#pragma once
#include "credentials.h"
#include "session.h"
#include <QImage>
#include <QCursor>
#include <QObject>
#include <QStringList>
#include <QTimer>
#include <QUrl>
#include <QVariantMap>
struct RustImageRef;

class Backend final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QVariantMap config READ config NOTIFY configChanged)
    Q_PROPERTY(QVariantMap windowState READ windowState CONSTANT)
    Q_PROPERTY(QVariantMap connectionBarState READ connectionBarState NOTIFY connectionBarStateChanged)
    Q_PROPERTY(QStringList pinnedComputers READ pinnedComputers NOTIFY recentChanged)
    Q_PROPERTY(QStringList recentComputers READ recentComputers NOTIFY recentChanged)
    Q_PROPERTY(QString state READ state NOTIFY stateChanged)
    Q_PROPERTY(QString message READ message NOTIFY stateChanged)
    Q_PROPERTY(bool credentialsRejected READ credentialsRejected NOTIFY stateChanged)
    Q_PROPERTY(bool usernameSaved READ usernameSaved NOTIFY configChanged)
    Q_PROPERTY(bool confirmDisconnect READ confirmDisconnect NOTIFY preferencesChanged)
    Q_PROPERTY(QVariantMap certificate READ certificate NOTIFY certificateChanged)
    Q_PROPERTY(int remoteWidth READ remoteWidth NOTIFY desktopSizeChanged)
    Q_PROPERTY(int remoteHeight READ remoteHeight NOTIFY desktopSizeChanged)
    Q_PROPERTY(QVariantMap networkQuality READ networkQuality NOTIFY networkQualityChanged)
    Q_PROPERTY(QVariantMap sessionCapabilities READ sessionCapabilities NOTIFY sessionSettingsChanged)
    Q_PROPERTY(bool reconnectRequired READ reconnectRequired NOTIFY sessionSettingsChanged)
  public:
    explicit Backend(QObject *parent = nullptr);
    ~Backend() override;
    QVariantMap config() const { return m_config; }
    QVariantMap windowState() const { return m_windowState; }
    QVariantMap connectionBarState() const { return m_connectionBarState; }
    QStringList pinnedComputers() const { return m_pins; }
    Q_INVOKABLE void pinComputer(QString computer, bool enabled) {
        call({{"op", "pin"}, {"computer", computer}, {"enabled", enabled}});
        persist();
    }
    QStringList recentComputers() const { return m_recents; }
    QString state() const { return m_state; }
    QString message() const { return m_message; }
    bool credentialsRejected() const { return m_credentialsRejected; }
    bool usernameSaved() const { return m_usernameSaved; }
    bool confirmDisconnect() const { return m_confirmDisconnect; }
    QVariantMap certificate() const { return m_certificate; }
    int remoteWidth() const { return m_remoteWidth; }
    int remoteHeight() const { return m_remoteHeight; }
    QVariantMap networkQuality() const { return m_networkQuality; }
    bool synchronizesLockKey(Qt::Key key) const;
    QVariantMap sessionCapabilities() const { return m_sessionCapabilities; }
    bool reconnectRequired() const { return m_reconnectRequired; }
    bool fileClipboardAvailable() const { return m_fileClipboardAvailable; }
    bool dropFiles(QList<QUrl> files, int x, int y);
    QImage frame(QRect region={}, quint64 *revision=nullptr, void **lease=nullptr) const;
    RustImageRef nativeFrame(QRect region,quint64 revision) const;
    QCursor remoteCursor() const { return m_cursor; }
    Q_INVOKABLE void setSharedFolder(QUrl folder);
    Q_INVOKABLE void discardPendingSessionSettings();
    Q_INVOKABLE void setOption(QString key, QVariant value);
    Q_INVOKABLE bool validate(bool requireUsername = true);
    Q_INVOKABLE void requestConnection();
    Q_INVOKABLE void removeRecentComputer(QString computer);
    Q_INVOKABLE void saveWindowState(int width, int height, bool expanded, int tab);
    Q_INVOKABLE void saveConnectionBarState(QString edge, double offset, double width,
                                            bool pinned);
    Q_INVOKABLE void connectToHost(QString password, bool remember = false,
                                   bool savedPassword = false);
    Q_INVOKABLE void editUsername();
    Credentials *credentials() const { return m_credentials; }
    Q_INVOKABLE void disconnectFromHost();
    Q_INVOKABLE void reconnectToHost();
    Q_INVOKABLE void setDisconnectConfirmation(bool enabled);
    Q_INVOKABLE void answerCertificate(int decision);
    Q_INVOKABLE bool openProfile(QUrl file);
    Q_INVOKABLE void saveProfile(QUrl file);
    Q_INVOKABLE void sendCtrlAltDelete();
    Q_INVOKABLE void sendWindowsKey();
    Q_INVOKABLE void resizeDesktop(int width, int height, double pixelRatio = 1.0);
    Q_INVOKABLE bool setRemoteResolution(int width, int height);
    void setMonitorLayout(const MonitorLayout &layout);
    Q_INVOKABLE void setMultiMonitorActive(bool active);
    Q_INVOKABLE void setMonitorScreens(QVariantList screens);
    Q_INVOKABLE void pasteText(QString text);
    Q_INVOKABLE void key(quint32 code, bool down, bool repeat = false);
    Q_INVOKABLE void mouse(quint32 flags, int x, int y);
  signals:
    void configChanged();
    void preferencesChanged();
    void connectionBarStateChanged();
    void recentChanged();
    void stateChanged();
    void certificateChanged();
    void certificatePrompt();
    void desktopSizeChanged();
    void monitorLayoutFailed(QString reason);
    void networkQualityChanged();
    void sessionSettingsChanged();
    void sessionNotice(QString message);
    void frameChanged();
    void cursorChanged(QCursor cursor);
    void profileResult(bool success, QString message);

  private:
    QVariantMap call(const QVariantMap &request);
    void applyView(const QVariantMap &view);
    void persist();
    void updateCredentialIdentity();
    void setState(QString state, QString message);
    void *m_rust = nullptr;
    QString m_identity;
    QVariantMap m_config;
    QVariantMap m_sessionCapabilities;
    bool m_reconnectRequired = false;
    bool m_reconnectRequested = false;
    QVariantMap m_windowState;
    QVariantMap m_connectionBarState;
    QTimer m_saveTimer;
    QStringList m_recents, m_pins;
    QString m_state = "idle";
    QString m_message;
    QVariantMap m_certificate;
    void synchronizeLockKeys();
    class KModifierKeyInfo *m_lockKeys = nullptr;
    Session *m_session = nullptr;
    QThread *m_preflight = nullptr;
    bool m_preflightCancelled = false;
    void *m_frame=nullptr;
    QCursor m_cursor;
    int m_remoteWidth = 0, m_remoteHeight = 0;
    QVariantMap m_networkQuality{
        {"level", 0}, {"latencyMs", -1}, {"bandwidthKbps", -1}, {"measuredByRdp", false}};
    bool m_receivingClipboard = false;
    bool m_fileClipboardAvailable = false;
    bool m_credentialsRejected = false;
    bool m_usernameSaved = false;
    bool m_confirmDisconnect = true;
    Credentials *m_credentials = nullptr;
};
