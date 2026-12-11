#include "ui_tools.h"
#include "backend.h"
#include "rust_core.h"
#include "clipboard_image.h"
#include <QApplication>
#include <QImageWriter>
#include <QClipboard>
#include <QMimeData>
#include <QQuickItem>
#include <QQuickWindow>
#include <QMouseEvent>
#include <QKeyEvent>
#include <QWheelEvent>
#include <QDropEvent>
#include <QStandardPaths>
#include <QtGui/qtestsupport_gui.h>
QVariantMap UiTools::takeBoot(){return rustObject(fnrdp_boot());}
QVariantMap UiTools::io(QVariantMap request){const auto json=QJsonDocument(QJsonObject::fromVariantMap(request)).toJson(QJsonDocument::Compact);return rustObject(fnrdp_test_tools(json.constData()));}
void UiTools::finish(int code){qApp->exit(code);}
QObject *UiTools::find(QObject *root,QString name){
    if(!root)return nullptr;
    if(root->objectName()==name)return root;
    const auto candidates=root->findChildren<QObject *>(name);
    for(auto *candidate:candidates){if(auto *item=qobject_cast<QQuickItem *>(candidate)){if(item->isVisible())return item;}else if(candidate->property("visible").toBool())return candidate;}
    if(!candidates.isEmpty())return candidates.first();
    if(auto *window=qobject_cast<QQuickWindow *>(root))if(auto *found=find(window->contentItem(),name))return found;
    if(auto *item=qobject_cast<QQuickItem *>(root))for(auto *child:item->childItems())if(auto *found=find(child,name))return found;
    return nullptr;
}
bool UiTools::watchDirectory(QString path){
    connect(&files,&QFileSystemWatcher::directoryChanged,this,&UiTools::directoryChanged,Qt::UniqueConnection);
    return files.directories().contains(path)||files.addPath(path);
}
bool UiTools::capture(QObject *object,QString path,int compression,QRectF region){
    auto *window=qobject_cast<QQuickWindow *>(object);
    if(auto *item=qobject_cast<QQuickItem *>(object))window=item->window();
    if(!window&&object){auto *content=object->property("contentItem").value<QObject *>();if(auto *item=qobject_cast<QQuickItem *>(content))window=item->window();}
    if(!window)return false;
    auto image=window->grabWindow();
    if(!region.isEmpty())image=image.copy(region.toAlignedRect().intersected(image.rect()));
    if(compression<0)return image.save(path,"PNG");
    QImageWriter writer(path,"PNG");writer.setCompression(compression);return writer.write(image);
}
void UiTools::click(QQuickItem *item){if(!item||!item->window())return;auto *w=item->window();const auto p=item->mapToScene(QPointF(item->width()/2,item->height()/2));mouse(w,0,p,0);mouse(w,1,p,1);mouse(w,2,p,0);}
void UiTools::mouse(QQuickWindow *w,int kind,QPointF p,int buttons){if(!w)return;const auto type=kind==1?QEvent::MouseButtonPress:kind==2?QEvent::MouseButtonRelease:QEvent::MouseMove;QMouseEvent event(type,p,w->mapToGlobal(p.toPoint()),kind==0?Qt::NoButton:Qt::LeftButton,Qt::MouseButtons(buttons),Qt::NoModifier);QCoreApplication::sendEvent(w,&event);}
void UiTools::key(QQuickItem *item,int key,quint32 scan,bool down,int modifiers,bool throughWindow){if(!item)return;QKeyEvent event(down?QEvent::KeyPress:QEvent::KeyRelease,key,Qt::KeyboardModifiers(modifiers),scan,0,0);QCoreApplication::sendEvent(throughWindow&&item->window()?static_cast<QObject *>(item->window()):item,&event);}
void UiTools::wheel(QQuickItem *item,int x,int y,bool pixel){if(!item||!item->window())return;auto *w=item->window();const auto p=item->mapToScene(QPointF(8,item->height()/2));QWheelEvent event(p,w->mapToGlobal(p.toPoint()),pixel?QPoint(x,y):QPoint(),pixel?QPoint():QPoint(x,y),Qt::NoButton,Qt::NoModifier,pixel?Qt::ScrollUpdate:Qt::NoScrollPhase,false);QCoreApplication::sendEvent(pixel?static_cast<QObject *>(item):static_cast<QObject *>(w),&event);}
bool UiTools::drop(QQuickItem *item,QString path){if(!item)return false;QMimeData mime;mime.setUrls({QUrl::fromLocalFile(path)});QDropEvent event(QPointF(item->width()/2,item->height()/2),Qt::CopyAction,&mime,Qt::LeftButton,Qt::NoModifier);QCoreApplication::sendEvent(item,&event);return event.isAccepted();}
void UiTools::setClipboard(QVariantMap value){auto *mime=new QMimeData;if(value.contains("text"))mime->setText(value.value("text").toString());if(value.contains("image"))mime->setImageData(ClipboardImage::decode(QByteArray::fromBase64(value.value("image").toByteArray()),ClipboardImage::Png));if(value.contains("files")){QList<QUrl> files;for(const auto &p:value.value("files").toList())files.append(QUrl::fromLocalFile(p.toString()));mime->setUrls(files);}QApplication::clipboard()->setMimeData(mime);}
QVariantMap UiTools::clipboard() const{auto *clip=QApplication::clipboard();const auto *mime=clip->mimeData();const auto image=clip->image();QVariantList files;if(mime)for(const auto &url:mime->urls())files.append(url.toString());return {{"text",clip->text()},{"files",files},{"width",image.width()},{"height",image.height()},{"first",image.isNull()?QString():image.pixelColor(qMin(16,image.width()-1),qMin(16,image.height()-1)).name()},{"last",image.isNull()?QString():image.pixelColor(qMax(0,image.width()-16),qMax(0,image.height()-16)).name()},{"remote",mime&&mime->hasFormat("application/x-fnrdp-remote-clipboard")}};}
QString UiTools::desktop() const{return QStandardPaths::writableLocation(QStandardPaths::DesktopLocation);}
void UiTools::watchClipboard(){connect(QApplication::clipboard(),&QClipboard::dataChanged,this,&UiTools::clipboardChanged);}

QString UiTools::snapshot(QQuickWindow *window){return window?QString::fromLatin1(ClipboardImage::encode(window->grabWindow(),ClipboardImage::Png).toBase64()):QString();}
QString UiTools::framebuffer(Backend *backend){return backend?QString::fromLatin1(ClipboardImage::encode(backend->frame(),ClipboardImage::Png).toBase64()):QString();}
class TouchSequence final:public QTest::QTouchEventSequence {public:TouchSequence(QWindow *window,QPointingDevice *device):QTouchEventSequence(window,device,false){}};
void UiTools::touch(QQuickWindow *window,int kind,QPointF point){if(!window)return;static auto *device=QTest::createTouchDevice();TouchSequence sequence(window,device);if(kind==0)sequence.press(0,point.toPoint(),window);else if(kind==1)sequence.move(0,point.toPoint(),window);else sequence.release(0,point.toPoint(),window);sequence.commit(false);}
