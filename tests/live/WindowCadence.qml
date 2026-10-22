// Owned native window for real compositor dragging and maximize/restore tests.
import QtQuick
import QtQuick.Controls
import QtQuick.Window
Window {
    id: root
    width: 840
    height: 540
    visible: true
    title: "FNRDP WAN window test"
    color: "#24374b"
    property int transitions: 0
    property bool cycling: false
    onVisibilityChanged: console.log("WINDOW_CADENCE_STATE", root.visibility, width, height)
    onWidthChanged: console.log("WINDOW_CADENCE_SIZE", width, height)
    onHeightChanged: console.log("WINDOW_CADENCE_SIZE", width, height)
    Timer {
        interval: 1600
        repeat: true
        running: root.cycling
        onTriggered: {
            if (root.visibility === Window.Maximized) root.showNormal();
            else root.showMaximized();
            ++root.transitions;
            console.log("WINDOW_CADENCE_TRANSITION", root.transitions, Date.now());
            if (root.transitions === 12) {
                root.cycling = false;
                root.showNormal();
                console.log("WINDOW_CADENCE_FINISHED", Date.now());
            }
        }
    }
    Column {
        anchors.centerIn: parent
        spacing: 16
        Label { text: "FNRDP window redraw test"; color: "white"; font.pixelSize: 28 }
        Label { text: "Drag the title bar. Press M for 12 maximize/restore transitions."; color: "white" }
        Label { text: "Transitions: " + root.transitions; color: "white" }
    }
    Repeater {
        model: 32
        Rectangle {
            required property int index
            x: 16 + (index % 8) * (root.width - 32) / 8
            y: 20 + Math.floor(index / 8) * 30
            width: (root.width - 48) / 8
            height: 22
            color: Qt.hsla(index / 32, 0.7, 0.6, 1)
        }
    }
    Item {
        anchors.fill: parent
        focus: true
        Keys.onPressed: event => {
            if (event.key === Qt.Key_M) { root.transitions = 0; root.cycling = true; }
            event.accepted = true;
        }
    }
}
