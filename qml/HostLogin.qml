import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ApplicationWindow {
    id: window
    readonly property bool rightToLeft: Qt.application.layoutDirection === Qt.RightToLeft
    LayoutMirroring.enabled: rightToLeft
    LayoutMirroring.childrenInherit: true
    readonly property int arg: Qt.application.arguments.indexOf("--host-login-ui")
    readonly property string directory: Qt.application.arguments[arg + 1]
    width: Number(Qt.application.arguments[arg + 2])
    height: Number(Qt.application.arguments[arg + 3])
    visible: true
    font.pointSize: 12
    color: Kirigami.Theme.backgroundColor
    Kirigami.Theme.colorSet: Kirigami.Theme.Window
    Kirigami.Theme.inherit: false
    property int sequence: -1
    property string account: ""
    property int passwordLength: 0
    property bool passwordSelected: false
    property bool passwordShown: false
    property string passwordPreview: ""
    property bool failed: false
    property var region: ({ x: 0, y: 0, width: window.width, height: window.height, scale: 1 })
    function saveLayout() {}
    function bounds(item) {
        const point = item.mapToItem(window.contentItem, 0, 0)
        return { x: Math.floor(point.x), y: Math.floor(point.y),
            width: Math.ceil(item.width * card.scale), height: Math.ceil(item.height * card.scale) }
    }
    Pane {
        id: card
        x: window.region.x + (window.region.width - width) / 2
        y: window.region.y + (window.region.height - height) / 2
        scale: window.region.scale
        width: Math.min(440, window.region.width / scale - 32)
        padding: Kirigami.Units.largeSpacing * 2
        background: Rectangle {
            radius: Kirigami.Units.cornerRadius
            color: Kirigami.Theme.alternateBackgroundColor
            border.color: Qt.rgba(Kirigami.Theme.textColor.r,
                Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.15)
        }
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing
                Kirigami.Icon {
                    source: "krdc"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.large
                    Layout.preferredHeight: Kirigami.Units.iconSizes.large
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    Kirigami.Heading {
                        Layout.fillWidth: true
                        text: qsTr("Remote Desktop")
                        level: 1
                        font.pointSize: 18
                        font.weight: Font.DemiBold
                        wrapMode: Text.Wrap
                    }
                    Label {
                        text: "FNRDP"
                        color: Kirigami.Theme.disabledTextColor
                    }
                }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            Label {
                Layout.fillWidth: true
                text: qsTr("Sign in as %1").arg(window.account)
                wrapMode: Text.WrapAnywhere
                textFormat: Text.PlainText
            }
            TextField {
                id: passwordDisplay
                Layout.fillWidth: true
                LayoutMirroring.enabled: false
                LayoutMirroring.childrenInherit: true
                horizontalAlignment: TextInput.AlignLeft
                // Rust supplies plaintext only after an explicit reveal click.
                readOnly: true
                persistentSelection: true
                activeFocusOnTab: false
                placeholderText: qsTr("Password")
                text: window.passwordShown ? window.passwordPreview : "\u2022".repeat(Math.min(window.passwordLength, 36))
                leftPadding: 12
                rightPadding: revealPassword.width + Kirigami.Units.smallSpacing
                ToolButton {
                    id: revealPassword
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.height
                    height: parent.height
                    focusPolicy: Qt.NoFocus
                    // The offscreen software renderer does not tint the
                    // system SVG reliably. Draw the small monochrome glyph.
                    contentItem: Canvas {
                        implicitWidth: Kirigami.Units.iconSizes.smallMedium
                        implicitHeight: Kirigami.Units.iconSizes.smallMedium
                        onPaint: {
                            const ctx = getContext("2d")
                            ctx.reset()
                            ctx.strokeStyle = passwordDisplay.color
                            ctx.lineWidth = 1.6
                            const w = width, h = height
                            ctx.beginPath()
                            ctx.moveTo(w * 0.1, h * 0.5)
                            ctx.quadraticCurveTo(w * 0.5, h * 0.05, w * 0.9, h * 0.5)
                            ctx.quadraticCurveTo(w * 0.5, h * 0.95, w * 0.1, h * 0.5)
                            ctx.stroke()
                            ctx.beginPath()
                            ctx.arc(w * 0.5, h * 0.5, Math.min(w, h) * 0.13, 0, Math.PI * 2)
                            ctx.stroke()
                            if (window.passwordShown) {
                                ctx.beginPath()
                                ctx.moveTo(w * 0.15, h * 0.15)
                                ctx.lineTo(w * 0.85, h * 0.85)
                                ctx.stroke()
                            }
                        }
                        Connections { target: window; function onPasswordShownChanged() { revealPassword.contentItem.requestPaint() } }
                    }
                    Accessible.name: window.passwordShown ? qsTr("Hide password") : qsTr("Show password")
                    ToolTip.text: Accessible.name
                    ToolTip.visible: hovered
                }
                background: Rectangle {
                    implicitHeight: Kirigami.Units.gridUnit * 2
                    radius: Kirigami.Units.cornerRadius
                    color: Kirigami.Theme.backgroundColor
                    border.color: window.failed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.focusColor
                }
            }
            Label {
                Layout.fillWidth: true
                visible: window.failed
                text: qsTr("Sign-in failed. Check your password and try again.")
                color: Kirigami.Theme.negativeTextColor
                wrapMode: Text.Wrap
            }
            Button {
                id: signIn
                Layout.alignment: Qt.AlignRight
                Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                text: qsTr("Sign In")
                icon.name: window.rightToLeft ? "go-previous" : "go-next"
                highlighted: true
            }
        }
    }
    Timer {
        interval: 50
        running: true
        repeat: true
        onTriggered: {
            const reply = qtBridge.io({ op: "read", path: window.directory + "/state.json" })
            if (reply.error) return
            const state = JSON.parse(reply.value)
            if (state.seq === window.sequence) return
            window.sequence = state.seq
            window.account = state.user
            window.passwordSelected = state.selected === true
            window.passwordLength = state.length
            window.passwordShown = state.revealed === true
            window.passwordPreview = window.passwordShown ? state.password : ""
            window.failed = state.error
            window.region = state.region
            Qt.callLater(function () {
                if (window.passwordSelected) passwordDisplay.selectAll()
                else {
                    passwordDisplay.deselect()
                    passwordDisplay.cursorPosition = passwordDisplay.length
                }
                if (qtBridge.capture(window, window.directory + "/frame.png"))
                    qtBridge.io({ op: "write", path: window.directory + "/frame.json", text: JSON.stringify({ seq: window.sequence,
                        submit: window.bounds(signIn), reveal: window.bounds(revealPassword) }) })
                else window.sequence = -1
            })
        }
    }
}
