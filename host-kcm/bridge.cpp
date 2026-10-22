// Qt/KCM marshaling only. Service and authentication policy live in Rust.
#include <KQuickConfigModule>
#include <KPluginFactory>
#include <QProcess>
class HostModule final : public KQuickConfigModule {
    Q_OBJECT
    Q_PROPERTY(QString account READ account CONSTANT)
public:
    HostModule(QObject *parent, const KPluginMetaData &data)
        : KQuickConfigModule(parent, data) { setButtons(NoAdditionalButton); }
    QString account() const { return QString::fromLocal8Bit(qgetenv("USER")); }
    Q_INVOKABLE void invoke(const QString &operation, const QString &input = {}) {
        auto *process = new QProcess(this);
        connect(process, &QProcess::finished, this, [this, process, operation](int code) {
            const auto text = QString::fromUtf8(process->readAllStandardOutput() + process->readAllStandardError());
            Q_EMIT completed(operation, code == 0, text);
            process->deleteLater();
        });
        connect(process, &QProcess::errorOccurred, this, [this, operation](QProcess::ProcessError) {
            Q_EMIT completed(operation, false, tr("Could not start Remote Desktop settings."));
        });
        QStringList arguments;
        if (operation == QStringLiteral("--status") || operation == QStringLiteral("--settings") || operation == QStringLiteral("--computer-name")) {
            process->setProgram(QStringLiteral("/usr/bin/fnrdp-host"));
            arguments = {operation};
        } else {
            process->setProgram(QStringLiteral("/usr/bin/pkexec"));
            arguments = {QStringLiteral("/usr/bin/fnrdp-host"), operation, account()};
        }
        process->setArguments(arguments);
        connect(process, &QProcess::started, this, [process, input] {
            process->write(input.toUtf8());
            process->closeWriteChannel();
        });
        process->start();
    }
Q_SIGNALS:
    void completed(const QString &operation, bool success, const QString &text);
};
K_PLUGIN_CLASS_WITH_JSON(HostModule, "kcm_fnrdphost.json")
#include "bridge.moc"
