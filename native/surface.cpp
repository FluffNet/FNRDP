#include "surface.h"
#include "rust_core.h"
#include <QMimeData>
#include <QDragEnterEvent>
#include <QDropEvent>
#include <QHoverEvent>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QSGImageNode>
#include <QSGRectangleNode>
#include <QQuickWindow>
#include <QSGTexture>
#include <QSGRendererInterface>
#include <QWheelEvent>
// The native texture itself and its EGL lifetime are owned by Rust.
class SurfaceNode final : public QSGNode {
  public:
    void *nativeTexture=nullptr;
    ~SurfaceNode() override {fnrdp_native_texture_free(nativeTexture);fnrdp_native_texture_cache_clear();}
};
RemoteSurface::RemoteSurface(QQuickItem *parent) : QQuickItem(parent), m_input(fnrdp_input_new()) {
    setAcceptedMouseButtons(Qt::AllButtons);
    setAcceptHoverEvents(true);
    setFlag(ItemIsFocusScope);
    setFlag(ItemAcceptsDrops);
    setFlag(ItemHasContents);
    setSmooth(false); // Native-resolution desktop pixels must not be filtered twice.
    connect(this, &QQuickItem::windowChanged, this, [this](QQuickWindow *view) {
        if (m_watchedWindow) {
            m_watchedWindow->removeEventFilter(this);
            disconnect(m_watchedWindow, nullptr, this, nullptr);
        }
        m_watchedWindow = view;
        m_nativeAllowed=true;
        m_revision=0;
        if (view) {
            view->installEventFilter(this);
            connect(view, &QWindow::screenChanged, this, [this] { m_resizeTimer.start(); });
        }
        m_resizeTimer.start();
    });
    m_resizeTimer.setInterval(350);
    m_resizeTimer.setSingleShot(true);
    connect(&m_resizeTimer, &QTimer::timeout, this, [this] {
        if (m_backend && m_autoResize) {
            m_backend->resizeDesktop(qRound(width()), qRound(height()), window() ? window()->devicePixelRatio() : 1.0);
        }
    });
}
void RemoteSurface::setBackend(Backend *backend) {
    if (m_backend == backend) {
        return;
    }
    if (m_backend) {
        disconnect(m_backend, nullptr, this, nullptr);
    }
    m_backend = backend;
    if (backend) {
        setCursor(backend->remoteCursor());
        connect(backend, &Backend::frameChanged, this, &RemoteSurface::refreshFrame);
        connect(backend, &Backend::cursorChanged, this,
                [this](QCursor cursor) { setCursor(cursor); });
        connect(backend, &Backend::stateChanged, this, [this] {
            if (m_backend->state() == "connected") {
                m_nativeAllowed=true;
                m_revision=0;
                forceActiveFocus();
                m_resizeTimer.start();
            } else {
                releaseKeys();
            }
        });
    }
    emit backendChanged();
}
QRect RemoteSurface::sourceRect() const {
    return m_viewport.isValid() ? m_viewport : QRect(QPoint(),m_frameSize);
}
RemoteSurface::~RemoteSurface() { releaseKeys(); fnrdp_input_free(m_input); }
QVariantMap RemoteSurface::displayGeometry() const {
    const auto source = sourceRect();
    const auto request = QJsonDocument(QJsonObject{{"sourceWidth",source.width()},{"sourceHeight",source.height()},{"width",width()},{"height",height()},{"ratio",window()?window()->devicePixelRatio():1.0}}).toJson(QJsonDocument::Compact);
    return rustObject(fnrdp_surface_rect(request.constData()));
}
QRectF RemoteSurface::desktopRect() const {
    const auto v = displayGeometry();
    return {v.value("x").toDouble(),v.value("y").toDouble(),v.value("width").toDouble(),v.value("height").toDouble()};
}
void RemoteSurface::refreshFrame() {
    if (!m_backend) return;
    const bool nativeAvailable=m_nativeAllowed && window() && window()->rendererInterface()->graphicsApi()==QSGRendererInterface::OpenGL;
    fnrdp_gpu_presentation_available(nativeAvailable);
    if(nativeAvailable){
        const auto native=m_backend->nativeFrame(m_viewport,m_revision);
        if(native.owner){
            m_gpuLease=std::shared_ptr<void>(native.owner,fnrdp_image_ref_free);
            m_imageLease=native.owner;m_frame={};m_frameSize=QSize(native.width,native.height);
            m_revision=native.revision;m_textureDirty=true;update();return;
        }
    }
    const auto image=m_backend->frame(m_viewport,&m_revision,&m_imageLease);
    if(image.isNull())return;
    m_gpuLease.reset();m_frame=image;m_frameSize=image.size();m_textureDirty=true;update();
}
QSGNode *RemoteSurface::updatePaintNode(QSGNode *node, UpdatePaintNodeData *) {
    if(!node){
        node=new SurfaceNode;
        node->appendChildNode(window()->createRectangleNode());
        m_textureDirty=true;
    }
    auto *background=static_cast<QSGRectangleNode *>(node->firstChild());
    background->setRect(boundingRect()); background->setColor(QColor("#15191e"));
    if(m_textureDirty){
        QSGTexture *texture=nullptr;void *nativeOwner=nullptr;
        if(m_gpuLease){
            window()->beginExternalCommands();
            const auto native=fnrdp_native_texture(m_imageLease);
            window()->endExternalCommands();
            if(native.owner){
                texture=QNativeInterface::QSGOpenGLTexture::fromNative(native.texture,window(),m_frameSize);
                nativeOwner=native.owner;
            }
            if(!texture){
                fnrdp_native_texture_free(nativeOwner);
                m_nativeAllowed=false;
                fnrdp_gpu_presentation_available(false);
                QMetaObject::invokeMethod(this,[this]{m_revision=0;refreshFrame();update();},Qt::QueuedConnection);
                return node;
            }
        }else if(!m_frame.isNull()) texture=window()->createTextureFromImage(m_frame);
        if(auto *old=background->nextSibling()){node->removeChildNode(old);delete old;}
        auto *surfaceNode=static_cast<SurfaceNode *>(node);
        fnrdp_native_texture_free(surfaceNode->nativeTexture);surfaceNode->nativeTexture=nativeOwner;
        if(texture){
            auto *image=window()->createImageNode();
            image->setTexture(texture);
            image->setOwnsTexture(true); node->appendChildNode(image);
            connect(window(),&QQuickWindow::frameSwapped,window(),[keep=m_frame,gpuKeep=m_gpuLease,lease=m_imageLease]{
                Q_UNUSED(keep);Q_UNUSED(gpuKeep);fnrdp_image_presented(lease);
            },Qt::ConnectionType(Qt::DirectConnection|Qt::SingleShotConnection));
        }
        m_textureDirty=false;
    }
    if(auto *image=static_cast<QSGImageNode *>(background->nextSibling())){
        image->setRect(desktopRect()); image->setSourceRect(QRect(QPoint(),m_frameSize));
        image->setFiltering(displayGeometry().value("native").toBool()?QSGTexture::Nearest:QSGTexture::Linear);
    }
    return node;
}
void RemoteSurface::dispatch(const QVariantMap &event) {
    const auto request=QJsonDocument(QJsonObject::fromVariantMap(event)).toJson(QJsonDocument::Compact);
    auto *result=fnrdp_input_event(m_input,request.constData());
    const auto commands=QJsonDocument::fromJson(QByteArray(result)).array(); fnrdp_string_free(result);
    if (!m_backend) return;
    for (const auto &command:commands) {
        const auto c=command.toObject();
        switch(c.value("kind").toInt()) {
        case 0: m_backend->key(c.value("code").toInt(),c.value("down").toBool(),c.value("repeat").toBool()); break;
        case 1: m_backend->pasteText(c.value("text").toString()); break;
        case 2: m_backend->mouse(c.value("code").toInt(),c.value("x").toInt(),c.value("y").toInt()); break;
        }
    }
}
QPoint RemoteSurface::remotePoint(QPointF pos) const {
    auto rect = desktopRect();
    const auto source = sourceRect();
    const int w = m_backend ? m_backend->remoteWidth() : 1, h = m_backend ? m_backend->remoteHeight() : 1;
    return MonitorLayout::mapInput(source, rect, pos, QSize(w,h));
}
void RemoteSurface::keyEvent(QKeyEvent *event, bool down) {
    if (event->key() == Qt::Key_NumLock && m_backend && m_backend->synchronizesNumLock()) {
        event->accept();
        return;
    }
    dispatch({{"type","key"},{"key",event->key()},{"modifiers",int(event->modifiers())},{"scan",event->nativeScanCode()},{"text",event->text()},{"down",down},{"repeat",event->isAutoRepeat()}}); event->accept();
}
void RemoteSurface::keyPressEvent(QKeyEvent *event) { keyEvent(event,true); }
void RemoteSurface::keyReleaseEvent(QKeyEvent *event) { keyEvent(event,false); }
void RemoteSurface::mouseEvent(QMouseEvent *event, bool down, bool move) {
    const auto p=remotePoint(event->position());
    dispatch({{"type","mouse"},{"x",p.x()},{"y",p.y()},{"button",int(event->button())},{"down",down},{"move",move}}); event->accept();
}
void RemoteSurface::mousePressEvent(QMouseEvent *event) { forceActiveFocus(); mouseEvent(event,true,false); }
void RemoteSurface::mouseReleaseEvent(QMouseEvent *event) { mouseEvent(event,false,false); }
void RemoteSurface::mouseMoveEvent(QMouseEvent *event) { mouseEvent(event,false,true); }
void RemoteSurface::hoverMoveEvent(QHoverEvent *event) {
    const auto p=remotePoint(event->position());
    dispatch({{"type","mouse"},{"x",p.x()},{"y",p.y()},{"move",true}}); event->accept();
}
void RemoteSurface::wheelEvent(QWheelEvent *event) {
    const auto p=remotePoint(event->position());
    dispatch({{"type","wheel"},{"x",p.x()},{"y",p.y()},{"deltaX",event->angleDelta().x()},{"deltaY",event->angleDelta().y()}}); event->accept();
}
void RemoteSurface::releaseKeys() { dispatch({{"type","release"}}); }
void RemoteSurface::focusOutEvent(QFocusEvent *event) {
    releaseKeys();
    QQuickItem::focusOutEvent(event);
}
void RemoteSurface::geometryChange(const QRectF &now, const QRectF &old) {
    QQuickItem::geometryChange(now, old);
    update();
    m_resizeTimer.start();
}

