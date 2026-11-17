#pragma once
#include <QString>
class QObject;
void fnrdpInstallLocalization(QObject *owner = nullptr);
QString fnrdpUiText(const QString &source);
