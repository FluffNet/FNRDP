#pragma once
#include <memory>
#include "backend.h"
#include <QQuickItem>
#include <QPixmap>
#include <QPointer>
#include <QTimer>
class RemoteSurface : public QQuickItem {
    Q_OBJECT
    Q_PROPERTY(Backend *backend READ backend WRITE setBackend NOTIFY backendChanged)
    Q_PROPERTY(QRect viewport READ viewport WRITE setViewport NOTIFY viewportChanged)
    Q_PROPERTY(bool autoResize READ autoResize WRITE setAutoResize)
  public:
    explicit RemoteSurface(QQuickItem *parent = nullptr);
    ~RemoteSurface() override;
    Backend *backend() const { return m_backend; }
    Q_INVOKABLE QVariantMap cursorInfo() const {
        const auto value = cursor(); const auto size = value.pixmap().size(); const auto point = value.hotSpot();
        return {{"shape", int(value.shape())}, {"width", size.width()}, {"height", size.height()}, {"x", point.x()}, {"y", point.y()}};
    }
    void setBackend(Backend *backend);
    Q_INVOKABLE void releaseInput() { releaseKeys(); }
    QRect viewport() const { return m_viewport; }
    void setViewport(QRect viewport) { if (viewport != m_viewport) { m_viewport = viewport; m_revision=0; refreshFrame(); update(); emit viewportChanged(); } }
    bool autoResize() const { return m_autoResize; }
    void setAutoResize(bool enabled) { if (m_autoResize == enabled) return; m_autoResize = enabled; if (enabled) m_resizeTimer.start(); else m_resizeTimer.stop(); }
  signals:
    void backendChanged();
    void viewportChanged();

  protected:
    QSGNode *updatePaintNode(QSGNode *, UpdatePaintNodeData *) override;
    void dragEnterEvent(QDragEnterEvent *) override;
    void dragMoveEvent(QDragMoveEvent *) override;
    void dropEvent(QDropEvent *) override;
    void keyPressEvent(QKeyEvent *) override;
    void keyReleaseEvent(QKeyEvent *) override;
    void mousePressEvent(QMouseEvent *) override;
    void mouseReleaseEvent(QMouseEvent *) override;
    void mouseMoveEvent(QMouseEvent *) override;
    void hoverMoveEvent(QHoverEvent *) override;
    void wheelEvent(QWheelEvent *) override;
    void focusOutEvent(QFocusEvent *) override;
    void geometryChange(const QRectF &, const QRectF &) override;
    bool eventFilter(QObject *, QEvent *) override;

  private:
    void refreshFrame();
    QRectF desktopRect() const;
    QVariantMap displayGeometry() const;
    void dispatch(const QVariantMap &event);
    void mouseEvent(QMouseEvent *, bool down, bool move);
    QRect sourceRect() const;
    QPoint remotePoint(QPointF) const;
    void keyEvent(QKeyEvent *, bool);
    void releaseKeys();
    Backend *m_backend = nullptr;
    QImage m_frame;
    QSize m_frameSize;
    std::shared_ptr<void> m_gpuLease;
    bool m_nativeAllowed=true;
    quint64 m_revision=0;
    bool m_textureDirty=true;
    void *m_imageLease=nullptr;
    QRect m_viewport;
    bool m_autoResize = true;
    void *m_input = nullptr;
    QTimer m_resizeTimer;
    QPointer<QQuickWindow> m_watchedWindow;
};
