// Disposable clipboard/drop receiver. Test-owned text only.
import QtQuick
import QtQuick.Controls
ApplicationWindow {
    id: root
    visible: true
    visibility: Window.Maximized
    width: 720
    height: 520
    title: "FNRDP host clipboard and drop test"
    property int drops: 0
    property string result: "No file drop received"
    DropArea {
        anchors.fill: parent
        z: 2
        onDropped: function(drop) {
            root.drops++;
            root.result = "Received " + drop.urls.length + " file(s)";
            console.warn("FNRDP_DROP", drop.urls);
            drop.acceptProposedAction();
        }
    }
    Column {
        anchors.fill: parent
        anchors.margins: 20
        spacing: 12
        Label { text: "FNRDP Host - clipboard and file drop test"; font.pixelSize: 23 }
        Label { text: "Paste HTML here. Drop a local file into the outlined area." }
        TextArea {
            id: editor
            width: parent.width
            height: 240
            textFormat: TextEdit.RichText
            selectByMouse: true
            wrapMode: TextEdit.Wrap
            focus: true
            onTextChanged: console.warn("FNRDP_RICH_PASTE", text)
        }
        Rectangle {
            width: parent.width
            height: 130
            color: "#263540"
            border.color: "#70bdd9"
            Label { anchors.centerIn: parent; text: root.result + " (" + root.drops + ")" }
            DropArea {
                anchors.fill: parent
                onDropped: function(drop) {
                    root.drops++;
                    root.result = "Received " + drop.urls.length + " file(s)";
                    console.warn("FNRDP_DROP", drop.urls);
                    drop.acceptProposedAction();
                }
            }
        }
    }
}
