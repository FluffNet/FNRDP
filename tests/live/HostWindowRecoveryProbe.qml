// Load through KWin's declarative-script API for the live topology test.
import QtQuick
import org.kde.kwin
Item {
    property bool positionFixtures: false
    Component.onCompleted: {
        if (positionFixtures && Workspace.screens.length >= 2) {
            for (var i = 0; i < Workspace.windows.length; ++i) {
                var window = Workspace.windows[i];
                if (window.caption.indexOf("FNRDP recovery test") !== 0)
                    continue;
                var second = window.caption.indexOf("second") >= 0;
                var screen = Workspace.screens[second ? 1 : 0];
                Workspace.sendClientToScreen(window, screen);
                window.frameGeometry = Qt.rect(screen.geometry.x + (second ? 430 : 40),
                                              screen.geometry.y + 80, 420, 330);
            }
        }
        report.start();
    }
    Timer {
        id: report
        interval: 1000
        onTriggered: {
            var screens = [];
            var windows = [];
            for (var i = 0; i < Workspace.screens.length; ++i) {
                var screen = Workspace.screens[i];
                screens.push({name: screen.name, geometry: screen.geometry});
            }
            for (var j = 0; j < Workspace.windows.length; ++j) {
                var window = Workspace.windows[j];
                if (window.caption.indexOf("FNRDP recovery test") !== 0
                        && window.caption.indexOf("mai-pc - FNRDP") !== 0)
                    continue;
                windows.push({title: window.caption, geometry: window.frameGeometry,
                              output: window.output ? window.output.name : "",
                              minimized: window.minimized});
            }
            console.warn("FNRDP_WINDOW_RECOVERY_PROBE", JSON.stringify({screens: screens, windows: windows}));
        }
    }
}
