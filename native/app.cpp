#include "backend.h"
#include "session_displays.h"
#include "surface.h"
#include "ui_tools.h"
#include <QApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QFile>
extern "C" int fnrdp_qt_main(int argc,char **argv){
    QApplication app(argc,argv);app.setApplicationName("FNRDP");app.setOrganizationName("FluffLinux");app.setApplicationVersion(QStringLiteral(FNRDP_VERSION));app.setDesktopFileName("com.flufflinux.FNRDP");app.setWindowIcon(QIcon::fromTheme("krdc"));
    if(qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE"))QQuickStyle::setStyle("org.kde.desktop");
    qmlRegisterType<RemoteSurface>("FNRDP",1,0,"RemoteSurface");
    Backend backend;DisplayPlatform displays;UiTools bridge;bridge.watchClipboard();QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("displayPlatform",&displays);engine.rootContext()->setContextProperty("qtBridge",&bridge);engine.rootContext()->setContextProperty("rdp",&backend);engine.rootContext()->setContextProperty("passwords",backend.credentials());engine.rootContext()->setContextProperty("applicationVersion",app.applicationVersion());
    QFile license(":/LICENSE");if(license.open(QIODevice::ReadOnly))engine.rootContext()->setContextProperty("applicationLicense",QString::fromUtf8(license.readAll()));
    engine.load(QUrl("qrc:/qml/Main.qml"));if(engine.rootObjects().isEmpty())return 1;
    auto *window=qobject_cast<QQuickWindow *>(engine.rootObjects().first());QObject::connect(&app,&QCoreApplication::aboutToQuit,window,[window]{QMetaObject::invokeMethod(window,"saveLayout");});
    return app.exec();
}
