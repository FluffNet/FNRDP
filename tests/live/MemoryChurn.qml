// QA fixture: text/cache churn, continuous video-like motion, and idle phases.
import QtQuick
import QtQuick.Window
Window {
    id: fixture
    width: 1366; height: 768; visible: true
    visibility: Window.FullScreen
    title: "FNRDP memory stress"
    color: "#eeeeee"
    property int generation: 0
    property int tick: 0
    property bool video: Math.floor(tick / 625) % 3 === 1
    property bool idle: Math.floor(tick / 625) % 3 === 2
    Grid {
        visible: !fixture.video
        columns: Math.ceil(parent.width / 64)
        Repeater {
            model: Math.ceil(fixture.width / 64) * Math.ceil(fixture.height / 64)
            Rectangle {
                required property int index
                width: 64; height: 64
                property int code: index + generation * 4096
                color: Qt.rgba((code & 255) / 255, ((code >> 8) & 255) / 255, ((code >> 16) & 255) / 255, 1)
                Text { anchors.centerIn: parent; text: index + ":" + generation; color: "white"; font.pixelSize: 11 }
            }
        }
    }
    Rectangle {
        anchors.fill: parent
        visible: fixture.video
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0; color: Qt.hsla((fixture.tick % 1000) / 1000, 0.7, 0.35, 1) }
            GradientStop { position: 1; color: Qt.hsla(((fixture.tick + 300) % 1000) / 1000, 0.8, 0.7, 1) }
        }
        Rectangle { x: (fixture.tick * 11) % fixture.width; y: 60; width: 120; height: fixture.height - 120; color: "#70505050" }
        Text { x: 30; y: 30; text: "FNRDP memory stress - " + fixture.tick; font.pixelSize: 25; color: "white" }
    }
    Timer { interval: 16; running: true; repeat: true; onTriggered: fixture.tick++ }
    Timer { interval: 500; running: true; repeat: true; onTriggered: if (!fixture.idle) fixture.generation++ }
    Timer { interval: 4200000; running: true; onTriggered: Qt.quit() }
}
