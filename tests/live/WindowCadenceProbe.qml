// Read compositor geometry for the owned fixture; never alter other windows.
import QtQuick
import org.kde.kwin
Item {
    property string previous: ""
    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            for (const window of Workspace.windows) {
                if (window.caption !== "FNRDP WAN window test") continue;
                const g = window.frameGeometry;
                const row = JSON.stringify({ x:g.x, y:g.y, width:g.width, height:g.height,
                    minimized:window.minimized, active:window.active });
                if (row !== previous) { previous = row; console.log("FNRDP_WINDOW_CADENCE", row); }
            }
        }
    }
}
