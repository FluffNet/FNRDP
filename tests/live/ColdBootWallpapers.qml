// Owned wallpaper-grid stress target. paths.json contains local image URLs;
// control.json accepts phase (0 = freeze, 1 = scroll), save and stop.
import QtQuick
import QtQuick.Window
import org.kde.kirigami as Kirigami

Window {
    id: root
    visible: true
    visibility: Window.FullScreen
    screen: Qt.application.screens.find(s => s.name.indexOf("FNRDP") >= 0) || Qt.application.screens[0]
    title: "FNRDP cold-boot wallpaper stress"
    color: "#202326"
    property string folder: Qt.application.arguments[Qt.application.arguments.length - 1]
    property var paths: []
    property int phase: 0
    property int saved: -1

    GridView {
        id: grid
        anchors.fill: parent
        anchors.margins: 12
        clip: true
        model: root.paths.length * 3
        cellWidth: Math.max(160, width / 4)
        cellHeight: cellWidth * 0.7 + 32
        delegate: Rectangle {
            required property int index
            width: grid.cellWidth - 12
            height: grid.cellHeight - 12
            color: "#34383c"
            Image {
                id: picture
                anchors { left: parent.left; right: parent.right; top: parent.top; bottom: label.top }
                source: root.paths[index % root.paths.length]
                fillMode: Image.PreserveAspectCrop
                clip: true
                asynchronous: false
                cache: true
            }
            Text {
                id: label
                anchors { bottom: parent.bottom; left: parent.left; right: parent.right; margins: 6 }
                height: 22
                text: "Wallpaper " + (parent.index + 1)
                color: "white"
                font.pixelSize: 16
            }
        }
        Kirigami.WheelHandler {
            target: grid
            blockTargetWheel: true
            scrollFlickableTarget: true
        }
    }
    SequentialAnimation {
        running: root.phase === 1 && root.paths.length > 0
        loops: Animation.Infinite
        NumberAnimation { target: grid; property: "contentY"; from: 0; to: Math.max(0, grid.contentHeight - grid.height); duration: 7500 }
        PauseAnimation { duration: 250 }
        NumberAnimation { target: grid; property: "contentY"; from: Math.max(0, grid.contentHeight - grid.height); to: 0; duration: 7500 }
        PauseAnimation { duration: 250 }
    }
    Component.onCompleted: {
        const request = new XMLHttpRequest()
        request.open("GET", "file:" + folder + "/paths.json")
        request.onreadystatechange = function() {
            if (request.readyState === XMLHttpRequest.DONE)
                root.paths = JSON.parse(request.responseText)
        }
        request.send()
    }
    Timer {
        interval: 100; running: true; repeat: true
        onTriggered: {
            const request = new XMLHttpRequest()
            request.open("GET", "file:" + root.folder + "/control.json")
            request.onreadystatechange = function() {
                if (request.readyState !== XMLHttpRequest.DONE) return
                try {
                    const command = JSON.parse(request.responseText)
                    if (command.stop) { Qt.quit(); return }
                    if (command.phase !== undefined) root.phase = command.phase
                    if (command.save !== undefined && command.save !== root.saved) {
                        root.saved = command.save
                        captureDelay.restart()
                    }
                } catch (_) {}
            }
            request.send()
        }
    }
    Timer {
        id: captureDelay
        interval: 250
        onTriggered: root.contentItem.grabToImage(result => result.saveToFile(root.folder + "/source-" + root.saved + ".png"))
    }
}
