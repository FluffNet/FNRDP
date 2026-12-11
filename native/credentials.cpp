#include "credentials.h"
#include "localization.h"
#include "rust_core.h"
#include <QGuiApplication>
#include <QWindow>
#include <memory>

static void erase(QByteArray &value) { fnrdp_cleanse(reinterpret_cast<unsigned char *>(value.data()),size_t(value.size())); value.clear(); }
struct Secret {
    QByteArray bytes, key;
    ~Secret() { erase(bytes); erase(key); }
};
Credentials::Credentials(QObject *parent) : QObject(parent) {
    m_rust = fnrdp_credentials_new(nullptr);
    m_probe.setSingleShot(true); m_probe.setInterval(150);
    connect(&m_probe, &QTimer::timeout, this, &Credentials::refresh);
    refresh();
}
Credentials::~Credentials() { if (m_worker) m_worker->wait(); fnrdp_credentials_free(m_rust); }
QVariantMap Credentials::handle(const QVariantMap &request) {
    auto encoded = QJsonDocument(QJsonObject::fromVariantMap(request)).toJson(QJsonDocument::Compact);
    const auto result = rustObject(fnrdp_credentials_call(m_rust, encoded.constData()));
    encoded.fill(0);
    m_key = result.value("key").toString(); m_walletName = result.value("wallet").toString();
    m_busy = result.value("busy").toBool(); m_stored = result.value("stored").toBool(); m_deriving = result.value("deriving").toBool(); m_message = fnrdpUiText(result.value("message").toString());
    emit changed();
    for (const auto &value : result.value("actions").toList()) {
        const auto action = value.toMap(); const auto type = action.value("type").toString();
        if (type == "probe") m_probe.start();
        else if (type == "wallet") walletRequest(action);
        else if (type == "master") emit masterPasswordRequested(action.value("create").toBool());
        else if (type == "master-finished") emit masterPasswordFinished(action.value("success").toBool(), fnrdpUiText(action.value("message").toString()));
        else if (type == "finished") emit operationFinished(action.value("success").toBool());
        else if (type == "password") emit passwordReady(action.value("password").toString(), action.value("saved").toBool());
        else if (type == "derive") {
            const auto serial = action.value("serial");
            auto secret = std::make_shared<Secret>(); secret->bytes = action.value("password").toString().toUtf8();
            const auto salt = QByteArray::fromBase64(action.value("salt").toByteArray());
            if(m_worker)m_worker->wait();
            m_worker = QThread::create([this, secret, salt, serial] {
                secret->key = rustBytes(fnrdp_derive_key(reinterpret_cast<const unsigned char *>(secret->bytes.constData()),size_t(secret->bytes.size()),reinterpret_cast<const unsigned char *>(salt.constData()),size_t(salt.size()))); erase(secret->bytes);
                QMetaObject::invokeMethod(this, [this, secret, serial] {
                    handle({{"op", "derived"}, {"serial", serial}, {"key", QString::fromLatin1(secret->key.toBase64())}});
                }, Qt::QueuedConnection);
            });
            m_worker->setParent(this);
            connect(m_worker, &QThread::finished, m_worker, &QObject::deleteLater);
            m_worker->start();
        }
    }
    return result;
}
void Credentials::refresh() { handle({{"op","native-refresh"}}); }
void Credentials::setIdentity(QString identity) { handle({{"op", "identity"}, {"identity", identity}}); }
void Credentials::startup() { refresh(); handle({{"op", "startup"}}); }
void Credentials::requestPassword() { refresh(); handle({{"op", "load"}}); }
void Credentials::remember(QString identity, QString password) { handle({{"op", "save"}, {"identity", identity}, {"password", password}}); password.fill(QChar(0)); }
void Credentials::forget() { handle({{"op", "forget"}}); }
void Credentials::reject(QString identity) { handle({{"op", "reject"}, {"identity", identity}}); }
void Credentials::submitMasterPassword(QString password) { handle({{"op", "master"}, {"password", password}}); password.fill(QChar(0)); }
void Credentials::cancelMasterPassword() { handle({{"op", "cancel"}}); }
bool Credentials::hasRememberedIdentity(const QString &identity) const {
    const auto request=QJsonDocument(QJsonObject{{"op","native-contains"},{"identity",identity}}).toJson(QJsonDocument::Compact);
    return rustObject(fnrdp_credentials_call(m_rust,request.constData())).value("contains").toBool();
}
void Credentials::walletRequest(const QVariantMap &request) {
    auto action=request;action.insert("wallet",m_walletName);
    const auto *window=QGuiApplication::focusWindow();action.insert("window",window?qint64(window->winId()):0);
    auto bytes=QJsonDocument(QJsonObject::fromVariantMap(action)).toJson(QJsonDocument::Compact);
    auto secret=std::make_shared<Secret>(); secret->bytes=std::move(bytes);
    if(m_worker)m_worker->wait();
    m_worker=QThread::create([this,secret] {
        auto result=rustObject(fnrdp_wallet_call(secret->bytes.constData()));erase(secret->bytes);
        QMetaObject::invokeMethod(this,[this,result] { auto reply=result;reply.insert("op","wallet-result");handle(reply); },Qt::QueuedConnection);
    });
    m_worker->setParent(this);connect(m_worker,&QThread::finished,m_worker,&QObject::deleteLater);m_worker->start();
}
