// Owned multi-output decoded-frame and input target for codec comparisons.
import QtQuick
import QtQml
import QtQuick.Controls
import QtQuick.Window
import QtQml.Models
QtObject {
    id: root
    property bool animate: true
    property bool sharedClock: Qt.application.arguments.indexOf("--shared-clock") >= 0
    property string outputSuffix: {
        const arg = Qt.application.arguments.find(s => s.indexOf("--output-suffix=") === 0);
        return arg ? arg.substring(16) : "";
    }
    property Timer clock: Timer {
        interval: 16; repeat: true; running: root.animate && root.sharedClock
        onTriggered: {
            for (let i = 0; i < outputs.count; ++i) {
                const window = outputs.objectAt(i);
                if (window) window.tick = (window.tick + 1) & 65535;
            }
        }
    }
    property Instantiator outputs: Instantiator {
        model: Qt.application.screens.filter(s => !root.outputSuffix || s.name.endsWith("-" + root.outputSuffix))
        delegate: Window {
            id: output
            required property var modelData
            required property int index
            property int tick: 0
            property bool inputSeen: false
            // Count source animation updates separately from frames queued for presentation.
            property int cadenceUpdates: 0
            property int cadencePresented: 0
            property double cadenceStarted: Date.now()
            property real measuredUpdates: 0
            property real measuredQueued: 0
            onTickChanged: ++cadenceUpdates
            onFrameSwapped: ++cadencePresented
            Timer {
                interval: 5000; repeat: true; running: true
                onTriggered: {
                    const now = Date.now();
                    const seconds = (now - output.cadenceStarted) / 1000;
                    output.measuredUpdates = output.cadenceUpdates / seconds;
                    output.measuredQueued = output.cadencePresented / seconds;
                    console.log("FIXTURE_CADENCE", modelData.name,
                                "updates_fps=" + output.measuredUpdates.toFixed(2),
                                "queued_fps=" + output.measuredQueued.toFixed(2),
                                "elapsed_s=" + seconds.toFixed(3), "tick=" + output.tick);
                    output.cadenceUpdates = 0;
                    output.cadencePresented = 0;
                    output.cadenceStarted = now;
                }
            }
            FrameAnimation { running: root.animate && !root.sharedClock; onTriggered: output.tick = (output.tick + 1) & 65535 }
            screen: modelData
            x: modelData.virtualX
            y: modelData.virtualY
            visible: true
            visibility: Window.FullScreen
            flags: Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
            title: "FNRDP output test " + index + " | " + modelData.name
            color: index % 2 ? "#17394a" : "#342446"
            Repeater {
                model: 16
                Rectangle {
                    required property int index
                    x: 20 + index * 12; y: 16; width: 12; height: 24
                    color: (output.tick & (1 << index)) ? "white" : "black"
                }
            }
            Repeater {
                model: 16
                Rectangle {
                    required property int index
                    x: 20 + index * 12; y: 40; width: 12; height: 24
                    color: (output.tick & (1 << index)) ? "black" : "white"
                }
            }
            Label { x: 235; y: 20; text: "FNRDP - native AV1 / H.264 comparison"; color: "white"; font.pixelSize: 26 }
            Label { x: 235; y: 52; text: modelData.name + " - " + output.width + " × " + output.height; color: "white"; font.pixelSize: 18 }
            Label { x: 24; y: 78; text: "Source animation: " + output.measuredUpdates.toFixed(1) + " fps | Window queued: " + output.measuredQueued.toFixed(1) + " fps"; color: "white"; font.pixelSize: 16 }
            Repeater {
                model: 48
                Rectangle {
                    required property int index
                    x: (index * 197 + output.tick * (1 + index % 5)) % output.width
                    y: 100 + (index * 71) % Math.max(1, output.height - 220)
                    width: 72; height: 38
                    color: Qt.hsla(index / 48, 0.8, 0.55, 1)
                }
            }
            Label { x: 24; y: output.height - 110; text: "Fine text: Rust / QML / FNRDP 0123456789\nעברית - independent monitors"; color: "white"; font.pixelSize: 18 }
            Rectangle { x: 8; y: output.height - 48; width: 48; height: 32; color: output.inputSeen ? "#00ff00" : "#ff0000" }
            Item {
                id: input
                anchors.fill: parent; focus: true
                Keys.onPressed: event => {
                    if (event.key === Qt.Key_Space) root.animate = !root.animate;
                    else output.inputSeen = !output.inputSeen;
                    event.accepted = true;
                }
                MouseArea { anchors.fill: parent; onClicked: { output.requestActivate(); input.forceActiveFocus(); } }
            }
        }
    }
}
