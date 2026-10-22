// Disposable live fixture. Its process and contents must survive link recovery.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
ApplicationWindow {
    visible: true
    width: 800
    height: 500
    title: "FNRDP session recovery - " + Qt.application.arguments.slice(-1)[0]
    property int clicks: 0
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 24
        spacing: 16
        Label { text: "FNRDP session recovery"; font.pixelSize: 28 }
        Label { text: "Account: " + Qt.application.arguments.slice(-1)[0]; font.pixelSize: 20 }
        Label { text: "This application stays open during network interruptions."; wrapMode: Text.Wrap; Layout.fillWidth: true }
        TextField {
            Layout.fillWidth: true
            placeholderText: "Type here after reconnecting"
            onTextChanged: console.warn("RECOVERY_TEXT", text)
        }
        Button {
            text: "Test pointer - clicks: " + clicks
            onClicked: { clicks++; console.warn("RECOVERY_CLICK", clicks); }
        }
        Label { text: "Keyboard, pointer and the existing desktop should remain usable."; wrapMode: Text.Wrap; Layout.fillWidth: true }
        Item { Layout.fillHeight: true }
    }
}
