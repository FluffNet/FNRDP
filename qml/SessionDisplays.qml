// Monitor windows, visibility and connection-bar movement belong to the QML UI.
import QtQuick
import QtQuick.Window
import QtQuick.Controls

Item {
    id: manager
    visible: false
    required property var primaryWindow
    property var primaryView
    property var views: []
    property bool fullscreen: false
    readonly property int monitorCount: views.length
    // Use the remote pixel crops, not local logical sizes or the combined
    // framebuffer. They differ on mixed-DPI and portrait monitor layouts.
    readonly property var remoteResolutions: fullscreen && views.length > 1
        ? views.map(view => ({ name: view.name, width: view.item.viewport.width, height: view.item.viewport.height }))
        : [{ name: "", width: rdp.remoteWidth, height: rdp.remoteHeight }]
    readonly property int hostMonitorCount: displayPlatform.hostMonitorCount
    property bool updating: false
    property bool suspended: false
    property bool minimizePending: false
    property bool primaryOnly: false
    property string singleScreenName: ""
    property bool moving: false
    property int barScreen: 0
    property bool useMultimon: rdp.config.useMultimon === "1"
    property string lastWarning: ""
    property string projectionKey: ""
    property var shortcutStatus: ({ available: false, active: false })
    property var mouseCapture: ({active:false,requested:false,supported:false})
    readonly property bool networkSessionFocused: primaryWindow.connectedView && rdp.state === "connected"
        && !suspended && ((primaryWindow.active && primaryWindow.visibility !== Window.Minimized)
            || views.some(view => view.window.active && view.window.visibility !== Window.Minimized))
    onNetworkSessionFocusedChanged: qtBridge.io({op:"network-focus",enabled:networkSessionFocused})
    Component.onCompleted: qtBridge.io({op:"network-focus",enabled:networkSessionFocused})
    function releaseMouse() {
        if (primaryView) primaryView.remoteSurface.releaseInput();
        for (const view of views) view.item.remoteSurface.releaseInput();
        const reply=qtBridge.io({op:"mouse-capture",release:true,focused:false});
        mouseCapture=reply.value || {};
    }
    function captureMouse() { qtBridge.io({op:"mouse-capture",requested:true,focused:false}); }
    function updateMouse() {
        let focused=primaryView && primaryView.remoteSurface.activeFocus && primaryWindow.active;
        for (const view of views) focused=focused || (view.window.active && view.item.remoteSurface.activeFocus);
        const reply=qtBridge.io({op:"mouse-capture",focused:!!focused && primaryWindow.connectedView});
        if (!reply.error) {
            mouseCapture=reply.value;
            if (mouseCapture.active && (mouseCapture.x || mouseCapture.y)) rdp.mouse(0x20800,mouseCapture.x,mouseCapture.y);
        }
    }
    Timer { interval: manager.mouseCapture.requested ? 8 : 16; running: manager.primaryWindow.connectedView; repeat:true; onTriggered:manager.updateMouse() }
    function updateShortcuts() {
        let focused = primaryView && primaryView.remoteSurface.activeFocus && primaryWindow.active;
        for (const view of views)
            focused = focused || (view.window.active && view.item.remoteSurface.activeFocus);
        const enabled = primaryWindow.connectedView && rdp.config.keyboardMode !== "0" && focused;
        const reply = qtBridge.io({ op: "shortcut-forwarding", enabled: enabled });
        if (!reply.error)
            shortcutStatus = reply.value;
    }
    function scheduleShortcuts() { Qt.callLater(updateShortcuts); }
    Timer {
        interval: 200
        repeat: true
        running: manager.primaryWindow.connectedView && rdp.config.keyboardMode !== "0"
        onTriggered: manager.updateShortcuts()
    }
    Connections {
        target: rdp
        function onConfigChanged() { manager.scheduleShortcuts(); }
        function onStateChanged() { manager.scheduleShortcuts(); if (rdp.state !== "connected") manager.releaseMouse(); }
    }
    Component.onDestruction: {
        qtBridge.io({op:"network-focus",enabled:false});
        qtBridge.io({op:"shortcut-forwarding",enabled:false});
    }
    signal layoutWarning(string message)
    onUseMultimonChanged: if (fullscreen) {
        if (!useMultimon) singleScreenName = primaryWindow.screen.name;
        primaryOnly = false;
        rebuild();
    }
    function setPrimaryView(view) {
        primaryView = view;
        displayPlatform.watchWindow(primaryWindow);
    }
    function clearSecondary() {
        for (const view of views)
            if (view.window !== primaryWindow) {
                view.window.hide();
                view.window.destroy();
            }
        views = [];
        barScreen = 0;
        moving = false;
    }
    function endSession() {
        updating = true;
        clearSecondary();
        fullscreen = false;
        projectionKey = "";
        lastWarning = "";
        primaryOnly = false;
        singleScreenName = "";
        suspended = false;
        minimizePending = false;
        rdp.setMultiMonitorActive(false);
        if (primaryView) {
            // Fullscreen projection assigns explicit dimensions. Restore the
            // window binding so normal-window geometry drives live resizing.
            primaryView.width = Qt.binding(function() { return manager.primaryWindow.width; });
            primaryView.height = Qt.binding(function() { return manager.primaryWindow.height; });
            primaryView.viewport = Qt.rect(0, 0, 0, 0);
            primaryView.barVisible = true;
            primaryView.barPaintVisible = true;
            primaryView.restoreBar(rdp.connectionBarState);
        }
        updating = false;
    }
    function updateVisibility() {
        if (updating || !primaryWindow.connectedView)
            return;
        if (suspended || primaryWindow.visibility === Window.Minimized) {
            for (const view of views)
                if (view.window !== primaryWindow)
                    view.window.hide();
            return;
        }
        if (primaryWindow.visibility === Window.FullScreen) {
            if (!fullscreen) {
                primaryOnly = false;
                singleScreenName = primaryWindow.screen.name;
                rebuild();
            } else
                for (const view of views)
                    if (view.window !== primaryWindow)
                        view.window.showFullScreen();
        } else if (fullscreen) {
            const wasMulti = views.length > 1;
            endSession();
            if (wasMulti || rdp.config.dynamicResolution === "1")
                rdp.resizeDesktop(primaryWindow.width, primaryWindow.height, displayPlatform.pixelRatio(primaryWindow));
        }
    }
    function rebuild(forcePrimary) {
        if (!primaryView || updating)
            return;
        updating = true;
        const changed = fullscreen;
        const minimized = suspended || primaryWindow.visibility === Window.Minimized;
        const layout = displayPlatform.plan(useMultimon, !!forcePrimary || primaryOnly, {
            connected: rdp.state === "connected", width: rdp.remoteWidth,
            height: rdp.remoteHeight, displayControl: !!rdp.sessionCapabilities.displayControl
        }, singleScreenName || primaryWindow.screen.name);
        if (layout.warning && layout.warning !== lastWarning)
            layoutWarning(layout.warning);
        lastWarning = layout.warning || "";
        if (layout.error) {
            layoutWarning(layout.error);
            updating = false;
            return;
        }
        const key = JSON.stringify({ host: displayPlatform.screens, monitors: layout.monitors, bounds: layout.bounds,
            wholeDesktop: !!layout.wholeDesktop });
        if (fullscreen && views.length > 0 && projectionKey === key) {
            updating = false;
            return;
        }
        clearSecondary();
        if (layout.monitors.length === 1) singleScreenName = layout.monitors[0].name;
        projectionKey = key;
        fullscreen = true;
        const next = [];
        // Keep the existing window on its current output. The RDP primary
        // monitor can use a satellite; moving an already-fullscreen Wayland
        // window between outputs can leave its native surface on the old one.
        const currentScreen = primaryWindow.screen.name;
        const mainScreen = layout.monitors.some(m => m.name === currentScreen)
            ? currentScreen : layout.monitors[0].name;
        for (let i = 0; i < layout.monitors.length; ++i) {
            const m = layout.monitors[i];
            let window = primaryWindow, view = primaryView;
            if (m.name !== mainScreen) {
                window = satelliteComponent.createObject(manager);
                view = primaryWindow.sessionViewComponent.createObject(window.contentItem, {
                    width: Qt.binding(function () {
                        return window.width;
                    }),
                    height: Qt.binding(function () {
                        return window.height;
                    })
                });
                if (!view) {
                    window.destroy();
                    updating = false;
                    endSession();
                    primaryWindow.showNormal();
                    layoutWarning(qsTr("Could not create a monitor view. Using one display."));
                    return;
                }
                displayPlatform.satellite(window, primaryWindow);
            }
            if (!displayPlatform.place(window, m.name)) {
                if (window !== primaryWindow)
                    window.destroy();
                continue;
            }
            // A single view fits the actual framebuffer, including while a
            // resize request is pending or a shared desktop ignores it.
            // Keep the monitor request below independent from this image crop.
            view.viewport = layout.wholeDesktop || layout.monitors.length === 1 ? Qt.rect(0, 0, 0, 0)
                : Qt.rect(m.x - layout.bounds.x, m.y - layout.bounds.y, m.width, m.height);
            view.barVisible = window === primaryWindow;
            view.barPaintVisible = window === primaryWindow;
            next.push({
                window: window,
                item: view,
                name: m.name
            });
            if (!minimized)
                window.showFullScreen();
        }
        views = next;
        barScreen = Math.max(0, next.findIndex(view => view.window === primaryWindow));
        if (changed)
            rdp.saveConnectionBarState("top", 0.5, rdp.connectionBarState.width, true);
        primaryView.restoreBar(rdp.connectionBarState);
        rdp.setMonitorScreens(layout.monitors);
        updating = false;
    }
    function startFullscreen() {
        suspended = false;
        singleScreenName = primaryWindow.screen.name;
        const layout = displayPlatform.plan(useMultimon, primaryOnly, {}, singleScreenName);
        if (layout.monitors.length === 1)
            displayPlatform.place(primaryWindow, layout.monitors[0].name);
        primaryWindow.showFullScreen();
        visibilityTimer.restart();
    }
    function minimize() {
        if (updating)
            return;
        if (!fullscreen) {
            primaryWindow.showMinimized();
            return;
        }
        if (suspended)
            return;
        minimizePending = true;
        suspended = true;
        hideSecondary();
        // Let the button release and satellite focus changes finish first.
        Qt.callLater(function() {
            if (manager.suspended)
                primaryWindow.showMinimized();
            minimizeSettle.restart();
        });
    }
    function hideSecondary() {
        for (const view of views)
            if (view.window !== primaryWindow)
                view.window.hide();
    }
    function restoreFullscreen() {
        if (updating || !fullscreen || !primaryWindow.connectedView)
            return;
        updating = true;
        suspended = false;
        minimizePending = false;
        primaryWindow.showFullScreen();
        for (const view of views)
            if (view.window !== primaryWindow)
                view.window.showFullScreen();
        updating = false;
        visibilityTimer.restart();
    }
    function revealBar() {
        const view = views[barScreen];
        if (view)
            view.item.revealBar();
        else if (primaryView)
            primaryView.revealBar();
    }
    function saveBar(view, edge, offset, length, pinned) {
        if (moving)
            return;
        if (view !== primaryView) {
            edge = rdp.connectionBarState.edge;
            offset = rdp.connectionBarState.offset;
        }
        rdp.saveConnectionBarState(edge, offset, length, pinned);
    }
    function moveBar(source, global, fraction, length, pinned) {
        if (!fullscreen || views.length < 2)
            return false;
        moving = true;
        let target = barScreen;
        for (let i = 0; i < views.length; ++i) {
            const g = displayPlatform.screenGeometry(views[i].name);
            if (global.x >= g.x && global.x < g.x + g.width && global.y >= g.y && global.y < g.y + g.height) {
                target = i;
                break;
            }
        }
        for (let i = 0; i < views.length; ++i) {
            views[i].item.barVisible = i === target || views[i].item === source;
            views[i].item.barPaintVisible = i === target;
            if (i !== target && views[i].item !== source)
                views[i].item.finishBarDrag();
        }
        const g = displayPlatform.screenGeometry(views[target].name);
        if (g.width <= 0) {
            moving = false;
            return false;
        }
        barScreen = target;
        views[target].item.dragBar(Qt.point(global.x - g.x, global.y - g.y), fraction, length, pinned);
        return true;
    }
    function finishBarMove() {
        if (!moving)
            return false;
        for (let i = 0; i < views.length; ++i) {
            views[i].item.finishBarDrag();
            views[i].item.barVisible = i === barScreen;
            views[i].item.barPaintVisible = i === barScreen;
        }
        moving = false;
        views[barScreen].item.saveBar();
        return true;
    }
    Timer {
        id: minimizeSettle
        interval: 75
        repeat: true
        property int inactiveTicks: 0
        onRunningChanged: if (running) inactiveTicks = 0
        onTriggered: {
            if (!manager.suspended || !manager.fullscreen || !manager.primaryWindow.connectedView) {
                manager.minimizePending = false;
                stop();
            } else if (!manager.primaryWindow.active) {
                // Hiding an active satellite can enqueue another activation of
                // its parent. Wait for focus to settle before accepting restore.
                if (++inactiveTicks >= 3) {
                    manager.minimizePending = false;
                    stop();
                }
            } else {
                inactiveTicks = 0;
                // A late Wayland fullscreen configure can overwrite the first
                // request. Keep the group minimized until KWin acknowledges it.
                manager.hideSecondary();
                manager.primaryWindow.showMinimized();
            }
        }
    }
    Timer {
        id: visibilityTimer
        interval: 100
        onTriggered: manager.updateVisibility()
    }
    Timer {
        id: screenTimer
        interval: 350
        onTriggered: if (manager.fullscreen)
            manager.rebuild()
    }
    Connections {
        target: displayPlatform
        function onScreensChanged() {
            screenTimer.restart();
        }
    }
    Connections {
        target: rdp
        function onDesktopSizeChanged() { screenTimer.restart(); }
        function onSessionSettingsChanged() { screenTimer.restart(); }
        function onMonitorLayoutFailed(reason) {
            if (manager.fullscreen && !manager.primaryOnly) {
                manager.primaryOnly = true;
                manager.rebuild(true);
                manager.layoutWarning(reason);
            }
        }
    }
    Connections {
        target: primaryWindow
        function onVisibilityChanged() {
            if (manager.updating || !manager.fullscreen || !primaryWindow.connectedView)
                return;
            if (primaryWindow.visibility === Window.Minimized) {
                if (!manager.suspended)
                    manager.minimizePending = true;
                manager.suspended = true;
                manager.hideSecondary();
                minimizeSettle.restart();
            } else if (manager.suspended && !manager.minimizePending && primaryWindow.active
                    && primaryWindow.visibility === Window.FullScreen) {
                manager.restoreFullscreen();
            }
            visibilityTimer.restart();
        }
        function onActiveChanged() {
            manager.scheduleShortcuts();
            if (primaryWindow.active && manager.suspended && !manager.minimizePending
                    && manager.fullscreen) {
                manager.restoreFullscreen();
            }
        }
    }
    Component {
        id: satelliteComponent
        Window {
            id: satellite
            visible: false
            flags: Qt.Tool | Qt.FramelessWindowHint
            title: manager.primaryWindow.title
            readonly property bool waitingTintVisible: waitingPopup.visible
            MouseArea {
                objectName: "secondaryDialogOutsideArea"
                parent: satellite.contentItem
                anchors.fill: parent
                z: 1000
                visible: manager.primaryWindow.outsideSessionDialogVisible
                    && !manager.primaryWindow.connectionProgressVisible
                acceptedButtons: Qt.AllButtons
                onPressed: manager.primaryWindow.dismissOutsideSessionDialog()
            }
            Popup {
                id: waitingPopup
                objectName: "secondaryWaitingTint"
                parent: satellite.contentItem
                popupType: Popup.Item
                width: 1
                height: 1
                padding: 0
                background: null
                modal: false
                dim: true
                Overlay.modeless: manager.primaryWindow.connectionProgressDimmer
                closePolicy: Popup.NoAutoClose
                visible: manager.primaryWindow.connectionProgressVisible
            }
            onVisibilityChanged: {
                if (!manager.updating && manager.fullscreen
                        && manager.primaryWindow.connectedView
                        && visibility === Window.Minimized)
                    manager.minimize();
            }
            onActiveChanged: {
                manager.scheduleShortcuts();
                if (active && manager.suspended && !manager.minimizePending
                        && visibility === Window.FullScreen)
                    manager.restoreFullscreen();
            }
            onClosing: function (event) {
                event.accepted = false;
                if (!manager.updating)
                    manager.primaryWindow.requestDisconnect();
            }
        }
    }
}
