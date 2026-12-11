// Owned test cards cover every output, avoiding personal desktop content in QA.
import QtQuick
import QtQuick.Controls
import QtQuick.Window
import QtQml.Models
Item {
    Instantiator {
        model: Qt.application.screens
        delegate: Window {
            id: output
            required property var modelData
            required property int index
            screen: modelData
            x: modelData.virtualX
            y: modelData.virtualY
            visible: true
            visibility: Window.FullScreen
            flags: Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
            Component.onCompleted: requestActivate()
            title: "FNRDP output test " + index
            color: index % 2 ? "#17394a" : "#342446"
            property int clicks: 0
            property int tick: 0
            FrameAnimation { running: true; onTriggered: tick = (tick + 1) & 65535 }
            Column {
                x: 60; y: 90; spacing: 24
                Label { text: "FNRDP - independent monitor graphics"; color: "white"; font.pixelSize: 32 }
                Label { text: modelData.name; color: "white"; font.pixelSize: 22 }
                Label { text: output.width + " × " + output.height; color: "white"; font.pixelSize: 24 }
                Label { text: "Pointer clicks: " + clicks; color: "#75e5b4"; font.pixelSize: 24 }
                Label { text: "Fine text and colors - Rust / QML / AVC444\nעברית 0123456789"; color: "white"; font.pixelSize: 20 }
                Row {
                    Repeater {
                        model: ["#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ff00ff", "#00ffff"]
                        Rectangle { required property var modelData; width: 70; height: 60; color: modelData }
                    }
                }
            }
            Rectangle { x: (tick * 5) % Math.max(1, parent.width-80); y: parent.height-110; width:80; height:50; color:"white" }
            MouseArea { anchors.fill: parent; onClicked: { clicks++; console.log("OUTPUT_INPUT",modelData.name,clicks); } }
        }
    }
}
