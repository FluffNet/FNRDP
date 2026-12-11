// Disposable Mac interoperability fixture. Contains only test data.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
ApplicationWindow {
    id: root
    visible: true
    visibility: Window.FullScreen
    width: 1000; height: 650
    title: "FNRDP Mac interoperability test"
    color: "#20272d"
    property int clicks: 0
    property bool moving: true
    property string lastKey: ""
    property string machine: Qt.application.arguments.slice(-1)[0]
    ColumnLayout {
        anchors.fill: parent; anchors.margins: 32; spacing: 16
        Label { text: "FNRDP - Mac interoperability"; font.pixelSize: 28; color: "white" }
        Label { text: root.machine + " - " + root.width + " x " + root.height; color: "#8ed5ff"; font.pixelSize: 20 }
        Rectangle {
            Layout.fillWidth: true; height: 64; color: "#11171c"; clip: true
            Rectangle {
                width: 64; height: 64; color: "#e7578c"
                NumberAnimation on x { from: 0; to: root.width - 128; duration: 3000; loops: Animation.Infinite; running: root.moving }
            }
        }
        Label { text: "Unicode: English / עברית / Ελληνικά / 日本語 / 😀"; color: "white"; font.pixelSize: 20 }
        TextArea {
            id: editor
            Layout.fillWidth: true; Layout.fillHeight: true
            selectByMouse: true; focus: true; textFormat: TextEdit.RichText
            placeholderText: "Paste test text or HTML here"
            Keys.onPressed: event => { root.lastKey = "Key " + event.key + ", modifiers 0x" + event.modifiers.toString(16); event.accepted = false; }
            onTextChanged: console.warn("FNRDP_MAC_TEXT", text)
        }
        RowLayout {
            Button { text: "Pointer clicks: " + root.clicks; onClicked: { root.clicks++; console.warn("FNRDP_MAC_CLICK", root.clicks); } }
            Button { text: root.moving ? "Pause motion" : "Resume motion"; onClicked: root.moving = !root.moving }
            ComboBox { model: ["Menu redraw test", "Second item", "Third item"] }
            Button { text: "Paste clipboard"; onClicked: { editor.forceActiveFocus(); editor.paste(); } }
            Button { text: "Copy text"; onClicked: { editor.forceActiveFocus(); editor.selectAll(); editor.copy(); } }
        }
        Rectangle {
            Layout.fillWidth: true; height: 64; color: "#263a48"; border.color: "#8ed5ff"
            Label { id: dropResult; anchors.centerIn: parent; text: "File drop test target"; color: "white" }
            DropArea { anchors.fill: parent; onDropped: drop => { dropResult.text = "Received " + drop.urls.length + " file(s)"; console.warn("FNRDP_MAC_DROP", drop.urls); drop.acceptProposedAction(); } }
        }
        Label { text: root.lastKey || "Resize / fullscreen / input / clipboard / redraw / reconnect"; color: "#bbc7d0" }
    }
}
