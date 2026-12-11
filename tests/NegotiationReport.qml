// Render measured negotiation evidence with Qt only.
// Place negotiation.json beside this file and run it with the Qt 6 qml tool.
// QML_XHR_ALLOW_FILE_READ=1 /usr/lib/qt6/bin/qml -f tests/NegotiationReport.qml
// Writes negotiation.png beside this file.
import QtQuick
import QtQuick.Window

Window {
    id: window
    width: 1280
    height: 920
    visible: true
    title: "FNRDP negotiation evidence"
    property var report: ({ servers: [], traces: [] })
    Rectangle {
        id: panel
        anchors.fill: parent
        color: "#161a20"
        Column {
            anchors.fill: parent
            anchors.margins: 36
            spacing: 22
            Text { text: "FNRDP - measured security negotiation"; color: "#f5f7fa"; font.pixelSize: 30; font.bold: true }
            Text { text: window.report.subtitle || ""; color: "#adb8c8"; font.pixelSize: 16 }
            Row {
                spacing: 24
                Repeater {
                    model: window.report.servers
                    Rectangle {
                        required property var modelData
                        width: 592
                        height: 334
                        color: "#222934"
                        radius: 12
                        Column {
                            anchors.fill: parent
                            anchors.margins: 22
                            spacing: 15
                            Text { text: modelData.name; color: "#f5f7fa"; font.pixelSize: 24; font.bold: true }
                            Text { text: modelData.address; color: "#adb8c8"; font.pixelSize: 16 }
                            Row { spacing: 14
                                Text { width: 280; text: "Client offer"; color: "#adb8c8"; font.pixelSize: 15 }
                                Text { text: "Server response"; color: "#adb8c8"; font.pixelSize: 15 }
                            }
                            Repeater {
                                model: modelData.rows
                                Row {
                                    required property var modelData
                                    spacing: 14
                                    Text { width: 280; text: modelData.offer; color: "#eef2f7"; font.pixelSize: 16 }
                                    Text { text: modelData.response; color: modelData.ok ? "#65dea1" : "#f4bd69"; font.pixelSize: 16 }
                                }
                            }
                        }
                    }
                }
            }
            Text { text: "Full FNRDP connection attempts"; color: "#f5f7fa"; font.pixelSize: 23; font.bold: true }
            Repeater {
                model: window.report.traces
                Rectangle {
                    required property var modelData
                    width: 1208
                    height: 105
                    color: "#10141a"
                    radius: 8
                    Column { anchors.fill: parent; anchors.margins: 16; spacing: 12
                        Text { text: modelData.name; color: "#89b9ff"; font.pixelSize: 17; font.bold: true }
                        Text { text: modelData.text; color: "#e1e8f0"; font.family: "monospace"; font.pixelSize: 15 }
                    }
                }
            }
            Text { width: 1208; text: window.report.note || ""; color: "#adb8c8"; font.pixelSize: 16; wrapMode: Text.WordWrap }
            Text { text: "Qt-rendered report from real handshake responses and FNRDP trace logs."; color: "#8190a3"; font.pixelSize: 14 }
        }
    }
    Component.onCompleted: {
        const request = new XMLHttpRequest();
        request.open("GET", Qt.resolvedUrl("negotiation.json"), false);
        request.send();
        report = JSON.parse(request.responseText);
        capture.start();
    }
    Timer {
        id: capture
        interval: 500
        onTriggered: panel.grabToImage(function(result) {
            const path = decodeURIComponent(Qt.resolvedUrl("negotiation.png").toString().replace(/^file:\/\//, ""));
            if (!result.saveToFile(path)) throw new Error("Report screenshot failed");
            Qt.quit();
        });
    }
}
