// Disposable per-output cursor targets. Contains no user content.
import QtQuick
import QtQuick.Window
QtObject {
    id: fixture
    property var windows: []
    property Component target: Component {
        Window {
            id: view
            visible: false
            flags: Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
            property string targetOutput: ""
            title: "FNRDP cursor shapes - " + targetOutput
            color: "#20272d"
            Component.onCompleted: Qt.callLater(function() { view.showFullScreen(); view.requestActivate() })
            Row {
                anchors.fill: parent
                Repeater {
                    model: [
                        {label: "Arrow", shape: Qt.ArrowCursor},
                        {label: "Text", shape: Qt.IBeamCursor},
                        {label: "Resize", shape: Qt.SizeHorCursor},
                        {label: "Drag", shape: Qt.OpenHandCursor},
                        {label: "Capture", shape: Qt.CrossCursor},
                        {label: "Hidden", shape: Qt.BlankCursor}
                    ]
                    Rectangle {
                        required property var modelData
                        width: view.width / 6
                        height: view.height
                        color: mouse.containsMouse ? "#39556b" : "#20272d"
                        border.color: "#6a8497"
                        Text {
                            anchors.centerIn: parent
                            text: modelData.label + "\n" + view.screen.name + (mouse.pressed ? "\nHeld" : "")
                            color: "white"
                            horizontalAlignment: Text.AlignHCenter
                            font.pixelSize: 20
                        }
                        MouseArea {
                            id: mouse
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: pressed && modelData.label === "Drag" ? Qt.ClosedHandCursor : modelData.shape
                            onEntered: console.warn("FNRDP_CURSOR_TARGET", view.targetOutput, modelData.label)
                            onPressed: console.warn("FNRDP_CURSOR_PRESS", view.targetOutput, modelData.label)
                            onReleased: console.warn("FNRDP_CURSOR_RELEASE", view.targetOutput, modelData.label)
                        }
                    }
                }
            }
        }
    }
    Component.onCompleted: {
        for (const screen of Qt.application.screens)
            if (screen.name.startsWith("Virtual-FNRDP"))
                windows.push(target.createObject(fixture, {targetOutput: screen.name, screen: screen, x: screen.virtualX, y: screen.virtualY}))
        if (windows.length === 0) throw new Error("No FNRDP outputs for cursor fixture")
    }
}
