#include "clipboard_image.h"
#include "rust_core.h"
namespace ClipboardImage {
QByteArray encode(const QImage &image,Format format){
    if(!fnrdp_image_allowed(image.width(),image.height(),size_t(image.width())*size_t(image.height())*4))return {};
    const auto converted=image.convertToFormat(QImage::Format_ARGB32);QByteArray pixels;
    for(int y=0;y<converted.height();++y)pixels.append(reinterpret_cast<const char *>(converted.constScanLine(y)),converted.width()*4);
    return rustBytes(fnrdp_image_encode(reinterpret_cast<const unsigned char *>(pixels.constData()),pixels.size(),converted.width(),converted.height(),format));
}
QImage decode(const QByteArray &data,Format format){auto p=fnrdp_image_decode(reinterpret_cast<const unsigned char *>(data.constData()),data.size(),format);auto image=QImage(p.bytes.data,p.width,p.height,p.stride,QImage::Format_ARGB32).copy();fnrdp_bytes_free(p.bytes);return image;}
}
