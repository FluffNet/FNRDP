#pragma once
#include <QByteArray>
#include <QImage>

namespace ClipboardImage {
enum Format { Png = 1, Dib = 2, DibV5 = 3 };
constexpr unsigned MaxBytes = 64 * 1024 * 1024;
QByteArray encode(const QImage &image, Format format);
QImage decode(const QByteArray &data, Format format);
}
