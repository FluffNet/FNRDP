#pragma once
// Only system Qt/KDE display APIs. Session/window/bar behavior is QML-owned.
#include <QObject>
#include <QRect>
#include <QVariantList>
#include <QPointer>
#include <QHash>
#include <QSharedPointer>
class QScreen;class QQuickWindow;
namespace KScreen{class Config;}
namespace KWayland::Client{class PlasmaShell;class PlasmaShellSurface;}
class DisplayPlatform final:public QObject {
    Q_OBJECT
    Q_PROPERTY(QVariantList screens READ screens NOTIFY screensChanged)
    Q_PROPERTY(int hostMonitorCount READ hostMonitorCount NOTIFY screensChanged)
public:
    explicit DisplayPlatform(QObject *parent=nullptr);
    ~DisplayPlatform() override;
    QVariantList screens() const;int hostMonitorCount() const;
    Q_INVOKABLE QVariantMap plan(bool all,bool primaryOnly=false,QVariantMap remote={},QString preferredScreen={}) const;
    Q_INVOKABLE QRect screenGeometry(QString name) const;
    Q_INVOKABLE double pixelRatio(QQuickWindow *window) const;
    Q_INVOKABLE void watchWindow(QQuickWindow *window);
    Q_INVOKABLE bool place(QQuickWindow *window,QString screen);
    Q_INVOKABLE void satellite(QQuickWindow *window,QQuickWindow *primary);
signals:void screensChanged();
protected:bool eventFilter(QObject *,QEvent *) override;
private:
    void watchScreen(QScreen *screen);void updateOutputs();void configureSatellite(QQuickWindow *window);
    QSharedPointer<KScreen::Config> m_config;
    QPointer<KWayland::Client::PlasmaShell> m_shell;
    QHash<QQuickWindow *,QPointer<KWayland::Client::PlasmaShellSurface>> m_surfaces;
};
