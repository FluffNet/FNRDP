// Optional compositor adapter. No KWin library is linked into the host.
// Only monitor changes involving FNRDP outputs trigger window recovery.
import QtQuick
import org.kde.kwin

Item {
    id: recovery
    property string previousLayout: ""
    property bool previouslyRemote: false
    property int remainingPasses: 0

    function remoteOutput(screen) {
        return screen.name.indexOf("FNRDP-") === 0
            || screen.name.indexOf("Virtual-FNRDP-") === 0;
    }

    function observe() {
        var layout = [];
        var remote = false;
        for (var i = 0; i < Workspace.screens.length; ++i) {
            var screen = Workspace.screens[i];
            var g = screen.geometry;
            layout.push([screen.name, g.x, g.y, g.width, g.height].join(":"));
            remote = remote || remoteOutput(screen);
        }
        var signature = layout.sort().join(";");
        if (signature !== previousLayout) {
            previousLayout = signature;
            if (remote || previouslyRemote) {
                remainingPasses = 3;
                settle.restart();
            }
            previouslyRemote = remote;
        }
    }

    function recoverWindows() {
        var screens = Workspace.screens;
        if (!screens.length)
            return;
        for (var i = 0; i < Workspace.windows.length; ++i) {
            var window = Workspace.windows[i];
            // Panels, desktop surfaces, menus and notifications belong to the
            // compositor. Preserve minimization and virtual-desktop membership.
            if (!window || window.deleted || window.move || window.resize
                    || (!window.normalWindow && !window.dialog && !window.utility && !window.toolbar))
                continue;
            var frame = window.frameGeometry;
            var target = null;
            var area = null;
            var bestOverlap = -1;
            var bestDistance = Infinity;
            var contained = false;
            for (var j = 0; j < screens.length; ++j) {
                var candidate = Workspace.clientArea(Workspace.PlacementArea,
                                                      screens[j], Workspace.currentDesktop);
                if (candidate.width <= 0 || candidate.height <= 0)
                    continue;
                if (frame.x >= candidate.x && frame.y >= candidate.y
                        && frame.x + frame.width <= candidate.x + candidate.width
                        && frame.y + frame.height <= candidate.y + candidate.height) {
                    contained = true;
                    break;
                }
                var overlap = Math.max(0, Math.min(frame.x + frame.width, candidate.x + candidate.width)
                                          - Math.max(frame.x, candidate.x))
                            * Math.max(0, Math.min(frame.y + frame.height, candidate.y + candidate.height)
                                          - Math.max(frame.y, candidate.y));
                var dx = frame.x + frame.width / 2 - candidate.x - candidate.width / 2;
                var dy = frame.y + frame.height / 2 - candidate.y - candidate.height / 2;
                var distance = dx * dx + dy * dy;
                if (overlap > bestOverlap || (overlap === bestOverlap && distance < bestDistance)) {
                    target = screens[j];
                    area = candidate;
                    bestOverlap = overlap;
                    bestDistance = distance;
                }
            }
            if (contained || !target)
                continue;
            Workspace.sendClientToScreen(window, target);
            if (!window.fullScreen && !window.maximizeMode) {
                var width = Math.min(frame.width, area.width);
                var height = Math.min(frame.height, area.height);
                window.frameGeometry = Qt.rect(
                    Math.max(area.x, Math.min(frame.x, area.x + area.width - width)),
                    Math.max(area.y, Math.min(frame.y, area.y + area.height - height)),
                    width, height);
            }
        }
    }

    // Output replacement and application configure acknowledgments are
    // asynchronous. Debounce topology changes and allow late acknowledgments.
    Timer { interval: 250; repeat: true; running: true; onTriggered: recovery.observe() }
    Timer {
        id: settle
        interval: 500
        onTriggered: {
            recovery.recoverWindows();
            if (--recovery.remainingPasses > 0)
                restart();
        }
    }
    Component.onCompleted: observe()
}
