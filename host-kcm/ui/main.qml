import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: root
    property bool active: false
    property bool busy: true
    property string mode: "tls"
    readonly property string selectedMode: ["tls", "nla", "legacy"][authentication.currentIndex] || "tls"
    property string message: ""
    property bool failed: false
    property string computerName: ""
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
                    } catch (e) { root.failed = true; root.message = i18n("Could not read Remote Desktop settings.") }
                } else { root.failed = true; root.message = text.trim() }
                root.busy = false
            } else {
                root.failed = !success
                root.message = success ? i18n("Remote Desktop settings updated.") : text.trim()
                password.text = ""
                root.refresh()
            }
        }
    }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        Controls.Label {
            text: i18n("Connect to this computer using its computer name or IP address.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: root.message.length > 0
            type: root.failed ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
            text: root.message
        }
        Kirigami.FormLayout {
            Controls.Label { Kirigami.FormData.label: i18n("Status:"); text: root.active ? i18n("On") : i18n("Off") }
            Controls.Label { Kirigami.FormData.label: i18n("Computer name:"); text: root.computerName }
            Controls.Label { Kirigami.FormData.label: i18n("User name:"); text: kcm.account }
            Controls.ComboBox {
                id: authentication
                Kirigami.FormData.label: i18n("Authentication:")
                enabled: !root.busy
                model: [i18n("TLS + Linux account password"), i18n("Network Level Authentication (NLA)"), i18n("Legacy RDP")]
                implicitContentWidthPolicy: Controls.ComboBox.WidestTextWhenCompleted
                Layout.minimumWidth: implicitWidth
                Layout.fillWidth: true
            }
            Controls.Label { Kirigami.FormData.label: i18n("Port:"); text: "3389" }
            RowLayout {
                Controls.Button {
                    text: root.active ? i18n("Turn Off") : i18n("Turn On")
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
                    text: root.selectedMode === "legacy" ? i18n("Use Legacy RDP") : root.selectedMode === "tls" ? i18n("Use TLS") : root.mode === "nla" ? i18n("Update NLA Password...") : i18n("Set Up NLA...")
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
                ? i18n("Allows older clients such as Windows XP and Windows Server 2003 to connect using your Linux account password. Modern clients can still use TLS. Legacy RDP encryption is weaker than TLS.")
                : authentication.currentIndex === 0
                ? i18n("TLS checks your current Linux account password each time you connect. No separate password setup is needed. While hosting is on, new local desktop accounts use TLS automatically unless Remote Desktop is turned off for that account.")
                : i18n("NLA needs a separate verifier for your current account password. After changing your Linux password elsewhere, use Update NLA Password here. This does not change your Linux password.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
        Item { Layout.fillHeight: true }
    }
    Controls.Dialog {
        id: nlaPassword
        title: i18n("Set NLA Password")
        modal: true
        anchors.centerIn: parent
        width: Math.min(root.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 25)
        standardButtons: Controls.Dialog.Ok | Controls.Dialog.Cancel
        onOpened: { password.text = ""; password.forceActiveFocus() }
        onAccepted: {
            if (password.text.length > 0) root.configure("--enable-nla", password.text)
            password.text = ""
        }
        onRejected: password.text = ""
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            Controls.Label {
                text: i18n("Enter your current Linux account password to enable or update NLA.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            Controls.TextField {
                id: password
                Layout.fillWidth: true
                echoMode: TextInput.Password
                placeholderText: i18n("Current account password")
                onAccepted: { if (text.length > 0) nlaPassword.accept() }
            }
        }
    }
}
