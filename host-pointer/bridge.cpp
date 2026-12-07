// Qt/QML object discovery and typed calls to runtime-resolved accessors only.
// No KWin private headers, class layouts, inline accessors or version gate.
#include <QCoreApplication>
#include <QQmlExtensionPlugin>
#include <QPointer>
#include <QPointF>
#include <QStringList>
#include <qqml.h>
extern "C" void *fnrdp_pointer_interface(unsigned int);
extern "C" void *fnrdp_pointer_start(void *, const char *);
extern "C" void fnrdp_pointer_seed(void *, bool);
extern "C" void fnrdp_pointer_stop(void *);
extern "C" void fnrdp_pointer_idle_callback(void *, void (*)(void *), void *);
extern "C" bool fnrdp_pointer_has_peers(void *);
extern "C" void fnrdp_pointer_position_callback(void *, void (*)(double *, double *));

// Qt owns object discovery and C++ return-value marshalling. Rust resolves the
// complete required interface set before any compositor accessor can be called.
struct CompositorBindings {
    QObject **server = static_cast<QObject **>(fnrdp_pointer_interface(0));
    void *(*display)(QObject *) = reinterpret_cast<void *(*)(QObject *)>(fnrdp_pointer_interface(1));
    QStringList (*socketNames)(const QObject *) = reinterpret_cast<QStringList (*)(const QObject *)>(fnrdp_pointer_interface(2));
    QObject *(*focusedSurface)(const QObject *) = reinterpret_cast<QObject *(*)(const QObject *)>(fnrdp_pointer_interface(3));
    QObject *(*lockedPointer)(const QObject *) = reinterpret_cast<QObject *(*)(const QObject *)>(fnrdp_pointer_interface(4));
    bool (*isLocked)(const QObject *) = reinterpret_cast<bool (*)(const QObject *)>(fnrdp_pointer_interface(5));
    QPointF (*cursorPosition)() = reinterpret_cast<QPointF (*)()>(fnrdp_pointer_interface(6));
};
static const CompositorBindings &bindings()
{
    static const CompositorBindings value;
    return value;
}
static QObject *childInterface(QObject *owner, const char *name)
{
    for (auto *child : owner->findChildren<QObject *>()) {
        if (child->inherits(name)) return child;
    }
    return nullptr;
}
class PointerObserver : public QObject {
    Q_OBJECT
    void *handle = nullptr;
    QPointer<QObject> attachedLock;
private Q_SLOTS:
    void seedLock() { fnrdp_pointer_seed(handle, attachedLock && bindings().isLocked(attachedLock)); }
public:
    explicit PointerObserver(QObject *parent = nullptr) : QObject(parent) {
        const auto &api = bindings();
        if (!api.server) return; // Rust logs the particular missing interface.
        auto *server = *api.server;
        if (!server || !server->inherits("KWin::WaylandServer")) {
            qCritical("FNRDP mouse locking unavailable: no compatible Wayland server object");
            return;
        }
        auto *display = childInterface(server, "KWin::Display");
        auto *seat = childInterface(server, "KWin::SeatInterface");
        if (!display || !seat) {
            qCritical("FNRDP mouse locking unavailable: compositor display or seat interface is missing");
            return;
        }
        const auto sockets = api.socketNames(display);
        if (sockets.isEmpty()) {
            qCritical("FNRDP mouse locking unavailable: compositor has no Wayland socket");
            return;
        }
        const auto socket = sockets.first().toUtf8();
        handle = fnrdp_pointer_start(api.display(display), socket.constData());
        if (!handle) {
            qCritical("FNRDP mouse locking unavailable: could not attach Wayland observer");
            return;
        }
        fnrdp_pointer_position_callback(handle, [](double *x, double *y) {
            const auto position = bindings().cursorPosition();
            *x = position.x();
            *y = position.y();
        });
        fnrdp_pointer_idle_callback(handle, [](void *self) { Q_EMIT static_cast<PointerObserver *>(self)->idle(); }, this);
        auto *surface = api.focusedSurface(seat);
        if (surface && surface->inherits("KWin::SurfaceInterface")) {
            attachedLock = api.lockedPointer(surface);
        }
        if (attachedLock && (!attachedLock->inherits("KWin::LockedPointerV1Interface")
                || attachedLock->metaObject()->indexOfSignal("lockedChanged()") < 0)) {
            qCritical("FNRDP mouse locking unavailable: incompatible existing pointer-lock interface");
            fnrdp_pointer_stop(handle);
            handle = nullptr;
            attachedLock = nullptr;
            return;
        }
        qInfo("FNRDP pointer attachment: locked=%d", attachedLock && api.isLocked(attachedLock));
        if (attachedLock) {
            seedLock();
            connect(attachedLock, SIGNAL(lockedChanged()), this, SLOT(seedLock()));
            connect(attachedLock, &QObject::destroyed, this, [this] { fnrdp_pointer_seed(handle, false); });
        }
    }
    ~PointerObserver() override { fnrdp_pointer_stop(handle); }
    Q_INVOKABLE bool hasPeers() const { return fnrdp_pointer_has_peers(handle); }
    Q_INVOKABLE void stopOwner(QObject *root) { if (root && root->parent()) QMetaObject::invokeMethod(root->parent(), "stop", Qt::QueuedConnection); }
    Q_PROPERTY(bool available READ available CONSTANT)
    bool available() const { return handle != nullptr; }
Q_SIGNALS:
    void idle();
};
class PointerPlugin : public QQmlExtensionPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)
public:
    void registerTypes(const char *uri) override {
        // Qt can load the same build from a second path during a live upgrade
        // or diagnostic import. The first type remains registered/protected in
        // the engine. A process-wide Qt marker survives separate DSO copies.
        const auto marker = QByteArray("fnrdp.pointer.registered.") + uri;
        auto *application = QCoreApplication::instance();
        if (application->property(marker.constData()).toBool()
                && qmlTypeId(uri, 1, 0, "PointerObserver") >= 0) return;
        const int type = qmlRegisterType<PointerObserver>(uri, 1, 0, "PointerObserver");
        if (type >= 0) application->setProperty(marker.constData(), true);
        else qCritical("FNRDP mouse locking unavailable: pointer type registration failed");
    }
};
#include "bridge.moc"
