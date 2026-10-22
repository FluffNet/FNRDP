// Only Qt/QML adaptation lives here. Camera, input and Wayland logic are Rust.
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QJsonDocument>
#include <QVariantMap>
extern "C" char *mouse_lab_call(const char *);
extern "C" void mouse_lab_free(char *);
class Bridge final : public QObject {
    Q_OBJECT
public:
    using QObject::QObject;
    Q_INVOKABLE QVariantMap exchange(const QVariantMap &request) {
        const auto bytes = QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact);
        char *reply = mouse_lab_call(bytes.constData());
        const auto value = QJsonDocument::fromJson(QByteArray(reply)).toVariant().toMap();
        mouse_lab_free(reply);
        return value;
    }
};
int main(int argc, char **argv) {
    QGuiApplication app(argc, argv);
    app.setApplicationName("FNRDP Mouse Lab");
    app.setDesktopFileName("com.flufflinux.FNRDP");
    QQmlApplicationEngine engine;
    Bridge bridge;
    engine.rootContext()->setContextProperty("mouseLab", &bridge);
    engine.load(QUrl::fromLocalFile(app.arguments().value(1, QStringLiteral(MOUSE_LAB_QML))));
    if (engine.rootObjects().isEmpty()) return 1;
    const int result = app.exec();
    bridge.exchange({{"op", "release"}});
    return result;
}
#include "bridge.moc"
