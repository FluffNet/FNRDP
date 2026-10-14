// Disposable full-screen target for resolution-change pointer tests.
import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: testWindow
    visible: true
    visibility: Window.FullScreen
    title: "FNRDP pointer test"
    GridLayout {
        anchors.fill: parent
        columns: 3
        rows: 3
        columnSpacing: 0
        rowSpacing: 0
        Repeater {
            model: 9
            Button {
                required property int index
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: testWindow.width / 3
                Layout.preferredHeight: testWindow.height / 3
                text: "Target " + index + "\n" + testWindow.width + " x " + testWindow.height
                property int clicks: 0
                contentItem: Text {
                    text: parent.text + "\nClicks: " + parent.clicks
                    font: parent.font
                    color: "black"
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
                font.pixelSize: 28
                onClicked: { clicks++; console.warn("FNRDP_POINTER", index, testWindow.width, testWindow.height) }
            }
        }
    }
}
