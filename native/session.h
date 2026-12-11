#pragma once
// Qt worker/signal adapter. The FreeRDP runtime and all its data live in Rust.
#include "monitor_layout.h"
#include <QImage>
#include <QThread>
#include <QUrl>
#include <QVariantMap>
class Session final : public QThread {
    Q_OBJECT
public:
    Session(QVariantMap options, QString password, QString clipboard, QImage clipboardImage, QList<QUrl> clipboardFiles, MonitorLayout layout, QObject *parent=nullptr);
    ~Session() override;
    void stop(); void answerCertificate(int decision);
    void key(quint32 scan,bool down,bool repeat=false); void unicode(QString text);
    void synchronizeLockKeys(quint32 flags);
    void mouse(quint32 flags,int x,int y); void resizeDesktop(int width,int height);
    void setMonitorLayout(MonitorLayout layout);
    void setMonitorScreens(QVariantList screens);
    void setClipboard(QString text,QImage image={},QList<QUrl> files={});
    void dropFiles(QList<QUrl> files,int x,int y); void setRuntimeOption(QString key,bool enabled);
    void shortcut(const char *name);
    void *takeFrame();
signals:
    void status(QString state,QString message); void credentialsRejected(); void frameAvailable();
    void cursorImageAvailable(QImage image,QPoint hotspot); void cursorShapeAvailable(int shape);
    void certificateRequested(QVariantMap certificate); void fileClipboardAvailable(bool available);
    void clipboardAvailable(bool available); void displayControlAvailable(bool available,int maxMonitors);
    void remoteClipboard(QString text,QImage image,QList<QUrl> files);
    void desktopSize(int width,int height); void monitorLayoutFailed(QString reason);
    void networkQuality(int latencyMs,int bandwidthKbps,bool measuredByRdp);
protected: void run() override;
private:
    void input(QVariantMap value,const QByteArray &bytes={});
    void event(const char *json,const unsigned char *data,size_t length);
    void *m_rust=nullptr;
};
