// Temporary live-test observer. The compositor owns the authoritative minimized state.
import QtQuick
import org.kde.kwin
Item {
    property string previous: ""
    Timer {
        interval: 100
        running: true
        repeat: true
        onTriggered: {
            const rows = [];
            for (const window of Workspace.windows) {
                if (String(window.resourceClass).toLowerCase().indexOf("fnrdp") < 0)
                    continue;
                rows.push({ id: String(window.internalId), pid: window.pid,
                    caption: window.caption, minimized: window.minimized,
                    fullscreen: window.fullScreen, active: window.active,
                    output: window.output ? window.output.name : "" });
            }
            const next = JSON.stringify(rows);
            if (next !== previous) {
                previous = next;
                console.log("FNRDP_GROUP_PROBE " + next);
            }
        }
    }
}
