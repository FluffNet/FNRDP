#pragma once
#include <QVariantMap>
#include <QObject>
#include <QPointer>
#include <QThread>
#include <QTimer>

class Credentials final : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool busy READ busy NOTIFY changed)
    Q_PROPERTY(bool available READ available CONSTANT)
    Q_PROPERTY(bool stored READ stored NOTIFY changed)
    Q_PROPERTY(bool deriving READ deriving NOTIFY changed)
    Q_PROPERTY(QString message READ message NOTIFY changed)
  public:
    explicit Credentials(QObject *parent = nullptr);
    ~Credentials() override;
    bool busy() const { return m_busy; }
    bool available() const { return true; }
    bool stored() const { return m_stored; }
    bool deriving() const { return m_deriving; }
    QString message() const { return m_message; }
    void setIdentity(QString identity);
    Q_INVOKABLE void startup();
    Q_INVOKABLE void requestPassword();
    Q_INVOKABLE void forget();
    Q_INVOKABLE void submitMasterPassword(QString password);
    Q_INVOKABLE void cancelMasterPassword();
    void remember(QString identity, QString password);
    bool hasRememberedIdentity(const QString &identity) const;
    void reject(QString identity);
  signals:
    void changed();
    void passwordReady(QString password, bool saved);
    void operationFinished(bool success);
    void masterPasswordRequested(bool create);
    void masterPasswordFinished(bool success, QString message);

  private:
    QVariantMap handle(const QVariantMap &request);
    void walletRequest(const QVariantMap &request);
    void refresh();
    void *m_rust = nullptr;
    QString m_key, m_message, m_walletName;
    bool m_busy = false, m_stored = false, m_deriving = false;
    QPointer<QThread> m_worker;
    QTimer m_probe;
};
