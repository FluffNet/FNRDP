#pragma once
// Generic Qt/QML integration operations; all test scenarios are Rust or QML.
#include <QObject>
#include <QFileSystemWatcher>
#include <QPointF>
#include <QRectF>
#include <QVariantMap>
class Backend;
class QQuickItem;
class QQuickWindow;
class UiTools final:public QObject {
    Q_OBJECT
    Q_PROPERTY(QVariantMap clipboard READ clipboard NOTIFY clipboardChanged)
    Q_PROPERTY(QString desktop READ desktop CONSTANT)
public:
    using QObject::QObject;
    Q_INVOKABLE QVariantMap takeBoot();
    Q_INVOKABLE QObject *find(QObject *root,QString name);
    Q_INVOKABLE bool capture(QObject *view,QString path,int compression=-1,QRectF region={});
    Q_INVOKABLE bool watchDirectory(QString path);
    Q_INVOKABLE QVariantMap io(QVariantMap request);
    Q_INVOKABLE void finish(int code);
    Q_INVOKABLE QString snapshot(QQuickWindow *window);
    Q_INVOKABLE QString framebuffer(Backend *backend);
    Q_INVOKABLE void touch(QQuickWindow *window,int kind,QPointF point);
    Q_INVOKABLE void click(QQuickItem *item);
    Q_INVOKABLE void key(QQuickItem *item,int key,quint32 scan,bool down,int modifiers=0,bool throughWindow=false);
    Q_INVOKABLE void mouse(QQuickWindow *window,int kind,QPointF point,int buttons=0);
    Q_INVOKABLE void wheel(QQuickItem *item,int x,int y,bool pixel=false);
    Q_INVOKABLE bool drop(QQuickItem *item,QString path);
    Q_INVOKABLE void setClipboard(QVariantMap value);
    QVariantMap clipboard() const;
    QString desktop() const;
    void watchClipboard();
signals:
    void clipboardChanged();
    void directoryChanged(QString path);
private:
    QFileSystemWatcher files{this};
};
