import QtQuick
import qs.theme
import "TextPlaces.js" as Places

// Picking text in a panel: two handles, a magnifier while one moves, and the bar of what can be done.
// One in each panel, last, over everything else. PhoneText, PhoneEntry and EditLine hand it a finger that was
// held, and answer where their letters are. It never does anything by itself: a tap on the bar does.
Item {
    id: marks
    objectName: "text-marks"
    property int keysH: 0              // the keyboard at the bottom goes on typing
    property int roof: 0               // nothing goes above this
    anchors.fill: parent
    visible: marks.box !== null

    property var box: null             // what is picked in
    property int a: 0
    property int b: 0
    property string phase: ""          // hold: the finger that began it. a, b: a handle. page: scrolling
    readonly property bool still: marks.phase !== ""          // the pages under it must not scroll by themselves
    readonly property bool picked: marks.b > marks.a
    property string whole: ""          // the text as it was when it began

    // ---- Beginning and ending
    property var lastBox: null
    property real lastAt: 0
    property real lastX: 0
    property real lastY: 0
    // The second tap of two, close together
    function twice(box, x, y) {
        const now = Date.now(), yes = marks.lastBox === box && now - marks.lastAt < 350 && Math.abs(x - marks.lastX) < 24 && Math.abs(y - marks.lastY) < 24;
        marks.lastBox = yes ? null : box;
        marks.lastAt = now;
        marks.lastX = x;
        marks.lastY = y;
        return yes;
    }
    property var base: ({ a: 0, b: 0 })
    property real fromX: 0
    property real fromY: 0
    property bool moved: false
    function hold(box, x, y) {
        if (marks.box && marks.box !== box) marks.end();
        if (!Theme.words) return;
        Theme.words.clipLook();
        const t = box.text;
        marks.box = box;
        marks.whole = t;
        marks.moved = false;
        marks.fromX = x;
        marks.fromY = y;
        if (box.secret && t !== "") marks.base = { a: 0, b: t.length };
        else if (box.editable && (t === "" || box.past(x, y))) { const at = box.near(x, y); marks.base = { a: at, b: at }; }
        else marks.base = box.whole(box.on(x, y));
        marks.phase = "hold";
        marks.menu = false;
        marks.set(marks.base.a, marks.base.b);
    }
    function lift() {
        if (marks.phase === "") return;
        marks.phase = "";
        if (marks.box) { marks.box.follow(marks.a); marks.place(); marks.look(); }
    }
    function end() {
        const was = marks.box;
        marks.phase = "";
        marks.menu = false;
        marks.acts = [];
        marks.more = [];
        marks.box = null;
        marks.a = 0;
        marks.b = 0;
        if (was) { was.markA = 0; was.markB = 0; }
    }
    function set(a, b) {
        marks.a = a;
        marks.b = b;
        marks.box.markA = a;
        marks.box.markB = b;
        if (marks.box.editable) marks.box.cursor = a;
        marks.place();
    }
    function all() { marks.menu = false; marks.set(0, marks.box.text.length); marks.look(); }

    // ---- Where the ends are, in this item
    property var from: ({ x: 0, y: 0, h: 0, row: 0 })
    property var to: ({ x: 0, y: 0, h: 0, row: 0 })
    property real seenTop: 0           // the part of the panel its text can be seen in
    property real seenBottom: 0
    function place() {
        const box = marks.box, p = box.mapToItem(marks, 0, 0), a = box.spot(marks.a), b = box.spot(marks.b);
        const page = box.page, view = page ? page.mapToItem(marks, 0, 0) : null;
        marks.seenTop = Math.max(marks.roof, view ? view.y : 0);
        marks.seenBottom = Math.min(marks.height - marks.keysH, view ? view.y + page.height : marks.height);
        if (marks.from.x !== p.x + a.x || marks.from.y !== p.y + a.y || marks.from.h !== a.h) marks.from = { x: p.x + a.x, y: p.y + a.y, h: a.h, row: a.row };
        if (marks.to.x !== p.x + b.x || marks.to.y !== p.y + b.y || marks.to.h !== b.h) marks.to = { x: p.x + b.x, y: p.y + b.y, h: b.h, row: b.row };
    }
    // What it is picked in can move, change or go: a message that came, a page that closed
    Timer {
        interval: 150
        repeat: true
        running: marks.box !== null
        onTriggered: { if (!marks.box || marks.box.text !== marks.whole || !marks.visible) marks.end(); else marks.place(); }
    }
    Connections { target: Theme; function onWordsMeasured() { if (marks.box) marks.place(); } }
    onKeysHChanged: if (marks.box) marks.place()

    // ---- A finger that moves
    property real holdX: 0             // from the finger to the middle of the letter it holds
    property real holdY: 0
    property int fixed: 0              // the end that stays
    function grab(which, x, y) {
        const p = which === "a" ? marks.from : marks.to;
        marks.menu = false;
        marks.fixed = which === "a" ? marks.b : marks.a;
        marks.holdX = p.x - x;
        marks.holdY = p.y + p.h / 2 - y;
        marks.phase = which;
        marks.fingerX = x;
        marks.fingerY = y;
    }
    property real fingerX: 0
    property real fingerY: 0
    function drag(x, y) {
        const box = marks.box;
        if (!box) return;
        marks.fingerX = x;
        marks.fingerY = y;
        if (marks.phase === "hold") {
            const p = box.mapFromItem(marks, x, y);
            if (!marks.moved && Math.abs(p.x - marks.fromX) < 12 && Math.abs(p.y - marks.fromY) < 12) return;
            marks.moved = true;
            if (box.secret || box.text === "") return;
            const w = Places.word(box.text, box.on(p.x, p.y));
            const a = Math.min(marks.base.a, w.a), b = Math.max(marks.base.b, w.b);
            box.follow(w.b > marks.base.b ? b : a);
            if (a !== marks.a || b !== marks.b) marks.set(a, b);
        } else if (marks.phase === "a" || marks.phase === "b") {
            const p = box.mapFromItem(marks, x + marks.holdX, y + marks.holdY);
            let at = box.near(p.x, p.y);
            box.follow(at);
            if (at === marks.fixed) return;                         // one letter at least
            const a = Math.min(at, marks.fixed), b = Math.max(at, marks.fixed);
            // Past the other end, it is the other end
            marks.phase = at < marks.fixed ? "a" : "b";
            if (a !== marks.a || b !== marks.b) marks.set(a, b);
        }
    }
    // Near the edge of its page, the page comes along
    Timer {
        interval: 40
        repeat: true
        running: marks.phase !== "" && marks.phase !== "page" && marks.box !== null && !!marks.box.page && (marks.moved || marks.phase !== "hold")
        onTriggered: {
            const step = marks.fingerY < marks.seenTop + 28 ? -9 : marks.fingerY > marks.seenBottom - 28 ? 9 : 0;
            if (step !== 0 && marks.scroll(marks.box.page.contentY + step)) marks.drag(marks.fingerX, marks.fingerY);
        }
    }
    function scroll(to) {
        const page = marks.box.page, y = Math.max(0, Math.min(marks.box.pageTall - page.height, to));
        if (y === page.contentY) return false;
        page.contentY = y;
        marks.place();
        return true;
    }

    // The rest of the panel: a tap ends it, a drag scrolls. While a finger marks, it follows it everywhere.
    MouseArea {
        id: under
        objectName: "marks-outside"
        width: parent.width
        height: marks.phase === "" || marks.phase === "page" ? parent.height - marks.keysH : parent.height
        property real pressX: 0
        property real pressY: 0
        property real pageY: 0
        onPressed: m => { under.pressX = m.x; under.pressY = m.y; under.pageY = marks.box && marks.box.page ? marks.box.page.contentY : 0; }
        onPositionChanged: m => {
            if (marks.phase !== "" && marks.phase !== "page") { marks.drag(m.x, m.y); return; }
            if (!under.pressed || !marks.box || !marks.box.page) return;
            if (marks.phase === "" && Math.abs(m.y - under.pressY) > 10) { marks.phase = "page"; marks.menu = false; }
            if (marks.phase === "page") marks.scroll(under.pageY + under.pressY - m.y);
        }
        onReleased: m => {
            if (marks.phase === "page") { marks.phase = ""; marks.place(); return; }
            const box = marks.box;
            if (!box) return;
            const p = box.mapFromItem(marks, m.x, m.y);
            marks.end();
            if (box.editable && p.x >= 0 && p.y >= 0 && p.x <= box.width && p.y <= box.height) box.tapAt(p.x, p.y);
        }
    }

    // ---- Handles. The finger is below or beside the letters, and what it holds is drawn away from it
    readonly property color ink: Theme.c.accent
    readonly property bool shown: marks.picked && marks.phase !== "page"
    Repeater {
        model: ["a", "b"]
        delegate: Item {
            id: handle
            required property string modelData
            readonly property bool first: modelData === "a"
            readonly property var at: first ? marks.from : marks.to
            readonly property bool up: Theme.phoneIos && first       // iOS has the first one on top
            objectName: first ? "handle-start" : "handle-end"
            Accessible.role: Accessible.Slider
            Accessible.name: first ? "Start of what is picked" : "End of what is picked"
            visible: marks.shown && (marks.phase === modelData || at.y + at.h > marks.seenTop + 2 && at.y + at.h < marks.seenBottom + 6)
            width: 48
            height: 48
            x: Theme.phoneIos ? at.x - 24 : first ? at.x - 37 : at.x - 11
            y: up ? at.y - 40 : at.y + at.h - 8
            // iOS: a line with a knob
            Rectangle { visible: Theme.phoneIos; x: 23; y: handle.up ? 38 : 8 - handle.at.h; width: 2; height: handle.at.h + 2; color: marks.ink }
            Rectangle { visible: Theme.phoneIos; x: 18; y: handle.up ? 28 : 8; width: 12; height: 12; radius: Theme.radiusSm; color: marks.ink }
            // Android and OSmund: a drop that hangs from the end
            Rectangle { visible: !Theme.phoneIos; x: handle.first ? 15 : 11; y: 8; width: 22; height: 22; radius: 11; color: marks.ink }
            Rectangle { visible: !Theme.phoneIos; x: handle.first ? 26 : 11; y: 8; width: 11; height: 11; color: marks.ink }
            MouseArea {
                anchors.fill: parent
                onPressed: m => marks.grab(handle.modelData, handle.x + m.x, handle.y + m.y)
                onReleased: marks.lift()
            }
        }
    }

    // ---- The magnifier: the line under the finger, larger and above it
    readonly property bool magnified: marks.box !== null && !marks.box.secret && (marks.phase === "a" || marks.phase === "b" || marks.phase === "hold" && marks.moved)
    readonly property var end_: marks.phase === "a" || marks.phase === "hold" && marks.fingerY < marks.from.y ? marks.from : marks.to
    Rectangle {
        id: glass
        visible: marks.magnified
        width: 200
        height: 48
        radius: 24
        x: Math.max(8, Math.min(marks.width - width - 8, marks.end_.x - width / 2))
        y: Math.max(4, marks.end_.y - height - 12)
        color: Theme.c.bg
        border.width: 1
        border.color: Theme.c.border
        Item {
            x: 6
            width: parent.width - 12
            height: parent.height
            clip: true
            readonly property real zoom: 1.4
            id: lens
            // How far along its line the end is
            readonly property int row: marks.end_.row
            readonly property real along: { const e = marks.end_; return marks.magnified ? marks.box.spot(e === marks.from ? marks.a : marks.b).x - marks.box.rowFrom(lens.row) : 0; }
            Repeater {
                model: marks.magnified ? marks.box.boxes(marks.a, marks.b).filter(r => Math.abs(r.y - marks.box.spot(marks.end_ === marks.from ? marks.a : marks.b).y) < 2) : []
                delegate: Rectangle { required property var modelData; x: lens.width / 2 + (modelData.x - marks.box.rowFrom(lens.row) - lens.along) * lens.zoom; y: 9; width: modelData.w * lens.zoom; height: 30; color: Theme.alpha(Theme.c.accent, 0.38) }
            }
            Text {
                x: lens.width / 2 - lens.along * lens.zoom
                height: parent.height
                verticalAlignment: Text.AlignVCenter
                text: marks.magnified ? marks.box.rowText(lens.row) : ""
                textFormat: Text.PlainText
                color: Theme.c.fg
                font.family: marks.box && marks.box.face === "m" ? Theme.mono : Theme.font
                font.weight: marks.box && marks.box.face === "b" ? Font.Bold : marks.box && marks.box.face === "s" ? Font.DemiBold : Font.Normal
                font.pixelSize: marks.box ? marks.box.size * lens.zoom : Theme.text
            }
            Rectangle { x: lens.width / 2 - 1; y: 9; width: 2; height: 30; color: marks.ink }
        }
    }

    // ---- What can be done
    property var acts: []
    property var more: []
    property int asked: 0
    function look() {
        marks.acts = [];
        marks.more = [];
        const box = marks.box;
        marks.asked += 1;
        if (!box || box.secret || !marks.picked) return;
        const t = box.text;
        // A page around it is enough to know what a word belongs to
        const from = Places.snap(t, Math.max(0, marks.a - 600)), to = Places.snap(t, Math.min(t.length, marks.b + 600));
        Theme.words.ask({ cmd: "look", n: marks.asked, before: t.slice(from, marks.a), text: t.slice(marks.a, marks.b), after: t.slice(marks.b, to) }, (r, asked) => {
            if (asked.n !== marks.asked || !marks.box || !r.ok) return;
            marks.acts = r.acts;
            marks.more = r.more;
        });
    }
    readonly property bool pasteable: marks.box !== null && marks.box.editable && Theme.words !== null && marks.canPaste
    property bool canPaste: false
    onBoxChanged: marks.canPaste = marks.box !== null && Theme.words !== null && Theme.words.clipText() !== ""
    readonly property var edits: {
        const box = marks.box, out = [];
        if (!box) return out;
        if (marks.picked && box.editable && !box.secret) out.push({ id: "cut", name: "Cut" });
        if (marks.picked && !box.secret) out.push({ id: "copy-picked", name: "Copy" });
        if (marks.pasteable) out.push({ id: "paste", name: "Paste" });
        if (marks.whole !== "" && !(marks.a === 0 && marks.b === marks.whole.length)) out.push({ id: "all", name: "Select all" });
        if (out.length === 0) out.push({ id: "none", name: "Nothing to paste" });
        return out;
    }
    // What the bar has room for: the first of what this text is, then the edits. The rest is one tap further
    readonly property var split: {
        const wide = o => o.name.length * 8 + 30;
        const extras = marks.box && marks.box.extras ? marks.box.extras.map(e => Object.assign({ extra: true }, e)) : [];
        const first = marks.acts.slice(0, 1), bar = [], over = [];
        let room = marks.width - 32 - 48;
        for (const o of first.concat(marks.edits)) { if (wide(o) <= room) { room -= wide(o); bar.push(o); } else over.push(o); }
        const rest = marks.acts.slice(1);
        if (over.length === 0 && rest.length > 0 && wide(rest[0]) <= room) { bar.push(rest[0]); return { bar: bar, menu: rest.slice(1).concat(marks.more, extras) }; }
        return { bar: bar, menu: rest.concat(over, marks.more, extras) };
    }
    property bool menu: false
    function choose(o) {
        const box = marks.box, t = box.text.slice(marks.a, marks.b);
        if (o.id === "none") { marks.end(); return; }
        if (o.id === "all") { marks.all(); return; }
        if (o.extra) { marks.end(); box.extra(o.id); return; }
        if (o.id === "copy-picked") { const b = marks.b; Theme.words.copy(t, false); marks.end(); if (box.editable) box.cursor = b; Theme.words.said("Copied"); return; }
        if (o.id === "cut") { const a = marks.a, b = marks.b; Theme.words.copy(t, false); marks.end(); box.put(a, b, ""); return; }
        if (o.id === "paste") { const a = marks.a, b = marks.b; marks.end(); box.put(a, b, Theme.words.clipText()); return; }
        marks.end();
        Theme.words.act(o);
    }

    // Above what is picked, or below its handles when there is no room. When it fills the panel, between them
    readonly property bool busy: marks.phase !== ""
    readonly property real above: marks.from.y - (Theme.phoneIos && marks.picked ? 20 : 8)
    readonly property real below: marks.to.y + marks.to.h + (marks.picked ? 34 : 8)
    readonly property real floor_: marks.height - marks.keysH - 6
    readonly property real roof_: marks.roof + 4
    function fit(h) {
        if (marks.above - h >= marks.roof_) return Math.min(marks.above, marks.floor_) - h;
        if (marks.below + h <= marks.floor_) return Math.max(marks.below, marks.roof_);
        return Math.round((Math.max(marks.roof_, marks.from.y) + Math.min(marks.floor_, marks.to.y) - h) / 2);
    }
    Rectangle {
        id: bar
        objectName: "marks-bar"
        Accessible.role: Accessible.ToolBar
        Accessible.name: "What to do with the text"
        visible: marks.box !== null && !marks.busy && !marks.menu
        width: buttons.width + 8
        height: 48
        radius: Theme.phoneIos ? Theme.radiusLg : 24
        x: Math.max(8, Math.min(marks.width - width - 8, Math.round((marks.from.row === marks.to.row ? (marks.from.x + marks.to.x) / 2 : marks.width / 2) - width / 2)))
        y: marks.fit(height)
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        MouseArea { anchors.fill: parent }
        Row {
            id: buttons
            x: 4
            Repeater {
                model: marks.split.bar
                delegate: Rectangle {
                    id: button
                    required property var modelData
                    objectName: "marks-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: marks.choose(button.modelData)
                    width: Math.max(48, label.implicitWidth + 24)
                    height: 48
                    radius: bar.radius
                    color: buttonMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent"
                    Text { id: label; anchors.centerIn: parent; text: button.modelData.name; textFormat: Text.PlainText; color: button.modelData.id === "none" ? Theme.c.muted : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                    MouseArea { id: buttonMa; anchors.fill: parent; onClicked: marks.choose(button.modelData) }
                }
            }
            Rectangle {
                visible: marks.split.menu.length > 0
                objectName: "marks-more"
                Accessible.role: Accessible.Button
                Accessible.name: "More"
                Accessible.onPressAction: marks.menu = true
                width: visible ? 48 : 0
                height: 48
                radius: bar.radius
                color: moreMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent"
                Glyph { anchors.centerIn: parent; name: "more"; size: Theme.icon; stroke: 3 }
                MouseArea { id: moreMa; anchors.fill: parent; onClicked: marks.menu = true }
            }
        }
    }
    Rectangle {
        id: list
        objectName: "marks-menu"
        Accessible.role: Accessible.PopupMenu
        Accessible.name: "More to do with the text"
        visible: marks.box !== null && !marks.busy && marks.menu
        readonly property real tall: rows.height + 16
        readonly property real room: Math.max(marks.above - marks.roof_, marks.floor_ - marks.below)
        width: 272
        height: Math.min(list.tall, Math.max(160, list.room))
        radius: Theme.radiusLg
        x: Math.max(8, Math.min(marks.width - width - 8, bar.x + bar.width - width))
        y: marks.fit(height)
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        MouseArea { anchors.fill: parent }
        Flickable {
            y: 8
            width: parent.width
            height: parent.height - 16
            contentHeight: rows.height
            clip: true
            Column {
                id: rows
                width: parent.width
                Repeater {
                    model: marks.menu ? marks.split.menu : []
                    delegate: Rectangle {
                        id: row
                        required property var modelData
                        objectName: "marks-" + modelData.id
                        Accessible.role: Accessible.MenuItem
                        Accessible.name: modelData.name
                        Accessible.onPressAction: marks.choose(row.modelData)
                        width: rows.width
                        height: 48
                        color: rowMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent"
                        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: row.modelData.icon || ""; size: Theme.icon; ink: Theme.c.muted }
                        Text { x: 50; width: parent.width - 62; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; text: row.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                        MouseArea { id: rowMa; anchors.fill: parent; onClicked: marks.choose(row.modelData) }
                    }
                }
            }
        }
    }
}
