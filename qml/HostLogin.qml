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
    property string focusedControl: "password"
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
                    source: "fnrdp-remote-desktop"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.large
                    Layout.preferredHeight: Kirigami.Units.iconSizes.large
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    Kirigami.Heading {
                        Layout.fillWidth: true
                        text: "FNRDP " + qsTr("Remote Desktop")
                        level: 1
                        font.pointSize: 18
                        font.weight: Font.DemiBold
                        wrapMode: Text.Wrap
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
                activeFocusOnTab: true
                placeholderText: qsTr("Password")
                text: window.passwordShown ? window.passwordPreview : "\u2022".repeat(Math.min(window.passwordLength, 36))
                leftPadding: 12
                rightPadding: revealPassword.width + 12
                ToolButton {
                    id: revealPassword
                    anchors.right: parent.right
                    anchors.rightMargin: 6
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.height - 4
                    height: parent.height - 4
                    padding: 6
                    focusPolicy: Qt.TabFocus
                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: 2
                        radius: Kirigami.Units.cornerRadius
                        color: "transparent"
                        border.color: Kirigami.Theme.focusColor
                        border.width: 2
                        visible: window.focusedControl === "reveal"
                    }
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
                    border.color: window.failed ? Kirigami.Theme.negativeTextColor
                        : window.focusedControl === "password" ? Kirigami.Theme.focusColor : Kirigami.Theme.disabledTextColor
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
                Rectangle {
                    anchors.fill: parent
                    anchors.margins: -2
                    radius: Kirigami.Units.cornerRadius
                    color: "transparent"
                    border.color: Kirigami.Theme.focusColor
                    border.width: 2
                    visible: window.focusedControl === "submit"
                }
            }
        }
    }
    property bool partialFrames: false
    property var previousCard: null
    property bool watchingState: false
    Component.onCompleted: {
        watchingState = qtBridge.watchDirectory(window.directory)
        refreshState()
    }
    Connections {
        target: qtBridge
        function onDirectoryChanged(path) {
            if (path === window.directory) window.refreshState()
        }
    }
    // Retry only when startup/capture is not ready or notifications unavailable.
    Timer {
        id: renderRetry
        interval: 16
        onTriggered: window.refreshState()
    }
    Timer {
        interval: 16
        running: !window.watchingState
        repeat: true
        onTriggered: window.refreshState()
    }
    function refreshState() {
        const reply = qtBridge.io({ op: "read", path: window.directory + "/state.json" })
        if (reply.error) { renderRetry.restart(); return }
        const state = JSON.parse(reply.value)
        if (state.seq === window.sequence) return
        if (state.partialFrames === true && window.sequence >= 0) {
            const consumed = qtBridge.io({ op: "read", path: window.directory + "/consumed.json" })
            if (consumed.error || JSON.parse(consumed.value).seq !== window.sequence) {
                renderRetry.restart()
                return
            }
        }
        window.partialFrames = state.partialFrames === true
        window.sequence = state.seq
        window.account = state.user
        window.passwordSelected = state.selected === true
        window.passwordLength = state.length
        window.passwordShown = state.revealed === true
        window.passwordPreview = window.passwordShown ? state.password : ""
        window.focusedControl = state.focus || "password"
        window.failed = state.error
        window.region = state.region
        Qt.callLater(function () {
            const control = window.focusedControl === "reveal" ? revealPassword
                : window.focusedControl === "submit" ? signIn : passwordDisplay
            control.forceActiveFocus(Qt.TabFocusReason)
            if (window.passwordSelected) passwordDisplay.selectAll()
            else {
                passwordDisplay.deselect()
                passwordDisplay.cursorPosition = passwordDisplay.length
            }
            const currentCard = window.bounds(card)
            let area = Qt.rect(0, 0, window.width, window.height)
            if (window.partialFrames && window.previousCard) {
                const left = Math.max(0, Math.min(currentCard.x, window.previousCard.x) - 2)
                const top = Math.max(0, Math.min(currentCard.y, window.previousCard.y) - 2)
                const right = Math.min(window.width, Math.max(currentCard.x + currentCard.width,
                    window.previousCard.x + window.previousCard.width) + 2)
                const bottom = Math.min(window.height, Math.max(currentCard.y + currentCard.height,
                    window.previousCard.y + window.previousCard.height) + 2)
                area = Qt.rect(left, top, right - left, bottom - top)
            }
            if (qtBridge.capture(window, window.directory + "/frame.png", 1, area)) {
                qtBridge.io({ op: "write", path: window.directory + "/frame.json", text: JSON.stringify({ seq: window.sequence,
                    frame: { x: area.x, y: area.y, width: area.width, height: area.height },
                    submit: window.bounds(signIn), reveal: window.bounds(revealPassword),
                    passwordField: window.bounds(passwordDisplay) }) })
                window.previousCard = currentCard
            }
            else { window.sequence = -1; renderRetry.restart() }
        })
    }
}
