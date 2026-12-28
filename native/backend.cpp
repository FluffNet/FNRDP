#include "backend.h"
#include "localization.h"
#include "rust_core.h"
#include <QApplication>
#include <KModifierKeyInfo>
#include <QClipboard>
#include <QMimeData>
#include <QUrl>
#include <QScreen>
#include <QWindow>
#include <memory>

Backend::Backend(QObject *parent) : QObject(parent) {
    m_lockKeys = new KModifierKeyInfo(this);
    connect(m_lockKeys, &KModifierKeyInfo::keyLocked, this, [this](Qt::Key key, bool) {
        if ((key == Qt::Key_NumLock || key == Qt::Key_CapsLock))
            synchronizeLockKeys();
    });
    connect(m_lockKeys, &KModifierKeyInfo::keyAdded, this, [this](Qt::Key key) {
        if ((key == Qt::Key_NumLock || key == Qt::Key_CapsLock))
            synchronizeLockKeys();
    });
    m_credentials = new Credentials(this);
    m_rust = fnrdp_state_new(nullptr);
    if (!m_rust) qFatal("Could not read FNRDP preferences. The existing configuration has been preserved.");
    const auto view = call({{"op", "view"}});
    if (view.value("needsMigration").toBool()) call({{"op", "migrate"}, {"found", m_credentials->hasRememberedIdentity(view.value("identity").toString())}});
    updateCredentialIdentity();
    m_saveTimer.setSingleShot(true);
    m_saveTimer.setInterval(200);
    connect(&m_saveTimer, &QTimer::timeout, this, &Backend::persist);
    connect(qApp, &QCoreApplication::aboutToQuit, this, &Backend::persist);
    connect(QApplication::clipboard(), &QClipboard::dataChanged, this, [this] {
        const auto *mime = QApplication::clipboard()->mimeData();
        if (qEnvironmentVariableIsSet("FNRDP_TRACE")) {
            QTextStream(stderr) << "Clipboard change: " << m_state
                                << "; receiving: " << m_receivingClipboard << "; remote origin: "
                                << (mime && mime->hasFormat("application/x-fnrdp-remote-clipboard"))
                                << Qt::endl;
        }
        if (!m_receivingClipboard && m_session && m_state == "connected" && m_config.value("clipboard").toString() == "1" && mime &&
            !mime->hasFormat("application/x-fnrdp-remote-clipboard")) {
            m_session->setClipboard(mime->hasText() ? mime->text() : QString(),
                                    QApplication::clipboard()->image(), mime->hasUrls() ? mime->urls() : QList<QUrl>());
        }
    });
}
Backend::~Backend() {
    if (m_preflight) { m_preflight->requestInterruption(); m_preflight->wait(); }
    persist();
    if (m_session) {
        m_session->stop();
        m_session->wait();
        delete m_session;
    }
    fnrdp_state_free(m_rust);
    fnrdp_snapshot_free(m_frame);
    m_rust = nullptr;
}
QImage Backend::frame(QRect region, quint64 *revision, void **lease) const {
    const auto image=fnrdp_snapshot_region(m_frame,region.x(),region.y(),region.width(),region.height(),revision?*revision:0);
    if(!image.data)return {};
    if(revision)*revision=image.revision;
    if(lease)*lease=image.owner;
    return QImage(image.data,image.width,image.height,image.stride,QImage::Format_RGB32,
        [](void *owner){fnrdp_image_ref_free(owner);},image.owner);
}
RustImageRef Backend::nativeFrame(QRect region,quint64 revision) const {
    return fnrdp_snapshot_native_region(m_frame,region.x(),region.y(),region.width(),region.height(),revision);
}
QVariantMap Backend::call(const QVariantMap &request) {
    auto encoded = QJsonDocument(QJsonObject::fromVariantMap(request)).toJson(QJsonDocument::Compact);
    const auto result = rustObject(fnrdp_state_call(m_rust, encoded.constData()));
    encoded.fill(0);
    applyView(result);
    const auto remember = result.value("remember").toMap();
    if (!remember.isEmpty()) m_credentials->remember(remember.value("identity").toString(), remember.value("password").toString());
    const auto rejected = result.value("rejectIdentity").toString();
    if (!rejected.isEmpty()) m_credentials->reject(rejected);
    for (const auto &identity : result.value("forgetIdentities").toList()) {
        if (m_credentials->hasRememberedIdentity(identity.toString())) m_credentials->reject(identity.toString());
    }
    if (result.value("requestPassword").toBool()) m_credentials->requestPassword();
    return result;
}
void Backend::applyView(const QVariantMap &view) {
    if (!view.contains("config")) return;
    const auto config = view.value("config").toMap();
    const bool usernameSaved = view.value("usernameSaved").toBool();
    const bool configChanged = m_config != config || m_usernameSaved != usernameSaved;
    m_config = config; m_usernameSaved = usernameSaved;
    const bool confirmDisconnect = view.value("confirmDisconnect", true).toBool();
    const bool preferencesChanged = m_confirmDisconnect != confirmDisconnect;
    m_confirmDisconnect = confirmDisconnect;
    m_windowState = view.value("window").toMap();
    const auto bar = view.value("bar").toMap();
    const bool barChanged = m_connectionBarState != bar;
    m_connectionBarState = bar;
    QStringList recents;
    for (const auto &item : view.value("recents").toList()) recents.append(item.toString());
    const auto pins = view.value("pins").toStringList();
    const bool recentChanged = m_recents != recents || m_pins != pins;
    m_recents = recents;
    m_pins = pins;
    const auto state = view.value("state").toString(), message = fnrdpUiText(view.value("message").toString());
    const bool rejected = view.value("credentialsRejected").toBool();
    const bool stateChanged = m_state != state || m_message != message || m_credentialsRejected != rejected;
    m_state = state; m_message = message; m_credentialsRejected = rejected;
    m_fileClipboardAvailable = view.value("fileClipboardAvailable").toBool();
    const auto capabilities = view.value("sessionCapabilities").toMap();
    const bool reconnect = view.value("reconnectRequired").toBool();
    const bool settingsChanged = m_sessionCapabilities != capabilities || m_reconnectRequired != reconnect;
    m_sessionCapabilities = capabilities; m_reconnectRequired = reconnect;
    m_identity = view.value("identity").toString();
    if (configChanged) emit this->configChanged();
    if (preferencesChanged) emit this->preferencesChanged();
    if (barChanged) emit connectionBarStateChanged();
    if (recentChanged) emit this->recentChanged();
    if (settingsChanged) emit sessionSettingsChanged();
    if (stateChanged) {
        if (state != "connected") { m_networkQuality = {{"level", 0}, {"latencyMs", -1}, {"bandwidthKbps", -1}, {"measuredByRdp", false}}; emit networkQualityChanged(); }
        emit this->stateChanged();
    }
}
void Backend::setSharedFolder(QUrl folder) {
    if (folder.isLocalFile() && folder.authority().isEmpty()) setOption("shareFolder", folder.toLocalFile());
}
void Backend::discardPendingSessionSettings() {
    if (call({{"op", "discard-pending-session-settings"}}).value("ok").toBool()) m_saveTimer.start();
}
void Backend::setOption(QString key, QVariant value) {
    if (!call({{"op", "set-option"}, {"key", key}, {"value", value.toString()}}).value("ok").toBool()) return;
    m_saveTimer.start(); updateCredentialIdentity();
    if (m_session && m_state == "connected" && (key == "clipboard" || key == "reconnect")) {
        const bool enabled = value.toString() == "1";
        m_session->setRuntimeOption(key, enabled);
        if (key == "clipboard" && enabled) {
            const auto *mime = QApplication::clipboard()->mimeData();
            if (mime && !mime->hasFormat("application/x-fnrdp-remote-clipboard"))
                m_session->setClipboard(mime->hasText() ? mime->text() : QString(), QApplication::clipboard()->image(), mime->hasUrls() ? mime->urls() : QList<QUrl>());
        }
    }
}
void Backend::persist() {
    if (!m_rust) return;
    const auto result=call({{"op","persist"}});
    if (!result.value("ok").toBool()) emit sessionNotice(fnrdpUiText(result.value("error").toString()));
}
void Backend::saveWindowState(int width, int height, bool expanded, int tab) { call({{"op", "window"}, {"width", width}, {"height", height}, {"expanded", expanded}, {"tab", tab}}); m_saveTimer.start(); }
void Backend::saveConnectionBarState(QString edge, double offset, double width, bool pinned) { call({{"op", "bar"}, {"edge", edge}, {"offset", offset}, {"width", width}, {"pinned", pinned}}); m_saveTimer.start(); }
void Backend::setState(QString state, QString message) { call({{"op", "status"}, {"state", state}, {"message", message}}); if (state == "connected") { synchronizeLockKeys(); persist(); } }
bool Backend::validate(bool requireUsername) { return call({{"op", "validate"}, {"requireUsername", requireUsername}}).value("ok").toBool(); }
void Backend::requestConnection() {
    if (m_preflight || m_credentials->busy() || (m_session && m_session->isRunning())) return;
    const auto begin = call({{"op", "preflight-begin"}});
    if (!begin.value("ok").toBool()) return;
    const auto wire = begin.value("probeWire").toString().toUtf8();
    const auto target = begin.value("probeTarget").toString();
    auto result = std::make_shared<QString>();
    auto *thread = QThread::create([wire, result] {
        char *value = fnrdp_preflight(wire.constData(), +[] { return QThread::currentThread()->isInterruptionRequested(); });
        *result = QString::fromUtf8(value); fnrdp_string_free(value);
    });
    m_preflightCancelled = false;
    m_preflight = thread;
    thread->setParent(this);
    connect(thread, &QThread::finished, this, [this, thread, target, result] {
        m_preflight = nullptr;
        call({{"op", "preflight-result"}, {"target", target}, {"cancelled", m_preflightCancelled},
              {"error", result->startsWith('!') ? result->mid(1) : QString()}});
        thread->deleteLater();
    });
    thread->start();
}
void Backend::removeRecentComputer(QString computer) {
    if (m_preflight || (m_session && m_session->isRunning())) return;
    call({{"op", "forget-connection"}, {"computer", computer}});
    updateCredentialIdentity(); persist();
}
void Backend::updateCredentialIdentity() { m_credentials->setIdentity(m_identity); }
void Backend::editUsername() { call({{"op", "edit-username"}}); }
void Backend::setMultiMonitorActive(bool active) { call({{"op", "multimon"}, {"active", active}}); }
void Backend::connectToHost(QString password, bool remember, bool savedPassword) {
    if (m_session && m_session->isRunning()) {
        return;
    }
    if (!call({{"op", "begin"}, {"password", password}, {"remember", remember}, {"savedPassword", savedPassword}}).value("ok").toBool()) return;
    persist();
    delete m_session;
    fnrdp_snapshot_free(m_frame); m_frame = nullptr;
    m_remoteWidth = m_remoteHeight = 0;
    const auto *clipboardMime = QApplication::clipboard()->mimeData();
    const auto screens=MonitorLayout::hostScreens();
    QJsonArray monitors;
    for(const auto &s:screens)monitors.append(QJsonObject{{"name",s.name},{"x",s.geometry.x()},{"y",s.geometry.y()},{"width",s.geometry.width()},{"height",s.geometry.height()},{"physicalWidth",s.physicalSize.width()},{"physicalHeight",s.physicalSize.height()},{"refreshRate",s.refreshRate},{"orientation",s.orientation},{"primary",s.primary},{"scale",s.pixelRatio}});
    const auto plan=QJsonDocument(QJsonObject{{"screens",monitors},{"initial",true},{"options",QJsonObject::fromVariantMap(m_config)},{"preferredScreen",QGuiApplication::focusWindow() && QGuiApplication::focusWindow()->screen() ? QGuiApplication::focusWindow()->screen()->name() : QString()}}).toJson(QJsonDocument::Compact);
    const auto initialLayout=MonitorLayout::fromValue(rustObject(fnrdp_display_plan(plan.constData())));
    setMultiMonitorActive(initialLayout.monitors.size() > 1);
    m_session = new Session(m_config, std::move(password),
        clipboardMime && clipboardMime->hasText() ? clipboardMime->text() : QString(),
        QApplication::clipboard()->image(), clipboardMime && clipboardMime->hasUrls() && !clipboardMime->hasFormat("application/x-fnrdp-remote-clipboard") ? clipboardMime->urls() : QList<QUrl>(), initialLayout, this);
    connect(m_session, &Session::monitorLayoutFailed, this, &Backend::monitorLayoutFailed);
    connect(m_session, &Session::fileClipboardAvailable, this, [this](bool available) { call({{"op", "file-clipboard"}, {"available", available}}); });
    connect(m_session, &Session::clipboardAvailable, this, [this](bool available) { call({{"op", "session-capabilities"}, {"clipboard", available}}); });
    connect(m_session, &Session::displayControlAvailable, this, [this](bool available, int count) { call({{"op", "session-capabilities"}, {"displayControl", available}, {"maxMonitors", count}}); });
    connect(m_session, &Session::credentialsRejected, this, [this] { call({{"op", "auth-rejected"}}); });
    connect(m_session, &Session::status, this, &Backend::setState);
    connect(m_session, &QThread::finished, this, [this] {
        if (m_reconnectRequested) { m_reconnectRequested = false; requestConnection(); }
    });
    connect(m_session, &Session::frameAvailable, this, [this] {
        fnrdp_snapshot_free(m_frame);
        m_frame = m_session->takeFrame();
        emit frameChanged();
    });
    connect(m_session, &Session::cursorImageAvailable, this, [this](QImage image, QPoint hotspot) {
        m_cursor = QCursor(QPixmap::fromImage(image), hotspot.x(), hotspot.y());
        emit cursorChanged(m_cursor);
    });
    connect(m_session, &Session::cursorShapeAvailable, this,
            [this](int shape) { m_cursor = QCursor(Qt::CursorShape(shape)); emit cursorChanged(m_cursor); });
    connect(m_session, &Session::desktopSize, this, [this](int w, int h) {
        m_remoteWidth = w;
        m_remoteHeight = h;
        emit desktopSizeChanged();
    });
    connect(m_session, &Session::networkQuality, this,
            [this](int latency, int bandwidth, bool rdp) {
                const QVariantMap quality{
                    {"level", fnrdp_connection_quality(latency)}, {"latencyMs", latency}, {"bandwidthKbps", bandwidth}, {"measuredByRdp", rdp}};
                if (quality != m_networkQuality) {
                    m_networkQuality = quality;
                    emit networkQualityChanged();
                }
            });
    connect(m_session, &Session::certificateRequested, this, [this](QVariantMap certificate) {
        m_certificate = std::move(certificate);
        emit certificateChanged();
        emit certificatePrompt();
    });
    connect(m_session, &Session::remoteClipboard, this, [this](QString text, QImage image, QList<QUrl> files) {
        if (m_state != "connected" || m_config.value("clipboard").toString() != "1") return;
        m_receivingClipboard = true;
        auto *mime = new QMimeData;
        if (!text.isNull()) mime->setText(text);
        if (!image.isNull()) mime->setImageData(image);
        if (!files.isEmpty()) {
            mime->setUrls(files);
            mime->setData("application/x-kde-cutselection", "0");
            QByteArray gnome("copy\n");
            for (const auto &file : files) gnome += file.toEncoded(QUrl::FullyEncoded) + '\n';
            mime->setData("x-special/gnome-copied-files", gnome);
        }
        // Wayland can notify asynchronously, after this callback has returned.
        mime->setData("application/x-fnrdp-remote-clipboard", "1");
        QApplication::clipboard()->setMimeData(mime);
        m_receivingClipboard = false;
    });
    setState("connecting", tr("Preparing connection…"));
    synchronizeLockKeys();
    m_session->start();
}
void Backend::disconnectFromHost() {
    m_reconnectRequested = false;
    if (m_preflight) {
        m_preflightCancelled = true;
        m_preflight->requestInterruption();
    }
    if (m_session) {
        m_session->stop();
    }
}
void Backend::reconnectToHost() {
    if (m_state != "connected") return;
    m_reconnectRequested = true;
    m_session->stop();
}
void Backend::setDisconnectConfirmation(bool enabled) {
    call({{"op", "disconnect-confirmation"}, {"enabled", enabled}});
    persist();
}
void Backend::answerCertificate(int decision) {
    if (m_session) {
        m_session->answerCertificate(decision);
    }
}
void Backend::key(quint32 code, bool down, bool repeat) {
    if (m_session && m_state == "connected") {
        m_session->key(code, down, repeat);
    }
}
bool Backend::synchronizesLockKey(Qt::Key key) const {
    return (key == Qt::Key_NumLock || key == Qt::Key_CapsLock) && m_lockKeys->knowsKey(key);
}
void Backend::synchronizeLockKeys() {
    if (!m_session || !m_lockKeys->knowsKey(Qt::Key_NumLock))
        return;
    const quint32 flags = (m_lockKeys->isKeyLocked(Qt::Key_ScrollLock) ? 1 : 0)
        | (m_lockKeys->isKeyLocked(Qt::Key_NumLock) ? 2 : 0)
        | (m_lockKeys->isKeyLocked(Qt::Key_CapsLock) ? 4 : 0);
    m_session->synchronizeLockKeys(flags);
}
void Backend::mouse(quint32 flags, int x, int y) {
    if (m_session && m_state == "connected") {
        m_session->mouse(flags, x, y);
    }
}
void Backend::resizeDesktop(int width, int height, double pixelRatio) {
    if (m_session && call({{"op", "can-resize"}}).value("allowed").toBool()) {
        const auto *screen = QGuiApplication::focusWindow() ? QGuiApplication::focusWindow()->screen() : MonitorLayout::primaryScreen();
        const auto layout = MonitorLayout::single(QSize(width, height), pixelRatio, screen ? screen->refreshRate() : 60.0);
        if (layout.valid()) m_session->setMonitorLayout(layout);
    }
}
bool Backend::setRemoteResolution(int width, int height) {
    const auto result = call({{"op", "manual-resolution"}, {"width", width}, {"height", height}});
    if (!result.value("ok").toBool()) { emit sessionNotice(fnrdpUiText(result.value("error").toString())); return false; }
    m_saveTimer.start();
    const auto *screen = QGuiApplication::focusWindow() ? QGuiApplication::focusWindow()->screen() : MonitorLayout::primaryScreen();
    if (m_session) m_session->setMonitorLayout(MonitorLayout::single(QSize(result.value("width").toInt(), result.value("height").toInt()), 1.0, screen ? screen->refreshRate() : 60.0));
    return true;
}
void Backend::setMonitorLayout(const MonitorLayout &layout) {
    setMultiMonitorActive(layout.monitors.size() > 1);
    if (m_session && m_session->isRunning() && layout.valid()) m_session->setMonitorLayout(layout);
}
void Backend::pasteText(QString text) {
    if (m_session && m_state == "connected") {
        m_session->unicode(std::move(text));
    }
}
void Backend::sendCtrlAltDelete(){if(m_session)m_session->shortcut("cad");}
void Backend::sendWindowsKey(){if(m_session)m_session->shortcut("windows");}
bool Backend::openProfile(QUrl url) {
    const auto result = call({{"op", "open-profile"}, {"path", url.toLocalFile()}});
    if (result.value("ok").toBool()) { m_saveTimer.start(); updateCredentialIdentity(); }
    emit profileResult(result.value("ok").toBool(), result.value("ok").toBool() ? tr("Connection settings opened.") : fnrdpUiText(result.value("error").toString()));
    return result.value("ok").toBool();
}
void Backend::saveProfile(QUrl url) {
    const auto result = call({{"op", "save-profile"}, {"path", url.toLocalFile()}});
    if (result.value("ok").toBool()) persist();
    emit profileResult(result.value("ok").toBool(), result.value("ok").toBool() ? tr("Connection settings saved. Your password is not included.") : fnrdpUiText(result.value("error").toString()));
}

bool Backend::dropFiles(QList<QUrl> files, int x, int y) {
    if (!m_session || !call({{"op", "can-drop"}}).value("allowed").toBool() ||
        localFileUris(files).isEmpty()) return false;
    m_session->dropFiles(std::move(files), x, y);
    return true;
}

void Backend::setMonitorScreens(QVariantList screens){setMultiMonitorActive(screens.size()>1);if(m_session&&m_session->isRunning())m_session->setMonitorScreens(screens);}
