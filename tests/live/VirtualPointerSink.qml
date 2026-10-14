// Disposable target window for the test VM's additional KRDP virtual output.
import QtQuick
import QtQuick.Window

PointerSink {
    id: fixture
    visibility: Window.Windowed
    property string targetOutputName: ""
    property string physicalOutputName: "Virtual-1"
    Component.onCompleted: {
        // QGuiApplication supplies this runtime extension; Qt 6.12 lint metadata omits it.
        // qmllint disable missing-property
        const output = Qt.application.screens.find(s => targetOutputName
            ? s.name === targetOutputName
            : s.name.startsWith("Virtual-") && s.name !== physicalOutputName);
        // qmllint enable missing-property
        if (!output)
            throw new Error("Requested test output missing");
        screen = output;
        x = output.virtualX;
        y = output.virtualY;
        showFullScreen();
        requestActivate();
    }
}
