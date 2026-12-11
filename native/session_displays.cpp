#include "session_displays.h"
#include "monitor_layout.h"
#include "rust_core.h"
#include <QGuiApplication>
#include <QScreen>
#include <QQuickWindow>
#include <QPlatformSurfaceEvent>
#include <QTimer>
#include <KWayland/Client/connection_thread.h>
#include <KWayland/Client/registry.h>
#include <KWayland/Client/plasmashell.h>
#include <KWayland/Client/surface.h>
#include <kscreen/config.h>
#include <kscreen/configmonitor.h>
#include <kscreen/getconfigoperation.h>
#include <kscreen/output.h>
DisplayPlatform::DisplayPlatform(QObject *parent):QObject(parent){
    auto *operation=new KScreen::GetConfigOperation(KScreen::ConfigOperation::NoEDID,this);
    connect(operation,&KScreen::ConfigOperation::finished,this,[this](KScreen::ConfigOperation *op){if(op->hasError()||!op->config())return;m_config=op->config();KScreen::ConfigMonitor::instance()->addConfig(m_config);updateOutputs();connect(KScreen::ConfigMonitor::instance(),&KScreen::ConfigMonitor::configurationChanged,this,&DisplayPlatform::updateOutputs);});
    if(auto *connection=KWayland::Client::ConnectionThread::fromApplication(this)){auto *registry=new KWayland::Client::Registry(this);connect(registry,&KWayland::Client::Registry::plasmaShellAnnounced,this,[this,registry](quint32 name,quint32 version){m_shell=registry->createPlasmaShell(name,version,this);for(auto *window:m_surfaces.keys())configureSatellite(window);});registry->create(connection);registry->setup();}
    for(auto *screen:QGuiApplication::screens())watchScreen(screen);
    connect(qApp,&QGuiApplication::screenAdded,this,[this](QScreen *screen){watchScreen(screen);emit screensChanged();});
    connect(qApp,&QGuiApplication::screenRemoved,this,&DisplayPlatform::screensChanged);
    connect(qApp,&QGuiApplication::primaryScreenChanged,this,&DisplayPlatform::screensChanged);
}
DisplayPlatform::~DisplayPlatform(){if(m_config)KScreen::ConfigMonitor::instance()->removeConfig(m_config);}
void DisplayPlatform::watchScreen(QScreen *screen){connect(screen,&QScreen::refreshRateChanged,this,&DisplayPlatform::screensChanged);connect(screen,&QScreen::geometryChanged,this,&DisplayPlatform::screensChanged);connect(screen,&QScreen::orientationChanged,this,&DisplayPlatform::screensChanged);connect(screen,&QScreen::logicalDotsPerInchChanged,this,&DisplayPlatform::screensChanged);}
void DisplayPlatform::updateOutputs(){QVariantMap scales,rotations;if(m_config)for(const auto &o:m_config->outputs())if(o->isEnabled()){scales.insert(o->name(),o->scale());rotations.insert(o->name(),int(o->rotation()));}qApp->setProperty("fnrdpOutputScales",scales);qApp->setProperty("fnrdpOutputRotations",rotations);const auto primary=m_config?m_config->primaryOutput():KScreen::OutputPtr{};if(primary&&primary->isEnabled())qApp->setProperty("fnrdpPrimaryOutput",primary->name());emit screensChanged();}
QVariantList DisplayPlatform::screens()const{QVariantList result;for(const auto &s:MonitorLayout::hostScreens())result.append(QVariantMap{{"name",s.name},{"x",s.geometry.x()},{"y",s.geometry.y()},{"width",s.geometry.width()},{"height",s.geometry.height()},{"physicalWidth",s.physicalSize.width()},{"physicalHeight",s.physicalSize.height()},{"refreshRate",s.refreshRate},{"orientation",s.orientation},{"primary",s.primary},{"scale",s.pixelRatio},{"desktopScaleFactor",qRound(s.pixelRatio*100)}});return result;}
int DisplayPlatform::hostMonitorCount()const{return QGuiApplication::screens().size();}
QVariantMap DisplayPlatform::plan(bool all,bool primaryOnly,QVariantMap remote,QString preferredScreen)const{const auto json=QJsonDocument(QJsonObject{{"screens",QJsonArray::fromVariantList(screens())},{"all",all},{"primaryOnly",primaryOnly},{"remote",QJsonObject::fromVariantMap(remote)},{"preferredScreen",preferredScreen}}).toJson(QJsonDocument::Compact);return rustObject(fnrdp_display_plan(json.constData()));}
QRect DisplayPlatform::screenGeometry(QString name)const{for(auto *screen:QGuiApplication::screens())if(screen->name()==name)return screen->geometry();return {};}
double DisplayPlatform::pixelRatio(QQuickWindow *window)const{return window?window->devicePixelRatio():1.0;}
void DisplayPlatform::watchWindow(QQuickWindow *window){if(window)window->installEventFilter(this);}
// Preserve window state while selecting an output. A normal-window configure
// during fullscreen handover can arrive late and dismantle the monitor views.
bool DisplayPlatform::place(QQuickWindow *window,QString name){if(!window)return false;for(auto *screen:QGuiApplication::screens())if(screen->name()==name){if(window->screen()!=screen)window->setScreen(screen);window->setGeometry(screen->geometry());return true;}return false;}
void DisplayPlatform::satellite(QQuickWindow *window,QQuickWindow *primary){if(!window)return;window->setTransientParent(primary);window->installEventFilter(this);m_surfaces.insert(window,{});connect(window,&QObject::destroyed,this,[this,window]{delete m_surfaces.take(window);});configureSatellite(window);}
void DisplayPlatform::configureSatellite(QQuickWindow *window){if(!m_shell||!m_surfaces.contains(window))return;auto *surface=KWayland::Client::Surface::fromWindow(window);if(!surface)return;auto shell=m_surfaces.value(window);if(!shell){shell=m_shell->createSurface(surface,window);m_surfaces.insert(window,shell);}shell->setSkipTaskbar(true);shell->setSkipSwitcher(true);shell->setPosition(window->screen()->geometry().topLeft());}
bool DisplayPlatform::eventFilter(QObject *object,QEvent *event){auto *window=qobject_cast<QQuickWindow *>(object);if(window&&event->type()==QEvent::DevicePixelRatioChange&&window->screen()){auto scales=qApp->property("fnrdpWindowOutputScales").toMap();scales.insert(window->screen()->name(),window->devicePixelRatio());qApp->setProperty("fnrdpWindowOutputScales",scales);emit screensChanged();}if(window&&(event->type()==QEvent::Show||event->type()==QEvent::PlatformSurface)){if(event->type()==QEvent::PlatformSurface&&static_cast<QPlatformSurfaceEvent *>(event)->surfaceEventType()==QPlatformSurfaceEvent::SurfaceAboutToBeDestroyed){delete m_surfaces.value(window);if(m_surfaces.contains(window))m_surfaces.insert(window,{});}else QTimer::singleShot(0,window,[this,window]{configureSatellite(window);});}return QObject::eventFilter(object,event);}
