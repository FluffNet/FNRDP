// Disposable remote window for native keyboard tests. Never attach to user files.
import QtQuick
import QtQuick.Controls
ApplicationWindow {
    id: testWindow
    visible: true
    width: 900
    height: 600
    title: "FNRDP keyboard test"
    property string lastKey: "Waiting for keyboard input"
    property var received: []
    function record(event) {
        if ([Qt.Key_Control, Qt.Key_Shift, Qt.Key_Alt, Qt.Key_Meta].includes(event.key)) return;
        const names = {};
        names[Qt.Key_Tab] = "Tab";
        names[Qt.Key_Backtab] = "Tab";
        names[Qt.Key_Return] = "Enter";
        names[Qt.Key_Enter] = "Enter";
        names[Qt.Key_Home] = "Home";
        names[Qt.Key_End] = "End";
        names[Qt.Key_Escape] = "Esc";
        const parts = [];
        if (event.modifiers & Qt.ControlModifier) parts.push("Ctrl");
        if (event.modifiers & Qt.AltModifier) parts.push("Alt");
        if (event.modifiers & Qt.ShiftModifier) parts.push("Shift");
        if (event.modifiers & Qt.MetaModifier) parts.push("Meta");
        parts.push(names[event.key] || String.fromCharCode(event.key));
        received = received.concat([parts.join("+")]).slice(-24);
    }
    Column {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 12
        Label { text: "FNRDP remote keyboard test"; font.pixelSize: 24 }
        Label { text: testWindow.lastKey }
        Label { text: "Received remotely: " + testWindow.received.join("  |  "); width: parent.width; wrapMode: Text.Wrap }
        TextArea {
            id: editor
            width: parent.width
            height: parent.height - 160
            focus: true
            text: "Disposable keyboard fixture. Select, copy, paste and undo here."
            wrapMode: TextEdit.Wrap
            Keys.onShortcutOverride: function(event) { event.accepted = true; }
            Keys.onPressed: function(event) {
                const message = "key=" + event.key + " modifiers=" + event.modifiers;
                lastKey = message;
                testWindow.record(event);
                console.warn("FNRDP_KEY", message);
                event.accepted = false;
            }
            Keys.onReleased: function(event) {
                console.warn("FNRDP_RELEASE", "key=" + event.key + " modifiers=" + event.modifiers);
                event.accepted = false;
            }
        }
    }
}
