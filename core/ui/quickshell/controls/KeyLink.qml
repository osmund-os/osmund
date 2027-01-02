import Quickshell
import Quickshell.Io
import QtQuick
import qs.theme

// The keyboard's line to /usr/lib/osmund/keyboard (osmund-keys): one program that runs as long as the shell.
// What is pressed goes to it in a small file in the session's private folder in memory, each thing with a
// number, and the file is emptied as soon as it says it is done. What it says back comes on its output.
// The session makes one and puts it in Theme.keys. Without it, as during setup, keys still type into the shell's own boxes.
Item {
    id: link
    visible: false
    readonly property string helper: Quickshell.env("OSMUND_KEYBOARD_HELPER") || "/usr/lib/osmund/keyboard"
    property bool ready: false

    // The box that is typed into, as the program sees it
    property bool on: false            // a program wants typing
    property int asked: 0              // goes up each time one asks
    property bool local: false         // what follows is about one of the shell's own boxes
    property string kind: "text"
    property string enter: ""
    property bool lines: false
    property bool secret: false
    property bool caps: false
    property var words: []
    property bool feel: false          // a key can be felt or heard, so the program is told when one goes down
    property bool fixing: false        // a space puts the first word in place of what was typed
    property string typed: ""

    // Voice typing. osmund-keys runs it, and ends it when the box goes or turns out to be private. `busy` is the
    // session's: on a locked or dark phone, or in a call, nobody may be listened to
    property bool talks: false         // it would work in this box
    property var talk: null            // while it listens: { level, so_far, ending }
    property string trouble: ""        // why it ended by itself
    property bool busy: false
    onBusyChanged: { if (link.busy) link.hush(); Theme.keysHeard(); }
    function listen() { if (!link.busy) link.send({ op: "talk" }); }
    function listened() { link.send({ op: "talk", on: false }); }
    function hush() { if (link.talk) link.send({ op: "hush" }); }

    // Boards hear through Theme, which is there before any of them
    signal heard()

    // The clipboard. Recent copies, the newest first, are only in memory, for an hour; what is copied in a private box
    // isn't among them. Theme.keysClips() says when any of it changed
    // Whether our engine can draw emoji: a face is about 1.2 times as wide as its size, the sign for a missing letter is not.
    // Looked at once and thrown away, as the engine measures such a thing again with every change
    property bool drawsEmoji: Quickshell.env("OSMUND_KEYBOARD_EMOJI") === "on"
    Loader {
        id: probe
        active: true
        sourceComponent: Component { TextMetrics { text: "😀"; font.family: "Noto Color Emoji"; font.pixelSize: 40 } }
    }
    Timer { running: true; interval: 500; onTriggered: { const w = probe.item ? probe.item.width : 0; if (w > 38 && w < 60) link.drawsEmoji = true; probe.active = false; link.heard(); Theme.keysHeard(); } }
    property var emoji: []
    property var emojiGroups: []
    property var emojiRecent: []
    property var clips: []
    property string clip: ""
    // A pulse of the vibrator for any touch: at most 60 ms and 60 percent, and nothing on a phone without one
    function buzz(ms, strength) { link.send({ op: "buzz", ms: ms, strength: strength }); }
    function copy(text, secret) { link.send({ op: "copy", text: text, secret: secret === true }); }
    // Into what is typed into now: a program, or the box of the keyboard that shows
    function paste(text) { link.send(text === undefined ? { op: "paste" } : { op: "paste", text: text }); }

    property int last: 0
    property var waiting: []
    function send(op) {
        if (!link.ready) return;
        link.last += 1;
        op.n = link.last;
        link.waiting = link.waiting.concat([op]);
        link.put();
    }
    function put() {
        queue.setText(link.waiting.length > 0 ? JSON.stringify({ ops: link.waiting }) : "{}");
        // The shell writes files when it next looks at one. This makes it look now
        nudge.reload();
    }
    FileView { id: queue; path: Quickshell.env("XDG_RUNTIME_DIR") + "/keyboard-queue.json"; printErrors: false }
    // A path whose changes our engine doesn't follow: on /dev/null it would wake for every program that throws words away
    FileView { id: nudge; path: "/proc/self/comm"; printErrors: false }

    function hear(line) {
        let s = null;
        try { s = JSON.parse(line); } catch (e) { return; }
        if (s.edit) { Theme.keysEdited(s.edit.erase, s.edit.text); return; }
        if (s.emoji) { link.emoji = s.emoji; link.emojiGroups = s.groups; link.emojiRecent = s.recent; Theme.keysEmoji(); return; }
        if (s.found) { Theme.keysFound(s.asked, s.found); return; }
        if (s.clips) { link.clips = s.clips; link.clip = s.clip; Theme.keysClips(); return; }
        if (s.press) { for (let i = 0; i < s.press.times; i++) Theme.keysPressed(s.press.key); return; }
        if (!link.ready) { link.last = 0; link.waiting = []; link.ready = true; }
        link.local = s.local;
        link.kind = s.kind;
        link.enter = s.enter;
        link.lines = s.lines;
        link.secret = s.private;
        link.caps = s.caps;
        link.fixing = s.fixing;
        link.feel = s.feel === true;
        link.typed = s.typed;
        link.talks = s.talks === true;
        link.talk = s.talk || null;
        link.trouble = s.trouble || "";
        if (s.words.join("\n") !== link.words.join("\n")) link.words = s.words;
        link.asked = s.asked;
        link.on = s.on;
        if (link.waiting.length > 0) {
            const left = link.waiting.filter(w => w.n > s.done);
            if (left.length !== link.waiting.length) { link.waiting = left; if (left.length === 0) link.put(); }
        }
        link.heard(); Theme.keysHeard();
    }
    Process {
        id: typist
        running: true
        command: [link.helper]
        stdout: SplitParser { onRead: data => link.hear(data) }
        onExited: (code, status) => { link.ready = false; link.on = false; link.talk = null; link.talks = false; link.waiting = []; if (link.tries < 20) again.restart(); }
    }
    property int tries: 0
    Timer { id: again; interval: 1000; onTriggered: { link.tries += 1; typist.running = true; } }

    // ---- What Settings chose
    property var set: ({})
    readonly property real size: link.set.size || 1
    readonly property string hand: link.set.hand || ""          // "left" or "right": all keys on that side
    readonly property string layout: link.set.layout || "gb"
    readonly property bool digits: link.set.digits !== false       // a row of numbers over the letters
    readonly property bool suggestions: link.set.suggestions !== false
    readonly property string path: (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/osmund/keyboard.json"
    FileView {
        id: chosen
        path: link.path
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { link.set = JSON.parse(text()); } catch (e) {} link.heard(); Theme.keysHeard(); }
    }
    function choose(what) {
        link.set = Object.assign({}, link.set, what);
        chosen.setText(JSON.stringify(link.set, null, 2) + "\n");
        nudge.reload();
        link.heard(); Theme.keysHeard();
    }
}
