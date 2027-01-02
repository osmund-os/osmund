import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// Notifications, as the card, the pull-down, the lock screen and Settings share them: the state that
// `notify watch` keeps, and asking /usr/lib/osmund/notify to do things. It shows nothing itself.
// What a notification says is somebody else's words: shown as plain text, and never given to the assistant.
Item {
    id: notes
    visible: false
    property string helper: Quickshell.env("OSMUND_NOTIFY_HELPER") || "/usr/lib/osmund/notify"

    property bool loaded: false
    property var groups: []            // by app, newest first: { key, name, icon, glyph, notes }
    property int many: 0
    property var lock: ({ how: "names", rows: [], more: 0 })
    property var quiet: ({ on: false, hours: false, from: "22:00", to: "07:00" })
    property var apps: []              // every app that ever sent one: { key, name, icon, glyph, how }
    property var dots: ({})            // apps with something to see, for home
    property int seen: -1
    signal arrived(var note)           // it may drop in
    signal changed()

    Timer { interval: 500; repeat: true; running: !notes.loaded && notes.tries < 40; onTriggered: { notes.tries += 1; file.reload(); } }
    property int tries: 0
    FileView {
        id: file
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/notifications.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { let s = null; try { s = JSON.parse(text()); } catch (e) {} if (s && s.groups) notes.heard(s); }
    }
    function heard(s) {
        const all = [], dots = {};
        for (let i = 0; i < s.groups.length; i++) {
            if (!s.groups[i].notes[0].own || s.groups[i].key === "files") dots[s.groups[i].key] = -1;
            for (let k = 0; k < s.groups[i].notes.length; k++) all.push(s.groups[i].notes[k]);
        }
        notes.groups = s.groups;
        notes.many = all.length;
        notes.lock = s.lock;
        notes.quiet = s.quiet;
        notes.apps = s.apps;
        notes.dots = dots;
        // What was there when the shell started is no news
        const from = notes.seen < 0 ? s.seq : notes.seen;
        notes.seen = s.seq;
        notes.loaded = true;
        notes.changed();
        const fresh = all.filter(n => n.seq > from).sort((a, b) => a.seq - b.seq);
        for (let i = 0; i < fresh.length; i++) notes.arrived(fresh[i]);
    }
    function find(id) {
        for (let i = 0; i < notes.groups.length; i++) {
            const n = notes.groups[i].notes.find(n => n.id === id);
            if (n) return n;
        }
        return null;
    }
    // The service belongs to the shell. If it stops, it starts again.
    Process { id: watcher; running: true; command: [notes.helper, "watch"]; onExited: (code, status) => watchAgain.restart() }
    Timer { id: watchAgain; interval: 3000; onTriggered: watcher.running = true }

    PhoneAsk { id: line; helper: notes.helper }
    function ask(request, done) { line.ask(request, done); }
    function away(id) { notes.ask({ cmd: "away", id: id }); }
    function clear(key) { notes.ask(key ? { cmd: "clear", app: key } : { cmd: "clear" }); }
    function act(id, action) { notes.ask({ cmd: "act", id: id, action: action, unlocked: true }); }
    function set(name, value, app) { notes.ask({ cmd: "set", name: name, value: value, app: app || "" }); }
    function look() { if (notes.loaded) notes.ask({ cmd: "look" }); }
    function setQuiet(on) { notes.quiet = Object.assign({}, notes.quiet, { on: on }); notes.set("quiet", on); }

    // ---- The phone's own. Each source says what it has now, again and again; the service knows what is new.
    // The first time it is only told what was there, and nothing drops in
    property var have: ({})
    property var told: ({})
    property var late: []
    property int again: 0
    function own(key, items) {
        const now = JSON.stringify(items);
        if (notes.have[key] === now) return;
        notes.have[key] = now;
        notes.again = 0;
        notes.say(key);
    }
    function say(key) {
        notes.ask({ cmd: "own", app: key, items: JSON.parse(notes.have[key]), fresh: notes.told[key] === true }, (r, asked) => {
            if (r.ok) notes.told[asked.app] = true;
            else if (notes.late.indexOf(asked.app) < 0) notes.late = notes.late.concat([asked.app]);
        });
    }
    // The service was not up yet
    Timer {
        interval: 1000
        running: notes.late.length > 0 && notes.again < 20
        onTriggered: { const l = notes.late; notes.again += 1; notes.late = []; l.forEach(k => notes.say(k)); }
    }
    function add(key, n) { notes.ask({ cmd: "add", app: key, n: n }); }

    function texts(threads) {
        return threads.filter(t => t.unread > 0).map(t => {
            const said = (t.messages || []).filter(m => !m.out), last = t.last.out && said.length > 0 ? said[said.length - 1] : t.last;
            return { tag: String(t.key), stamp: String(last.id), title: String(t.name || t.number), body: last.picture ? "Picture message" : String(last.text || ""), count: t.unread, opens: String(t.number), at: last.at };
        });
    }
    // The newest calls that were missed, as many as nobody has seen. One line for each caller
    function calls(recents, missed) {
        const out = [];
        let left = missed;
        for (let i = 0; i < recents.length && left > 0; i++) {
            const c = recents[i];
            if (c.kind !== "missed") continue;
            const n = Math.min(left, c.count), key = String(c.key || "hidden"), had = out.find(o => o.tag === key);
            left -= n;
            if (had) { had.count += n; had.title = had.count + " missed calls"; continue; }
            out.push({ tag: key, stamp: String(c.id) + " " + c.count, title: n === 1 ? "Missed call" : n + " missed calls", body: String(c.name || c.number || "Hidden number"), count: n, opens: "", at: c.ended || c.started });
        }
        return out;
    }
    function alarms(missed) {
        return missed.map(m => ({ tag: String(m.at) + m.label, stamp: "1", title: (m.kind === "timer" ? "Missed timer" : "Missed alarm") + (m.time ? ", " + m.time : ""), body: [m.label, m.rang ? "" : "The phone was off"].filter(t => t !== "").join(". "), count: 1, at: Math.floor(m.at / 1000) }));
    }

    // "now", "5 min", "14:05", "Mon"
    function when(at) {
        const s = Math.floor((Date.now() - at) / 1000), d = new Date(at);
        if (s < 60) return "now";
        if (s < 3600) return Math.floor(s / 60) + " min";
        return s < 86400 ? Qt.formatTime(d, "HH:mm") : Qt.formatDate(d, "ddd");
    }
}
