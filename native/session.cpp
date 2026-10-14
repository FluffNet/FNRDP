#include "session.h"
#include "rust_core.h"
#include <QJsonArray>
static QVariantList urls(const QList<QUrl> &files) {
    QVariantList values;
    for (const auto &url:files) values.append(QVariantMap{{"uri",QString::fromUtf8(url.toEncoded(QUrl::FullyEncoded))},{"path",url.toLocalFile()},{"authority",url.authority()},{"local",url.isLocalFile()}});
    return values;
}
Session::Session(QVariantMap options,QString password,QString clipboard,QImage image,QList<QUrl> files,MonitorLayout layout,QObject *parent):QThread(parent) {
    const auto encoded=QJsonDocument(QJsonObject::fromVariantMap(options)).toJson(QJsonDocument::Compact);
    auto secret=password.toUtf8();m_rust=fnrdp_session_new(encoded.constData(),reinterpret_cast<const unsigned char *>(secret.constData()),secret.size());secret.fill(0);password.fill(QChar(0));
    const auto monitors=QJsonDocument(QJsonObject::fromVariantMap(layout.json())).toJson(QJsonDocument::Compact);
    fnrdp_session_layout(m_rust,monitors.constData());setClipboard(clipboard,image,files);
}
Session::~Session(){stop();wait();fnrdp_session_free(m_rust);}
void Session::stop(){if(m_rust)fnrdp_session_stop(m_rust);}
void Session::answerCertificate(int decision){fnrdp_session_certificate(m_rust,2,decision);}
void Session::input(QVariantMap value,const QByteArray &data){const auto json=QJsonDocument(QJsonObject::fromVariantMap(value)).toJson(QJsonDocument::Compact);fnrdp_session_input(m_rust,json.constData(),reinterpret_cast<const unsigned char *>(data.constData()),data.size());}
void Session::key(quint32 scan,bool down,bool repeat){input({{"kind",0},{"code",scan},{"down",down},{"repeat",repeat}});}
void Session::unicode(QString text){input({{"kind",1},{"text",text}});}
void Session::mouse(quint16 flags,int x,int y){input({{"kind",2},{"code",flags},{"x",x},{"y",y}});}
void Session::resizeDesktop(int w,int h){input({{"kind",3},{"x",w},{"y",h}});}
void Session::setMonitorLayout(MonitorLayout layout){setMonitorScreens(layout.json().value("monitors").toList());}
void Session::setMonitorScreens(QVariantList screens){input({{"kind",6},{"screens",screens}});}
void Session::setClipboard(QString text,QImage image,QList<QUrl> files){if(!fnrdp_image_allowed(image.width(),image.height(),size_t(image.width())*size_t(image.height())*4))image={};image=image.convertToFormat(QImage::Format_ARGB32);QByteArray data;if(!image.isNull())for(int y=0;y<image.height();++y)data.append(reinterpret_cast<const char *>(image.constScanLine(y)),image.width()*4);input({{"kind",4},{"text",text},{"width",image.width()},{"height",image.height()},{"files",urls(files)}},data);}
void Session::dropFiles(QList<QUrl> files,int x,int y){input({{"kind",5},{"files",urls(files)},{"x",x},{"y",y}});}
void Session::setRuntimeOption(QString key,bool enabled){input({{"kind",7},{"text",key},{"down",enabled}});}
void Session::shortcut(const char *name){fnrdp_session_shortcut(m_rust,name);}
QImage Session::takeFrame(){auto pixels=fnrdp_session_pixels(m_rust);const QImage image(pixels.bytes.data,pixels.width,pixels.height,pixels.stride,QImage::Format_RGB32);auto copy=image.copy();fnrdp_bytes_free(pixels.bytes);return copy;}
void Session::run(){const RustSessionUi ui{[](void *p,const char *json,const unsigned char *data,size_t size){static_cast<Session *>(p)->event(json,data,size);}};fnrdp_session_run(m_rust,this,&ui);}
void Session::event(const char *json,const unsigned char *data,size_t length){
    const auto v=QJsonDocument::fromJson(json).object().toVariantMap();const auto name=v.value("event").toString();
    if(name=="status")emit status(v.value("state").toString(),v.value("message").toString());
    else if(name=="credentialsRejected")emit credentialsRejected();
    else if(name=="frame")emit frameAvailable();
    else if(name=="desktopSize")emit desktopSize(v.value("width").toInt(),v.value("height").toInt());
    else if(name=="certificate")emit certificateRequested(v);
    else if(name=="monitorError")emit monitorLayoutFailed(v.value("message").toString());
    else if(name=="fileClipboard")emit fileClipboardAvailable(v.value("available").toBool());
    else if(name=="clipboard")emit clipboardAvailable(v.value("available").toBool());
    else if(name=="display")emit displayControlAvailable(v.value("available").toBool(),v.value("count").toInt());
    else if(name=="network"){const auto n=v.value("value").toMap();emit networkQuality(n.value("latencyMs").toInt(),n.value("bandwidthKbps").toInt(),n.value("measuredByRdp").toBool());}
    else if(name=="cursorShape")emit cursorShapeAvailable(v.value("blank").toBool()?Qt::BlankCursor:Qt::ArrowCursor);
    else if(name=="cursor"||name=="remoteClipboard"){
        const int w=v.value("width").toInt(),h=v.value("height").toInt();QImage image;if(w>0&&h>0&&size_t(w)*size_t(h)*4==length)image=QImage(data,w,h,w*4,QImage::Format_ARGB32).copy();
        if(name=="cursor")emit cursorImageAvailable(image,QPoint(v.value("x").toInt(),v.value("y").toInt()));
        else{QList<QUrl> files;for(const auto &f:v.value("files").toList())files.append(QUrl::fromEncoded(f.toString().toUtf8()));emit remoteClipboard(v.value("text").toString(),image,files);}
    }
}
