// Monitor windows, visibility and connection-bar movement belong to the QML UI.
import QtQuick
import QtQuick.Window

Item {
    id: manager
    visible: false
    required property var primaryWindow
    property var primaryView
    property var views: []
    property bool fullscreen: false
    readonly property int monitorCount: views.length
    readonly property int hostMonitorCount: displayPlatform.hostMonitorCount
    property bool updating: false
    property bool suspended: false
    property bool primaryOnly: false
    property bool moving: false
    property int barScreen: 0
    property bool useMultimon: rdp.config.useMultimon === "1"
    property string lastWarning: ""
    property string projectionKey: ""
    property var shortcutStatus: ({ available: false, active: false })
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
        function onStateChanged() { manager.scheduleShortcuts(); }
    }
    Component.onDestruction: qtBridge.io({ op: "shortcut-forwarding", enabled: false });
    signal layoutWarning(string message)
    onUseMultimonChanged: if (fullscreen) {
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
        suspended = false;
        rdp.setMultiMonitorActive(false);
        if (primaryView) {
            primaryView.viewport = Qt.rect(0, 0, 0, 0);
            primaryView.barVisible = true;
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
        });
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
        projectionKey = key;
        fullscreen = true;
        const next = [];
        for (let i = 0; i < layout.monitors.length; ++i) {
            const m = layout.monitors[i];
            let window = primaryWindow, view = primaryView;
            if (i > 0) {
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
                if (i > 0)
                    window.destroy();
                continue;
            }
            // A single view fits the actual framebuffer, including while a
            // resize request is pending or a shared desktop ignores it.
            // Keep the monitor request below independent from this image crop.
            view.viewport = layout.wholeDesktop || layout.monitors.length === 1 ? Qt.rect(0, 0, 0, 0)
                : Qt.rect(m.x - layout.bounds.x, m.y - layout.bounds.y, m.width, m.height);
            view.barVisible = i === 0;
            next.push({
                window: window,
                item: view,
                name: m.name
            });
            if (!minimized)
                window.showFullScreen();
        }
        views = next;
        if (changed)
            rdp.saveConnectionBarState("top", 0.5, rdp.connectionBarState.width, true);
        primaryView.restoreBar(rdp.connectionBarState);
        rdp.setMonitorScreens(layout.monitors);
        updating = false;
    }
    function startFullscreen() {
        suspended = false;
        const layout = displayPlatform.plan(useMultimon, primaryOnly);
        if (layout.monitors.length)
            displayPlatform.place(primaryWindow, layout.monitors[0].name);
        primaryWindow.showFullScreen();
        visibilityTimer.restart();
    }
    function minimize() {
        suspended = true;
        for (const view of views)
            if (view.window !== primaryWindow)
                view.window.hide();
        primaryWindow.showMinimized();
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
        }
        moving = false;
        views[barScreen].item.saveBar();
        return true;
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
            if (primaryWindow.visibility === Window.Minimized)
                manager.suspended = true;
            visibilityTimer.restart();
        }
        function onActiveChanged() {
            manager.scheduleShortcuts();
            if (primaryWindow.active && manager.suspended) {
                manager.suspended = false;
                visibilityTimer.restart();
            }
        }
    }
    Component {
        id: satelliteComponent
        Window {
            visible: false
            flags: Qt.Tool | Qt.FramelessWindowHint
            title: manager.primaryWindow.title
            onActiveChanged: manager.scheduleShortcuts()
            onClosing: function (event) {
                event.accepted = false;
                if (!manager.updating)
                    manager.primaryWindow.requestDisconnect();
            }
        }
    }
}
