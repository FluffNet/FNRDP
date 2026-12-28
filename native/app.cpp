#include "backend.h"
#include "localization.h"
#include "places.h"
#include "rust_core.h"
#include "session_displays.h"
#include "surface.h"
#include "ui_tools.h"
#include <QApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QFile>
#include <QSurfaceFormat>
extern "C" int fnrdp_qt_main(int argc,char **argv){
    const int interval=fnrdp_video_swap_interval();
    if(interval>=0){auto format=QSurfaceFormat::defaultFormat();format.setSwapInterval(interval);QSurfaceFormat::setDefaultFormat(format);}
    QApplication app(argc,argv);app.setApplicationName("FNRDP");app.setOrganizationName("FluffLinux");app.setApplicationVersion(QStringLiteral(FNRDP_VERSION));app.setDesktopFileName("com.flufflinux.FNRDP");app.setWindowIcon(QIcon::fromTheme("fnrdp-remote-desktop"));
    fnrdpInstallLocalization();
    if(app.arguments().contains(QStringLiteral("--folder-places")))return fnrdpPlacesMain(argc,argv);
    if(qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE"))QQuickStyle::setStyle("org.kde.desktop");
    if(app.arguments().contains(QStringLiteral("--host-login-ui"))){
        UiTools bridge;QQmlApplicationEngine engine;engine.rootContext()->setContextProperty("qtBridge",&bridge);
        engine.load(QUrl("qrc:/qml/HostLogin.qml"));if(engine.rootObjects().isEmpty())return 1;return app.exec();
    }
    qmlRegisterType<RemoteSurface>("FNRDP",1,0,"RemoteSurface");
    Backend backend;DisplayPlatform displays;UiTools bridge;bridge.watchClipboard();QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("displayPlatform",&displays);engine.rootContext()->setContextProperty("qtBridge",&bridge);engine.rootContext()->setContextProperty("rdp",&backend);engine.rootContext()->setContextProperty("passwords",backend.credentials());engine.rootContext()->setContextProperty("applicationVersion",app.applicationVersion());
    QFile license(":/LICENSE");if(license.open(QIODevice::ReadOnly))engine.rootContext()->setContextProperty("applicationLicense",QString::fromUtf8(license.readAll()));
    engine.load(QUrl("qrc:/qml/Main.qml"));if(engine.rootObjects().isEmpty())return 1;
    auto *window=qobject_cast<QQuickWindow *>(engine.rootObjects().first());QObject::connect(&app,&QCoreApplication::aboutToQuit,window,[window]{QMetaObject::invokeMethod(window,"saveLayout");});
    return app.exec();
}
