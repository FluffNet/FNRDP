// Optional VM-only observer. Install explicitly for desktop handoff tests,
// remove its widget and package afterwards. Never installed by FNRDP.
import QtQuick
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore

PlasmoidItem {
    Plasmoid.backgroundHints: PlasmaCore.Types.NoBackground
    width: 1
    height: 1
    preferredRepresentation: fullRepresentation
    fullRepresentation: Item { width: 1; height: 1 }

    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: {
            for (var item = parent; item; item = item.parent) {
                var layer = item.folderViewLayer;
                if (!layer || !layer.model || !layer.view)
                    continue;
                console.log("FNRDP_DESKTOP_PROBE " + JSON.stringify({
                    screen: layer.model.applet.screen,
                    files: layer.model.rowCount(),
                    grid: layer.view.view.count,
                    ready: layer.ready
                }));
                break;
            }
        }
    }
}
