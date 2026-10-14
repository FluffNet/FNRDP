// Set targetOutputName: "Virtual-1" for the physical-output control.
import QtQuick

VirtualPointerSink {
    id: fixture
    property int tick: 0
    Timer {
        interval: 500
        repeat: true
        running: true
        onTriggered: {
            fixture.tick++;
            console.warn("FNRDP_VIDEO_TICK", fixture.tick);
        }
    }
    Text {
        parent: fixture.contentItem
        x: 10
        y: 10
        z: 10
        color: "red"
        font.pixelSize: 18
        text: "Live video tick: " + fixture.tick
    }
}
