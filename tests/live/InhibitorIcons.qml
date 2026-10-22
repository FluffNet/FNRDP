// Read Plasma's actual inhibition model without opening or changing its UI.
import QtQuick
import QtQuick.Window
import org.kde.plasma.private.batterymonitor
import org.kde.kirigami as Kirigami

Window {
    // Run with QT_QPA_PLATFORM=offscreen; keep the QML event loop alive.
    visible: true
    width: 1
    height: 1
    property InhibitionControl control: InhibitionControl {}
    Repeater {
        id: icons
        model: control.requestedInhibitions
        Kirigami.Icon {
            required property var modelData
            source: modelData.icon
            width: 24
            height: 24
        }
    }
    property Timer timer: Timer {
        interval: 2000
        running: true
        onTriggered: {
            const rows = [];
            const entries = control.requestedInhibitions;
            for (let i = 0; i < entries.length; ++i) {
                const entry = entries[i];
                if (entry.appName.startsWith("com.flufflinux.FNRDP") || entry.appName.startsWith("FNRDP"))
                    rows.push({ application: entry.appName, name: entry.prettyName,
                        icon: entry.icon, iconAvailable: icons.itemAt(i)?.valid === true,
                        active: entry.active, reason: entry.reason });
            }
            console.log("FNRDP_INHIBITOR_ICONS", JSON.stringify(rows));
            Qt.quit();
        }
    }
}