void RemoteSurface::dragEnterEvent(QDragEnterEvent *event) {
    if (m_backend && m_backend->state() == "connected" && m_backend->fileClipboardAvailable() &&
        m_backend->config().value("clipboard").toString() == "1" &&
        !localFileUris(event->mimeData()->urls()).isEmpty()) {
        event->setDropAction(Qt::CopyAction);
        event->accept();
    } else event->ignore();
}
void RemoteSurface::dragMoveEvent(QDragMoveEvent *event) {
    if (desktopRect().contains(event->position())) {
        event->setDropAction(Qt::CopyAction);
        event->accept();
    } else event->ignore();
}
void RemoteSurface::dropEvent(QDropEvent *event) {
    if (!desktopRect().contains(event->position())) { event->ignore(); return; }
    const auto point = remotePoint(event->position());
    if (m_backend && m_backend->dropFiles(event->mimeData()->urls(), point.x(), point.y())) {
        releaseKeys();
        forceActiveFocus();
        event->setDropAction(Qt::CopyAction);
        event->accept();
    } else event->ignore();
}

bool RemoteSurface::eventFilter(QObject *object, QEvent *event) {
    if (object == m_watchedWindow && event->type() == QEvent::DevicePixelRatioChange) {
        m_resizeTimer.start(); update();
    }
    return QQuickItem::eventFilter(object, event);
}
