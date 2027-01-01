import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// The AI app's line to `osmund-assistant`: what it asks goes in on stdin, and every change comes as a line while the
// app is open. It shows nothing itself. Nothing here can answer a card: that is the assistant's own sheet.
Item {
    id: link
    visible: false
    property string helper: Quickshell.env("OSMUND_ASSISTANT_HELPER") || "/usr/lib/osmund/assistant"
    property bool open: false          // the app is on the screen

    property bool loaded: false
    property var phone: []             // the threads here, as a tree
    property var computer: []          // and on the computer
    property var pc: ({ state: "none", name: "", seen: 0, note: "", waits: 0, no_project: true })
    property string find: ""
    property bool settled: false
    property bool keep: true
    property var head: ({ id: "" })    // the thread that is open
    property var ways: ({ phone: [], computer: [], projects: [], first: { provider: "", model: "", account: "", effort: "" }, first_label: "", first_model: "", plans: true, screen: false, rules: [] })
    property var tray: ({ files: [], ids: [], busy: false, note: "" })
    property var setup: null
    property var changes: null         // what a thread on the computer changed
    signal linesCame(var part)
    signal rowsOpened(var rows)
    signal rowsCame(int from, var rows)
    signal said(string text)

    PhoneAsk { id: asker; helper: link.helper }
    // `done` gets the reply and the request: our engine forgets the variables around a function that runs later
    function ask(what, more, done) { asker.ask(Object.assign({ cmd: "ai", do: what }, more || {}), done || link.replied); }
    function replied(r, asked) { if (!r.ok) link.said(r.error); }
    function other(request, done) { asker.ask(request, done || link.replied); }

    onOpenChanged: link.ask("look", { on: link.open })
    Process {
        id: line
        running: link.open
        command: [link.helper, "ai-watch"]
        stdout: SplitParser { onRead: text => { let e = null; try { e = JSON.parse(text); } catch (err) {} if (e) link.heard(e); } }
        onExited: (code, status) => { if (link.open) again.restart(); }
    }
    Timer { id: again; interval: 1000; onTriggered: if (link.open) line.running = true }
    function heard(e) {
        const k = e.e;
        if (k === "rows") { if (e.id === link.head.id) link.rowsCame(e.from, e.rows); }
        else if (k === "head") link.head = e;
        else if (k === "open") { const rows = e.rows; delete e.rows; link.head = e; link.rowsOpened(rows); }
        else if (k === "list") { link.phone = e.phone; link.computer = e.computer; link.pc = e.link; link.find = e.find; link.settled = e.settled; link.keep = e.keep; }
        else if (k === "ways") { link.ways = e; link.loaded = true; }
        else if (k === "tray") link.tray = e;
        else if (k === "setup") link.setup = e.setup;
        else if (k === "changes") link.changes = e;
        else if (k === "lines") link.linesCame(e);
        else if (k === "say") link.said(e.text);
    }
}
