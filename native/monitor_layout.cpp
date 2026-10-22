#include "monitor_layout.h"
#include "rust_core.h"
#include <QJsonArray>
#include <QGuiApplication>
#include <QScreen>
#include <QWindow>

QScreen *MonitorLayout::primaryScreen() {
    const auto name = qApp->property("fnrdpPrimaryOutput").toString();
    for (auto *screen : QGuiApplication::screens()) if (screen->name() == name) return screen;
    return QGuiApplication::primaryScreen();
}
QList<HostMonitor> MonitorLayout::hostScreens() {
    QList<HostMonitor> result;
    const auto scales = qApp->property("fnrdpOutputScales").toMap();
    const auto windowScales = qApp->property("fnrdpWindowOutputScales").toMap();
    const auto rotations = qApp->property("fnrdpOutputRotations").toMap();
    for (auto *screen : QGuiApplication::screens()) {
        // wl_output advertises an integer buffer scale. QScreen can therefore
        // report 2 for a 125% output, while the actual window renders at 1.25.
        double ratio = scales.value(screen->name(),windowScales.value(screen->name(), screen->devicePixelRatio())).toDouble();
        for (auto *window : QGuiApplication::allWindows()) {
            if (window->screen() == screen && window->isVisible()) { ratio = window->devicePixelRatio(); break; }
        }
        const int angle = fnrdp_monitor_orientation(rotations.value(screen->name()).toInt(),
            screen->angleBetween(screen->nativeOrientation(), screen->orientation()),
            screen->geometry().height() > screen->geometry().width());
        result.append({screen->name(), screen->geometry(), screen->physicalSize(), angle,
                       screen == primaryScreen(), ratio, 100, screen->refreshRate()});
    }
    return result;
}
MonitorLayout MonitorLayout::single(QSize size, double pixelRatio, double refreshRate) {
    return build({{QString(), QRect(QPoint(), size), QSizeF(340, 190), 0, true, pixelRatio, 100, refreshRate}});
}
MonitorLayout MonitorLayout::build(QList<HostMonitor> screens) {
    QJsonArray input;
    for (const auto &screen : screens) input.append(QJsonObject{{"name", screen.name}, {"x", screen.geometry.x()}, {"y", screen.geometry.y()}, {"width", screen.geometry.width()}, {"height", screen.geometry.height()}, {"physicalWidth", screen.physicalSize.width()}, {"physicalHeight", screen.physicalSize.height()}, {"orientation", screen.orientation}, {"primary", screen.primary}, {"scale", screen.pixelRatio}, {"refreshRate", screen.refreshRate}, {"desktopScaleFactor", screen.pixelRatio == 1.0 ? screen.desktopScaleFactor : qRound(screen.pixelRatio * 100)}});
    const auto encoded = QJsonDocument(input).toJson(QJsonDocument::Compact);
    return fromValue(rustObject(fnrdp_monitors(encoded.constData())));
}
MonitorLayout MonitorLayout::fromValue(const QVariantMap &value) {
    MonitorLayout result;
    result.error = value.value("error").toString();
    const auto bounds = value.value("bounds").toMap();
    result.bounds = QRect(bounds.value("x").toInt(), bounds.value("y").toInt(), bounds.value("width").toInt(), bounds.value("height").toInt());
    for (const auto &item : value.value("monitors").toList()) {
        const auto m = item.toMap();
        result.monitors.append({m.value("name").toString(), QRect(m.value("x").toInt(), m.value("y").toInt(), m.value("width").toInt(), m.value("height").toInt()), QSizeF(m.value("physicalWidth").toDouble(), m.value("physicalHeight").toDouble()), m.value("orientation").toInt(), m.value("primary").toBool(), 1.0, m.value("desktopScaleFactor").toInt(), m.value("refreshRate",60.0).toDouble()});
    }
    return result;
}

QRect MonitorLayout::viewport(int index) const {
    return monitors.value(index).geometry.translated(-bounds.topLeft());
}
QVariantMap MonitorLayout::json() const {
    QVariantList values;
    for(const auto &m:monitors)values.append(QVariantMap{{"name",m.name},{"x",m.geometry.x()},{"y",m.geometry.y()},{"width",m.geometry.width()},{"height",m.geometry.height()},{"physicalWidth",m.physicalSize.width()},{"physicalHeight",m.physicalSize.height()},{"orientation",m.orientation},{"primary",m.primary},{"desktopScaleFactor",m.desktopScaleFactor},{"refreshRate",m.refreshRate}});
    return {{"monitors",values},{"bounds",QVariantMap{{"x",bounds.x()},{"y",bounds.y()},{"width",bounds.width()},{"height",bounds.height()}}}};
}

QPoint MonitorLayout::mapInput(QRect source, QRectF target, QPointF position, QSize framebuffer) {
    const auto p = fnrdp_map_coordinates(source.x(), source.y(), source.width(), source.height(), target.x(), target.y(), target.width(), target.height(), position.x(), position.y(), framebuffer.width(), framebuffer.height());
    return {p.x, p.y};
}
