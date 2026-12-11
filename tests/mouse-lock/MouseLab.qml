import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window

ApplicationWindow {
    id: root
    objectName: "mouseLabWindow"
    visible: true
    width: 1280; height: 800
    title: "FNRDP Mouse Lab"
    color: "#121d2d"
    property var reading: ({locked:false, requested:false, yaw:0, pitch:0, dx:0, dy:0, events:0, distance:0})
    property real sensitivity: 0.035
    function send(op, extra) {
        const request = {op:op, width:scene.width, height:scene.height, focused:root.active, sensitivity:sensitivity};
        if (extra) Object.assign(request, extra);
        reading = mouseLab.exchange(request);
        scene.requestPaint();
    }
    function release() { send("release"); }
    onActiveChanged: if (!active) release()
    onClosing: release()
    Component.onCompleted: {
        if (Qt.application.arguments.indexOf("--fullscreen") >= 0) showFullScreen();
        scene.forceActiveFocus();
        requestActivate();
    }
    Component.onDestruction: mouseLab.exchange({op:"release"})
    FrameAnimation { running: root.visible; onTriggered: root.send("tick") }
    Timer {
        interval:1000;running:Qt.application.arguments.indexOf("--check-lock") >= 0
        onTriggered: root.send("capture")
    }
    Timer {
        interval:1000;repeat:true;running:Qt.application.arguments.indexOf("--report") >= 0
        onTriggered: console.log("MOUSE_LAB_READING",JSON.stringify({locked:root.reading.locked,
            requested:root.reading.requested,available:root.reading.available,yaw:root.reading.yaw,
            pitch:root.reading.pitch,events:root.reading.events,distance:root.reading.distance,
            rawX:root.reading.rawX,rawY:root.reading.rawY}))
    }

    Canvas {
        id: scene
        anchors.fill: parent
        focus: true
        onPaint: {
            const ctx = getContext("2d");
            ctx.fillStyle = "#121d2d"; ctx.fillRect(0,0,width,height);
            const data = root.reading.scene;
            if (!data) return;
            ctx.lineWidth = 1; ctx.strokeStyle = "#334a61";
            ctx.beginPath();
            for (const line of data.lines) {ctx.moveTo(line[0][0],line[0][1]);ctx.lineTo(line[1][0],line[1][1]);}
            ctx.stroke();
            for (const face of data.faces) {
                ctx.beginPath(); ctx.moveTo(face.points[0][0],face.points[0][1]);
                for (let i=1;i<face.points.length;++i) ctx.lineTo(face.points[i][0],face.points[i][1]);
                ctx.closePath();ctx.fillStyle=face.color;ctx.fill();ctx.strokeStyle="#ffffff40";ctx.stroke();
            }
        }
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Escape) root.release();
            else if (event.key === Qt.Key_F11) root.visibility = root.visibility === Window.FullScreen ? Window.Windowed : Window.FullScreen;
            else if (!event.isAutoRepeat) root.send("key",{key:event.key,down:true});
            event.accepted=true;
        }
        Keys.onReleased: event => {if (!event.isAutoRepeat) root.send("key",{key:event.key,down:false});event.accepted=true;}
        MouseArea {
            anchors.fill: parent
            cursorShape: root.reading.locked ? Qt.BlankCursor : Qt.ArrowCursor
            onClicked: {scene.forceActiveFocus();root.send("capture");}
        }
    }
    Rectangle {anchors.centerIn: parent;width:20;height:2;color:"white";opacity:0.9}
    Rectangle {anchors.centerIn: parent;width:2;height:20;color:"white";opacity:0.9}

    Rectangle {
        anchors {left:parent.left;top:parent.top;margins:24}
        width: Math.min(430,root.width-48); height: details.implicitHeight+32
        radius:12;color:"#e61b2b3b";border.color:"#44586b"
        ColumnLayout {
            id: details
            anchors {left:parent.left;right:parent.right;top:parent.top;margins:16}
            spacing:8
            Label {text:"FNRDP Mouse Lab";font.pixelSize:24;font.bold:true;color:"white"}
            Label {text:root.reading.locked ? "Application lock active - move to look around" : root.reading.requested ? "Waiting for pointer focus" : "Click the scene to lock the mouse";color:root.reading.locked?"#8de3ba":"#d9e5ef";wrapMode:Text.WordWrap;Layout.fillWidth:true}
            Label {text:"Escape releases the mouse. F11 toggles fullscreen.\nWASD or arrow keys move. Win+Alt+M releases FNRDP's local mouse lock.";color:"#aebfcf";wrapMode:Text.WordWrap;Layout.fillWidth:true}
            Rectangle {Layout.fillWidth:true;height:1;color:"#44586b"}
            Label {text:"Yaw: "+Number(root.reading.yaw).toFixed(1)+"°    Pitch: "+Number(root.reading.pitch).toFixed(1)+"°";color:"white"}
            Label {text:"Relative motion: "+root.reading.dx+", "+root.reading.dy+"\nMotion batches: "+root.reading.events+"    Distance: "+Number(root.reading.distance).toFixed(0);color:"#aebfcf"}
            RowLayout {
                Label {text:"Sensitivity: "+root.sensitivity.toFixed(3)+"° / count";color:"#aebfcf"}
                Slider {from:0.005;to:0.12;stepSize:0.005;value:0.035;Layout.fillWidth:true;onMoved:root.sensitivity=value}
            }
            RowLayout {
                Button {text:root.reading.locked?"Release mouse":"Lock mouse";onClicked:{scene.forceActiveFocus();root.send(root.reading.locked?"release":"capture");}}
                Button {text:"Reset camera";onClicked:{root.send("reset");scene.forceActiveFocus();}}
            }
            Label {text:"Real Wayland relative motion. No cursor recentering.\nThis is an input test, not a graphics benchmark.";font.pixelSize:11;color:"#8ca1b4";wrapMode:Text.WordWrap;Layout.fillWidth:true}
        }
    }
}
