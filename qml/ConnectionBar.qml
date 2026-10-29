import QtQuick
import QtQuick.Controls
import QtQuick.Shapes
import org.kde.kirigami as Kirigami

Item {
    id: dock
    objectName: "connectionBarDock"
    property alias contentItem: panel.contentItem
    readonly property alias panel: panel
    property var initialState: ({})
    property string edge: "top"
    property real offset: 0.5
    // Zero follows the current hostname and controls; dragging a resize grip
    // stores an explicit preferred length instead.
    property real preferredWidth: 0
    property real contentMinimumLength: 0
    property bool pinned: true
    property bool hideHandle: false
    property bool keepOpen: false
    property color backgroundColor: Kirigami.Theme.backgroundColor
    property color borderColor: Kirigami.Theme.textColor
    property color handleColor: Kirigami.Theme.highlightColor
    property bool revealed: true
    property bool initialized: false
    property bool placementValidated: false
    property bool moving: false
    property bool resizing: false
    property point pointerStart
    property point positionStart
    property real lengthStart: 0
    property real dragFraction: 0.5
    readonly property int endPadding: 28
    readonly property bool sideEdge: edge === "left" || edge === "right"
    readonly property real availableLength: sideEdge ? height : width
    readonly property real minimumLength: Math.min(availableLength, Math.ceil(contentMinimumLength + endPadding * 2))
    readonly property real barLength: Math.min(availableLength, Math.max(minimumLength, preferredWidth))
    readonly property real restingX: edge === "left" ? 0 : edge === "right" ? width - panel.width
        : offset * Math.max(0, width - panel.width)
    readonly property real restingY: edge === "top" ? 0 : edge === "bottom" ? height - panel.height
        : offset * Math.max(0, height - panel.height)
    signal placementChanged(string edge, real offset, real width, bool pinned)

    function restore(state) {
        initialized = false
        initialState = state
        edge = state.edge || "top"
        offset = state.offset === undefined ? 0.5 : state.offset
        preferredWidth = state.width === undefined ? 0 : Number(state.width)
        pinned = state.pinned !== false
        placementValidated = false
        initialized = true
        reveal(); placementTimer.restart()
    }
    function bounded(value, lower, upper) { return Math.max(lower, Math.min(value, upper)) }
    function savePlacement() {
        if (initialized) placementChanged(edge, offset, preferredWidth, pinned)
    }
    function reveal() { revealed = true; hideTimer.restart() }
    function validatePlacement() {
        if (!initialized || !visible || width <= 0 || height <= 0 || placementValidated) return
        placementValidated = true
        if (initialState.valid === false || preferredWidth > availableLength ||
            contentMinimumLength + endPadding * 2 > availableLength) {
            edge = "top"
            offset = 0.5
            preferredWidth = 0
            pinned = true
            savePlacement()
            reveal()
        }
    }
    function beginMove(point) {
        dragFraction = bounded((sideEdge ? point.y - panel.y : point.x - panel.x) / barLength, 0, 1)
        moving = true
        reveal()
    }
    function moveTo(point) {
        if (!moving) return
        // Follow the nearest edge throughout the drag, never float over the desktop.
        const distances = [point.y, width - point.x, height - point.y, point.x]
        const edges = ["top", "right", "bottom", "left"]
        let nearest = edges.indexOf(edge)
        for (let i = 0; i < 4; ++i) {
            if (distances[i] < distances[nearest]) nearest = i
        }
        edge = edges[nearest]
        const available = availableLength - barLength
        if (available > 0) offset = bounded(((sideEdge ? point.y : point.x) - dragFraction * barLength) / available, 0, 1)
    }
    function endMove() {
        if (!moving) return
        moving = false
        savePlacement(); reveal()
    }
    function beginResize(point) {
        pointerStart = point
        positionStart = Qt.point(panel.x, panel.y)
        lengthStart = barLength
        resizing = true
        reveal()
    }
    function resizeTo(point, fromStart) {
        if (!resizing) return
        const delta = sideEdge ? point.y - pointerStart.y : point.x - pointerStart.x
        const start = sideEdge ? positionStart.y : positionStart.x
        const maximum = fromStart ? start + lengthStart : availableLength - start
        preferredWidth = bounded(lengthStart + (fromStart ? -delta : delta), minimumLength, maximum)
        const available = availableLength - barLength
        if (available > 0) offset = bounded((fromStart ? start + lengthStart - barLength : start) / available, 0, 1)
    }
    function endResize() {
        if (!resizing) return
        resizing = false
        savePlacement(); reveal()
    }
    onPinnedChanged: { if (initialized) { savePlacement(); reveal() } }
    onVisibleChanged: {
        placementValidated = false
        if (visible) { reveal(); placementTimer.restart() }
        else { hideTimer.stop(); placementTimer.stop() }
    }
    onWidthChanged: if (visible && !placementValidated) placementTimer.restart()
    onHeightChanged: if (visible && !placementValidated) placementTimer.restart()
    Component.onCompleted: {
        edge = initialState.edge || "top"
        offset = initialState.offset === undefined ? 0.5 : initialState.offset
        preferredWidth = initialState.width === undefined ? 0 : Number(initialState.width)
        pinned = initialState.pinned !== false
        initialized = true
        if (visible) placementTimer.restart()
    }
    Pane {
        id: panel
        objectName: "connectionToolbar"
        x: dock.restingX
        y: dock.restingY
        width: dock.sideEdge ? Math.min(dock.width, Math.max(44, implicitWidth)) : dock.barLength
        height: dock.sideEdge ? dock.barLength : Math.min(dock.height, implicitHeight)
        leftPadding: dock.sideEdge ? 3 : dock.endPadding; rightPadding: leftPadding
        topPadding: dock.sideEdge ? dock.endPadding : 3; bottomPadding: topPadding
        visible: dock.pinned || dock.revealed || dock.moving || dock.resizing || dock.keepOpen
        background: Item {
            // The wide, straight edge meets the screen; both ends taper inward.
            // Rotate the same outline for bottom and vertical side docking.
            Shape {
                id: outline
                objectName: "connectionBarOutline"
                anchors.centerIn: parent
                width: dock.sideEdge ? parent.height : parent.width
                height: dock.sideEdge ? parent.width : parent.height
                rotation: dock.edge === "bottom" ? 180 : dock.edge === "left" ? -90 : dock.edge === "right" ? 90 : 0
                preferredRendererType: Shape.CurveRenderer
                readonly property real taper: Math.min(dock.endPadding, height * 0.75)
                ShapePath {
                    // Keep the theme's RGB and the controls opaque; blend only the backdrop.
                    fillColor: Qt.rgba(dock.backgroundColor.r, dock.backgroundColor.g,
                        dock.backgroundColor.b, dock.backgroundColor.a
                        * (dock.backgroundColor.hslLightness < 0.5 ? 0.60 : 0.65))
                    strokeColor: dock.borderColor
                    strokeWidth: 1
                    joinStyle: ShapePath.RoundJoin
                    startX: 0.5; startY: 0.5
                    PathLine { x: outline.width - 0.5; y: 0.5 }
                    PathLine { x: outline.width - outline.taper - 0.5; y: outline.height - 0.5 }
                    PathLine { x: outline.taper + 0.5; y: outline.height - 0.5 }
                    PathLine { x: 0.5; y: 0.5 }
                }
            }
        }
        HoverHandler {
            id: panelHover
            onHoveredChanged: if (hovered) dock.reveal(); else hideTimer.restart()
        }
    }
    Repeater {
        parent: panel
        model: 2
        MouseArea {
            id: resizeGrip
            required property int index
            objectName: index === 0 ? "connectionBarResizeLeft" : "connectionBarResizeRight"
            x: dock.sideEdge || index === 0 ? 0 : panel.width - width
            y: !dock.sideEdge || index === 0 ? 0 : panel.height - height
            width: dock.sideEdge ? panel.width : dock.endPadding
            height: dock.sideEdge ? dock.endPadding : panel.height
            hoverEnabled: true
            cursorShape: dock.sideEdge ? Qt.SizeVerCursor : Qt.SizeHorCursor
            preventStealing: true
            onPressed: function(mouse) { dock.beginResize(mapToItem(dock, mouse.x, mouse.y)) }
            onPositionChanged: function(mouse) { if (pressed) dock.resizeTo(mapToItem(dock, mouse.x, mouse.y), index === 0) }
            onReleased: dock.endResize()
            onCanceled: dock.endResize()
            Shape {
                id: resizeOutline
                parent: panel
                anchors.centerIn: parent
                width: outline.width
                height: outline.height
                rotation: outline.rotation
                preferredRendererType: Shape.CurveRenderer
                visible: resizeGrip.containsMouse || resizeGrip.pressed
                // Match the tapered outline, including which end maps to the
                // leading grip after bottom/left docking rotates the bar.
                readonly property bool leading: (dock.edge === "bottom" || dock.edge === "left")
                    ? resizeGrip.index !== 0 : resizeGrip.index === 0
                ShapePath {
                    fillColor: "transparent"
                    strokeColor: dock.handleColor
                    strokeWidth: 2
                    capStyle: ShapePath.RoundCap
                    startX: resizeOutline.leading ? 0.5 : outline.width - 0.5
                    startY: 0.5
                    PathLine {
                        x: resizeOutline.leading ? outline.taper + 0.5 : outline.width - outline.taper - 0.5
                        y: outline.height - 0.5
                    }
                }
            }
        }
    }
    MouseArea {
        id: revealArea
        objectName: "connectionBarRevealArea"
        x: dock.edge === "left" ? 0 : dock.edge === "right" ? dock.width - width : panel.x
        y: dock.edge === "top" ? 0 : dock.edge === "bottom" ? dock.height - height : panel.y
        width: dock.sideEdge ? 6 : panel.width
        height: dock.sideEdge ? panel.height : 6
        visible: !panel.visible
        hoverEnabled: true
        onEntered: dock.reveal()
        onPressed: dock.reveal()
        Rectangle {
            objectName: "connectionBarRevealLine"
            anchors.fill: parent
            visible: !dock.hideHandle
            color: dock.handleColor
            radius: 3
        }
    }
    // Validate after the session's initial Wayland fullscreen/window geometry settles.
    Timer { id: placementTimer; interval: 250; onTriggered: dock.validatePlacement() }
    Timer {
        id: hideTimer
        interval: 2200
        onTriggered: {
            if (dock.pinned || panelHover.hovered || dock.moving || dock.resizing || dock.keepOpen) restart()
            else dock.revealed = false
        }
    }
}
