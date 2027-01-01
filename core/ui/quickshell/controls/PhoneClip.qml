import Quickshell.Io
import QtQuick
import qs.theme

// The clipboard, for picking text: the only file that knows how it is reached. osmund-keys keeps it while the
// session runs; without that, wl-clipboard does.
Item {
    id: clip
    visible: false
    property string held: ""           // what could be pasted. Empty when it isn't text
    readonly property bool ours: Theme.keys !== null
    function linked() { return Theme.keys !== null && Theme.keys.ready; }

    // `secret` keeps it out of the recent copies and marks it for other programs
    function copy(text, secret) {
        clip.held = text;
        if (clip.linked()) { Theme.keys.copy(text, secret === true); return; }
        copier.stdinText = text;
        copier.running = true;
    }
    // Looks again. With osmund-keys there is no need, as it says when something changes
    function look() { if (clip.linked()) clip.held = Theme.keys.clip; else if (!paster.running) paster.running = true; }
    Connections { target: Theme; function onKeysClips() { clip.held = Theme.keys.clip; } }

    Process { id: copier; property string stdinText: ""; command: ["wl-copy", "--type", "text/plain;charset=utf-8"]; onExited: (code, status) => copier.stdinText = "" }
    Process { id: paster; command: ["wl-paste", "--no-newline", "--type", "text"]; stdout: StdioCollector { id: got } onExited: (code, status) => clip.held = code === 0 ? got.text : "" }
}
