import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// What the Bluetooth page, the pull-down and the keyboard share: the state that `bluetooth serve` keeps, and asking
// it things. It shows nothing itself. Names in here come from strangers' devices, already cut short and cleaned.
Item {
    id: radio
    visible: false
    property string helper: Quickshell.env("OSMUND_BLUETOOTH_HELPER") || "/usr/lib/osmund/bluetooth"
    property bool loaded: false
    property var now: radio.nothing
    readonly property var nothing: ({ present: false, on: false, name: "", page: false, searching: false, devices: [], near: [], ask: null, note: { id: 0, text: "" },
                                      playing: false, keyboard: false, outputs: [], speakers: null, set: { answers: true, keys_too: false } })
    // The page is open, on an unlocked phone with its screen on. Only then can the phone be found, and pair
    property bool open: false
    onOpenChanged: radio.ask({ cmd: "page", on: radio.open })

    Timer { interval: 500; repeat: true; running: !radio.loaded; onTriggered: file.reload() }
    FileView {
        id: file
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/bluetooth.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { let s = null; try { s = JSON.parse(text()); } catch (e) {} if (s && s.devices) radio.heard(s); }
    }
    function heard(s) {
        radio.now = s;
        // One that has started again doesn't know yet
        if (!radio.loaded && radio.open) radio.ask({ cmd: "page", on: true });
        radio.loaded = true;
    }
    // The service belongs to the shell. If it stops, nothing can pair, and it starts again.
    Process { id: service; running: true; command: [radio.helper, "serve"]; onExited: (code, status) => { radio.loaded = false; radio.now = radio.nothing; again.restart(); } }
    Timer { id: again; interval: 3000; onTriggered: service.running = true }

    PhoneAsk { id: line; helper: radio.helper }
    function ask(request, done) { line.ask(request, done); }
    function power(on) { radio.ask({ cmd: "power", on: on }); }
}
