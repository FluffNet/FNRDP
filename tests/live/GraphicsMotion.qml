// Disposable motion/latency target. Black/white counters survive AVC chroma subsampling.
import QtQuick
import QtQuick.Controls
import QtQuick.Window
ApplicationWindow {
    id: root
    visible: true
    visibility: Window.FullScreen
    title: "FNRDP graphics performance"
    property int tick: 0
    property bool inputSeen: false
    property bool animate: true
    color: "#172638"
    FrameAnimation { running: root.animate; onTriggered: root.tick = (root.tick + 1) & 65535 }
    Repeater {
        model: 16
        Rectangle {
            required property int index
            x: 20 + index * 12; y: 16; width: 12; height: 24
            color: (root.tick & (1 << index)) ? "white" : "black"
        }
    }
    Repeater {
        model: 16
        Rectangle {
            required property int index
            x: 20 + index * 12; y: 40; width: 12; height: 24
            color: (root.tick & (1 << index)) ? "black" : "white"
        }
    }
    Label { x: 235; y: 20; text: "FNRDP - live graphics test"; color: "white"; font.pixelSize: 26 }
    Label { x: 235; y: 52; text: "Frame " + root.tick; color: "white"; font.pixelSize: 18 }
    Repeater {
        model: 48
        Rectangle {
            required property int index
            x: (index * 197 + root.tick * (1 + index % 5)) % root.width
            y: 100 + (index * 71) % Math.max(1, root.height - 220)
            width: 72; height: 38
            color: Qt.hsla(index / 48, 0.8, 0.55, 1)
        }
    }
    Label {
        x: 24; y: root.height - 110; color: "white"; font.pixelSize: 18
        text: "Fine text: Rust / QML / FNRDP 0123456789\nעברית - graphics clarity and smooth motion"
    }
    Rectangle { x: 8; y: root.height - 48; width: 48; height: 32; color: root.inputSeen ? "#00ff00" : "#ff0000" }
    Item {
        id: input
        anchors.fill: parent; focus: true
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Space) root.animate = !root.animate;
            else root.inputSeen = !root.inputSeen;
            event.accepted = true;
        }
        MouseArea { anchors.fill: parent; onClicked: input.forceActiveFocus() }
    }
    Timer {
        interval: 1000; running: true; repeat: true
        onTriggered: {
            if (root.width !== root.screen.width || root.height !== root.screen.height) {
                root.showNormal(); root.showFullScreen();
            }
            root.requestActivate(); input.forceActiveFocus();
        }
    }
}
