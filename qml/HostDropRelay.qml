// A native Wayland drag source. File bytes have already arrived through RDP.
import QtQuick
import QtQuick.Window
import org.kde.layershell as LayerShell
Window {
    id: relay
    visible: true
    width: 2
    height: 2
    title: "FNRDP native drop relay"
    color: "transparent"
    flags: Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    LayerShell.Window.anchors: LayerShell.Window.AnchorTop | LayerShell.Window.AnchorLeft
    LayerShell.Window.exclusionZone: -1
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityNone
    LayerShell.Window.scope: "fnrdp-file-drop"
    property var urls: Qt.application.arguments.slice(Qt.application.arguments.indexOf("--fnrdp-uris") + 1)
    property bool announced: false
    onFrameSwapped: {
        if (!announced) {
            announced = true;
            console.warn("FNRDP_DROP_READY", screen.virtualX + 1, screen.virtualY + 1);
        }
    }
    Item {
        id: payload
        width: 1
        height: 1
        Drag.source: payload
        Drag.mimeData: ({"text/uri-list": relay.urls.join("\r\n") + "\r\n"})
        Drag.supportedActions: Qt.CopyAction
        Drag.onDragStarted: console.warn("FNRDP_DROP_STARTED")
        Drag.onDragFinished: function(action) {
            console.warn("FNRDP_DROP_FINISHED", action);
            Qt.quit();
        }
    }
    MouseArea {
        anchors.fill: parent
        onPressed: {
            Qt.callLater(function() {
                payload.Drag.active = true;
                payload.Drag.startDrag(Qt.CopyAction);
            });
        }
    }
    Timer { interval: 8000; running: true; onTriggered: Qt.quit() }
}
