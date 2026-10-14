#pragma once
#include "backend.h"
#include <QQuickPaintedItem>
#include <QPointer>
#include <QTimer>
class RemoteSurface : public QQuickPaintedItem {
    Q_OBJECT
    Q_PROPERTY(Backend *backend READ backend WRITE setBackend NOTIFY backendChanged)
    Q_PROPERTY(QRect viewport READ viewport WRITE setViewport NOTIFY viewportChanged)
    Q_PROPERTY(bool autoResize READ autoResize WRITE setAutoResize)
  public:
    explicit RemoteSurface(QQuickItem *parent = nullptr);
    ~RemoteSurface() override;
    Backend *backend() const { return m_backend; }
    void setBackend(Backend *backend);
    void paint(QPainter *painter) override;
    QRect viewport() const { return m_viewport; }
    void setViewport(QRect viewport) { if (viewport != m_viewport) { m_viewport = viewport; update(); emit viewportChanged(); } }
    bool autoResize() const { return m_autoResize; }
    void setAutoResize(bool enabled) { if (m_autoResize == enabled) return; m_autoResize = enabled; if (enabled) m_resizeTimer.start(); else m_resizeTimer.stop(); }
  signals:
    void backendChanged();
    void viewportChanged();

  protected:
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
    QRect m_viewport;
    bool m_autoResize = true;
    void *m_input = nullptr;
    QTimer m_resizeTimer;
    QPointer<QQuickWindow> m_watchedWindow;
};
