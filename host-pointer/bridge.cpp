// Qt/QML registration and typed KWin-to-Rust bindings only.
#include <QCoreApplication>
#include <QQmlExtensionPlugin>
#include <qqml.h>
#include <config-kwin.h>
#include <wayland_server.h>
#include <wayland/display.h>
#include <wayland/seat.h>
#include <wayland/surface.h>
#include <wayland/pointerconstraints_v1.h>
#include <input.h>
#include <pointer_input.h>
extern "C" bool fnrdp_pointer_compatible(const char *, const char *);
extern "C" void *fnrdp_pointer_start(void *, const char *);
extern "C" void fnrdp_pointer_seed(void *, bool);
extern "C" void fnrdp_pointer_stop(void *);
extern "C" void fnrdp_pointer_idle_callback(void *, void (*)(void *), void *);
extern "C" bool fnrdp_pointer_has_peers(void *);
extern "C" void fnrdp_pointer_position_callback(void *, void (*)(double *, double *));
class PointerObserver : public QObject {
    Q_OBJECT
    void *handle = nullptr;
public:
    explicit PointerObserver(QObject *parent = nullptr) : QObject(parent) {
        const auto version = QCoreApplication::applicationVersion().toUtf8();
        if (!fnrdp_pointer_compatible(version.constData(), KWIN_PLUGIN_VERSION_STRING)) return;
        auto *server = KWin::waylandServer();
        if (!server) return;
        auto *display = server->display();
        const auto socket = display->socketNames().value(0).toUtf8();
        handle = fnrdp_pointer_start(*display, socket.constData());
        fnrdp_pointer_position_callback(handle, [](double *x, double *y) {
            const auto position = KWin::input()->pointer()->pos();
            *x = position.x();
            *y = position.y();
        });
        fnrdp_pointer_idle_callback(handle, [](void *self) { Q_EMIT static_cast<PointerObserver *>(self)->idle(); }, this);
        auto *surface = server->seat()->focusedPointerSurface();
        auto *lock = surface ? surface->lockedPointer() : nullptr;
        qInfo("FNRDP pointer attachment: locked=%d confined=%d", lock && lock->isLocked(), surface && surface->confinedPointer() && surface->confinedPointer()->isConfined());
        if (handle && lock) {
            fnrdp_pointer_seed(handle, lock->isLocked());
            connect(lock, &KWin::LockedPointerV1Interface::lockedChanged, this, [this, lock] { fnrdp_pointer_seed(handle, lock->isLocked()); });
            connect(lock, &QObject::destroyed, this, [this] { fnrdp_pointer_seed(handle, false); });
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
    void registerTypes(const char *uri) override { qmlRegisterType<PointerObserver>(uri, 1, 0, "PointerObserver"); }
};
#include "bridge.moc"
