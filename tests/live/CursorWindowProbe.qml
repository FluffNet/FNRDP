// Disposable placement/inspection script for the cursor fixture only.
import QtQuick
import org.kde.kwin
Item {
    Component.onCompleted: {
        for (const window of Workspace.windows) {
            if (!window.caption.startsWith("FNRDP cursor shapes - ")) continue
            const name = window.caption.slice("FNRDP cursor shapes - ".length)
            const target = Workspace.screens.find(s => s.name === name)
            if (target) {
                Workspace.sendClientToScreen(window, target)
                window.fullScreen = true
                Workspace.activeWindow = window
            }
            console.warn("FNRDP_CURSOR_WINDOW", window.caption,
                window.output ? window.output.name : "", window.frameGeometry)
        }
    }
}
