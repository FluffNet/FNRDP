// Disposable per-output targets. Animation stops after 20 seconds so the
// stationary-pointer decoded images can be compared with a host reference.
import QtQuick
import QtQuick.Controls
import QtQuick.Window
QtObject {
    id: root
    property var windows: []
    property Component fixture: Window {
        id: view
        width: 620; height: 360
        visible: false
        color: "#253440"
        title: "FNRDP monitor verification - " + screen.name
        property int clicks: 0
        property string targetName: ""
        MouseArea {
            anchors.fill: parent
            onPressed: mouse => console.warn("FNRDP_MONITOR_PRESS", view.targetName, mouse.x, mouse.y)
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top; anchors.topMargin: 80
            color: "white"; font.pixelSize: 28
            text: view.targetName + "\n" + view.screen.width + " x " + view.screen.height
        }
        Button {
            anchors.centerIn: parent
            width: 270; height: 60
            font.pixelSize: 22
            text: "Verified clicks: " + view.clicks
            onClicked: { view.clicks++; console.warn("FNRDP_MONITOR_CLICK", view.screen.name, view.clicks); }
        }
        Rectangle {
            x: 40; y: 200; width: parent.width - 80; height: 100; color: "#101820"
            clip: true
            Rectangle {
                width: 80; height: 100; color: "#e7578c"
                NumberAnimation on x { from: 0; to: view.width - 160; duration: 500; loops: 40 }
            }
        }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom; anchors.bottomMargin: 100
            Repeater {
                model: ["#ff0000", "#00ff00", "#0000ff", "#ffffff", "#000000", "#808080"]
                Rectangle { required property string modelData; color: modelData; width: 100; height: 100 }
            }
        }
    }
    Component.onCompleted: {
        // QGuiApplication runtime property omitted by older lint metadata.
        // qmllint disable missing-property
        for (const output of Qt.application.screens) {
            if (!output.name.includes("FNRDP-")) continue
            const view = fixture.createObject(root, { screen: output, targetName: output.name,
                x: output.virtualX + (output.width - 620) / 2,
                y: output.virtualY + (output.height - 360) / 2 })
            windows.push(view)
            view.showFullScreen()
        }
        // qmllint enable missing-property
    }
}
