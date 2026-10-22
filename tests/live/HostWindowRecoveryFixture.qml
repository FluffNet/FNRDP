import QtQuick
import QtQuick.Controls

ApplicationWindow {
    width: 420
    height: 300
    visible: true
    title: "FNRDP recovery test - first application"
    color: "#233448"
    Label {
        anchors.centerIn: parent
        text: "First application\nKeep both applications reachable"
        color: "white"
        horizontalAlignment: Text.AlignHCenter
    }
    ApplicationWindow {
        width: 420
        height: 300
        visible: true
        title: "FNRDP recovery test - second application"
        color: "#365337"
        Label {
            anchors.centerIn: parent
            text: "Second application\nMove back when its monitor disappears"
            color: "white"
            horizontalAlignment: Text.AlignHCenter
        }
    }
}
