import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// What the volume buttons bring up: one bar beside them for the volume in use, and from its dots every
// volume at once. The session gives it a window for each.
Item {
    id: vol
    visible: false
    property string helper: "/usr/lib/osmund/volume"
    property string current: ""        // the bar on show: ringer | media | call, or none
    property bool all: false           // every volume
    property bool silent: false
    property var levels: ({ ringer: 0, media: 0, call: 0, alarm: 0 })
    // A button was pressed, and this is where it left things
    function pressed(id, level) {
        vol.keep(id, level / 100);
        if (!vol.all) vol.current = id;
        away.restart();
    }
    function openAll() { vol.current = ""; vol.all = true; readProc.running = true; away.stop(); }
    function close() { vol.current = ""; vol.all = false; }
    function keep(id, level) { const n = Object.assign({}, vol.levels); n[id] = level; vol.levels = n; }

    // One change at a time while a finger moves, and always the last one
    property var due: null
    function move(id, level) { vol.keep(id, level); vol.due = { id: id, n: Math.round(level * 100) }; vol.send(); away.stop(); }
    function send() {
        if (setProc.running || vol.due === null) return;
        setProc.command = [vol.helper, "set", vol.due.id, String(vol.due.n)];
        vol.due = null;
        setProc.running = true;
    }
    function letGo() { if (!vol.all) away.restart(); }
    function flipSilent() { vol.setSilent(!vol.silent); vol.openAll(); }
    function setSilent(on) { vol.silent = on; silentProc.command = [vol.helper, "silent", on ? "on" : "off"]; silentProc.running = true; }
    Timer { id: away; interval: 2500; onTriggered: vol.current = "" }
    Process { id: setProc; onExited: (code, status) => vol.send() }
    Process { id: silentProc }
    Process {
        id: readProc
        running: true
        command: [vol.helper, "get"]
        stdout: StdioCollector { id: readOut }
        onExited: (code, status) => {
            try {
                const v = JSON.parse(readOut.text);
                vol.levels = { ringer: v.ringer / 100, media: v.media / 100, call: v.call / 100, alarm: (v.alarm || 0) / 100 };
                vol.silent = v.silent === true;
            } catch (e) {}
        }
    }
}
