import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Basic as Basic
import QtQuick.Layouts
import QtQuick.Window
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import FNRDP 1.0

Kirigami.ApplicationWindow {
    id: root
    SessionDisplays { id: sessionDisplays; primaryWindow: root }
    Checks { window: root; displays: sessionDisplays }
    objectName: "connectionWindow"
    readonly property bool rightToLeft: Qt.application.layoutDirection === Qt.RightToLeft
    LayoutMirroring.enabled: rightToLeft
    LayoutMirroring.childrenInherit: true
    // Qt is the normal clipboard path. Check once after a remote delivery;
    // Rust requires an observed Qt failure and unchanged KDE text history.
    Connections {
        target: qtBridge
        function onClipboardChanged() {
            if (rdp.state === "connected" && rdp.config.clipboard === "1"
                    && qtBridge.io({ op: "clipboard-publication" }).value)
                clipboardPublicationCheck.restart();
        }
    }
    Timer {
        id: clipboardPublicationCheck
        interval: 150
        onTriggered: {
            if (rdp.state === "connected" && rdp.config.clipboard === "1")
                qtBridge.io({ op: "clipboard-publication", finish: true, clipboard: qtBridge.clipboard });
        }
    }
    visible: true
    flags: Qt.Window | Qt.CustomizeWindowHint | Qt.WindowTitleHint | Qt.WindowSystemMenuHint
        | Qt.WindowMinimizeButtonHint | Qt.WindowCloseButtonHint
        | (connectedView ? Qt.WindowMaximizeButtonHint : 0)
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    pageStack.interactive: false
    font: Qt.application.font
    color: backgroundColor
    Kirigami.Theme.colorSet: Kirigami.Theme.Window
    Kirigami.Theme.inherit: false
    width: 760
    height: 400
    // Plasma removes the final application-name suffix from task previews.
    // The preview shows FNRDP above the remaining host-only session title.
    title: connectedView ? qsTr("%1 - FNRDP").arg(rdp.config.computer) : "FNRDP"
    // Share AppCenter's surfaces using Kirigami's live KDE color roles.
    // QApplication's fallback palette can differ from KDE's color scheme.
    readonly property bool darkTheme: backgroundColor.hslLightness < 0.5
    readonly property color backgroundColor: Kirigami.Theme.backgroundColor
    readonly property color textColor: Kirigami.Theme.textColor
    readonly property color mutedTextColor: Kirigami.Theme.disabledTextColor
    readonly property color accentColor: Kirigami.Theme.highlightColor
    readonly property color accentForegroundColor: Kirigami.Theme.highlightedTextColor
    readonly property color surfaceColor: Qt.tint(backgroundColor, Qt.rgba(1, 1, 1, darkTheme ? 0.035 : 0.60))
    readonly property color borderColor: Qt.tint(surfaceColor, Qt.rgba(textColor.r, textColor.g, textColor.b, 0.11))
    readonly property color hoverColor: Qt.tint(surfaceColor, Qt.rgba(textColor.r, textColor.g, textColor.b, 0.085))
    readonly property int cornerRadius: 8
    readonly property int pageMargin: 24
    property bool optionsExpanded: false
    property bool restoringLayout: true
    // A compositor can temporarily expose a zero-size placeholder output
    // during takeover/hotplug. Never commit an invalid Wayland window size.
    readonly property int availableDesktopWidth: Screen.desktopAvailableWidth > 0 ? Screen.desktopAvailableWidth : 760
    readonly property int availableDesktopHeight: Screen.desktopAvailableHeight > 40 ? Screen.desktopAvailableHeight : 800
    readonly property int compactWidth: Math.min(Math.ceil(Math.max(launcherBanner.implicitWidth,
        compactFields.implicitWidth + root.pageMargin * 2, launcherFooter.implicitWidth)), availableDesktopWidth)
    readonly property int compactHeight: Math.min(Math.ceil(launcherBanner.implicitHeight + compactForm.implicitHeight
        + compactForm.Layout.topMargin + compactForm.Layout.bottomMargin + launcherFooter.implicitHeight + 2), availableDesktopHeight - 40)
    readonly property int expandedWidth: Math.min(800, availableDesktopWidth)
    readonly property int expandedHeight: Math.min(740, availableDesktopHeight - 40)
    readonly property int launcherWidth: optionsExpanded ? expandedWidth : compactWidth
    readonly property int launcherHeight: optionsExpanded ? expandedHeight : compactHeight
    property bool connectedView: false
    property bool disconnectPending: false
    property bool closeRequested: false
    property bool credentialsStarted: false
    property bool launchConnectionPending: false
    property bool launcherFocusPending: false
    property var launcherBeforeSession: null
    readonly property bool busy: rdp.state === "connecting"
    readonly property bool connectionProgressVisible: (busy || (passwords.busy && !connectedView))
        && !masterDialog.visible && !credentials.opened && !certificateDialog.opened && !compactError.opened
    readonly property Component connectionProgressDimmer: progress.Overlay.modal
    readonly property bool outsideSessionDialogVisible: infoDialog.opened
        || (quickSettings.opened && !folderDialog.visible && quickWindow.childPopupCount === 0) || credentials.opened
        || compactError.opened || disconnectDialog.opened
    function dismissOutsideSessionDialog() {
        if (infoDialog.opened) infoDialog.close()
        else if (quickSettings.opened && !folderDialog.visible && quickWindow.childPopupCount === 0) quickSettings.close()
        else if (credentials.opened) credentials.reject()
        else if (compactError.opened) compactError.close()
        else if (disconnectDialog.opened) disconnectDialog.reject()
    }
    readonly property bool fullScreen: visibility === Window.FullScreen
    property var graphicsStatus: ({})
    Timer {
        interval: 1000; repeat: true; running: root.connectedView
        onTriggered: {
            const status = qtBridge.io({op: "graphics-status"});
            const graphics = status.value || {};
            for (const key of ["fallbackReason", "decoderFallback"])
                if (typeof graphics[key] === "string") graphics[key] = qsTranslate("FNRDP", graphics[key]);
            root.graphicsStatus = graphics;
        }
    }
    Connections { target: rdp; function onStateChanged() { if (rdp.state !== "connected") root.graphicsStatus = {}; } }
    readonly property int connectionQualityLevel: graphicsStatus.graphicsLimited ? 1 : rdp.networkQuality.level
    readonly property string authenticationMethod: {
        switch (rdp.sessionCapabilities.securityProtocol) {
        case 0: return "Legacy RDP security"
        case 1: return "TLS"
        case 2: return "NLA (CredSSP)"
        case 4: return "RDSTLS"
        case 8: return "Extended NLA (CredSSP)"
        case 16: return "RDS-AAD authentication"
        default: return "Unknown"
        }
    }
    readonly property string connectionQualityText: graphicsStatus.graphicsLimited ? qsTr("Graphics performance limited") : [qsTr("Connection quality unavailable"),
        qsTr("Poor Connection"), qsTr("Fair Connection"), qsTr("Good Connection")][connectionQualityLevel]
    readonly property string connectionPingText: rdp.networkQuality.latencyMs < 0
        ? qsTr("Measuring…") : rdp.networkQuality.latencyMs === 0
            ? qsTr("<1 ms") : qsTr("%1 ms").arg(rdp.networkQuality.latencyMs)
    readonly property color connectionPingColor: root.connectionQualityLevel === 0
        ? root.mutedTextColor : root.connectionQualityLevel === 3
            ? (root.darkTheme ? "#2ecc71" : "#167c39") : root.connectionQualityLevel === 2
                ? (root.darkTheme ? "#f5b041" : "#996000") : (root.darkTheme ? "#ff6b6b" : "#c62828")
    readonly property string connectionLatencyText: rdp.networkQuality.latencyMs < 0
        ? qsTr("Waiting for a connection measurement")
        : !rdp.networkQuality.measuredByRdp && rdp.config.gateway.length > 0
            ? qsTr("%1 ms round trip to the gateway").arg(rdp.networkQuality.latencyMs)
            : qsTr("%1 ms round trip").arg(rdp.networkQuality.latencyMs)
    function flag(key) { return rdp.config[key] === "1" }
    function recoverSession() {
        const reply = qtBridge.io({ op: "recover-session" })
        if (reply.error) root.showClientNotice(reply.error)
    }
    function requestConnection() { if (!passwords.busy) rdp.requestConnection() }
    function reconnectWithSettings() {
        const reply = qtBridge.io({ op: "restart-session", options: rdp.config })
        if (reply.error) root.showClientNotice(reply.error)
        else {
            quickSettings.applying = true
            quickSettings.close()
        }
    }
    function openConnectionFile(url) {
        if (rdp.openProfile(url)) {
            launchConnectionPending = true
            startLaunchedConnection()
        }
    }
    function startLaunchedConnection() {
        if (launchConnectionPending && credentialsStarted && !passwords.busy && !busy && !connectedView) {
            launchConnectionPending = false
            requestConnection()
        }
    }
    function showCredentialPrompt() {
        password.text = ""
        password.showPassword = false
        credentials.errorMessage = ""
        credentials.loadedUsername = rdp.config.username
        credentials.open()
        if (rdp.config.username.trim().length === 0) credentialUser.forceActiveFocus()
        else password.forceActiveFocus()
    }
    function saveLayout() {
        if (restoringLayout || connectedView || visibility !== Window.Windowed) return
        rdp.saveWindowState(width, height, optionsExpanded, tabs.currentIndex)
    }
    function rememberLauncher() {
        if (launcherBeforeSession || connectedView) return
        saveLayout()
        launcherBeforeSession = { screenName: screen.name, expanded: optionsExpanded, tab: tabs.currentIndex }
    }
    function restoreLauncher() {
        const saved = launcherBeforeSession
        restoringLayout = true
        layoutSave.stop()
        // Reconfigure the launcher while hidden so the session window never
        // appears at an intermediate size or position during the transition.
        hide()
        sessionDisplays.endSession()
        connectedView = false
        if (saved) {
            optionsExpanded = saved.expanded
            tabs.currentIndex = saved.tab
            const output = Qt.application.screens.find(s => s.name === saved.screenName)
            if (output) screen = output
        }
        fitLauncher()
        const output = screen
        if (output) {
            x = output.virtualX + Math.round((output.width - width) / 2)
            y = output.virtualY + Math.round((output.height - height) / 2)
        }
        showNormal()
        launcherBeforeSession = null
        Qt.callLater(function() {
            fitLauncher()
            restoringLayout = false
            saveLayout()
            restoreRemoteFocus()
        })
    }
    function applyWindowLimits() {
        // Release the old minimum before changing the maximum. Qt otherwise
        // clamps the new minimum to the previous compact maximum on expansion.
        minimumWidth = connectedView ? 400 : 0
        minimumHeight = connectedView ? 300 : 0
        maximumWidth = connectedView ? 16777215 : launcherWidth
        maximumHeight = connectedView ? 16777215 : launcherHeight
        if (!connectedView) {
            minimumWidth = launcherWidth
            minimumHeight = launcherHeight
        }
    }
    onConnectedViewChanged: applyWindowLimits()
    onLauncherWidthChanged: if (!connectedView) Qt.callLater(fitLauncher)
    onLauncherHeightChanged: if (!connectedView) Qt.callLater(fitLauncher)
    function fitLauncher() {
        if (connectedView || visibility === Window.FullScreen) return
        applyWindowLimits()
        width = launcherWidth
        height = launcherHeight
    }
    function restoreRemoteFocus() {
        if (connectedView && primarySession.item && !quickSettings.opened
                && !credentials.opened && !certificateDialog.opened
                && !disconnectDialog.opened && !aboutDialog.opened && !masterDialog.opened)
            primarySession.item.remoteSurface.forceActiveFocus();
        else if (!connectedView && launcherFocusPending && !busy && !passwords.busy
                && !credentials.visible && !certificateDialog.opened && !compactError.visible
                && !disconnectDialog.visible && !aboutDialog.visible && !masterDialog.visible) {
            if (optionsExpanded) tabs.currentIndex = 0
            const computerBox = optionsExpanded ? computer : compactComputer
            computerBox.contentItem.forceActiveFocus()
            launcherFocusPending = false
        }
    }
    onActiveChanged: if (active && connectedView) Qt.callLater(function() {
        // Activation may arrive between a toolbar button's press and release.
        // Moving keyboard focus away at that point cancels its click in Qt.
        if (!primarySession.item || !primarySession.item.barHasFocus())
            root.restoreRemoteFocus()
    })
    function toggleOptions() {
        saveLayout()
        restoringLayout = true
        optionsExpanded = !optionsExpanded
        if (optionsExpanded) tabs.currentIndex = 0
        applyWindowLimits()
        width = optionsExpanded ? expandedWidth : compactWidth
        height = optionsExpanded ? expandedHeight : compactHeight
        Qt.callLater(function() {
            restoringLayout = false
            saveLayout()
            const computerBox = optionsExpanded ? computer : compactComputer
            computerBox.contentItem.forceActiveFocus()
        })
    }
    // Wayland may deliver the old fullscreen configure after showNormal().
    // Keep the content-sized launcher fitted when that late resize arrives.
    onWidthChanged: if (!restoringLayout && !connectedView) { Qt.callLater(fitLauncher); layoutSave.restart() }
    onHeightChanged: if (!restoringLayout && !connectedView) { Qt.callLater(fitLauncher); layoutSave.restart() }
    onVisibilityChanged: {
        if (!restoringLayout && !connectedView) Qt.callLater(fitLauncher)
        if (connectedView && visibility === Window.Maximized && flag("maximizeToFullscreen")) {
            // Wayland can restore the pre-fullscreen maximized state after
            // showNormal(). Finish that restore instead of entering it again.
            if (sessionDisplays.fullscreen && !sessionDisplays.suspended) {
                root.showNormal()
                return
            }
            // A native title-bar maximize arrives asynchronously on Wayland.
            Qt.callLater(function() {
                if (root.connectedView && root.visibility === Window.Maximized
                        && root.flag("maximizeToFullscreen"))
                    sessionDisplays.startFullscreen()
            })
        }
    }
    Component.onCompleted: {
        const saved = rdp.windowState
        optionsExpanded = saved.expanded === true
        applyWindowLimits()
        tabs.currentIndex = 0
        width = optionsExpanded ? expandedWidth : compactWidth
        height = optionsExpanded ? expandedHeight : compactHeight
        Qt.callLater(function() {
            restoringLayout = false
            // Focus the editor, not just the ComboBox outline, so the first
            // keystroke and Enter work without clicking inside the field.
            const computerBox = optionsExpanded ? computer : compactComputer
            computerBox.contentItem.forceActiveFocus()
            passwords.startup()
            credentialsStarted = true
            startLaunchedConnection()
        })
    }
    function toggleFullscreen() { if (fullScreen) root.showNormal(); else sessionDisplays.startFullscreen(); primarySession.item.remoteSurface.forceActiveFocus() }
    function revealToolbar() { sessionDisplays.revealBar() }
    function requestDisconnect() {
        if (rdp.confirmDisconnect) disconnectDialog.open()
        else finishDisconnect()
    }
    function finishDisconnect() {
        disconnectPending = closeRequested
        closeRequested = false
        rdp.disconnectFromHost()
        if (disconnectPending && !connectedView && !busy) Qt.quit()
    }
    onClosing: function(close) {
        if (connectedView || busy) { close.accepted = false; closeRequested = true; requestDisconnect() }
        else { saveLayout(); Qt.quit() }
    }
    Connections { target: sessionDisplays; function onLayoutWarning(message) { root.showClientNotice(message, "long") } }
    function showClientNotice(message, timeout) {
        if (!message) return
        clientNotice.text = message
        clientNotice.visible = true
        clientNoticeTimer.interval = timeout === "long" ? 12000 : 7000
        clientNoticeTimer.restart()
    }
    Kirigami.InlineMessage {
        id: clientNotice
        objectName: "dismissibleClientNotice"
        parent: Overlay.overlay
        x: (parent.width - width) / 2
        y: parent.height - height - 16
        width: Math.max(0, Math.min(600, parent.width - 32))
        visible: false
        showCloseButton: true
        type: Kirigami.MessageType.Warning
        onVisibleChanged: if (!visible) clientNoticeTimer.stop()
    }
    Timer {
        id: clientNoticeTimer
        onTriggered: clientNotice.visible = false
    }
    Timer { id: layoutSave; interval: 250; onTriggered: root.saveLayout() }

    component ButtonSurface: Rectangle {
        property var control: parent
        property bool flat: false
        implicitWidth: 100
        implicitHeight: 40
        radius: root.cornerRadius
        color: control.enabled && (control.hovered || control.down || control.checked) ? root.hoverColor : flat ? "transparent" : root.surfaceColor
        border.color: control.visualFocus ? root.accentColor : flat ? "transparent" : root.borderColor
        border.width: control.visualFocus ? 2 : 1
    }
    component ButtonContent: Item {
        property var control: parent
        implicitWidth: contents.implicitWidth
        implicitHeight: contents.implicitHeight
        opacity: control.enabled ? 1 : 0.45
        RowLayout {
            id: contents
            anchors.centerIn: parent
            width: Math.min(implicitWidth, parent.width)
            spacing: 8
            Kirigami.Icon {
                visible: control.icon.name.length > 0 || control.icon.source.toString().length > 0
                Layout.preferredWidth: 20
                Layout.preferredHeight: 20
                Layout.alignment: Qt.AlignVCenter
                source: control.icon.source.toString().length > 0 ? control.icon.source : control.icon.name
                isMask: true
                color: root.textColor
                Accessible.ignored: true
            }
            Label {
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter
                visible: text.length > 0
                text: control.text.replace(/&(.)/g, "$1")
                textFormat: Text.PlainText
                font: control.font
                color: root.textColor
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                wrapMode: Text.Wrap
                elide: Text.ElideNone
            }
        }
    }
    Component { id: buttonSurface; ButtonSurface {} }
    Component { id: buttonContent; ButtonContent {} }
    function styleDialogButton(button) {
        if (!button) return
        button.leftPadding = 12; button.rightPadding = 12
        button.topPadding = 8; button.bottomPadding = 8
        button.leftInset = 0; button.rightInset = 0
        button.topInset = 0; button.bottomInset = 0
        button.background = buttonSurface.createObject(button, {control: button})
        button.contentItem = buttonContent.createObject(button, {control: button})
    }
    component AppButton: Button {
        id: button
        implicitWidth: Math.max(implicitBackgroundWidth, implicitContentWidth + leftPadding + rightPadding)
        implicitHeight: Math.max(implicitBackgroundHeight, implicitContentHeight + topPadding + bottomPadding)
        leftPadding: 12; rightPadding: 12
        topPadding: 8; bottomPadding: 8
        leftInset: 0; rightInset: 0; topInset: 0; bottomInset: 0
        hoverEnabled: true
        contentItem: ButtonContent { control: button }
        background: ButtonSurface { control: button }
    }
    component AppToolButton: ToolButton {
        id: button
        implicitWidth: Math.max(implicitBackgroundWidth, implicitContentWidth + leftPadding + rightPadding)
        implicitHeight: Math.max(implicitBackgroundHeight, implicitContentHeight + topPadding + bottomPadding)
        leftPadding: 10; rightPadding: 10
        topPadding: 6; bottomPadding: 6
        leftInset: 0; rightInset: 0; topInset: 0; bottomInset: 0
        hoverEnabled: true
        contentItem: ButtonContent { control: button }
        background: ButtonSurface { control: button; flat: true; implicitWidth: 40 }
    }
    component SessionToolButton: AppToolButton {
        id: button
        implicitWidth: Math.max(32, implicitContentWidth + leftPadding + rightPadding)
        implicitHeight: Math.max(32, implicitContentHeight + topPadding + bottomPadding)
        leftPadding: 4; rightPadding: 4
        topPadding: 4; bottomPadding: 4
        leftInset: 0; rightInset: 0; topInset: 0; bottomInset: 0
        background: ButtonSurface {
            control: button; flat: true; implicitWidth: 32; implicitHeight: 32
            // Blend feedback over the translucent bar instead of adding an opaque tile.
            color: Qt.rgba(root.textColor.r, root.textColor.g, root.textColor.b,
                !button.enabled ? 0 : button.down ? 0.18 : button.hovered ? 0.12 : button.checked ? 0.08 : 0)
        }
    }
    component AppCombo: Basic.ComboBox {
        property bool removableConnections: false
        property bool windowPopup: removableConnections
        property var popupOwnerWindow: combo.Window.window
        readonly property real popupRowHeight: Math.max(40, Math.ceil(popupFontMetrics.height) + 12)
        id: combo
        FontMetrics { id: popupFontMetrics; font: combo.font }
        leftPadding: mirrored ? 36 : 12; rightPadding: mirrored ? 12 : 36
        topPadding: 8; bottomPadding: 8
        hoverEnabled: true
        palette.text: root.textColor
        palette.highlight: root.accentColor
        palette.highlightedText: root.accentForegroundColor
        onHighlightedIndexChanged: {
            if (popup.visible && highlightedIndex >= 0)
                popupList.positionViewAtIndex(highlightedIndex, ListView.Contain)
        }
        Keys.onPressed: event => {
            if (event.key === Qt.Key_F4 || (event.key === Qt.Key_Down && (event.modifiers & Qt.AltModifier))) {
                if (popup.visible) popup.close()
                else popup.open()
                event.accepted = true
            }
        }
        property Component editableContent: TextField {
            LayoutMirroring.enabled: false
            text: combo.editable ? combo.editText : combo.displayText
            font: combo.font
            color: root.textColor
            opacity: combo.enabled ? 1 : 0.45
            enabled: combo.editable
            readOnly: !combo.editable || combo.down
            autoScroll: combo.editable
            selectByMouse: combo.selectTextByMouse
            inputMethodHints: combo.inputMethodHints
            validator: combo.validator
            verticalAlignment: Text.AlignVCenter
            padding: 0
            background: null
        }
        property Component wrappedContent: Label {
            text: combo.displayText
            font: combo.font
            color: root.textColor
            opacity: combo.enabled ? 1 : 0.45
            wrapMode: Text.Wrap
            verticalAlignment: Text.AlignVCenter
            textFormat: Text.PlainText
        }
        contentItem: editable ? editableContent.createObject(combo) : wrappedContent.createObject(combo)
        indicator: Kirigami.Icon {
            x: combo.mirrored ? 12 : combo.width - width - 12
            y: (combo.height - height) / 2
            width: 16; height: 16
            source: "arrow-down"
            isMask: true
            color: root.textColor
            Accessible.ignored: true
        }
        background: ButtonSurface { control: combo; implicitWidth: 210; implicitHeight: 42 }
        delegate: ItemDelegate {
            id: historyRow
            required property int index
            width: popupList.width
            height: Math.max(combo.popupRowHeight, contentItem.implicitHeight + topPadding + bottomPadding)
            topPadding: 6; bottomPadding: 6
            // ComboBox scrolls hovered delegates into view. Keep hover feedback
            // independent so merely pointing at a partial row never scrolls it.
            hoverEnabled: false
            HoverHandler { id: rowHover }
            text: combo.textAt(index)
            highlighted: combo.highlightedIndex === index
            contentItem: RowLayout {
                spacing: 8
                Button {
                    objectName: "removeRecentConnectionButton"
                    property string computer: historyRow.text
                    visible: combo.removableConnections
                    implicitWidth: 28; implicitHeight: 28
                    Accessible.name: qsTr("Forget %1").arg(historyRow.text)
                    contentItem: Kirigami.Icon { source: Qt.resolvedUrl("icons/remove.svg"); implicitWidth: 14; implicitHeight: 14 }
                    background: Rectangle { radius: 4; color: parent.hovered || parent.visualFocus ? root.hoverColor : "transparent" }
                    onClicked: {
                        const computer = historyRow.text
                        const backend = rdp
                        const popup = combo.popup
                        popup.close()
                        backend.removeRecentComputer(computer)
                    }
                }
                Label {
                    Layout.fillWidth: true
                    LayoutMirroring.enabled: false
                    horizontalAlignment: combo.mirrored ? Text.AlignRight : Text.AlignLeft
                    text: historyRow.text
                    textFormat: Text.PlainText
                    color: root.textColor
                    font: combo.font
                    wrapMode: combo.removableConnections ? Text.NoWrap : Text.Wrap
                    elide: combo.removableConnections ? Text.ElideMiddle : Text.ElideNone
                }
                Button {
                    objectName: "pinRecentConnectionButton"
                    visible: combo.removableConnections
                    implicitWidth: 28; implicitHeight: 28
                    readonly property bool pinned: visible && rdp.pinnedComputers.indexOf(historyRow.text) >= 0
                    Accessible.name: ToolTip.text + " " + historyRow.text
                    ToolTip.text: pinned ? qsTr("Unpin connection information") : qsTr("Pin connection information")
                    ToolTip.visible: hovered
                    contentItem: Kirigami.Icon {
                        source: parent.pinned ? "window-unpin" : "window-pin"
                        implicitWidth: 16; implicitHeight: 16
                        isMask: true
                        color: root.textColor
                    }
                    background: Rectangle { radius: 4; color: parent.hovered || parent.visualFocus ? root.hoverColor : "transparent" }
                    onClicked: {
                        const host = historyRow.text
                        const enable = !pinned
                        const backend = rdp
                        combo.popup.close()
                        backend.pinComputer(host, enable)
                    }
                }
            }
            background: Rectangle {
                radius: root.cornerRadius
                color: parent.highlighted || rowHover.hovered ? root.hoverColor : "transparent"
            }
        }
        popup: Basic.Popup {
            parent: combo
            objectName: combo.objectName + "Popup"
            y: combo.height + 4
            width: combo.width
            padding: 6
            // A child popup overlays the interface and can cross its window edge.
            popupType: combo.windowPopup ? Popup.Window : Popup.Item
            property var leasedWindow: null
            function releaseWindow() {
                const owner = leasedWindow
                leasedWindow = null
                if (owner) {
                    owner.childPopupCount = Math.max(0, owner.childPopupCount - 1)
                    owner.recheckOutsideFocus()
                }
            }
            onAboutToShow: {
                const owner = combo.popupOwnerWindow
                if (owner && owner.childPopupCount !== undefined) {
                    leasedWindow = owner
                    owner.childPopupCount += 1
                }
            }
            onClosed: releaseWindow()
            Component.onDestruction: releaseWindow()
            focus: true
            implicitHeight: Math.min(combo.count * combo.popupRowHeight,
                                     combo.removableConnections ? 4 * combo.popupRowHeight : 260,
                                     root.availableDesktopHeight - 24) + topPadding + bottomPadding
            background: Rectangle { color: root.surfaceColor; radius: root.cornerRadius; border.color: root.borderColor }
            contentItem: Item {
                id: popupContent
                LayoutMirroring.enabled: root.rightToLeft
                LayoutMirroring.childrenInherit: true
                ListView {
                    id: popupList
                    objectName: combo.objectName + "PopupList"
                    anchors.fill: parent
                    anchors.rightMargin: popupScrollBar.visible ? popupScrollBar.width + 6 : 0
                    clip: true
                    focus: true
                    Keys.forwardTo: [combo]
                    model: combo.popup.visible ? combo.delegateModel : null
                    currentIndex: combo.highlightedIndex
                    boundsBehavior: Flickable.StopAtBounds
                    ScrollBar.vertical: ScrollBar {
                        id: popupScrollBar
                        parent: popupContent
                        anchors.top: parent.top
                        anchors.bottom: parent.bottom
                        anchors.right: parent.right
                        policy: ScrollBar.AsNeeded
                    }
                    Kirigami.WheelHandler {
                        target: popupList
                        blockTargetWheel: true
                        scrollFlickableTarget: true
                        filterMouseEvents: false
                    }
                }
            }
        }
    }
    component FieldSurface: Rectangle {
        property var control: parent
        implicitWidth: 210; implicitHeight: 42
        radius: root.cornerRadius
        color: root.surfaceColor
        border.color: control.activeFocus ? root.accentColor : root.borderColor
        border.width: control.activeFocus ? 2 : 1
    }
    component AppMessage: Kirigami.InlineMessage {
    }
    component AppTextArea: TextArea {
        id: field
        color: root.textColor
        padding: 12
        background: FieldSurface { control: field }
    }
    component AppGroup: GroupBox {
        id: group
        padding: 18
        topPadding: label.implicitHeight + 30
        label: Label {
            x: group.leftPadding; y: 18
            width: Math.max(0, group.width - group.leftPadding - group.rightPadding)
            wrapMode: Text.Wrap
            text: group.title
            font.pixelSize: 18
            font.weight: Font.DemiBold
            color: root.textColor
        }
        background: Rectangle { color: root.surfaceColor; radius: root.cornerRadius; border.color: root.borderColor }
    }
    component AppField: TextField {
        id: field
        LayoutMirroring.enabled: false
        horizontalAlignment: Text.AlignLeft
        leftPadding: 12; rightPadding: 12
        topPadding: 8; bottomPadding: 8
        color: root.textColor
        selectionColor: root.accentColor
        selectedTextColor: root.accentForegroundColor
        background: FieldSurface { control: field }
    }
    component AppPassword: Kirigami.PasswordField {
        id: field
        LayoutMirroring.enabled: false
        LayoutMirroring.childrenInherit: true
        horizontalAlignment: TextInput.AlignLeft
        leftPadding: 12
        rightPadding: Kirigami.Units.smallSpacing + _rightActionsRow.width + 5
        topPadding: 8; bottomPadding: 8
        color: root.textColor
        selectionColor: root.accentColor
        selectedTextColor: root.accentForegroundColor
        background: FieldSurface { control: field }
        Component.onCompleted: _rightActionsRow.anchors.rightMargin = 6
    }
    component ComputerBox: AppCombo {
        id: box
        implicitHeight: 42
        rightPadding: mirrored ? 12 : height + 20
        leftPadding: mirrored ? height + 20 : 12
        indicator: AppToolButton {
            id: historyButton
            objectName: box.objectName + "HistoryButton"
            x: box.mirrored ? 0 : box.width - width
            y: 0
            implicitWidth: box.height; implicitHeight: box.height
            width: box.height; height: box.height
            leftPadding: (width - 16) / 2; rightPadding: leftPadding
            topPadding: (height - 16) / 2; bottomPadding: topPadding
            Accessible.name: qsTr("Recent computers")
            contentItem: Kirigami.Icon {
                source: "arrow-down"
                isMask: true
                color: root.textColor
                implicitWidth: 16; implicitHeight: 16
                Accessible.ignored: true
            }
            background: ButtonSurface { control: historyButton; implicitWidth: 42; implicitHeight: 42 }
            onClicked: {
                if (box.popup.visible) box.popup.close()
                else box.popup.open()
            }
        }
        background: Item {
            implicitWidth: 210; implicitHeight: 42
            FieldSurface {
                control: box
                x: box.mirrored ? box.height + 8 : 0
                width: parent.width - box.height - 8
                height: parent.height
            }
        }
        Component.onCompleted: Qt.callLater(function() { box.editText = rdp.config.computer })
        onCurrentIndexChanged: Qt.callLater(function() { box.editText = rdp.config.computer })
        Layout.fillWidth: true
        editable: true
        Accessible.name: qsTr("Computer")
        ToolTip.text: editText
        ToolTip.visible: hovered && editText.length > 0
        ToolTip.delay: 1200
        selectTextByMouse: true
        model: rdp.recentComputers
        removableConnections: true
        currentIndex: rdp.recentComputers.indexOf(rdp.config.computer)
        editText: rdp.config.computer
        onActivated: rdp.setOption("computer", currentText)
        onAccepted: { rdp.setOption("computer", editText); root.requestConnection() }
        Connections {
            target: box.contentItem
            function onTextEdited() { rdp.setOption("computer", box.contentItem.text) }
        }
        Connections {
            target: rdp
            function onConfigChanged() { if (box.editText !== rdp.config.computer) box.editText = rdp.config.computer }
            function onRecentChanged() { Qt.callLater(function() { box.editText = rdp.config.computer }) }
        }
        Label {
            LayoutMirroring.enabled: false
            horizontalAlignment: Text.AlignLeft
            x: box.contentItem.x + box.contentItem.leftPadding
            y: box.contentItem.y
            width: box.contentItem.width - box.contentItem.leftPadding - box.contentItem.rightPadding
            height: box.contentItem.height
            visible: box.editText.length === 0
            text: qsTr("fluff-pc, 192.168.1.10, example.com")
            color: Kirigami.Theme.disabledTextColor
            font: box.font
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
    }

    component AppCheck: CheckBox {
        id: check
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        spacing: 10
        padding: 4
        contentItem: Label {
            text: check.text
            font: check.font
            color: root.textColor
            opacity: check.enabled ? 1 : 0.45
            textFormat: Text.PlainText
            verticalAlignment: Text.AlignVCenter
            wrapMode: Text.Wrap
            leftPadding: check.mirrored ? 0 : check.indicator.width + check.spacing
            rightPadding: check.mirrored ? check.indicator.width + check.spacing : 0
        }
        indicator: Rectangle {
            implicitWidth: 22; implicitHeight: 22
            x: check.mirrored ? check.width - width - check.rightPadding : check.leftPadding; y: (check.height - height) / 2
            radius: 5
            color: check.checked ? root.accentColor : root.surfaceColor
            border.color: check.visualFocus || check.checked ? root.accentColor : root.mutedTextColor
            border.width: check.visualFocus ? 2 : 1
            opacity: check.enabled ? 1 : 0.45
            Kirigami.Icon {
                anchors.fill: parent
                anchors.margins: 3
                visible: check.checkState !== Qt.Unchecked
                source: check.checkState === Qt.PartiallyChecked ? "list-remove" : "dialog-ok-apply"
                isMask: true
                color: root.accentForegroundColor
                Accessible.ignored: true
            }
        }
    }
    component AppTabButton: TabButton {
        id: tab
        width: (tabs.availableWidth - (tabs.count - 1) * tabs.spacing) / tabs.count
        implicitHeight: Math.max(40, implicitContentHeight + topPadding + bottomPadding)
        leftPadding: 8; rightPadding: 8
        topPadding: 10; bottomPadding: 10
        leftInset: 2; rightInset: 2; topInset: 0; bottomInset: 0
        contentItem: Label {
            text: tab.text
            font.family: tab.font.family
            font.pixelSize: tab.font.pixelSize
            font.weight: tab.checked ? Font.DemiBold : Font.Normal
            color: root.textColor
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            wrapMode: Text.Wrap
            elide: Text.ElideNone
        }
        background: Rectangle {
            radius: root.cornerRadius
            color: tab.checked ? root.surfaceColor : tab.hovered ? root.hoverColor : "transparent"
            border.color: tab.visualFocus ? root.accentColor : tab.checked ? root.borderColor : "transparent"
            border.width: tab.visualFocus ? 2 : 1
        }
    }
    component OptionCheck: AppCheck {
        property string optionKey
        property bool inverted: false
        checked: inverted ? !root.flag(optionKey) : root.flag(optionKey)
        onToggled: rdp.setOption(optionKey, (inverted ? !checked : checked) ? "1" : "0")
    }
    component OptionField: AppField {
        property string optionKey
        text: rdp.config[optionKey] || ""
        onTextEdited: rdp.setOption(optionKey, text)
        selectByMouse: true
    }
    component SharedFolderField: AppTextArea {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        LayoutMirroring.enabled: false
        readOnly: true
        selectByMouse: true
        text: rdp.config.shareFolder || qsTr("No folder selected")
        textFormat: TextEdit.PlainText
        wrapMode: TextEdit.WrapAnywhere
        horizontalAlignment: !rdp.config.shareFolder && root.rightToLeft ? TextEdit.AlignRight : TextEdit.AlignLeft
        color: rdp.config.shareFolder ? root.textColor : Kirigami.Theme.disabledTextColor
        Accessible.name: qsTr("Shared folder:")
    }
    component UsernameRow: RowLayout {
        id: usernameRow
        property string fieldName
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing
        Label {
            objectName: fieldName + "SavedName"
            visible: rdp.usernameSaved
            text: rdp.config.domain ? rdp.config.domain + "\\" + rdp.config.username : rdp.config.username
            Layout.minimumWidth: 0
            Layout.maximumWidth: Math.max(0, usernameRow.width - usernameChange.implicitWidth - usernameRow.spacing * 2)
            elide: Text.ElideMiddle
        }
        OptionField {
            id: usernameInput
            objectName: fieldName
            visible: !rdp.usernameSaved
            Layout.fillWidth: true
            optionKey: "username"
            placeholderText: qsTr("User, DOMAIN\\user, or user@example.com")
            onAccepted: root.requestConnection()
        }
        AppButton {
            id: usernameChange
            objectName: fieldName + "ChangeButton"
            visible: rdp.usernameSaved
            text: qsTr("Change")
            icon.name: "document-edit"
            Accessible.name: qsTr("Change saved user name")
            onClicked: {
                rdp.editUsername()
                Qt.callLater(function() { usernameInput.forceActiveFocus(); usernameInput.selectAll() })
            }
        }
        Item { visible: rdp.usernameSaved; Layout.fillWidth: true }
    }
    component Note: Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        color: root.mutedTextColor
    }
    component FormSpacer: Item {
        implicitHeight: 8
        Layout.fillWidth: true
    }
    component SettingPage: ScrollView {
        id: settingsPage
        Kirigami.WheelHandler {
            target: settingsPage.contentItem
            blockTargetWheel: true
            scrollFlickableTarget: true
            filterMouseEvents: false
        }
        objectName: "settingsScrollView"
        padding: 0
        contentWidth: availableWidth
        contentHeight: contentChildren.length > 0 ? contentChildren[0].implicitHeight + root.pageMargin * 2 : 0
        clip: true
        ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
        ScrollBar.vertical.policy: ScrollBar.AsNeeded
        ScrollBar.vertical.objectName: "settingsVerticalScrollBar"
    }

    Connections {
        target: passwords
        function onChanged() { Qt.callLater(root.startLaunchedConnection) }
        function onMasterPasswordRequested(create) {
            masterDialog.creating = create
            masterDialog.errorMessage = ""
            masterPassword.text = ""
            confirmMaster.text = ""
            masterPassword.showPassword = false
            confirmMaster.showPassword = false
            masterDialog.open()
            masterPassword.forceActiveFocus()
        }
        function onMasterPasswordFinished(success, message) {
            if (success) { masterPassword.text = ""; confirmMaster.text = ""; masterDialog.close() }
            else { masterDialog.errorMessage = message; masterPassword.selectAll(); masterPassword.forceActiveFocus() }
        }
        function onPasswordReady(value, saved) {
            if (saved) {
                rdp.connectToHost(value, false, true)
                return
            }
            root.showCredentialPrompt()
        }
        function onOperationFinished(success) {
            if (!success && root.connectedView && passwords.message.length > 0) walletError.open()
        }
    }
    Connections {
        target: rdp
        function onConfigChanged() {
            if (credentials.visible && credentials.loadedUsername !== rdp.config.username) {
                credentials.loadedUsername = rdp.config.username
                password.text = ""
            }
        }
        function onCertificatePrompt() { rememberCertificate.checked = false; certificateDialog.open() }
        function onProfileResult(success, message) { profileNotice.text = message; profileNotice.color = success ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor }
        function onSessionNotice(message) { root.showClientNotice(message) }
        function onStateChanged() {
            if (rdp.state === "idle" && !root.connectedView) root.launcherBeforeSession = null
            if (rdp.state === "connecting" && !root.connectedView) root.rememberLauncher()
            if (rdp.state === "connecting") root.launcherFocusPending = false
            if (root.disconnectPending && rdp.state === "idle") { root.disconnectPending = false; Qt.quit(); return }
            if (rdp.state === "connected") { certificateDialog.close(); credentials.close(); password.text = "" }
            if (rdp.state === "connected" && !root.connectedView) {
                root.rememberLauncher()
                root.connectedView = true; root.revealToolbar()
                if (rdp.config.screenMode === "2") sessionDisplays.startFullscreen()
                else { root.width = 1280; root.height = 800 }
                primarySession.item.remoteSurface.forceActiveFocus()
                Qt.callLater(root.restoreRemoteFocus)
            }
            if (rdp.state === "error" || rdp.state === "disconnected") {
                root.launcherFocusPending = true
                quickSettings.close()
                infoDialog.close()
                disconnectDialog.close()
                certificateDialog.close()
                if (root.connectedView) {
                    root.restoreLauncher()
                }
                else root.launcherBeforeSession = null
                if (root.disconnectPending) { root.disconnectPending = false; Qt.quit() }
                else if (rdp.state === "error" && rdp.credentialsRejected) {
                    password.text = ""
                    password.showPassword = false
                    credentials.errorMessage = qsTr("The server rejected the sign-in. Check your user name and password.")
                    credentials.open()
                    password.forceActiveFocus()
                }
                else if (rdp.state === "error" && !root.optionsExpanded) compactError.open()
                Qt.callLater(root.restoreRemoteFocus)
            }
        }
    }

    pageStack.initialPage: Kirigami.Page {
        padding: 0
        background: Rectangle { color: root.backgroundColor }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        visible: !root.connectedView
        enabled: !root.busy && !passwords.busy

        Pane {
            id: launcherBanner
            Layout.fillWidth: true
            leftPadding: root.pageMargin
            rightPadding: root.pageMargin
            topPadding: 12
            bottomPadding: 12
            background: Rectangle { color: root.backgroundColor }
            contentItem: Item {
                implicitWidth: headerContent.implicitWidth + (aboutButton.implicitWidth + 8) * 2
                implicitHeight: Math.max(headerContent.implicitHeight, aboutButton.implicitHeight)
                RowLayout {
                    id: headerContent
                    anchors.centerIn: parent
                    anchors.horizontalCenterOffset: -12
                    width: Math.min(implicitWidth, Math.max(0, parent.width - (aboutButton.implicitWidth + 8) * 2))
                    spacing: Kirigami.Units.largeSpacing * 2
                    Kirigami.Icon { source: "fnrdp-remote-desktop"; implicitWidth: 48; implicitHeight: 48 }
                    Kirigami.Heading {
                        objectName: "connectionHeading"
                        Layout.fillWidth: true
                        level: 1
                        text: qsTr("Remote Desktop Connection")
                        font.pixelSize: 26
                        font.weight: Font.Bold
                        color: root.textColor
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                    }
                }
                AppToolButton {
                    id: aboutButton
                    objectName: "aboutButton"
                    anchors.right: parent.right
                    anchors.top: parent.top
                    icon.name: "help-about"
                    background: ButtonSurface { control: aboutButton; implicitWidth: 40 }
                    Accessible.name: qsTr("About FNRDP")
                    ToolTip.text: qsTr("About FNRDP")
                    ToolTip.visible: hovered
                    ToolTip.delay: 1000
                    onClicked: aboutDialog.open()
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true; color: root.borderColor }
        ColumnLayout {
            id: compactForm
            Layout.fillWidth: true
            Layout.leftMargin: root.pageMargin
            Layout.rightMargin: root.pageMargin
            Layout.topMargin: 16
            Layout.bottomMargin: 16
            spacing: 0
            visible: !root.optionsExpanded
            GridLayout {
                id: compactFields
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: Kirigami.Units.largeSpacing
                Label { text: qsTr("Computer:") }
                ComputerBox { id: compactComputer; objectName: "compactComputerField" }
                Label { text: qsTr("User name:") }
                UsernameRow { fieldName: "compactUsernameField" }
            }
        }
        TabBar {
            id: tabs
            objectName: "settingsTabs"
            Layout.fillWidth: true
            Layout.leftMargin: 24
            Layout.rightMargin: 24
            Layout.topMargin: 16
            visible: root.optionsExpanded
            spacing: 4
            background: null
            currentIndex: 0
            onCurrentIndexChanged: if (!root.restoringLayout) layoutSave.restart()
            AppTabButton { text: qsTr("General") }
            AppTabButton { text: qsTr("Display") }
            AppTabButton { text: qsTr("Local Resources") }
            AppTabButton { text: qsTr("Experience") }
            AppTabButton { text: qsTr("Advanced") }
        }
        StackLayout {
            objectName: "settingsPages"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: root.optionsExpanded
            currentIndex: tabs.currentIndex
            SettingPage {
                ColumnLayout {
                    width: root.width - root.pageMargin * 2
                    x: root.pageMargin
                    y: root.pageMargin
                    spacing: Kirigami.Units.largeSpacing * 3
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.largeSpacing
                        Label { text: qsTr("Logon settings"); font.pixelSize: 18; font.weight: Font.DemiBold }
                        GridLayout {
                            columns: 2
                            columnSpacing: Kirigami.Units.largeSpacing
                            rowSpacing: Kirigami.Units.largeSpacing
                            Layout.fillWidth: true
                            Label {
                                text: qsTr("Computer:")
                                Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter
                            }
                            ComputerBox {
                                id: computer
                                objectName: "computerField"
                            }
                            Label {
                                text: qsTr("User name:")
                                Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter
                            }
                            UsernameRow {
                                fieldName: "usernameField"
                            }
                            Label {
                                text: qsTr("Domain:")
                                Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter
                                visible: !rdp.usernameSaved
                            }
                            OptionField {
                                Layout.fillWidth: true
                                optionKey: "domain"
                                placeholderText: qsTr("Optional")
                                visible: !rdp.usernameSaved
                            }
                        }
                    }
                    AppGroup {
                        title: qsTr("Connection settings")
                        Layout.fillWidth: true
                        visible: root.optionsExpanded
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Kirigami.Units.largeSpacing * 2
                            Note { text: qsTr("Save these settings to a connection file, or open an existing .rdp file.") }
                            RowLayout {
                                AppButton { text: qsTr("Save As…"); icon.name: "document-save-as"; onClicked: saveDialog.open() }
                                AppButton { text: qsTr("Open…"); icon.name: "document-open"; onClicked: openDialog.open() }
                                Item { Layout.fillWidth: true }
                            }
                            Note { id: profileNotice; text: ""; visible: text.length > 0 }
                        }
                    }
                }
            }
            SettingPage {
                ColumnLayout {
                    width: root.width - root.pageMargin * 2
                    x: root.pageMargin
                    y: root.pageMargin
                    spacing: Kirigami.Units.largeSpacing * 3
                    AppGroup {
                        title: qsTr("Display configuration")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Kirigami.Units.largeSpacing * 2
                            Note { text: qsTr("Choose the size of your remote desktop. Move the slider to the right for full screen.") }
                            Slider {
                                id: displaySize
                                Layout.fillWidth: true
                                from: 0; to: 5; stepSize: 1; snapMode: Slider.SnapAlways
                                value: rdp.config.screenMode === "2" ? 5 : Math.max(0, sizes.findIndex(s => s[0] === Number(rdp.config.width)))
                                property var sizes: [[800,600], [1024,768], [1280,720], [1600,900], [1920,1080]]
                                onMoved: {
                                    rdp.setOption("screenMode", value === 5 ? "2" : "1")
                                    if (value < 5) { rdp.setOption("width", sizes[value][0]); rdp.setOption("height", sizes[value][1]) }
                                }
                            }
                            RowLayout {
                                Layout.fillWidth: true
                                Label { text: qsTr("Small") }
                                Item { Layout.fillWidth: true }
                                Label { text: rdp.config.screenMode === "2" ? qsTr("Full screen") : rdp.config.width + " × " + rdp.config.height; font.weight: Font.DemiBold }
                                Item { Layout.fillWidth: true }
                                Label { text: qsTr("Full screen") }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.largeSpacing
                                OptionCheck { text: qsTr("Use all my monitors for the remote session"); optionKey: "useMultimon" }
                                OptionCheck { text: qsTr("Resize the remote desktop when the window changes"); optionKey: "dynamicResolution" }
                                OptionCheck {
                                    objectName: "maximizeToFullscreen"
                                    text: qsTr("Use full screen when maximizing")
                                    optionKey: "maximizeToFullscreen"
                                }
                                Note { text: qsTr("When enabled, the connection bar's window controls appear only in full screen.") }
                                OptionCheck { text: qsTr("Hide the connection bar's reveal line when unpinned"); optionKey: "hideConnectionBarHandle" }
                            }
                            Note { text: qsTr("Use the connection bar to switch full screen. When shortcut forwarding is off, Ctrl+Alt+Enter switches full screen and Ctrl+Alt+Home reveals the bar.") }
                        }
                    }
                    AppGroup {
                        title: qsTr("Colors")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            Note { text: qsTr("Choose the color depth for your remote session.") }
                            AppCombo {
                                Layout.fillWidth: true
                                model: [qsTr("High Color (16 bit)"), qsTr("True Color (24 bit)"), qsTr("Highest Quality (32 bit)")]
                                currentIndex: ["16","24","32"].indexOf(rdp.config.colorDepth)
                                onActivated: rdp.setOption("colorDepth", ["16","24","32"][currentIndex])
                            }
                        }
                    }
                }
            }
            SettingPage {
                objectName: "resourcesScrollView"
                ColumnLayout {
                    width: root.width - root.pageMargin * 2
                    x: root.pageMargin
                    y: root.pageMargin
                    spacing: Kirigami.Units.largeSpacing * 3
                    AppGroup {
                        title: qsTr("Remote audio")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            Label { text: qsTr("Remote audio playback:") }
                            AppCombo {
                                objectName: "audioPlaybackMode"
                                Layout.fillWidth: true
                                model: [qsTr("Play on this computer"), qsTr("Play on the remote computer"), qsTr("Do not play")]
                                currentIndex: Number(rdp.config.audio)
                                onActivated: rdp.setOption("audio", currentIndex)
                            }
                        }
                    }
                    AppGroup {
                        title: qsTr("Local devices and resources")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            GridLayout {
                                columns: 2
                                columnSpacing: Kirigami.Units.largeSpacing
                                OptionCheck { text: qsTr("Clipboard"); optionKey: "clipboard" }
                                OptionCheck { objectName: "forwardShortcuts"; text: qsTr("Forward Keyboard Shortcuts"); optionKey: "keyboardMode"; checked: rdp.config.keyboardMode !== "0" }
                                OptionCheck { text: qsTr("Printers"); optionKey: "printers" }
                                OptionCheck { text: qsTr("Smart cards"); optionKey: "smartcards" }
                                OptionCheck { objectName: "microphoneSharing"; text: qsTr("Microphones"); optionKey: "microphone" }
                                OptionCheck {
                                    objectName: "cameraSharing"
                                    text: qsTr("Cameras")
                                    optionKey: "camera"
                                    enabled: false
                                    ToolTip.text: qsTr("Camera passthrough is not ready yet.")
                                    ToolTip.visible: hovered
                                }
                            }
                            RowLayout {
                                Layout.fillWidth: true
                                Layout.topMargin: 6
                                Label { text: qsTr("Shared folder:") }
                                SharedFolderField {}
                                AppToolButton {
                                    id: removeSharedFolder
                                    objectName: "removeSharedFolderButton"
                                    enabled: rdp.config.shareFolder.length > 0
                                    Accessible.name: qsTr("Stop sharing this folder")
                                    contentItem: Kirigami.Icon {
                                        source: "dialog-close"
                                        isMask: true
                                        implicitWidth: 20; implicitHeight: 20
                                        color: removeSharedFolder.enabled ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                                        Accessible.ignored: true
                                    }
                                    onClicked: rdp.setOption("shareFolder", "")
                                    ToolTip.text: qsTr("Stop sharing this folder")
                                    ToolTip.visible: hovered
                                }
                                AppButton { objectName: "browseFolderButton"; icon.name: "folder-open"; text: qsTr("Browse…"); onClicked: { folderDialog.parentWindow = root; folderDialog.open() } }
                            }
                        }
                    }
                }
            }
            SettingPage {
                ColumnLayout {
                    width: root.width - root.pageMargin * 2
                    x: root.pageMargin
                    y: root.pageMargin
                    spacing: Kirigami.Units.largeSpacing * 3
                    AppGroup {
                        title: qsTr("Performance")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Kirigami.Units.largeSpacing
                            Label { text: qsTr("Allow the following:") }
                            OptionCheck { text: qsTr("Desktop background"); optionKey: "disableWallpaper"; inverted: true }
                            OptionCheck { text: qsTr("Font smoothing"); optionKey: "fontSmoothing" }
                            OptionCheck { text: qsTr("Show window contents while dragging"); optionKey: "disableDrag"; inverted: true }
                            OptionCheck { text: qsTr("Menu and window animation"); optionKey: "disableAnimations"; inverted: true }
                            OptionCheck { text: qsTr("Visual styles"); optionKey: "disableThemes"; inverted: true }
                            Kirigami.Separator { Layout.fillWidth: true; color: root.borderColor }
                            OptionCheck { text: qsTr("Persistent bitmap caching"); optionKey: "bitmapCache" }
                            OptionCheck { text: qsTr("Reconnect if the connection is dropped"); optionKey: "reconnect" }
                        }
                    }
                }
            }
            SettingPage {
                ColumnLayout {
                    width: root.width - root.pageMargin * 2
                    x: root.pageMargin
                    y: root.pageMargin
                    spacing: Kirigami.Units.largeSpacing * 3
                    AppGroup {
                        title: qsTr("Server authentication")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Kirigami.Units.largeSpacing * 2
                            Note { text: qsTr("If the identity of the remote computer cannot be verified:") }
                            AppCombo {
                                objectName: "serverAuthenticationCombo"
                                Layout.fillWidth: true
                                model: [qsTr("Warn me and let me decide"), qsTr("Do not connect"), qsTr("Connect anyway")]
                                currentIndex: rdp.config.authentication === "0" ? 2 : rdp.config.authentication === "1" ? 1 : 0
                                onActivated: rdp.setOption("authentication", ["2", "1", "0"][currentIndex])
                            }
                            OptionCheck { text: qsTr("Connect to the administrative session"); optionKey: "admin" }
                        }
                    }
                    AppGroup {
                        title: qsTr("Connect from anywhere")
                        Layout.fillWidth: true
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Kirigami.Units.largeSpacing * 2
                            Note { text: qsTr("Use an RD Gateway server to connect through your organization’s network.") }
                            Label { text: qsTr("RD Gateway server:") }
                            OptionField { Layout.fillWidth: true; optionKey: "gateway"; placeholderText: qsTr("Optional gateway hostname") }
                            Note { text: qsTr("The gateway uses the same credentials as the remote computer.") }
                        }
                    }
                }
            }
        }
        Pane {
            Layout.fillWidth: true
            visible: root.optionsExpanded && rdp.state === "error"
            padding: root.pageMargin
            RowLayout {
                anchors.fill: parent
                Kirigami.Icon { source: rdp.state === "error" ? "dialog-error" : "dialog-information"; implicitWidth: 24; implicitHeight: 24 }
                Label { text: rdp.message; Layout.fillWidth: true; wrapMode: Text.Wrap; color: rdp.state === "error" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true; color: root.borderColor }
        Pane {
            id: launcherFooter
            Layout.fillWidth: true
            leftPadding: 24; rightPadding: 24
            topPadding: 12; bottomPadding: 12
            background: Rectangle { color: root.backgroundColor }
            contentItem: RowLayout {
                AppToolButton {
                    objectName: "optionsButton"
                    text: root.optionsExpanded ? qsTr("Hide Options") : qsTr("Show Options")
                    icon.name: root.optionsExpanded ? "arrow-up" : "arrow-down"
                    onClicked: root.toggleOptions()
                }
                Item { Layout.fillWidth: true }
                AppButton { objectName: "connectButton"; text: qsTr("Connect"); icon.name: "network-connect"; highlighted: true; enabled: rdp.config.computer.trim().length > 0; onClicked: root.requestConnection() }
            }
        }
    }

    Loader {
        id: primarySession
        anchors.fill: parent
        visible: root.connectedView
        sourceComponent: root.sessionViewComponent
        onLoaded: sessionDisplays.setPrimaryView(item)
    }
    }

    property Component sessionViewComponent: Component {
    Item {
        id: sessionView
        objectName: "sessionView"
        property rect viewport
        property bool barVisible: true
        property bool barPaintVisible: true
        property alias remoteSurface: surface
        function barHasFocus() {
            if (toolbar.moving || toolbar.resizing) return true
            for (let item = sessionView.Window.window.activeFocusItem; item; item = item.parent)
                if (item === toolbar) return true
            return false
        }
        function revealBar() { toolbar.reveal(); toolbar.panel.forceActiveFocus() }
        function restoreBar(state) { toolbar.restore(state) }
        function dragBar(point, fraction, length, pin) {
            toolbar.dragFraction = fraction; toolbar.preferredWidth = length; toolbar.pinned = pin
            toolbar.moving = true; toolbar.reveal(); toolbar.moveTo(point)
        }
        function finishBarDrag() { toolbar.moving = false; toolbar.reveal() }
        function saveBar() { toolbar.savePlacement() }
        RemoteSurface {
            LayoutMirroring.enabled: false
            LayoutMirroring.childrenInherit: false
            id: surface
            objectName: "remoteSurface"
            anchors.fill: parent
            backend: rdp
            enabled: !root.connectionProgressVisible
            viewport: sessionView.viewport
            autoResize: !sessionDisplays.fullscreen && root.flag("dynamicResolution")
            focus: root.connectedView
            onActiveFocusChanged: sessionDisplays.scheduleShortcuts()
            Keys.onShortcutOverride: function(event) {
                if (rdp.config.keyboardMode !== "0") event.accepted = true;
            }
        }
        ConnectionBar {
            id: toolbar
            anchors.fill: parent
            visible: sessionView.barVisible
            // Keep the original MouseArea's grab alive across native windows
            // without drawing a second bar on the monitor it has left.
            opacity: sessionView.barPaintVisible ? 1 : 0
            initialState: rdp.connectionBarState
            hideHandle: root.flag("hideConnectionBarHandle")
            keepOpen: sessionMenu.visible || infoDialog.visible || disconnectDialog.visible || quickSettings.visible
            contentMinimumLength: toolbar.sideEdge ? toolbarGrid.implicitHeight : toolbarGrid.implicitWidth
            backgroundColor: root.backgroundColor
            borderColor: root.borderColor
            handleColor: root.accentColor
            onPlacementChanged: function(edge, offset, width, pinned) { sessionDisplays.saveBar(sessionView, edge, offset, width, pinned) }
            contentItem: GridLayout {
                id: toolbarGrid
                columns: toolbar.sideEdge ? 1 : (root.fullScreen || !root.flag("maximizeToFullscreen") ? 7 : 4)
                columnSpacing: Kirigami.Units.smallSpacing
                rowSpacing: Kirigami.Units.smallSpacing
                SessionToolButton { objectName: "connectionBarPinButton"; Layout.fillWidth: toolbar.sideEdge; icon.name: toolbar.pinned ? "window-unpin" : "window-pin"; checkable: true; checked: toolbar.pinned; onClicked: toolbar.pinned = checked; ToolTip.text: toolbar.pinned ? qsTr("Unpin the connection bar") : qsTr("Pin the connection bar"); ToolTip.visible: hovered }
                SessionToolButton {
                    objectName: "connectionQualityButton"
                    Layout.fillWidth: toolbar.sideEdge
                    contentItem: GridLayout {
                        columns: toolbar.sideEdge ? 1 : 2
                        columnSpacing: Kirigami.Units.smallSpacing
                        rowSpacing: 0
                        Item {
                            Layout.alignment: Qt.AlignHCenter
                            implicitWidth: 20
                            implicitHeight: 20
                            Row {
                                anchors.centerIn: parent
                                spacing: 2
                                Repeater {
                                    model: 3
                                    Rectangle {
                                        required property int index
                                        width: 4
                                        height: 4 + index * 6
                                        radius: 1
                                        anchors.bottom: parent ? parent.bottom : undefined
                                        color: index < root.connectionQualityLevel ? root.connectionPingColor
                                            : Qt.rgba(root.textColor.r, root.textColor.g, root.textColor.b, 0.20)
                                    }
                                }
                            }
                        }
                        Label {
                            visible: rdp.networkQuality.latencyMs >= 0
                            Layout.alignment: Qt.AlignHCenter
                            text: !toolbar.sideEdge ? root.connectionPingText : rdp.networkQuality.latencyMs < 0
                                ? "…" : rdp.networkQuality.latencyMs === 0 ? "<1" : String(rdp.networkQuality.latencyMs)
                            color: root.connectionPingColor
                            font.pointSize: toolbar.sideEdge ? Math.max(8, root.font.pointSize - 1) : root.font.pointSize
                        }
                        Label {
                            visible: toolbar.sideEdge && rdp.networkQuality.latencyMs >= 0
                            Layout.alignment: Qt.AlignHCenter
                            text: qsTr("ms")
                            color: root.connectionPingColor
                            font.pointSize: Math.max(8, root.font.pointSize - 2)
                        }
                    }
                    Accessible.name: root.connectionQualityText + ". " + root.connectionLatencyText
                    ToolTip.text: root.connectionQualityText
                    ToolTip.visible: hovered
                    ToolTip.delay: 500
                    onClicked: infoDialog.open()
                }
                Item {
                    implicitWidth: toolbar.sideEdge ? toolbarHost.implicitHeight : toolbarHost.implicitWidth
                    implicitHeight: toolbar.sideEdge ? toolbarHost.implicitWidth : toolbarHost.implicitHeight
                    Layout.fillHeight: toolbar.sideEdge
                    Layout.preferredWidth: implicitWidth
                    Layout.preferredHeight: implicitHeight
                    Layout.minimumWidth: 0
                    Layout.minimumHeight: 0
                    Layout.fillWidth: true
                    Label {
                        id: toolbarHost
                        objectName: "connectionBarHost"
                        anchors.centerIn: parent
                        width: toolbar.sideEdge ? parent.height : parent.width
                        height: toolbar.sideEdge ? parent.width : parent.height
                        rotation: toolbar.edge === "left" ? -90 : toolbar.edge === "right" ? 90 : 0
                        text: rdp.config.computer
                        elide: Text.ElideMiddle
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        font.weight: Font.DemiBold
                    }
                    MouseArea {
                        objectName: "connectionBarDragArea"
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
                        preventStealing: true
                        onPressed: function(mouse) { toolbar.beginMove(mapToItem(toolbar, mouse.x, mouse.y)) }
                        onPositionChanged: function(mouse) { if (pressed && !sessionDisplays.moveBar(sessionView, mapToGlobal(mouse.x, mouse.y), toolbar.dragFraction, toolbar.preferredWidth, toolbar.pinned)) toolbar.moveTo(mapToItem(toolbar, mouse.x, mouse.y)) }
                        onReleased: { if (!sessionDisplays.finishBarMove()) toolbar.endMove() }
                        onCanceled: { if (!sessionDisplays.finishBarMove()) toolbar.endMove() }
                        ToolTip.text: qsTr("Drag to move the connection bar")
                        ToolTip.visible: containsMouse && !pressed
                        ToolTip.delay: 700
                    }
                }
                SessionToolButton {
                    id: sessionActionsButton
                    objectName: "sessionActionsButton"
                    Layout.fillWidth: toolbar.sideEdge
                    icon.name: "view-more-symbolic"
                    onClicked: {
                        if (sessionMenu.visible) sessionMenu.close()
                        else sessionMenu.open()
                    }
                    ToolTip.text: qsTr("Session actions")
                    ToolTip.visible: hovered && !sessionMenu.visible
                }
                SessionToolButton { objectName: "connectionBarMinimizeButton"; visible: root.fullScreen || !root.flag("maximizeToFullscreen"); Layout.fillWidth: toolbar.sideEdge; icon.name: "window-minimize"; onClicked: sessionDisplays.minimize(); ToolTip.text: qsTr("Minimize"); ToolTip.visible: hovered }
                SessionToolButton { objectName: "connectionBarFullscreenButton"; visible: root.fullScreen || !root.flag("maximizeToFullscreen"); Layout.fillWidth: toolbar.sideEdge; icon.name: root.fullScreen ? "view-restore" : "view-fullscreen"; onClicked: root.toggleFullscreen(); ToolTip.text: root.fullScreen ? qsTr("Restore window") : qsTr("Full screen"); ToolTip.visible: hovered }
                SessionToolButton { objectName: "connectionBarDisconnectButton"; visible: root.fullScreen || !root.flag("maximizeToFullscreen"); Layout.fillWidth: toolbar.sideEdge; icon.name: "window-close"; onClicked: root.requestDisconnect(); ToolTip.text: qsTr("Disconnect"); ToolTip.visible: hovered }
            }
        }
        Menu {
            id: sessionMenu
            parent: sessionActionsButton
            x: Qt.application.layoutDirection === Qt.RightToLeft ? parent.width - width : 0
            y: parent.height
            closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent
            MenuItem { text: qsTr("Send Ctrl+Alt+Delete"); icon.name: "input-keyboard"; onTriggered: { rdp.sendCtrlAltDelete(); surface.forceActiveFocus() } }
            MenuSeparator {}
            MenuItem { objectName: "quickSettingsMenuItem"; text: qsTr("Quick settings…"); icon.name: "configure"; onTriggered: quickSettings.open() }
            MenuItem { objectName: "recoverSessionMenuItem"; text: qsTr("Restart session"); icon.name: "view-refresh"; enabled: rdp.state === "connected"; onTriggered: root.recoverSession() }
            MenuItem { objectName: "connectionInformationMenuItem"; text: qsTr("Connection information…"); icon.name: "dialog-information"; onTriggered: infoDialog.open() }
        }
    }
    }

    Shortcut { sequence: "Ctrl+Alt+Return"; context: Qt.ApplicationShortcut; enabled: root.connectedView; onActivated: root.toggleFullscreen() }
    Shortcut { sequence: "Meta+Alt+M"; context: Qt.ApplicationShortcut; enabled: root.connectedView; onActivated: sessionDisplays.releaseMouse() }
    Shortcut { sequence: "F1"; enabled: !root.connectedView && !root.busy && !passwords.busy; onActivated: aboutDialog.open() }
    Shortcut { sequence: "Ctrl+Alt+Home"; context: Qt.ApplicationShortcut; enabled: root.connectedView; onActivated: { root.revealToolbar() } }
    Shortcut { sequence: "Ctrl+Alt+End"; context: Qt.ApplicationShortcut; enabled: root.connectedView; onActivated: rdp.sendCtrlAltDelete() }

    // Window popups can exceed the compact launcher without clipping their contents.
    Item {
        id: dialogAnchor
        parent: root.contentItem
        anchors.centerIn: parent
        width: Screen.width - Kirigami.Units.largeSpacing * 4
        height: Screen.height - Kirigami.Units.gridUnit * 4
    }
    component AppDialog: Kirigami.Dialog {
        parent: dialogAnchor
        popupType: Popup.Window
        anchors.centerIn: parent
        maximumWidth: Math.min(Screen.width - Kirigami.Units.largeSpacing * 4, preferredWidth + leftPadding + rightPadding)
        maximumHeight: Screen.height - Kirigami.Units.gridUnit * 4
        padding: root.pageMargin
        Component.onCompleted: {
            contentItem.LayoutMirroring.enabled = Qt.binding(function() { return root.rightToLeft })
            contentItem.LayoutMirroring.childrenInherit = true
            if (header) {
                header.LayoutMirroring.enabled = Qt.binding(function() { return root.rightToLeft })
                header.LayoutMirroring.childrenInherit = true
            }
            // Native dialog windows use the same compositor decoration as the
            // client. Only embedded dialogs need our rounded border/shadow.
            background.border.width = Qt.binding(function() { return popupType === Popup.Item ? 1 : 0 })
            background.border.color = Qt.binding(function() { return root.borderColor })
            background.color = Qt.binding(function() { return root.surfaceColor })
            background.radius = Qt.binding(function() { return popupType === Popup.Item ? root.cornerRadius : 0 })
            if (footer) {
                footer.LayoutMirroring.enabled = Qt.binding(function() { return root.rightToLeft })
                footer.LayoutMirroring.childrenInherit = true
                footer.leftPadding = root.pageMargin
                footer.rightPadding = root.pageMargin
                footer.topPadding = 16
                footer.bottomPadding = root.pageMargin
            }
            Qt.callLater(function() {
                for (const kind of [Dialog.Ok, Dialog.Cancel, Dialog.Close, Dialog.Yes, Dialog.No]) {
                    const button = standardButton(kind)
                    if (button) {
                        button.icon.name = kind === Dialog.Ok || kind === Dialog.Yes ? "dialog-ok"
                            : kind === Dialog.Close ? "window-close" : "dialog-cancel"
                        button.display = AbstractButton.TextBesideIcon
                    }
                    root.styleDialogButton(button)
                }
                for (const action of customFooterActions) {
                    const button = customFooterButton(action)
                    root.styleDialogButton(button)
                }
            })
        }
    }

    component FittedDialogWindow: Window {
        id: fittedWindow
        required property var dialog
        property bool keepOpenForChildWindow: false
        property int childPopupCount: 0
        property bool closeOnFocusLoss: true
        property bool rejectOnDismiss: false
        property bool dragStarted: false
        property bool hadFocus: false
        transientParent: root
        flags: Qt.Dialog | Qt.FramelessWindowHint
        modality: Qt.NonModal
        title: dialog.title
        color: "transparent"
        readonly property int fittedWidth: Math.ceil(dialog.implicitWidth)
        readonly property int fittedHeight: Math.ceil(dialog.implicitHeight)
        property alias contentAnchor: windowAnchor
        width: fittedWidth
        height: fittedHeight
        minimumWidth: fittedWidth
        maximumWidth: fittedWidth
        minimumHeight: fittedHeight
        maximumHeight: fittedHeight
        function fitContent() {
            if (width !== fittedWidth) width = fittedWidth
            if (height !== fittedHeight) height = fittedHeight
            if (dialog.width !== fittedWidth) dialog.width = fittedWidth
            if (dialog.height !== fittedHeight) dialog.height = fittedHeight
        }
        Connections {
            target: fittedWindow.dialog
            function onWidthChanged() { Qt.callLater(fittedWindow.fitContent) }
            function onHeightChanged() { Qt.callLater(fittedWindow.fitContent) }
        }
        function openForDialog() {
            outsideClose.stop()
            hadFocus = false
            const projection = sessionDisplays.fullscreen
                ? sessionDisplays.views[sessionDisplays.barScreen] : null
            const owner = (dialog === quickSettings || dialog === infoDialog) && projection
                ? projection.window : root
            transientParent = owner
            screen = owner.screen
            fitContent()
            show()
            requestActivate()
        }
        function hideForDialog() { outsideClose.stop(); hide() }
        function dismissDialog() { if (rejectOnDismiss) dialog.reject(); else dialog.close() }
        onWidthChanged: Qt.callLater(fitContent)
        onHeightChanged: Qt.callLater(fitContent)
        onFittedWidthChanged: Qt.callLater(fitContent)
        onFittedHeightChanged: Qt.callLater(fitContent)
        function recheckOutsideFocus() {
            if (closeOnFocusLoss && hadFocus && dialog.opened && !active
                    && !keepOpenForChildWindow && childPopupCount === 0 && visibility !== Window.Minimized)
                outsideClose.restart()
        }
        onActiveChanged: {
            if (active) { hadFocus = true; outsideClose.stop() }
            else recheckOutsideFocus()
        }
        Timer {
            id: outsideClose
            interval: 50
            onTriggered: if (fittedWindow.closeOnFocusLoss && !fittedWindow.active && fittedWindow.dialog.opened
                && !fittedWindow.keepOpenForChildWindow && fittedWindow.childPopupCount === 0
                && fittedWindow.visibility !== Window.Minimized)
                fittedWindow.dismissDialog()
        }
        onClosing: function(event) { event.accepted = false; dismissDialog() }
        Item {
            id: windowAnchor
            anchors.centerIn: parent
            width: fittedWindow.dialog.maximumWidth + Kirigami.Units.largeSpacing * 2
            height: fittedWindow.dialog.maximumHeight + Kirigami.Units.largeSpacing * 2
        }
    }
    component FittedDialogHeader: Item {
        id: caption
        required property var dialog
        required property var dialogWindow
        property string titleBarName
        property string closeButtonName
        property bool applicationIcon: false
        property bool pinVisible: false
        property bool pinned: false
        property string pinButtonName
        signal pinToggled(bool pinned)
        implicitWidth: Math.ceil(titleMetrics.advanceWidth) + closeButton.width
            + (applicationIcon ? 24 + Kirigami.Units.smallSpacing * 2 : 0)
            + (pinVisible ? pinButton.width : 0)
        implicitHeight: Math.max(32, Math.ceil(captionTitle.implicitHeight) + Kirigami.Units.smallSpacing * 2)
        TextMetrics { id: titleMetrics; font: caption.dialog.font; text: caption.dialog.title }
        Item {
            objectName: caption.titleBarName
            property alias mouseX: titleHover.mouseX
            property alias mouseY: titleHover.mouseY
            property alias containsMouse: titleHover.containsMouse
            anchors.left: pinButton.visible ? pinButton.right : parent.left
            anchors.right: closeButton.left
            height: parent.height
            DragHandler {
                target: null
                acceptedButtons: Qt.LeftButton
                onActiveChanged: if (active) {
                    caption.dialogWindow.startSystemMove()
                    caption.dialogWindow.dragStarted = true
                }
            }
            MouseArea {
                id: titleHover
                anchors.fill: parent
                acceptedButtons: Qt.NoButton
                hoverEnabled: true
                cursorShape: Qt.OpenHandCursor
            }
            RowLayout {
                anchors.centerIn: parent
                width: Math.min(implicitWidth, parent.width - Kirigami.Units.smallSpacing * 2)
                spacing: Kirigami.Units.smallSpacing * 2
                Kirigami.Icon {
                    objectName: caption.titleBarName + "Icon"
                    visible: caption.applicationIcon
                    source: "fnrdp-remote-desktop"
                    Layout.preferredWidth: 24
                    Layout.preferredHeight: 24
                }
                Label {
                    id: captionTitle
                    Layout.fillWidth: true
                    font: caption.dialog.font
                    text: caption.dialog.title
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }
            }
        }
        SessionToolButton {
            id: pinButton
            objectName: caption.pinButtonName
            visible: caption.pinVisible
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            width: implicitWidth
            height: implicitHeight
            icon.name: caption.pinned ? "window-unpin" : "window-pin"
            checkable: true
            checked: caption.pinned
            onClicked: caption.pinToggled(checked)
            Accessible.name: caption.pinned ? qsTr("Unpin connection information") : qsTr("Pin connection information")
            ToolTip.text: Accessible.name
            ToolTip.visible: hovered
        }
        SessionToolButton {
            id: closeButton
            objectName: caption.closeButtonName
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            width: implicitWidth
            height: implicitHeight
            icon.name: "window-close"
            Accessible.name: qsTr("Close")
            onClicked: caption.dialogWindow.dismissDialog()
        }
    }
    component ErrorDialogWindow: FittedDialogWindow {
        id: errorWindow
        onActiveChanged: if (active && dialog.opened) Qt.callLater(dialog.focusOk)
        Shortcut {
            sequences: ["Return", "Enter", "Escape"]
            context: Qt.ApplicationShortcut
            enabled: errorWindow.active && errorWindow.dialog.opened
            autoRepeat: false
            onActivated: errorWindow.dialog.accept()
        }
    }
    component AppErrorDialog: AppDialog {
        id: errorDialog
        required property var dialogWindow
        property string message: ""
        property string okButtonName
        property string titleBarName
        property string closeButtonName
        parent: dialogWindow.contentAnchor
        popupType: Popup.Item
        anchors.centerIn: parent
        preferredWidth: -1
        maximumWidth: Screen.desktopAvailableWidth - 32
        maximumHeight: Screen.desktopAvailableHeight - 64
        width: dialogWindow.width
        height: dialogWindow.height
        padding: 12
        bottomPadding: 0
        spacing: 0
        title: "FNRDP"
        header: FittedDialogHeader {
            dialog: errorDialog
            dialogWindow: errorDialog.dialogWindow
            applicationIcon: true
            titleBarName: errorDialog.titleBarName
            closeButtonName: errorDialog.closeButtonName
        }
        modal: false
        focus: true
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        standardButtons: Dialog.Ok
        function focusOk() {
            if (opened && dialogWindow.active)
                standardButton(Dialog.Ok).forceActiveFocus(Qt.TabFocusReason)
        }
        onAboutToShow: {
            footer.leftPadding = padding
            footer.rightPadding = padding
            footer.topPadding = 8
            footer.bottomPadding = padding
            standardButton(Dialog.Ok).objectName = okButtonName
            dialogWindow.openForDialog()
        }
        onOpened: Qt.callLater(focusOk)
        onClosed: { dialogWindow.hideForDialog(); Qt.callLater(root.restoreRemoteFocus) }
        RowLayout {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Icon { source: "dialog-warning"; implicitWidth: 40; implicitHeight: 40; Layout.alignment: Qt.AlignTop }
            Label { Layout.fillWidth: true; text: errorDialog.message; textFormat: Text.PlainText; wrapMode: Text.WrapAnywhere }
        }
    }
    FittedDialogWindow {
        id: quickWindow
        objectName: "quickSettingsWindow"
        dialog: quickSettings
        keepOpenForChildWindow: folderDialog.visible
    }
    MouseArea {
        objectName: "quickSettingsOutsideArea"
        parent: root.contentItem
        anchors.fill: parent
        z: 1000
        visible: quickSettings.opened && !folderDialog.visible && quickWindow.childPopupCount === 0
        acceptedButtons: Qt.AllButtons
        onPressed: quickSettings.close()
    }
    Connections {
        target: folderDialog
        function onVisibleChanged() {
            if (!folderDialog.visible && quickSettings.opened)
                Qt.callLater(function() { quickWindow.requestActivate() })
        }
    }
    AppDialog {
        id: quickSettings
        property bool applying: false
        onClosed: {
            if (!applying) rdp.discardPendingSessionSettings()
            applying = false
            quickWindow.hideForDialog()
            Qt.callLater(root.restoreRemoteFocus)
        }
        objectName: "quickSettingsDialog"
        parent: quickWindow.contentAnchor
        popupType: Popup.Item
        title: qsTr("Quick settings")
        padding: 12
        bottomPadding: rdp.reconnectRequired ? 0 : padding
        spacing: 0
        modal: false
        // Outside clicks are handled by the session surfaces and focus timer.
        // Changing this policy while a child popup opens disrupts its mouse grab.
        closePolicy: Popup.CloseOnEscape
        preferredWidth: -1
        maximumWidth: Screen.desktopAvailableWidth - 32
        maximumHeight: Screen.desktopAvailableHeight - 64
        width: quickWindow.width
        height: quickWindow.height
        header: FittedDialogHeader {
            dialog: quickSettings
            dialogWindow: quickWindow
            titleBarName: "quickSettingsTitleBar"
            closeButtonName: "quickSettingsCloseButton"
        }
        footer: DialogButtonBox {
            visible: rdp.reconnectRequired
            alignment: Qt.AlignHCenter
            AppButton {
                text: qsTr("Apply")
                icon.name: "view-refresh"
                enabled: root.connectedView && !root.busy
                DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
                onClicked: root.reconnectWithSettings()
            }
        }
        onAboutToShow: {
            resolutionWidth.text = String(rdp.remoteWidth)
            resolutionHeight.text = String(rdp.remoteHeight)
            footer.leftPadding = padding
            footer.rightPadding = padding
            footer.topPadding = 8
            footer.bottomPadding = padding
            quickWindow.openForDialog()
        }
        ColumnLayout {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            TabBar {
                id: quickTabs
                objectName: "quickSettingsTabs"
                Layout.fillWidth: true
                implicitWidth: Math.max(quickDisplayTab.implicitWidth, quickResourcesTab.implicitWidth, quickExperienceTab.implicitWidth) * 3 + spacing * 2
                spacing: Kirigami.Units.smallSpacing
                background: Item {}
                enabled: rdp.state === "connected"
                AppTabButton { id: quickDisplayTab; objectName: "quickDisplayTab"; text: qsTr("Display"); width: (quickTabs.availableWidth - quickTabs.spacing * 2) / 3 }
                AppTabButton { id: quickResourcesTab; objectName: "quickResourcesTab"; text: qsTr("Resources"); width: (quickTabs.availableWidth - quickTabs.spacing * 2) / 3 }
                AppTabButton { id: quickExperienceTab; objectName: "quickExperienceTab"; text: qsTr("Experience"); width: (quickTabs.availableWidth - quickTabs.spacing * 2) / 3 }
            }
            Item {
                id: quickPages
                objectName: "quickSettingsPages"
                readonly property int currentIndex: quickTabs.currentIndex
                enabled: rdp.state === "connected"
                Layout.fillWidth: true
                implicitWidth: Math.max(quickDisplayContent.implicitWidth, quickResourcesContent.implicitWidth, quickExperienceContent.implicitWidth)
                implicitHeight: currentIndex === 0 ? quickDisplayContent.implicitHeight
                    : currentIndex === 1 ? quickResourcesContent.implicitHeight
                    : quickExperienceContent.implicitHeight
                Layout.preferredHeight: implicitHeight
                Layout.minimumHeight: 0
                Layout.maximumHeight: implicitHeight
                SettingPage {
                    id: quickDisplayPage
                    anchors.fill: parent
                    visible: quickPages.currentIndex === 0
                    contentHeight: quickDisplayContent.implicitHeight
                    ColumnLayout {
                        id: quickDisplayContent
                        width: quickDisplayPage.availableWidth
                        spacing: Kirigami.Units.largeSpacing
                        Repeater {
                            objectName: "quickResolutionSummary"
                            model: sessionDisplays.remoteResolutions
                            delegate: Note {
                                required property var modelData
                                text: modelData.name.length
                                    ? qsTr("%1: %2 × %3").arg(modelData.name).arg(modelData.width).arg(modelData.height)
                                    : qsTr("Remote desktop: %1 × %2").arg(modelData.width).arg(modelData.height)
                            }
                        }
                        OptionCheck {
                            id: quickMultiMonitor
                            objectName: "quickMultiMonitor"
                            visible: rdp.sessionCapabilities.displayControl === true && rdp.sessionCapabilities.maxMonitors > 1 && sessionDisplays.hostMonitorCount > 1
                            text: qsTr("Use all my monitors for the remote session")
                            optionKey: "useMultimon"
                        }
                        Note {
                            visible: quickMultiMonitor.visible && !sessionDisplays.fullscreen
                            text: qsTr("Your monitor arrangement is applied in full screen.")
                        }
                        Note {
                            visible: !rdp.sessionCapabilities.displayControl
                            text: qsTr("This server does not support live display changes.")
                        }
                        OptionCheck {
                            id: quickAutoResize
                            objectName: "quickAutoResize"
                            visible: rdp.sessionCapabilities.displayControl === true && !sessionDisplays.fullscreen
                            text: qsTr("Change remote resolution when the window is resized")
                            optionKey: "dynamicResolution"
                        }
                        Note {
                            visible: quickAutoResize.visible && !root.flag("dynamicResolution")
                            text: qsTr("The remote resolution stays fixed; the desktop scales to fit the window.")
                        }
                        RowLayout {
                            visible: quickAutoResize.visible && !root.flag("dynamicResolution")
                            Layout.fillWidth: true
                            AppField {
                                id: resolutionWidth
                                objectName: "quickResolutionWidth"
                                Layout.fillWidth: true
                                Accessible.name: qsTr("Remote width in pixels")
                                validator: IntValidator { bottom: 200; top: 8192 }
                                inputMethodHints: Qt.ImhDigitsOnly
                            }
                            Label { text: "×" }
                            AppField {
                                id: resolutionHeight
                                objectName: "quickResolutionHeight"
                                Layout.fillWidth: true
                                Accessible.name: qsTr("Remote height in pixels")
                                validator: IntValidator { bottom: 200; top: 8192 }
                                inputMethodHints: Qt.ImhDigitsOnly
                            }
                            AppButton {
                                objectName: "quickApplyResolution"
                                text: qsTr("Apply")
                                icon.name: "dialog-ok-apply"
                                enabled: resolutionWidth.acceptableInput && resolutionHeight.acceptableInput
                                onClicked: rdp.setRemoteResolution(Number(resolutionWidth.text), Number(resolutionHeight.text))
                            }
                        }
                        OptionCheck { text: qsTr("Reconnect if the connection is dropped"); optionKey: "reconnect" }
                        OptionCheck {
                            objectName: "quickMaximizeToFullscreen"
                            text: qsTr("Use full screen when maximizing")
                            optionKey: "maximizeToFullscreen"
                        }
                        OptionCheck { text: qsTr("Hide the connection bar's reveal line"); optionKey: "hideConnectionBarHandle" }
                        AppCheck {
                            text: qsTr("Ask before disconnecting")
                            checked: rdp.confirmDisconnect
                            onToggled: rdp.setDisconnectConfirmation(checked)
                        }
                    }
                }
                SettingPage {
                    id: quickResourcesPage
                    objectName: "quickResourcesScrollView"
                    anchors.fill: parent
                    visible: quickPages.currentIndex === 1
                    contentHeight: quickResourcesContent.implicitHeight
                    ColumnLayout {
                        id: quickResourcesContent
                        width: quickResourcesPage.availableWidth
                        spacing: Kirigami.Units.largeSpacing
                        RowLayout {
                            OptionCheck {
                                objectName: "quickClipboard"
                                visible: rdp.sessionCapabilities.clipboard === true
                                text: qsTr("Clipboard")
                                optionKey: "clipboard"
                            }
                            OptionCheck { objectName: "quickForwardShortcuts"; text: qsTr("Forward Keyboard Shortcuts"); optionKey: "keyboardMode"; checked: rdp.config.keyboardMode !== "0" }
                        }
                        RowLayout {
                            AppButton { objectName: "quickReleaseMouseButton"; text: qsTr("Release mouse"); icon.name: "input-mouse"; onClicked: sessionDisplays.releaseMouse() }
                        }
                        Note { text: qsTr("Win+Alt+M always releases the mouse from the remote desktop.") }
                        Note { visible: !rdp.sessionCapabilities.clipboard; text: qsTr("Clipboard sharing is unavailable on this server.") }
                        Kirigami.Separator { Layout.fillWidth: true; color: root.borderColor }
                        Note { text: qsTr("Device and audio changes apply when you restart the session.") }
                        GridLayout {
                            columns: 2
                            columnSpacing: Kirigami.Units.largeSpacing
                            OptionCheck { objectName: "quickPrinters"; text: qsTr("Printers"); optionKey: "printers" }
                            OptionCheck { text: qsTr("Smart cards"); optionKey: "smartcards" }
                            OptionCheck { objectName: "quickMicrophoneSharing"; text: qsTr("Microphones"); optionKey: "microphone" }
                            OptionCheck {
                                objectName: "quickCameraSharing"
                                text: qsTr("Cameras")
                                optionKey: "camera"
                                enabled: false
                                ToolTip.text: qsTr("Camera passthrough is not ready yet.")
                                ToolTip.visible: hovered
                            }
                        }
                        Label { text: qsTr("Remote audio playback:") }
                        AppButton {
                            id: quickAudioMode
                            objectName: "quickAudioPlaybackMode"
                            Layout.fillWidth: true
                            readonly property var model: [qsTr("Play on this computer"), qsTr("Play on the remote computer"), qsTr("Do not play")]
                            readonly property int count: model.length
                            readonly property real popupRowHeight: 40
                            property alias popup: playbackMenu
                            contentItem: RowLayout {
                                spacing: 12
                                Label { Layout.fillWidth: true; text: quickAudioMode.model[Number(rdp.config.audio)]; color: root.textColor; elide: Text.ElideRight }
                                Kirigami.Icon { source: "arrow-down"; isMask: true; color: root.textColor; implicitWidth: 16; implicitHeight: 16 }
                            }
                            onClicked: if (playbackMenu.visible) playbackMenu.close(); else playbackMenu.open()
                            Basic.Menu {
                                id: playbackMenu
                                objectName: "quickAudioPlaybackModePopup"
                                y: quickAudioMode.height + 4
                                width: quickAudioMode.width
                                padding: 6
                                popupType: Popup.Window
                                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent
                                onAboutToShow: { quickWindow.childPopupCount += 1; currentIndex = Number(rdp.config.audio) }
                                onClosed: { quickWindow.childPopupCount = Math.max(0, quickWindow.childPopupCount - 1); quickWindow.requestActivate() }
                                background: Rectangle { color: root.surfaceColor; radius: root.cornerRadius; border.color: root.borderColor }
                                component PlaybackItem: MenuItem {
                                    required property int audioMode
                                    text: quickAudioMode.model[audioMode]
                                    implicitHeight: quickAudioMode.popupRowHeight
                                    contentItem: Label { text: parent.text; color: root.textColor; verticalAlignment: Text.AlignVCenter }
                                    background: Rectangle { radius: root.cornerRadius; color: parent.highlighted || parent.hovered ? root.hoverColor : "transparent" }
                                    onTriggered: rdp.setOption("audio", audioMode)
                                }
                                PlaybackItem { audioMode: 0 }
                                PlaybackItem { audioMode: 1 }
                                PlaybackItem { audioMode: 2 }
                            }
                        }
                        Label {
                            Layout.topMargin: 6
                            text: qsTr("Shared folder:")
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            SharedFolderField {}
                            AppToolButton {
                                id: quickRemoveSharedFolder
                                objectName: "quickRemoveSharedFolderButton"
                                enabled: rdp.config.shareFolder.length > 0
                                Accessible.name: qsTr("Stop sharing this folder")
                                contentItem: Kirigami.Icon {
                                    source: "dialog-close"
                                    isMask: true
                                    implicitWidth: 20; implicitHeight: 20
                                    color: quickRemoveSharedFolder.enabled ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                                    Accessible.ignored: true
                                }
                                onClicked: rdp.setOption("shareFolder", "")
                                ToolTip.text: qsTr("Stop sharing this folder")
                                ToolTip.visible: hovered
                            }
                            AppButton { objectName: "quickBrowseFolderButton"; icon.name: "folder-open"; text: qsTr("Browse…"); onClicked: { folderDialog.parentWindow = quickWindow; folderDialog.open() } }
                        }
                    }
                }
                SettingPage {
                    id: quickExperiencePage
                    anchors.fill: parent
                    visible: quickPages.currentIndex === 2
                    contentHeight: quickExperienceContent.implicitHeight
                    ColumnLayout {
                        id: quickExperienceContent
                        width: quickExperiencePage.availableWidth
                        spacing: Kirigami.Units.largeSpacing
                        Note { text: qsTr("Appearance changes apply when you restart the session.") }
                        OptionCheck { objectName: "quickWallpaper"; text: qsTr("Desktop background"); optionKey: "disableWallpaper"; inverted: true }
                        OptionCheck { text: qsTr("Font smoothing"); optionKey: "fontSmoothing" }
                        OptionCheck { text: qsTr("Show window contents while dragging"); optionKey: "disableDrag"; inverted: true }
                        OptionCheck { text: qsTr("Menu and window animation"); optionKey: "disableAnimations"; inverted: true }
                        OptionCheck { text: qsTr("Visual styles"); optionKey: "disableThemes"; inverted: true }
                        OptionCheck { text: qsTr("Persistent bitmap caching"); optionKey: "bitmapCache" }
                        RowLayout {
                            Layout.fillWidth: true
                            Label { text: qsTr("Color depth:") }
                            AppCombo {
                                Layout.fillWidth: true
                                model: [qsTr("16 bit"), qsTr("24 bit"), qsTr("32 bit")]
                                currentIndex: ["16", "24", "32"].indexOf(rdp.config.colorDepth)
                                onActivated: rdp.setOption("colorDepth", ["16", "24", "32"][currentIndex])
                            }
                        }
                    }
                }
            }
            Note {
                objectName: "quickReconnectNotice"
                visible: rdp.reconnectRequired
                text: qsTr("Some changes need a session restart. Your remote programs will keep running.")
            }
        }
    }
    component AppBusyIndicator: Basic.BusyIndicator {
        id: indicator
        implicitWidth: 32
        implicitHeight: 32
        padding: 0
        property double rotationStartedMs: 0
        property double lastRotationMs: 0
        contentItem: Item {
            id: loadingIcon
            objectName: indicator.objectName + "Icon"
            visible: indicator.running
            Canvas {
                id: loadingArc
                readonly property color stroke: root.surfaceColor.hslLightness < 0.5 ? "white" : "black"
                onStrokeChanged: requestPaint()
                anchors.fill: parent
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()
                onPaint: {
                    const context = getContext("2d")
                    context.reset()
                    context.clearRect(0, 0, width, height)
                    context.beginPath()
                    context.arc(width / 2, height / 2,
                                Math.max(0, Math.min(width, height) / 2 - 3),
                                0, Math.PI * 1.45)
                    context.lineWidth = 3
                    context.lineCap = "round"
                    context.strokeStyle = stroke
                    context.stroke()
                }
            }
        }
        Timer {
            // Limit this decoration independently of the remote desktop's
            // refresh rate. Missed updates advance by time, without a burst.
            interval: 17
            repeat: true
            running: indicator.running && indicator.visible
                && indicator.Window.visibility !== Window.Hidden
                && indicator.Window.visibility !== Window.Minimized
                && Kirigami.Units.longDuration > 1
            onRunningChanged: if (running) {
                indicator.rotationStartedMs = Date.now()
                indicator.lastRotationMs = indicator.rotationStartedMs
                loadingIcon.rotation = 0
            }
            onTriggered: {
                const now = Date.now()
                if (now < indicator.lastRotationMs) {
                    indicator.rotationStartedMs = now
                    indicator.lastRotationMs = now
                    return
                }
                if (now - indicator.lastRotationMs < 1000 / 60) return
                indicator.lastRotationMs = now
                loadingIcon.rotation = ((now - indicator.rotationStartedMs) % 900) * (360 / 900)
            }
        }
    }
    Shortcut {
        sequence: "Escape"
        context: Qt.WindowShortcut
        enabled: root.busy && root.connectionProgressVisible && !root.outsideSessionDialogVisible
        autoRepeat: false
        onActivated: rdp.disconnectFromHost()
    }
    AppDialog {
        id: progress
        objectName: "connectionProgressDialog"
        // Keep startup/recovery attached to the session scene. A native popup
        // can outlive its visible binding during a fullscreen/output handover.
        parent: root.contentItem
        popupType: Popup.Item
        anchors.centerIn: parent
        preferredWidth: Math.min(Kirigami.Units.gridUnit * 24, root.width - 32)
        maximumWidth: root.width - 32
        header: null
        footer: null
        // Keep local session controls usable during recovery. Remote input is
        // disabled separately until a desktop image is available.
        modal: false
        dim: true
        Overlay.modeless: root.connectionProgressDimmer
        closePolicy: Popup.NoAutoClose
        function syncOpen() {
            if (root.connectionProgressVisible) open()
            else close()
        }
        Connections {
            target: root
            function onConnectionProgressVisibleChanged() { progress.syncOpen() }
        }
        Component.onCompleted: syncOpen()
        showCloseButton: false
        padding: 16
        ColumnLayout {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            RowLayout {
                spacing: Kirigami.Units.largeSpacing
                AppBusyIndicator {
                    objectName: "connectionLoadingGear"
                    Layout.preferredWidth: 32
                    Layout.preferredHeight: 32
                    running: root.busy || passwords.busy
                }
                Label { text: root.busy ? rdp.message : qsTr("Waiting for the remote desktop…"); Layout.fillWidth: true; wrapMode: Text.Wrap }
            }
            AppButton { objectName: "connectionCancelButton"; text: qsTr("Cancel"); icon.name: "dialog-cancel"; visible: root.busy; Layout.alignment: Qt.AlignRight; onClicked: rdp.disconnectFromHost() }
        }
    }
    FittedDialogWindow {
        id: credentialWindow
        objectName: "credentialsWindow"
        dialog: credentials
        rejectOnDismiss: true
    }
    MouseArea {
        objectName: "credentialsOutsideArea"
        parent: root.contentItem
        anchors.fill: parent
        z: 1000
        visible: credentials.opened
        acceptedButtons: Qt.AllButtons
        onPressed: credentials.reject()
    }
    AppDialog {
        id: credentials
        onClosed: {
            password.text = ""
            password.showPassword = false
            credentialWindow.hideForDialog()
            Qt.callLater(root.restoreRemoteFocus)
        }
        objectName: "credentialsDialog"
        parent: credentialWindow.contentAnchor
        popupType: Popup.Item
        property string loadedUsername: ""
        property string errorMessage: ""
        anchors.centerIn: parent
        maximumWidth: Screen.desktopAvailableWidth - 32
        maximumHeight: Screen.desktopAvailableHeight - 64
        padding: 12
        spacing: 0
        width: credentialWindow.width
        height: credentialWindow.height
        header: FittedDialogHeader {
            dialog: credentials
            dialogWindow: credentialWindow
            titleBarName: "credentialsTitleBar"
            closeButtonName: "credentialsCloseButton"
        }
        footer: null
        preferredWidth: -1
        title: rdp.config.computer
        modal: false
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        onAccepted: {
            rdp.connectToHost(password.text, savePasswordCheck.checked)
            password.text = ""
            password.showPassword = false
        }
        onRejected: { password.text = ""; password.showPassword = false }
        onAboutToShow: {
            savePasswordCheck.checked = false
            credentialWindow.openForDialog()
        }
        ColumnLayout {
            id: credentialForm
            objectName: "credentialForm"
            width: parent.width
            height: implicitHeight
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading {
                objectName: "credentialsConnectingHeading"
                level: 4
                text: qsTr("Connecting to %1 …").arg(rdp.config.computer)
                Layout.fillWidth: true
                wrapMode: Text.Wrap
            }
            GridLayout {
                id: credentialFields
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                columns: 2
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: Kirigami.Units.smallSpacing * 2
                Label {
                    text: qsTr("User name:")
                    Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                }
                OptionField {
                    id: credentialUser
                    objectName: "credentialUsernameField"
                    Accessible.name: qsTr("User name")
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    optionKey: "username"
                    placeholderText: qsTr("User, DOMAIN\\user, or user@example.com")
                    onAccepted: password.forceActiveFocus()
                }
                Label {
                    text: qsTr("Password:")
                    Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                }
                AppPassword {
                    id: password
                    objectName: "passwordField"
                    Accessible.name: qsTr("Password")
                    Layout.fillWidth: true
                    placeholderText: ""
                    Layout.minimumWidth: 0
                    passwordMaskDelay: 0
                    onAccepted: credentials.accept()
                }
            }
            AppCheck {
                id: savePasswordCheck
                objectName: "savePasswordCheck"
                text: qsTr("Save Password")
                checked: false
            }
            AppMessage {
                objectName: "credentialErrorMessage"
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                text: credentials.errorMessage
                visible: text.length > 0
            }
            AppMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Information
                text: passwords.message
                visible: text.length > 0 && credentials.errorMessage.length === 0
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                spacing: 8
                AppButton { objectName: "credentialOkButton"; text: qsTr("OK"); icon.name: "dialog-ok-apply"; onClicked: credentials.accept() }
                AppButton { objectName: "credentialCancelButton"; text: qsTr("Cancel"); icon.name: "dialog-cancel"; onClicked: credentials.reject() }
            }
        }
    }
    AppDialog {
        id: masterDialog
        objectName: "masterPasswordDialog"
        property bool creating: false
        property string errorMessage: ""
        preferredWidth: Kirigami.Units.gridUnit * 30
        title: creating ? qsTr("Create a master password") : qsTr("Unlock remembered passwords")
        modal: true
        closePolicy: Popup.NoAutoClose
        showCloseButton: !passwords.deriving
        onRejected: { masterPassword.text = ""; confirmMaster.text = ""; passwords.cancelMasterPassword() }
        function submit() {
            if (creating && masterPassword.text.length < 12) {
                errorMessage = qsTr("Use at least 12 characters for your master password.")
                return
            }
            if (creating && masterPassword.text !== confirmMaster.text) {
                errorMessage = qsTr("The master passwords do not match.")
                return
            }
            errorMessage = ""
            passwords.submitMasterPassword(masterPassword.text)
            masterPassword.text = ""
            confirmMaster.text = ""
        }
        customFooterActions: [
            Kirigami.Action {
                text: masterDialog.creating ? qsTr("Create") : qsTr("Unlock")
                icon.name: "document-encrypt"
                enabled: !passwords.deriving && masterPassword.text.length > 0
                onTriggered: masterDialog.submit()
            },
            Kirigami.Action {
                text: qsTr("Cancel")
                icon.name: "dialog-cancel"
                enabled: !passwords.deriving
                onTriggered: masterDialog.reject()
            }
        ]
        ColumnLayout {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing * 2
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: masterDialog.creating
                    ? qsTr("A system wallet is unavailable. Create a master password to encrypt your remembered passwords. You will need it when you open FNRDP.")
                    : qsTr("Enter your master password to unlock remembered passwords. You can cancel and enter connection passwords manually.")
            }
            Kirigami.FormLayout {
                implicitWidth: masterDialog.preferredWidth
                Layout.fillWidth: true
                wideMode: true
                enabled: !passwords.deriving
                AppPassword {
                    id: masterPassword
                    objectName: "masterPasswordField"
                    Kirigami.FormData.label: qsTr("Master password:")
                    Layout.fillWidth: true
                    passwordMaskDelay: 0
                    placeholderText: ""
                    onAccepted: { if (masterDialog.creating) confirmMaster.forceActiveFocus(); else masterDialog.submit() }
                }
                AppPassword {
                    id: confirmMaster
                    Kirigami.FormData.label: qsTr("Confirm password:")
                    Layout.fillWidth: true
                    visible: masterDialog.creating
                    passwordMaskDelay: 0
                    placeholderText: ""
                    onAccepted: masterDialog.submit()
                }
            }
            AppMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                visible: masterDialog.errorMessage.length > 0
                text: masterDialog.errorMessage
            }
            RowLayout {
                visible: passwords.deriving
                AppBusyIndicator { objectName: "vaultLoadingGear"; running: passwords.deriving }
                Label { text: qsTr("Unlocking remembered passwords…") }
            }
        }
    }
    ErrorDialogWindow {
        id: connectionErrorWindow
        objectName: "connectionErrorWindow"
        dialog: compactError
    }
    MouseArea {
        objectName: "connectionErrorOutsideArea"
        parent: root.contentItem
        anchors.fill: parent
        z: 1000
        visible: compactError.opened
        acceptedButtons: Qt.AllButtons
        onPressed: compactError.close()
    }
    AppErrorDialog {
        id: compactError
        objectName: "connectionErrorDialog"
        dialogWindow: connectionErrorWindow
        okButtonName: "connectionErrorOkButton"
        titleBarName: "connectionErrorTitleBar"
        closeButtonName: "connectionErrorCloseButton"
        message: rdp.message
    }
    ErrorDialogWindow {
        id: walletErrorWindow
        objectName: "vaultErrorWindow"
        dialog: walletError
    }
    AppErrorDialog {
        id: walletError
        objectName: "vaultErrorDialog"
        dialogWindow: walletErrorWindow
        okButtonName: "vaultErrorOkButton"
        titleBarName: "vaultErrorTitleBar"
        closeButtonName: "vaultErrorCloseButton"
        preferredWidth: Kirigami.Units.gridUnit * 25
        message: passwords.message
    }
    FittedDialogWindow {
        id: certificateWindow
        objectName: "certificateWindow"
        dialog: certificateDialog
        rejectOnDismiss: true
        closeOnFocusLoss: false
        Shortcut {
            sequences: ["Return", "Enter"]
            context: Qt.WindowShortcut
            enabled: certificateDialog.opened
            autoRepeat: false
            onActivated: certificateDialog.accept()
        }
        Shortcut {
            sequence: "Escape"
            context: Qt.WindowShortcut
            enabled: certificateDialog.opened
            autoRepeat: false
            onActivated: certificateDialog.reject()
        }
    }
    Pane {
        id: certificateDialog
        objectName: "certificateDialog"
        parent: certificateWindow.contentAnchor
        anchors.centerIn: parent
        property bool opened: false
        readonly property int maximumWidth: Screen.desktopAvailableWidth - 32
        readonly property int maximumHeight: Screen.desktopAvailableHeight - 64
        property string title: rdp.certificate.changed ? qsTr("The remote computer’s identity has changed") : qsTr("Verify the remote computer")
        function open() { opened = true; certificateWindow.openForDialog(); forceActiveFocus() }
        function close() { opened = false; certificateWindow.hideForDialog(); Qt.callLater(root.restoreRemoteFocus) }
        function accept() { rdp.answerCertificate(rememberCertificate.checked ? 1 : 2); close() }
        function reject() { rdp.answerCertificate(0); close() }
        implicitWidth: Math.min(maximumWidth, certificateContents.implicitWidth + leftPadding + rightPadding)
        implicitHeight: Math.min(maximumHeight, certificateContents.implicitHeight + topPadding + bottomPadding)
        width: certificateWindow.width
        height: certificateWindow.height
        padding: 12
        background: Rectangle { color: root.surfaceColor; radius: root.cornerRadius; border.width: 1; border.color: root.borderColor }
        contentItem: ColumnLayout {
            id: certificateContents
            spacing: 0
            FittedDialogHeader {
                Layout.fillWidth: true
                dialog: certificateDialog
                dialogWindow: certificateWindow
                titleBarName: "certificateTitleBar"
                closeButtonName: "certificateCloseButton"
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing
                RowLayout {
                    Kirigami.Icon { source: "dialog-warning"; implicitWidth: 40; implicitHeight: 40 }
                    Label { Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 28; wrapMode: Text.Wrap; text: rdp.certificate.changed ? qsTr("The certificate differs from the one you previously trusted. Verify the fingerprint before connecting.") : qsTr("The identity of this remote computer could not be verified. Connect only if you recognize this computer.") }
                }
                Label { text: qsTr("Computer: %1").arg(rdp.certificate.host || ""); Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                Label { text: qsTr("Subject: %1").arg(rdp.certificate.subject || ""); Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                Label { text: qsTr("Issuer: %1").arg(rdp.certificate.issuer || ""); Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                Label { text: qsTr("Fingerprint:") }
                AppTextArea { objectName: "certificateFingerprint"; text: rdp.certificate.fingerprint || ""; readOnly: true; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true; font.family: "monospace"; selectByMouse: true }
                Label { visible: rdp.certificate.changed === true; text: qsTr("Previously trusted: %1").arg(rdp.certificate.oldFingerprint || ""); Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                AppCheck { id: rememberCertificate; objectName: "rememberCertificateCheck"; text: qsTr("Remember this certificate for this computer") }
                RowLayout {
                    Layout.alignment: Qt.AlignRight
                    AppButton { objectName: "certificateConnectButton"; text: qsTr("Connect"); icon.name: "network-connect"; onClicked: certificateDialog.accept() }
                    AppButton { objectName: "certificateCancelButton"; text: qsTr("Cancel"); icon.name: "dialog-cancel"; onClicked: certificateDialog.reject() }
                }
            }
        }
    }
    Window {
        id: disconnectWindow
        flags: Qt.Tool | Qt.FramelessWindowHint
        transientParent: root
        title: disconnectDialog.title
        color: "transparent"
        readonly property real fittedWidth: Math.min(root.width - 24, disconnectDialog.preferredWidth + disconnectDialog.leftPadding + disconnectDialog.rightPadding)
        readonly property real fittedHeight: disconnectContent.implicitHeight + disconnectDialog.topPadding + disconnectDialog.bottomPadding + disconnectDialog.header.implicitHeight + disconnectDialog.footer.implicitHeight
        width: fittedWidth
        height: fittedHeight
        minimumWidth: fittedWidth
        maximumWidth: fittedWidth
        minimumHeight: fittedHeight
        maximumHeight: fittedHeight
        property bool hadFocus: false
        property bool dragStarted: false
        onActiveChanged: {
            if (active) { hadFocus = true; outsideCancel.stop() }
            else if (hadFocus && disconnectDialog.opened && visibility !== Window.Minimized)
                outsideCancel.restart()
        }
        Timer {
            id: outsideCancel
            interval: 50
            onTriggered: if (!disconnectWindow.active && disconnectDialog.opened && disconnectWindow.visibility !== Window.Minimized) disconnectDialog.reject()
        }
        onVisibilityChanged: {
            if (visibility === Window.Minimized && disconnectDialog.opened) {
                sessionDisplays.minimize()
                disconnectDialog.reject()
            }
        }
        onClosing: function(event) {
            event.accepted = false
            disconnectDialog.reject()
        }
        Item {
            id: disconnectWindowAnchor
            anchors.centerIn: parent
            width: disconnectDialog.maximumWidth + Kirigami.Units.largeSpacing * 2
            height: disconnectDialog.maximumHeight + Kirigami.Units.largeSpacing * 2
        }
    }
    MouseArea {
        objectName: "disconnectOutsideArea"
        parent: root.contentItem
        anchors.fill: parent
        z: 1000
        visible: disconnectDialog.opened
        hoverEnabled: true
        acceptedButtons: Qt.AllButtons
        onPressed: disconnectDialog.reject()
    }
    AppDialog {
        id: disconnectDialog
        objectName: "disconnectDialog"
        parent: disconnectWindowAnchor
        popupType: Popup.Item
        property bool confirmed: false
        width: disconnectWindow.fittedWidth
        height: disconnectWindow.fittedHeight
        anchors.centerIn: parent
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: Math.min(root.width - 24, preferredWidth + leftPadding + rightPadding)
        maximumHeight: root.height - Kirigami.Units.gridUnit * 4
        padding: 16
        bottomPadding: 0
        spacing: 0
        title: qsTr("Disconnect remote desktop?")
        modal: false
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        standardButtons: Dialog.Yes | Dialog.No
        header: Item {
            implicitHeight: 32
            MouseArea {
                objectName: "disconnectTitleBar"
                anchors.left: parent.left
                anchors.right: disconnectClose.left
                height: parent.height
                acceptedButtons: Qt.LeftButton
                hoverEnabled: true
                onPressed: disconnectWindow.dragStarted = disconnectWindow.startSystemMove()
                Label { anchors.centerIn: parent; text: disconnectDialog.title }
            }
            AppToolButton {
                id: disconnectClose
                objectName: "disconnectCloseButton"
                anchors.right: parent.right
                width: 32
                height: 32
                icon.name: "window-close"
                flat: true
                Accessible.name: qsTr("Close")
                onClicked: disconnectDialog.reject()
            }
        }
        onAboutToShow: {
            confirmed = false
            outsideCancel.stop()
            disconnectWindow.hadFocus = false
            dontAskDisconnect.checked = false
            standardButton(Dialog.Yes).objectName = "disconnectYesButton"
            standardButton(Dialog.No).objectName = "disconnectNoButton"
            footer.leftPadding = padding
            footer.rightPadding = padding
            footer.topPadding = 12
            footer.bottomPadding = padding
            disconnectWindow.show()
            disconnectWindow.requestActivate()
        }
        onClosed: {
            outsideCancel.stop()
            disconnectWindow.hide()
            if (!confirmed) {
                root.closeRequested = false
                root.disconnectPending = false
            }
            Qt.callLater(root.restoreRemoteFocus)
        }
        onAccepted: {
            confirmed = true
            if (dontAskDisconnect.checked) rdp.setDisconnectConfirmation(false)
            root.finishDisconnect()
        }
        onRejected: { root.closeRequested = false; root.disconnectPending = false }
        ColumnLayout {
            id: disconnectContent
            spacing: 12
            Label { Layout.fillWidth: true; wrapMode: Text.Wrap; text: qsTr("Your programs will continue running on the remote computer. You can reconnect later.") }
            AppCheck { id: dontAskDisconnect; objectName: "dontAskDisconnectCheck"; text: qsTr("Don't ask me again") }
        }
    }
    FittedDialogWindow {
        id: infoWindow
        objectName: "connectionInformationWindow"
        dialog: infoDialog
        closeOnFocusLoss: !infoDialog.pinned
    }
    MouseArea {
        objectName: "connectionInformationOutsideArea"
        parent: root.contentItem
        anchors.fill: parent
        z: 1000
        visible: infoDialog.opened && !infoDialog.pinned
        acceptedButtons: Qt.AllButtons
        onPressed: infoDialog.close()
    }
    AppDialog {
        id: infoDialog
        objectName: "connectionInformationDialog"
        property bool pinned: false
        property string transportText: "TCP"
        property var traffic: null
        function updateTransport() {
            const value = qtBridge.io({ op: "transport-info" }).value
            if (typeof value === "string") transportText = value
            traffic = qtBridge.io({ op: "traffic-info" }).value
        }
        Timer { interval: 1000; running: infoDialog.opened; repeat: true; onTriggered: infoDialog.updateTransport() }
        parent: infoWindow.contentAnchor
        popupType: Popup.Item
        anchors.centerIn: parent
        preferredWidth: -1
        maximumWidth: Screen.desktopAvailableWidth - 32
        maximumHeight: Screen.desktopAvailableHeight - 64
        width: infoWindow.width
        height: infoWindow.height
        padding: 12
        spacing: 0
        title: qsTr("Connection information")
        modal: false
        closePolicy: pinned ? Popup.CloseOnEscape : Popup.CloseOnEscape | Popup.CloseOnPressOutside
        onClosed: { infoWindow.hideForDialog(); Qt.callLater(root.restoreRemoteFocus) }
        onAboutToShow: {
            updateTransport()
            infoWindow.openForDialog()
        }
        header: FittedDialogHeader {
            dialog: infoDialog
            dialogWindow: infoWindow
            titleBarName: "connectionInformationTitleBar"
            closeButtonName: "connectionInformationCloseButton"
            pinVisible: true
            pinned: infoDialog.pinned
            pinButtonName: "connectionInformationPinButton"
            onPinToggled: function(pinned) { infoDialog.pinned = pinned }
        }
        ColumnLayout {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            Label { text: qsTr("Computer: %1").arg(rdp.config.computer); Layout.fillWidth: true; wrapMode: Text.Wrap }
            RowLayout {
                spacing: Kirigami.Units.smallSpacing
                Label { text: qsTr("Ping:") }
                Label { text: root.connectionPingText; color: root.connectionPingColor }
            }
            Label { objectName: "downloadRateLabel"; text: infoDialog.traffic ? qsTr("Download: %1 KB/s").arg(Number(infoDialog.traffic.downloadKBps).toFixed(2)) : qsTr("Download: Measuring…"); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { objectName: "uploadRateLabel"; text: infoDialog.traffic ? qsTr("Upload: %1 KB/s").arg(Number(infoDialog.traffic.uploadKBps).toFixed(2)) : qsTr("Upload: Measuring…"); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { text: qsTr("User: %1").arg(rdp.config.username); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { objectName: "authenticationMethodLabel"; text: qsTr("Authentication: %1").arg(root.authenticationMethod); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { visible: sessionDisplays.monitorCount <= 1; text: qsTr("Desktop: %1 × %2").arg(rdp.remoteWidth).arg(rdp.remoteHeight); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Repeater {
                model: sessionDisplays.monitorCount > 1 ? sessionDisplays.remoteResolutions : []
                Label { required property int index; required property var modelData; text: qsTr("Display %1 resolution: %2 × %3").arg(index+1).arg(modelData.width).arg(modelData.height); Layout.fillWidth:true; wrapMode:Text.Wrap }
            }
            Label { text: qsTr("Display: Qt 6 / Wayland"); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { text: qsTr("Protocol: System FreeRDP 3"); Layout.fillWidth: true; wrapMode: Text.Wrap }
            Label { objectName: "transportMethodLabel"; text: qsTr("Transport: %1").arg(infoDialog.transportText); Layout.fillWidth: true; wrapMode: Text.Wrap }
            ColumnLayout {
                objectName: "fnrdpGraphicsDetails"
                visible: !!root.graphicsStatus.reported
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                Label { objectName: "graphicsCodecLabel"; visible: !!root.graphicsStatus.reported; text: qsTr("Graphics: %1").arg(root.graphicsStatus.codec || ""); textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { objectName: "graphicsEncoderLabel"; text: root.graphicsStatus.reported ? qsTr("Encoder: %1 (%2)").arg(root.graphicsStatus.encoder || "").arg(root.graphicsStatus.hardwareEncoding ? "hardware" : "software") : qsTr("Host graphics capabilities were not reported"); textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Repeater {
                    model: root.graphicsStatus.monitors || []
                    Label { required property int index; required property var modelData; text: qsTr("Display %1: %2 Hz (maximum %3 Hz)").arg(index+1).arg(Number(modelData.refreshRate).toFixed(2)).arg(Number(modelData.maxRefreshRate || modelData.refreshRate).toFixed(2)); Layout.fillWidth:true; wrapMode:Text.Wrap }
                }
                Label { visible: !!root.graphicsStatus.reported; text: qsTr("Color conversion: %1").arg(root.graphicsStatus.gpuConversion ? "GPU (shared encoder surfaces)" : "CPU"); Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { visible: !!root.graphicsStatus.decoder; text: qsTr("Decoder: %1").arg(root.graphicsStatus.decoder || ""); Layout.fillWidth: true; wrapMode: Text.Wrap }
                Repeater {
                    model: root.graphicsStatus.deliveredOutputs || []
                    Label { required property int index; required property var modelData; text: qsTr("Display %1 delivered: %2 fps").arg(index+1).arg(Number(modelData.presentedFps || 0).toFixed(1)); Layout.fillWidth:true; wrapMode:Text.Wrap }
                }
                Label { visible: !!root.graphicsStatus.decoderFallback; text: root.graphicsStatus.decoderFallback || ""; textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { visible: !!root.graphicsStatus.decodeMs; text: qsTr("Decoding time: %1 ms").arg(Number(root.graphicsStatus.decodeMs || 0).toFixed(1)); Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { visible: !!root.graphicsStatus.reported; text: qsTr("Graphics processing time: %1 ms").arg(Number(root.graphicsStatus.encodeMs || 0).toFixed(1)); Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { objectName: "graphicsFallbackLabel"; visible: !!root.graphicsStatus.fallbackReason; text: root.graphicsStatus.fallbackReason || ""; textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Label { visible: !!root.graphicsStatus.graphicsLimited; text: qsTr("Graphics processing may reduce responsiveness"); color: root.connectionPingColor; Layout.fillWidth: true; wrapMode: Text.Wrap }
            }
            Label { visible: !rdp.networkQuality.measuredByRdp && rdp.config.gateway.length > 0; text: qsTr("Ping measured to the gateway"); Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
    }
    AppDialog {
        id: aboutDialog
        objectName: "aboutDialog"
        anchors.centerIn: parent
        preferredWidth: Kirigami.Units.gridUnit * 18
        title: qsTr("About FNRDP")
        modal: true
        standardButtons: Dialog.Close
        onAboutToHide: licenseDialog.close()
        onOpened: {
            standardButton(Dialog.Close).DialogButtonBox.buttonBox.alignment = Qt.AlignHCenter
            const popupWindow = contentItem.Window.window
            if (popupWindow) {
                popupWindow.flags = (popupWindow.flags | Qt.CustomizeWindowHint) & ~Qt.WindowMaximizeButtonHint
                popupWindow.minimumWidth = popupWindow.maximumWidth = popupWindow.width
                popupWindow.minimumHeight = popupWindow.maximumHeight = popupWindow.height
            }
        }
        ColumnLayout {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Icon { source: "fnrdp-remote-desktop"; implicitWidth: 48; implicitHeight: 48; Layout.alignment: Qt.AlignHCenter }
            Kirigami.Heading { text: "FNRDP"; level: 1; Layout.alignment: Qt.AlignHCenter }
            Label { text: qsTr("Version %1").arg(applicationVersion); Layout.alignment: Qt.AlignHCenter }
            Label { text: qsTr("Copyright © 2026 FluffNet LLC"); Layout.alignment: Qt.AlignHCenter }
            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                spacing: Kirigami.Units.largeSpacing
                AppButton { objectName: "licenseButton"; text: qsTr("MIT License"); icon.name: "text-x-generic"; onClicked: licenseDialog.open() }
                AppButton { objectName: "githubButton"; text: qsTr("GitHub"); icon.name: "globe"; onClicked: Qt.openUrlExternally("https://github.com/FluffNet/FNRDP") }
            }
        }
    }
    AppDialog {
        id: licenseDialog
        objectName: "licenseDialog"
        anchors.centerIn: parent
        preferredWidth: Kirigami.Units.gridUnit * 32
        title: qsTr("MIT License")
        modal: true
        standardButtons: Dialog.Close
        onOpened: {
            const popupWindow = contentItem.Window.window
            if (popupWindow) {
                popupWindow.flags = (popupWindow.flags | Qt.CustomizeWindowHint) & ~Qt.WindowMaximizeButtonHint
                popupWindow.minimumWidth = popupWindow.maximumWidth = popupWindow.width
                popupWindow.minimumHeight = popupWindow.maximumHeight = popupWindow.height
            }
        }
        ScrollView {
            id: licenseScroll
            Kirigami.WheelHandler {
                target: licenseScroll.contentItem
                blockTargetWheel: true
                scrollFlickableTarget: true
                filterMouseEvents: false
            }
            width: parent.width
            implicitWidth: licenseDialog.preferredWidth
            implicitHeight: Math.min(Kirigami.Units.gridUnit * 20, Screen.height * 0.5)
            contentWidth: availableWidth
            ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
            AppTextArea { text: applicationLicense; readOnly: true; selectByMouse: true; wrapMode: Text.Wrap; textFormat: TextEdit.PlainText }
        }
    }
    FileDialog { id: openDialog; title: qsTr("Open connection settings"); nameFilters: [qsTr("Remote Desktop files (*.rdp)")]; onAccepted: rdp.openProfile(selectedFile) }
    FileDialog { id: saveDialog; title: qsTr("Save connection settings"); nameFilters: [qsTr("Remote Desktop files (*.rdp)")]; fileMode: FileDialog.SaveFile; defaultSuffix: "rdp"; onAccepted: rdp.saveProfile(selectedFile) }
    FolderDialog { id: folderDialog; objectName: "sharedFolderDialog"; parentWindow: root; title: qsTr("Choose a folder to share"); onAccepted: rdp.setSharedFolder(selectedFolder) }
}
