// Qt translation and layout adapter. Locale selection and lookup live in Rust.
#include "localization.h"
#include "rust_core.h"
#include <QCoreApplication>
#include <QGuiApplication>
#include <QLocale>
#include <QStandardPaths>
#include <QTranslator>
#include <QDir>
#include <QFileInfo>
class RustTranslator final : public QTranslator {
    bool moduleScoped;
public:
    RustTranslator(QObject *owner, bool scoped) : QTranslator(owner), moduleScoped(scoped) {}
    QString translate(const char *context, const char *source, const char *, int) const override {
        if (moduleScoped && qstrcmp(context, "HostSettings") && qstrcmp(context, "FNRDP") && qstrcmp(context, "HostModule"))
            return {};
        char *translated = fnrdp_translate(source);
        const auto result = translated && *translated ? QString::fromUtf8(translated) : QString();
        fnrdp_string_free(translated);
        return result;
    }
    bool isEmpty() const override { return false; }
};
void fnrdpInstallLocalization(QObject *owner) {
    if (!owner) owner = QCoreApplication::instance();
    if (owner->property("fnrdpLocalizationInstalled").toBool()) return;
    const auto directories = QStandardPaths::locateAll(QStandardPaths::GenericDataLocation,
        QStringLiteral("fnrdp/translations"), QStandardPaths::LocateDirectory);
    QJsonArray paths, languages;
    const auto sourceCatalogs = QDir(QCoreApplication::applicationDirPath()).filePath(QStringLiteral("../translations/catalogs"));
    if (QFileInfo(sourceCatalogs).isDir()) paths.append(sourceCatalogs);
    for (const auto &directory : directories) paths.append(directory);
    for (const auto &language : QLocale::system().uiLanguages()) languages.append(language);
    const auto encoded = QJsonDocument(QJsonObject{{"directories",paths},{"languages",languages}}).toJson(QJsonDocument::Compact);
    const auto plan = rustObject(fnrdp_localization_init(encoded.constData()));
    QGuiApplication::setLayoutDirection(plan.value("rtl").toBool() ? Qt::RightToLeft : Qt::LeftToRight);
    QCoreApplication::instance()->setProperty("fnrdpUiLanguage", plan.value("language"));
    QCoreApplication::installTranslator(new RustTranslator(owner, owner != QCoreApplication::instance()));
    owner->setProperty("fnrdpLocalizationInstalled", true);
}
QString fnrdpUiText(const QString &source) {
    const auto encoded = source.toUtf8();
    return QCoreApplication::translate("FNRDP", encoded.constData());
}
