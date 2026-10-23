// Fullscreen traffic fixture: settle, remain static, animate, then remain
// static again. Capture the RDP connection separately; the compositor's own
// frame callbacks must not make the static phases produce screen traffic.
import QtQuick
import QtQuick.Controls
import QtQuick.Window

ApplicationWindow {
    id: root
    visible: true
    visibility: Window.FullScreen
    title: "FNRDP idle traffic regression"
    color: "#172638"
    property int phase: 0
    property int tick: 0
    property int elapsed: 0
    readonly property bool moving: phase === 1

    Label {
        x: 32; y: 32
        color: "white"
        font.pixelSize: 28
        text: root.moving ? "Motion - screen updates expected" : "Static - desktop retained on client"
    }
    Repeater {
        model: 16
        Rectangle {
            required property int index
            x: 32 + index * 14; y: 90
            width: 14; height: 24
            color: (root.tick & (1 << index)) ? "white" : "black"
        }
    }
    Repeater {
        model: 48
        Rectangle {
            required property int index
            x: (index * 197 + root.tick * (1 + index % 5)) % root.width
            y: 150 + (index * 71) % Math.max(1, root.height - 230)
            width: 72; height: 38
            color: Qt.hsla(index / 48, 0.8, 0.55, 1)
        }
    }
    FrameAnimation {
        running: root.moving
        onTriggered: root.tick = (root.tick + 1) & 65535
    }
    Timer {
        interval: 1000; repeat: true; running: true
        onTriggered: {
            ++root.elapsed;
            if (root.elapsed === 5) console.log("IDLE_TRAFFIC static-start");
            if (root.elapsed === 70) {
                console.log("IDLE_TRAFFIC motion-start");
                root.phase = 1;
            }
            if (root.elapsed === 95) {
                root.phase = 2;
                console.log("IDLE_TRAFFIC static-return frame=" + root.tick);
            }
            if (root.elapsed === 160) {
                console.log("IDLE_TRAFFIC finished frame=" + root.tick);
                Qt.quit();
            }
        }
    }
}
