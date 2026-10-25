// Display pre-rendered, pixel-identical pages for matched graphics tests.
// control.json: {"page": 0}. Page files are source-0.png, source-1.png, etc.
import QtQuick
import QtQuick.Window
import QtQml.Models
QtObject {
    id: root
    property string folder: Qt.application.arguments[Qt.application.arguments.length - 1]
    property int page: 0
    property Instantiator outputs: Instantiator {
        model: Qt.application.screens
        delegate: Window {
            required property var modelData
            required property int index
            screen: modelData
            x: modelData.virtualX
            y: modelData.virtualY
            visible: true
            visibility: Window.FullScreen
            flags: Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
            title: "FNRDP desktop graphics fixture " + index
            color: "black"
            Component.onCompleted: console.log("FIXTURE_OUTPUT", modelData.name,
                modelData.virtualX, modelData.virtualY, modelData.width, modelData.height)
            Image {
                anchors.fill: parent
                source: "file:" + root.folder + "/source-" + root.page + ".png"
                fillMode: Image.Pad
                smooth: false
                cache: true
                asynchronous: false
            }
        }
    }
    property Timer control: Timer {
        interval: 80; running: true; repeat: true
        onTriggered: {
            const request = new XMLHttpRequest()
            request.open("GET", "file:" + root.folder + "/control.json")
            request.onreadystatechange = function() {
                if (request.readyState !== XMLHttpRequest.DONE) return
                try {
                    const command = JSON.parse(request.responseText)
                    if (command.stop) { Qt.quit(); return }
                    const page = Number(command.page)
                    if (Number.isInteger(page) && page >= 0 && page <= 7) root.page = page
                } catch (_) { }
            }
            request.send()
        }
    }
}
