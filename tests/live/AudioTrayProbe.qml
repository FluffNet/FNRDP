// Read-only QA: use the installed tray's own model and filtering policy.
// No audio streams are opened and no microphone samples are captured.
import QtQuick
import QtQml.Models
import org.kde.plasma.private.volume

Item {
    SourceModel { id: sources }
    SinkModel { id: sinks }
    PulseObjectFilterModel {
        id: inputs
        sourceModel: sources
        filterOutInactiveDevices: true
        filterVirtualDevices: true
    }
    PulseObjectFilterModel {
        id: outputs
        sourceModel: sinks
        filterOutInactiveDevices: true
        filterVirtualDevices: true
    }
    property var devices: []
    Instantiator {
        model: inputs
        delegate: QtObject {
            property var device: model.PulseObject
            Component.onCompleted: devices.push(device)
        }
    }
    Timer {
        interval: 1200
        running: true
        onTriggered: {
            const result = {
                inputCount: inputs.count,
                outputCount: outputs.count,
                inputs: devices.map(d => ({name: d.name, description: d.description, virtual: d.virtualDevice}))
            }
            console.log("FNRDP_AUDIO_TRAY", JSON.stringify(result))
            Qt.quit()
        }
    }
}
