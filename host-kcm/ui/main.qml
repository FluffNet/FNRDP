import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: root
    title: qsTranslate("HostSettings", "Remote Desktop")
    actions: [
        Kirigami.Action {
            text: root.active ? qsTranslate("HostSettings", "Disable") : qsTranslate("HostSettings", "Enable")
            icon.name: root.active ? "system-shutdown" : "media-playback-start"
            enabled: !root.busy
            onTriggered: {
                if (root.active) root.configure("--disable")
                else if (root.selectedMode === "nla") nlaPassword.open()
                else root.configure("--enable-" + root.selectedMode)
            }
        }
    ]
    LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
    LayoutMirroring.childrenInherit: true
    property bool active: false
    property bool busy: true
    property string mode: "tls"
    readonly property string selectedMode: ["tls", "nla", "legacy"][authentication.currentIndex] || "tls"
    property string message: ""
    property bool failed: false
    property string computerName: ""
    property string savedPort: ""
    property string defaultPort: ""
    property var networkAddresses: []
    readonly property int rowPadding: 3
    readonly property bool portChanged: portField.text !== savedPort
    readonly property bool authenticationChanged: active && selectedMode !== mode
    property bool applyPortAfterAuthentication: false

    Timer {
        interval: 5000
        running: root.message.length > 0 && !root.failed
        onTriggered: root.message = ""
    }

    function applySettings() {
        if (!authenticationChanged) {
            configure("--set-port", portField.text)
        } else if (selectedMode === "nla") {
            nlaPassword.open()
        } else {
            applyPortAfterAuthentication = portChanged
            configure("--enable-" + selectedMode)
        }
    }
    function localizeMessage(text) {
        const lines = text.split("\n").filter(line => line.trim() !== "This incident has been reported.")
        return qsTranslate("FNRDP", lines.join("\n").trim())
    }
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
                        root.savedPort = state.port || ""
                        root.defaultPort = state.defaultPort || ""
                        root.networkAddresses = state.addresses || []
                        portField.text = root.savedPort
                        root.mode = ["tls", "nla", "legacy"].includes(state.mode) ? state.mode : "tls"
                        authentication.currentIndex = ["tls", "nla", "legacy"].indexOf(root.mode)
                    } catch (e) { root.failed = true; root.message = qsTranslate("HostSettings", "Could not read Remote Desktop settings.") }
                } else { root.failed = true; root.message = root.localizeMessage(text) }
                root.busy = false
            } else {
                if (root.applyPortAfterAuthentication) {
                    root.applyPortAfterAuthentication = false
                    if (success) {
                        root.configure("--set-port", portField.text)
                        return
                    }
                }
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
            Controls.Label { topPadding: root.rowPadding; bottomPadding: root.rowPadding; Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "Status:"); color: root.active ? "#29a35a" : Kirigami.Theme.textColor; text: root.active ? qsTranslate("HostSettings", "Enabled") : qsTranslate("HostSettings", "Disabled") }
            Controls.Label {
                topPadding: root.rowPadding
                bottomPadding: root.rowPadding
                Kirigami.FormData.label: qsTranslate("HostSettings", "Version:")
                Layout.fillWidth: true
                LayoutMirroring.enabled: false
                horizontalAlignment: root.LayoutMirroring.enabled ? Text.AlignRight : Text.AlignLeft
                text: kcm.version
            }
            Controls.Label { topPadding: root.rowPadding; bottomPadding: root.rowPadding; Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "Computer name:"); LayoutMirroring.enabled: false; horizontalAlignment: root.LayoutMirroring.enabled ? Text.AlignRight : Text.AlignLeft; text: root.computerName }
            Controls.Label { topPadding: root.rowPadding; bottomPadding: root.rowPadding; Layout.fillWidth: true; wrapMode: Text.Wrap; Kirigami.FormData.label: qsTranslate("HostSettings", "User name:"); LayoutMirroring.enabled: false; horizontalAlignment: root.LayoutMirroring.enabled ? Text.AlignRight : Text.AlignLeft; text: kcm.account }
            Controls.ComboBox {
                id: authentication
                Kirigami.FormData.label: qsTranslate("HostSettings", "Authentication:")
                enabled: !root.busy
                model: [qsTranslate("HostSettings", "TLS + Linux account password"), qsTranslate("HostSettings", "Network Level Authentication (NLA)"), qsTranslate("HostSettings", "Legacy RDP")]
                implicitContentWidthPolicy: Controls.ComboBox.WidestTextWhenCompleted
                Layout.minimumWidth: 0
                Layout.fillWidth: true
            }
            Controls.Label {
                Kirigami.FormData.label: qsTranslate("HostSettings", "Network Addresses:")
                Layout.fillWidth: true
                LayoutMirroring.enabled: false
                horizontalAlignment: root.LayoutMirroring.enabled ? Text.AlignRight : Text.AlignLeft
                topPadding: root.rowPadding
                bottomPadding: root.rowPadding
                wrapMode: Text.WrapAnywhere
                text: root.networkAddresses.map(address => "\u2066" + address + "\u2069").join("\n")
            }
            ColumnLayout {
                Kirigami.FormData.label: qsTranslate("HostSettings", "Port:")
                Kirigami.FormData.labelAlignment: Qt.AlignTop

                spacing: 12
                Controls.TextField {
                    id: portField
                    enabled: !root.busy
                    placeholderText: root.defaultPort
                    maximumLength: 5
                    Layout.preferredWidth: portMetrics.advanceWidth + leftPadding + rightPadding
                    Layout.maximumWidth: Layout.preferredWidth
                    TextMetrics { id: portMetrics; font: portField.font; text: "00000" }
                    inputMethodHints: Qt.ImhDigitsOnly | Qt.ImhLatinOnly
                    validator: IntValidator { bottom: 1024; top: 65535; locale: "C" }
                    onAccepted: if (applyButton.enabled) root.applySettings()
                }
                Controls.Button {
                    id: applyButton
                    icon.name: "dialog-ok-apply"
                    text: qsTranslate("HostSettings", "Apply")
                    enabled: !root.busy && (root.portChanged || root.authenticationChanged)
                        && (portField.text === "" || portField.acceptableInput)
                    onClicked: root.applySettings()
                }
            }
            RowLayout {
                Controls.Button {
                    visible: root.active && root.mode === "nla" && root.selectedMode === "nla"
                    text: qsTranslate("HostSettings", "Update NLA Password...")
                    icon.name: "dialog-password"
                    enabled: !root.busy
                    onClicked: nlaPassword.open()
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
            password.showPassword = false
            password.forceActiveFocus()
            standardButton(Controls.Dialog.Ok).text = qsTranslate("HostSettings", "OK")
            standardButton(Controls.Dialog.Ok).icon.name = "dialog-ok"
            standardButton(Controls.Dialog.Ok).display = Controls.AbstractButton.TextBesideIcon
            standardButton(Controls.Dialog.Cancel).text = qsTranslate("HostSettings", "Cancel")
            standardButton(Controls.Dialog.Cancel).icon.name = "dialog-cancel"
            standardButton(Controls.Dialog.Cancel).display = Controls.AbstractButton.TextBesideIcon
        }
        onAccepted: {
            if (password.text.length > 0) {
                root.applyPortAfterAuthentication = root.authenticationChanged && root.portChanged
                root.configure("--enable-nla", password.text)
            }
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
            Kirigami.PasswordField {
                id: password
                Layout.fillWidth: true
                LayoutMirroring.enabled: false
                LayoutMirroring.childrenInherit: true
                horizontalAlignment: TextInput.AlignLeft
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
