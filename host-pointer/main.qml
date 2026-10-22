import QtQuick
import org.kde.kwin
import "native" as Native

Item {
    id: root
    // Stop this exact script object. A name-based asynchronous unload can
    // otherwise destroy its replacement during a fast reconnect.
    Native.PointerObserver { id: observer; onIdle: observer.stopOwner(root) }
    Component.onCompleted: console.log("FNRDP pointer observer available:", observer.available)
    // Handle a host that dies between loading the adapter and opening its
    // status connection. No timer remains once the bootstrap check completes.
    Timer { interval: 3000; running: true; onTriggered: if (!observer.hasPeers()) observer.stopOwner(root) }
}
