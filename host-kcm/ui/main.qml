import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: root
    title: qsTranslate("HostSettings", "Remote Desktop")
    LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
    LayoutMirroring.childrenInherit: true
    property bool active: false
    property bool busy: true
    property string mode: "tls"
    readonly property string selectedMode: ["tls", "nla", "legacy"][authentication.currentIndex] || "tls"
    property string message: ""
    property bool failed: false
    property string computerName: ""
    function localizeMessage(text) { return qsTranslate("FNRDP", text.trim()) }
    function refresh() { kcm.invoke("--settings") }
    function configure(operation, secret) {
        root.busy = true
        root.message = ""
        kcm.invoke(operation, secret || "")
    }
    Component.onCompleted: { refresh(); kcm.invoke("--computer-name") }
    Connections {
        target: kcm
        function onCompleted(operation, success, text) {
            if (operation === "--computer-name") {
                root.computerName = success ? text.trim() : ""
            } else if (operation === "--settings") {
                if (success) {
                    try {
                        const state = JSON.parse(text)
                        root.active = state.active
                        root.mode = ["tls", "nla", "legacy"].includes(state.mode) ? state.mode : "tls"
                        authentication.currentIndex = ["tls", "nla", "legacy"].indexOf(root.mode)
                    } catch (e) { root.failed = true; root.message = qsTranslate("HostSettings", "Could not read Remote Desktop settings.") }
                } else { root.failed = true; root.message = root.localizeMessage(text) }
                root.busy = false
            } else {
                root.failed = !success
                root.message = success ? qsTranslate("HostSettings", "Remote Desktop settings updated.") : root.localizeMessage(text)
                password.text = ""
                root.refresh()
            }
        }
    }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        Controls.Label {
            text: qsTranslate("HostSettings", "Connect to this computer using its computer name or IP address.")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: root.message.length > 0
            type: root.failed ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
            text: root.message
        }
        Kirigami.FormLayout {
            Controls.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "Status:"); text: root.active ? qsTranslate("HostSettings", "On") : qsTranslate("HostSettings", "Off") }
            Controls.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "Computer name:"); text: root.computerName }
            Controls.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "User name:"); text: kcm.account }
            Controls.ComboBox {
                id: authentication
                Kirigami.FormData.label: qsTranslate("HostSettings", "Authentication:")
                enabled: !root.busy
                model: [qsTranslate("HostSettings", "TLS + Linux account password"), qsTranslate("HostSettings", "Network Level Authentication (NLA)"), qsTranslate("HostSettings", "Legacy RDP")]
                implicitContentWidthPolicy: Controls.ComboBox.WidestTextWhenCompleted
                Layout.minimumWidth: 0
                contentItem: Controls.Label {
                    text: authentication.displayText
                    font: authentication.font
                    wrapMode: Text.Wrap
                    verticalAlignment: Text.AlignVCenter
                }
                Layout.fillWidth: true
            }
            Controls.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "Port:"); text: "3389" }
            RowLayout {
                Controls.Button {
                    text: root.active ? qsTranslate("HostSettings", "Turn Off") : qsTranslate("HostSettings", "Turn On")
                    icon.name: root.active ? "system-shutdown" : "media-playback-start"
                    enabled: !root.busy
                    onClicked: {
                        if (root.active) root.configure("--disable")
                        else if (root.selectedMode === "nla") nlaPassword.open()
                        else root.configure("--enable-" + root.selectedMode)
                    }
                }
                Controls.Button {
                    visible: root.active && (root.selectedMode !== root.mode || root.selectedMode === "nla")
                    text: root.selectedMode === "legacy" ? qsTranslate("HostSettings", "Use Legacy RDP") : root.selectedMode === "tls" ? qsTranslate("HostSettings", "Use TLS") : root.mode === "nla" ? qsTranslate("HostSettings", "Update NLA Password...") : qsTranslate("HostSettings", "Set Up NLA...")
                    icon.name: "dialog-password"
                    enabled: !root.busy
                    onClicked: {
                        if (root.selectedMode === "nla") nlaPassword.open()
                        else root.configure("--enable-" + root.selectedMode)
                    }
                }
            }
        }
        Controls.Label {
            text: root.selectedMode === "legacy"
                ? qsTranslate("HostSettings", "Allows older clients such as Windows XP and Windows Server 2003 to connect using your Linux account password. Modern clients can still use TLS. Legacy RDP encryption is weaker than TLS.")
                : authentication.currentIndex === 0
                ? qsTranslate("HostSettings", "TLS checks your current Linux account password each time you connect. No separate password setup is needed. While hosting is on, new local desktop accounts use TLS automatically unless Remote Desktop is turned off for that account.")
                : qsTranslate("HostSettings", "NLA needs a separate verifier for your current account password. After changing your Linux password elsewhere, use Update NLA Password here. This does not change your Linux password.")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Item { Layout.fillHeight: true }
    }
    Controls.Dialog {
        id: nlaPassword
        title: qsTranslate("HostSettings", "Set NLA Password")
        modal: true
        anchors.centerIn: parent
        width: Math.min(root.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 25)
        standardButtons: Controls.Dialog.Ok | Controls.Dialog.Cancel
        onOpened: {
            password.text = ""
            password.forceActiveFocus()
            standardButton(Controls.Dialog.Ok).text = qsTranslate("HostSettings", "OK")
            standardButton(Controls.Dialog.Cancel).text = qsTranslate("HostSettings", "Cancel")
        }
        onAccepted: {
            if (password.text.length > 0) root.configure("--enable-nla", password.text)
            password.text = ""
        }
        onRejected: password.text = ""
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            Controls.Label {
                text: qsTranslate("HostSettings", "Enter your current Linux account password to enable or update NLA.")
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Controls.TextField {
                id: password
                Layout.fillWidth: true
                LayoutMirroring.enabled: false
                LayoutMirroring.childrenInherit: true
                horizontalAlignment: TextInput.AlignLeft
                echoMode: TextInput.Password
                placeholderText: qsTranslate("HostSettings", "Current account password")
                onAccepted: { if (text.length > 0) nlaPassword.accept() }
            }
        }
    }
    Loader {
        active: Qt.application.arguments.join(" ").includes("fnrdp-l10n-out=")
        source: active ? "Checks.qml" : ""
        onLoaded: { item.page = root; item.authentication = authentication; item.passwordDialog = nlaPassword }
    }

}
