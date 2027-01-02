import Quickshell
import QtQuick
import qs.controls
import qs.home
import qs.panels
import qs.theme

// Notes: a list, and a page to write on. Each note is a file in Documents, Notes, and its lines are what is in it: one
// that begins with "- [ ]" has a box to tick. Everything is kept a moment after it is written.
Item {
    id: book
    objectName: "phone-notes"
    Accessible.role: Accessible.Pane
    Accessible.name: "Notes"

    property var notes: []
    property bool loaded: false
    property bool open: false          // a note, not the list
    property var sheet: null           // { title, items, note }

    function asked(what) { if (what !== "") book.show(what); }
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (book.sheet) { book.sheet = null; return true; }
        if (book.typing) { book.typing = false; return true; }
        if (book.open) { book.close(); return true; }
        if (find.text !== "") { find.text = ""; return true; }
        return false;
    }
    onVisibleChanged: book.shown()
    Component.onCompleted: book.shown()
    function shown() { if (book.visible) book.list(); else { picker.end(); book.typing = false; book.sheet = null; if (book.open) book.put(true); } }

    PhoneAsk { id: line; helper: Everyday.helper }
    function list() { line.ask({ app: "notes", cmd: "list", find: find.text }, (r, asked) => { if (!r.ok) { toast.say(r.error); return; } if (asked.find !== find.text) return; book.notes = r.notes; book.loaded = true; }); }
    function changed() { book.list(); Everyday.notes += 1; }
    Timer { id: letters; interval: 140; onTriggered: book.list() }

    // ---- The list
    function when(at) {
        const d = new Date(at * 1000), now = new Date();
        if (Qt.formatDate(d, "yyyyMMdd") === Qt.formatDate(now, "yyyyMMdd")) return Qt.formatTime(d, "HH:mm");
        return Qt.formatDate(d, d.getFullYear() === now.getFullYear() ? "d MMM" : "d MMM yyyy");
    }
    readonly property var rows: {
        const out = [], pinned = book.notes.some(n => n.pinned);
        let part = "";
        for (const n of book.notes) {
            const at = n.pinned ? "Pinned" : "Notes";
            if (pinned && at !== part) { part = at; out.push({ head: at }); }
            out.push({ key: n.name, name: n.name, title: n.title || "No title", sub: (n.boxes > 0 ? n.done + " of " + n.boxes + " done" + (n.more !== "" ? " · " : "") : "") + n.more, side: book.when(n.at), glyph: n.pinned ? "tack" : "note", pinned: n.pinned });
        }
        return out;
    }
    Item {
        visible: !book.open
        anchors.fill: parent
        Text { x: 20; y: 14; text: "Notes"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.phoneIos ? Theme.textDisplay : Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
        PhoneRowList {
            id: all
            y: 64
            width: parent.width
            height: parent.height - y - 72 - (keys.visible ? keys.height : 0)
            rows: book.rows
            empty: !book.loaded ? "" : find.text !== "" ? "No note has those words" : "Write something down. Each note is a file in Documents, Notes."
            onOpened: r => book.show(r.name)
            onHeld: r => { book.typing = false; book.sheet = { title: r.title, name: r.name, items: book.deeds(r.pinned, false) }; }
        }
        PhoneEntry {
            id: find
            x: Theme.space3
            y: parent.height - 60 - (keys.visible ? keys.height : 0)
            width: parent.width - 2 * Theme.space3 - 60
            placeholder: "Search notes"
            icon: "search"
            most: 80
            active: book.typing && !book.open
            marks: picker
            onTapped: book.typing = true
            onTextChanged: { all.toTop(); letters.restart(); }
        }
        Rectangle {
            id: add
            anchors.right: parent.right
            anchors.rightMargin: Theme.space3
            y: find.y - 2
            width: 52
            height: 52
            radius: Theme.phoneOsmund ? Theme.radiusLg : Theme.phoneIos ? 26 : Theme.radius
            color: addMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent
            objectName: "note-new"
            Accessible.role: Accessible.Button
            Accessible.name: "New note"
            Accessible.onPressAction: book.begin()
            Glyph { anchors.centerIn: parent; name: "plus"; size: 28; stroke: 2.25; ink: Theme.onAccent }
            MouseArea { id: addMa; anchors.fill: parent; onClicked: book.begin() }
        }
    }

    // ---- One note. Its lines: { pre, kind, on, t }. `pre` is what makes it a box or a bullet and isn't shown
    property string name: ""           // its file, or nothing until there is something to keep
    property string mark: ""           // which version of the file this came from
    property string called: ""         // the title its file was named after
    property bool locked: false
    property bool pinned: false
    property var lines: []
    property int here: 0               // the line that is written in
    property bool typing: false
    property bool dirty: false
    property bool leaving: false
    function parse(t) {
        const b = t.match(/^(\s*- \[([ xX])\] ?)(.*)$/);
        if (b) return { pre: b[1].slice(-1) === " " ? b[1] : b[1] + " ", kind: "box", on: b[2] !== " ", t: b[3] };
        const p = t.match(/^(\s*[-*] )(.*)$/);
        return p ? { pre: p[1], kind: "dot", on: false, t: p[2] } : { pre: "", kind: "", on: false, t: t };
    }
    // ---- Where each line is. Only those near the screen are there: a long note would fill our engine up. A line's height
    // is known once it has been seen, by what is in it; until then it is guessed
    property var tops: [0]             // and where the last one ends
    property var known: ({})
    property int knownCount: 0
    function keyOf(i) { const l = book.lines[i]; return (i === 0 ? "h" : l.kind) + l.t; }
    function lay() {
        const all = book.lines, out = [], wide = Math.max(200, book.width - 40), has = book.known;
        let y = 0;
        for (let i = 0; i < all.length; i++) {
            out.push(y);
            if (book.typing && i === book.here) y += entry.height;
            else { const h = has[book.keyOf(i)]; y += h !== undefined ? h : Math.max(34, 14 + 20 * Math.ceil(all[i].t.length * 8.2 / wide)); }
        }
        out.push(y);
        book.tops = out;
    }
    function learn(i, h) {
        if (i >= book.lines.length) return;
        const k = book.keyOf(i);
        if (book.known[k] === h) return;
        if (book.knownCount > 3000) { book.known = {}; book.knownCount = 0; }
        book.known[k] = h;
        book.knownCount += 1;
        again.restart();
    }
    Timer { id: again; interval: 1; onTriggered: book.lay() }
    onTypingChanged: again.restart()
    onHereChanged: again.restart()
    function firstAt(y) { let a = 0, b = book.tops.length - 1; while (a < b) { const m = Math.floor((a + b) / 2); if (book.tops[m + 1] <= y) a = m + 1; else b = m; } return a; }
    readonly property int first: book.open ? Math.max(0, book.firstAt(sheet.contentY) - 4) : 0
    function text() { return book.lines.map(l => l.pre + l.t).join("\n") + (book.lines.length > 1 || book.lines[0].t !== "" ? "\n" : ""); }
    function begin() {
        book.name = ""; book.mark = ""; book.called = ""; book.locked = false; book.pinned = false; book.dirty = false; book.leaving = false;
        book.lines = [book.parse("")];
        book.lay();
        book.here = 0;
        entry.text = "";
        sheet.contentY = 0;
        book.open = true;
        book.typing = true;
    }
    function show(name) {
        if (name === "new") { book.begin(); return; }
        // What is being written goes first
        if (book.open) book.put(true);
        line.ask({ app: "notes", cmd: "open", name: name }, (r, asked) => {
            if (!r.ok) { toast.say(r.error); book.open = false; book.list(); return; }
            const had = book.notes.find(n => n.name === r.name);
            book.name = r.name; book.mark = r.mark; book.called = r.title; book.locked = r.locked; book.pinned = had ? had.pinned : false; book.dirty = false; book.leaving = false;
            const t = r.text.replace(/\r\n/g, "\n");
            book.lines = (t.slice(-1) === "\n" ? t.slice(0, t.length - 1) : t).split("\n").map(l => book.parse(l));
            book.lay();
            book.typing = false;
            book.here = 0;
            entry.text = book.lines[0].t;
            sheet.contentY = 0;
            book.open = true;
            if (r.locked) toast.say("This file has letters this phone can’t write, so it can only be read");
        });
    }
    function close() { book.typing = false; book.put(true); book.open = false; find.text = ""; }

    // ---- Keeping it. One at a time: each answer says which version the next one changes
    property bool saving: false
    Timer { id: soon; interval: 1200; onTriggered: book.put(false) }
    function touch() { book.dirty = true; soon.restart(); }
    property var waiting: null         // what to keep once the writer is free
    function put(done) {
        soon.stop();
        if (book.locked || !book.dirty && !(done && book.name !== "")) return;
        const q = { app: "notes", cmd: "save", name: book.name, mark: book.mark, title: book.called, text: book.text(), done: done === true };
        book.dirty = false;
        if (book.saving) { book.waiting = q; return; }
        book.saving = true;
        // Not by this page's own line, which would end with the page
        Everyday.keep(q, (r, asked) => book.kept(r, asked));
    }
    function kept(r, asked) {
        const w = book.waiting;
        book.waiting = null;
        book.saving = false;
        // Is the page still about the note that was kept?
        const same = book.name === asked.name && book.mark === asked.mark;
        if (!r.ok) { if (same) book.dirty = true; toast.say(r.error); return; }
        if (r.apart) toast.say("This note was changed somewhere else, so both are kept");
        if (same) { book.name = r.name; book.mark = r.mark; if (asked.name !== r.name) book.called = r.title; }
        if (w) {
            if (w.name === asked.name && w.mark === asked.mark) { w.name = r.name; w.mark = r.mark; if (asked.name === "") w.title = r.title; }
            book.saving = true;
            Everyday.keep(w, (r, asked) => book.kept(r, asked));
        }
        book.changed();
    }

    // ---- Writing
    function set(i, l) { const all = book.lines.slice(); all[i] = l; book.lines = all; book.touch(); }
    function go(i, at) {
        book.here = Math.max(0, Math.min(book.lines.length - 1, i));
        entry.text = book.lines[book.here].t;
        entry.cursor = at < 0 ? entry.text.length : Math.min(at, entry.text.length);
        book.typing = !book.locked;
        follow.restart();
    }
    // What is in the box changed: typed, erased or pasted, which can bring lines of its own
    function wrote(next) {
        const l = book.lines[book.here];
        if (next.indexOf("\n") < 0) {
            // "- " and "[] " at the start of a line make it a bullet or a box
            const made = l.kind === "" && /^(- |\[\] |\[ \] )/.test(next) ? book.parse(next.replace(/^\[ ?\] /, "- [ ] ")) : null;
            book.set(book.here, made || Object.assign({}, l, { t: next }));
            if (made) book.go(book.here, 0); else entry.text = next;
            return;
        }
        const parts = next.split("\n"), all = book.lines.slice(), more = parts.map((t, k) => k === 0 ? Object.assign({}, l, { t: t }) : book.parse(t));
        all.splice.apply(all, [book.here, 1].concat(more));
        book.lines = all;
        book.lay();
        book.touch();
        book.go(book.here + more.length - 1, -1);
    }
    function enter() {
        const l = book.lines[book.here], at = entry.cursor, all = book.lines.slice();
        // Enter on a box or bullet with nothing in it ends the list
        if (l.kind !== "" && l.t === "") { book.set(book.here, book.parse("")); return; }
        const next = { pre: l.kind === "box" ? l.pre.replace(/\[[xX]\]/, "[ ]") : l.pre, kind: l.kind, on: false, t: l.t.slice(at) };
        all.splice(book.here, 1, Object.assign({}, l, { t: l.t.slice(0, at) }), next);
        book.lines = all;
        book.lay();
        book.touch();
        book.go(book.here + 1, 0);
    }
    function erase() {
        if (entry.markB > entry.markA || entry.cursor > 0) { entry.erase(); return; }
        const l = book.lines[book.here];
        if (l.kind !== "") { book.set(book.here, book.parse("").kind === "" ? { pre: "", kind: "", on: false, t: l.t } : l); book.go(book.here, 0); return; }
        if (book.here === 0) return;
        const all = book.lines.slice(), up = all[book.here - 1], end = up.t.length;
        all.splice(book.here - 1, 2, Object.assign({}, up, { t: up.t + l.t }));
        book.lines = all;
        book.lay();
        book.touch();
        book.go(book.here - 1, end);
    }
    function tick(i) {
        const l = book.lines[i];
        if (book.locked || l.kind !== "box") return;
        book.set(i, Object.assign({}, l, { on: !l.on, pre: l.pre.replace(/\[[ xX]\]/, l.on ? "[ ]" : "[x]") }));
    }
    // The line that is written in becomes one to tick, or stops being one
    function flip() {
        if (book.locked) return;
        if (!book.typing) { const last = book.lines[book.lines.length - 1]; if (book.lines.length === 1 || last.t !== "" || last.kind !== "") book.lines = book.lines.concat([book.parse("- [ ] ")]); else book.set(book.lines.length - 1, book.parse("- [ ] ")); book.lay(); book.touch(); book.go(book.lines.length - 1, 0); return; }
        const l = book.lines[book.here], at = entry.cursor;
        book.set(book.here, l.kind === "box" ? { pre: "", kind: "", on: false, t: l.t } : { pre: "- [ ] ", kind: "box", on: false, t: l.t });
        book.go(book.here, at);
    }

    // ---- What else can be done with it
    function deeds(pinned, inside) {
        const some = inside && book.lines.some(l => l.on);
        return [{ id: pinned ? "unpin" : "pin", name: pinned ? "Unpin" : "Pin to the top", icon: "tack" }]
            .concat(inside ? [{ id: "copy", name: "Copy all of it", icon: "copy" }] : [])
            .concat(some ? [{ id: "ticked", name: "Take out what is ticked", icon: "check" }] : [])
            .concat([{ id: "delete", name: "Delete", icon: "trash", danger: true }]);
    }
    function chosen(id) {
        const s = book.sheet;
        book.sheet = null;
        if (id === "copy") { if (Theme.words) { Theme.words.copy(book.lines.map(l => (l.kind === "box" ? (l.on ? "☑ " : "☐ ") : l.kind === "dot" ? "• " : "") + l.t).join("\n"), false); toast.say("Copied"); } }
        else if (id === "ticked") { const left = book.lines.filter(l => !l.on); book.lines = left.length > 0 ? left : [book.parse("")]; book.typing = false; book.here = 0; book.lay(); book.touch(); }
        else if (id === "pin" || id === "unpin") {
            if (s.name === book.name && book.open) book.pinned = id === "pin";
            line.ask({ app: "notes", cmd: "pin", name: s.name, on: id === "pin" }, r => { if (!r.ok) toast.say(r.error); book.changed(); });
        } else if (id === "delete") book.drop(s.name);
    }
    property string held: ""
    function drop(name) {
        if (book.open) { book.typing = false; if (book.name === "") { book.dirty = false; soon.stop(); book.open = false; return; } book.put(false); book.open = false; }
        // After what was still being kept of it
        if (book.saving) { book.dropping = name; return; }
        line.ask({ app: "notes", cmd: "delete", name: name }, r => { if (r.ok) { book.held = r.held; toast.say("The note is in the Trash", true); } else toast.say(r.error); book.changed(); });
    }
    property string dropping: ""
    Timer { interval: 60; repeat: true; running: book.dropping !== ""; onTriggered: if (!book.saving) { const n = book.dropping; book.dropping = ""; book.drop(n); } }

    Item {
        visible: book.open
        anchors.fill: parent
        PhoneTool { key: "note-back"; name: "Back"; icon: "back"; onPressed: book.close() }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 4
            PhoneTool { visible: !book.locked; key: "note-tick"; name: "A line to tick"; icon: "check"; on: book.typing && book.lines.length > book.here && book.lines[book.here].kind === "box"; onPressed: book.flip() }
            PhoneTool { key: "note-more"; name: "More"; icon: "dots"; onPressed: { if (book.name === "" && book.dirty) book.put(false); book.typing = false; book.sheet = { title: "Note", name: book.name, items: book.deeds(book.pinned, true).filter(d => book.name !== "" || d.id === "copy" || d.id === "delete") }; } }
        }
        Flickable {
            id: sheet
            y: 64
            width: parent.width
            height: parent.height - 64 - (keys.visible ? keys.height : 0)
            // While a finger picks, the page stays
            contentHeight: picker.still ? 0 : sheet.tall
            readonly property real tall: Math.max(sheet.height, body.height + 120)
            clip: true
            // Under the last line there is always a place to go on writing
            MouseArea { objectName: "note-end"; width: sheet.width; height: sheet.tall; onClicked: if (!book.locked) book.go(book.lines.length - 1, -1) }
            Item {
                id: body
                width: parent.width
                height: book.tops[book.tops.length - 1]
                readonly property int slots: Math.ceil(Math.max(300, book.height) / 34) + 10
                Repeater {
                    model: book.open ? body.slots : 0
                    delegate: Item {
                        id: row
                        required property int index
                        // The line it has now. They go round, so scrolling changes one or two at a time
                        readonly property int at: book.first + (((row.index - book.first) % body.slots) + body.slots) % body.slots
                        visible: row.at < book.lines.length
                        y: book.tops[Math.min(row.at, book.tops.length - 1)]
                        readonly property int need: Math.max(34, words.height + 12)
                        onNeedChanged: if (!row.mine) book.learn(row.at, row.need)
                        onAtChanged: if (!row.mine) book.learn(row.at, row.need)
                        readonly property var l: book.lines[row.at] || ({ pre: "", kind: "", on: false, t: "" })
                        readonly property bool head: row.at === 0
                        readonly property bool mine: book.typing && book.here === row.at
                        readonly property int inset: row.l.kind === "box" ? 60 : row.l.kind === "dot" ? 44 : 20
                        width: sheet.width
                        height: row.mine ? entry.height : row.need
                        objectName: "note-line-" + row.at
                        Accessible.role: Accessible.StaticText
                        Accessible.name: row.l.t
                        Accessible.onPressAction: book.go(row.at, -1)
                        Item {
                            visible: row.l.kind === "box"
                            x: 8
                            width: 48
                            height: 34
                            objectName: "note-box-" + row.at
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: row.l.t
                            Accessible.checked: row.l.on
                            Accessible.onPressAction: book.tick(row.at)
                            Rectangle { anchors.centerIn: parent; width: 24; height: 24; radius: Theme.phoneIos ? 12 : 7; color: row.l.on ? Theme.c.accent : "transparent"; border.width: 2; border.color: row.l.on ? Theme.c.accent : Theme.c.muted
                                Glyph { visible: row.l.on; anchors.centerIn: parent; name: "check"; size: 18; stroke: 2.25; ink: Theme.onAccent } }
                            MouseArea { anchors.fill: parent; anchors.margins: -5; onClicked: book.tick(row.at) }
                        }
                        Rectangle { visible: row.l.kind === "dot"; x: 27; y: 14; width: 6; height: 6; radius: 3; color: Theme.c.fg }
                        PhoneText {
                            id: words
                            visible: !row.mine
                            x: row.inset
                            y: 6
                            width: parent.width - x - 20
                            text: row.l.t
                            size: row.head ? Theme.textXl : Theme.text
                            face: row.head ? "b" : /^#+ /.test(row.l.t) ? "s" : "r"
                            color: row.l.on ? Theme.c.muted : Theme.c.fg
                            linked: !row.head
                            reach: 6
                            page: sheet
                            pageTall: sheet.tall
                            marks: picker
                            onTapped: { const at = words.near(words.pressX, words.pressY); if (!book.locked) book.go(row.at, at); }
                        }
                    }
                }
            }
            PhoneEntry {
                id: entry
                readonly property var l: book.lines[book.here] || ({ kind: "", on: false, t: "" })
                visible: book.typing && book.open
                bare: true
                lines: 1000
                most: 100000
                x: entry.l.kind === "box" ? 60 : entry.l.kind === "dot" ? 44 : 20
                y: book.tops[Math.min(book.here, book.tops.length - 1)]
                width: sheet.width - x - 18
                face: book.here === 0 ? "b" : "r"
                size: book.here === 0 ? Theme.textXl : Theme.text
                given: true
                active: book.typing
                marks: picker
                page: sheet
                pageTall: sheet.tall
                placeholder: book.here === 0 && book.lines.length === 1 ? "Title" : ""
                Accessible.name: book.here === 0 ? "Title" : "Line " + (book.here + 1)
                onEdited: next => book.wrote(next)
                onCursorChanged: follow.restart()
                onHeightChanged: again.restart()
            }
        }
        // The line that is written in stays over the keyboard
        Timer {
            id: follow
            interval: 30
            onTriggered: {
                if (!book.typing || picker.box) return;
                const y = entry.y + entry.beamAt.row * entry.rowH, high = sheet.height;
                if (y < sheet.contentY + 4) sheet.contentY = Math.max(0, y - 8);
                else if (y + entry.rowH + 20 > sheet.contentY + high) sheet.contentY = y + entry.rowH + 20 - high;
            }
        }
    }

    TouchKeyboard {
        id: keys
        visible: book.typing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: book.open ? entry : find
        kind: book.open ? "text" : "search"
        lines: book.open
        enter: book.open ? "" : "search"
        onVisibleChanged: follow.restart()
        onKeyPressed: t => keys.into.type(t)
        onBackspacePressed: { if (book.open) book.erase(); else find.erase(); }
        onEnterPressed: { if (book.open) book.enter(); else book.typing = false; }
    }
    PhoneToast { id: toast; lift: keys.visible ? keys.height : book.open ? 0 : 64; onUndone: line.ask({ app: "notes", cmd: "undo", held: book.held }, r => { toast.say(r.ok ? "The note is back" : r.error); book.changed(); }) }
    Rectangle { visible: book.sheet !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6) }
    PhoneSheet { visible: book.sheet !== null; anchors.fill: parent; title: book.sheet ? book.sheet.title : ""; items: book.sheet ? book.sheet.items : []; onChosen: id => book.chosen(id); onCloseRequested: book.sheet = null }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
