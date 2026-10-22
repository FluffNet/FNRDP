#pragma once
#include <QList>
#include <QRect>
#include <QPointF>
#include <QSizeF>
#include <QString>
#include <QVariantMap>


class QScreen;
struct HostMonitor {
    QString name;
    QRect geometry;
    QSizeF physicalSize;
    int orientation = 0;
    bool primary = false;
    double pixelRatio = 1.0;
    int desktopScaleFactor = 100;
    double refreshRate = 60.0;
};
// Host input uses Qt logical coordinates plus pixelRatio; the built layout
// uses native pixels, with per-monitor Windows desktop scaling.
// RDP coordinates are primary-relative; framebuffer crops are bounding-box-relative.
struct MonitorLayout {
    QList<HostMonitor> monitors;
    QRect bounds;
    QString error;
    bool valid() const { return !monitors.isEmpty() && error.isEmpty(); }
    QRect viewport(int index) const;
    QVariantMap json() const;


    static MonitorLayout fromValue(const QVariantMap &);
    static MonitorLayout build(QList<HostMonitor> screens);
    static MonitorLayout single(QSize size, double pixelRatio = 1.0, double refreshRate = 60.0);
    static QList<HostMonitor> hostScreens();
    static QScreen *primaryScreen();
    static QPoint mapInput(QRect source, QRectF target, QPointF position, QSize framebuffer);
};
