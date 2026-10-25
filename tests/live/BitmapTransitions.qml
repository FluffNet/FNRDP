// Owned color/hover target for standard bitmap and video interoperability.
import QtQuick
import QtQuick.Window
Window {
    id: root
    visible: true
    visibility: Window.FullScreen
    screen: Qt.application.screens.find(s => s.name.indexOf("FNRDP-") === 0) || Qt.application.screens[0]
    title: "FNRDP bitmap transition test"
    color: "#202326"
    property string folder: Qt.application.arguments[Qt.application.arguments.length - 1]
    property int phase: 0
    property int tick: 0
    property int hovered: -1
    property int saved: -1
    property var colors: ["#202326", "#808080", "#d0d0d0", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#ff00ff", "#00ffff", "#ffff00", "#102040", "#804020"]
    FrameAnimation { running: root.phase > 0; onTriggered: { root.tick++; if (root.phase === 3) preview.requestPaint() } }
    Repeater {
        model: 12
        Rectangle {
            required property int index
            x: (index % 4) * root.width / 4
            y: Math.floor(index / 4) * root.height / 3
            width: root.width / 4
            height: root.height / 3
            property color baseColor: root.colors[index]
            // Phase 2 changes every tile by one code value, forcing video
            // even when a moving flat rectangle would stay in bitmap mode.
            property real shadeStep: root.phase === 2 && root.tick % 2 ? 1 / 255 : 0
            color: Qt.rgba(Math.max(0, baseColor.r - shadeStep), Math.max(0, baseColor.g - shadeStep), Math.max(0, baseColor.b - shadeStep), 1)
            border.width: root.hovered === index ? 8 : 1
            border.color: root.hovered === index ? "#e84573" : "#404040"
            Text { x: 20; y: 20; text: index + " " + root.colors[index]; color: index === 3 || index === 8 || index === 9 ? "black" : "white"; font.pixelSize: 26 }
            MouseArea { anchors.fill: parent; hoverEnabled: true; onEntered: root.hovered = index; onExited: if (root.hovered === index) root.hovered = -1 }
        }
    }
    Rectangle {
        visible: root.phase === 1
        x: (root.tick * 17) % Math.max(1, root.width - width)
        y: (root.tick * 11) % Math.max(1, root.height - height)
        width: root.width / 2; height: root.height / 2
        color: "#30253a"
        Text { anchors.centerIn: parent; text: "VIDEO " + root.tick; font.pixelSize: 46; color: "white" }
    }
    Canvas {
        id: preview
        visible: root.phase === 3
        x: root.width * 0.52; y: root.height * 0.48
        width: root.width * 0.42; height: root.height * 0.38
        onPaint: {
            const ctx = getContext("2d")
            const gradient = ctx.createLinearGradient(0, 0, width, height)
            gradient.addColorStop(0, Qt.hsla((root.tick % 360) / 360, 0.8, 0.45, 1))
            gradient.addColorStop(0.5, "#d0e3a8")
            gradient.addColorStop(1, Qt.hsla(((root.tick + 180) % 360) / 360, 0.8, 0.4, 1))
            ctx.fillStyle = gradient; ctx.fillRect(0, 0, width, height)
            ctx.strokeStyle = "#302945"; ctx.lineWidth = 3
            for (let i = 0; i < 18; ++i) {
                ctx.beginPath(); ctx.moveTo((i * 43 + root.tick * 7) % width, 0)
                ctx.lineTo((i * 67 + root.tick * 11) % width, height); ctx.stroke()
            }
        }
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
                    if (command.hover !== undefined) root.hovered = command.hover
                    if (command.save !== undefined && command.save !== root.saved) {
                        root.saved = command.save
                        root.contentItem.grabToImage(result => result.saveToFile(root.folder + "/source-" + command.save + ".png"))
                    }
                } catch (_) {}
            }
            request.send()
        }
    }
}
