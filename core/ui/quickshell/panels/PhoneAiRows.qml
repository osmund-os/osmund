import QtQuick
import qs.controls
import qs.theme

// A conversation as a list of rows that are as tall as they like. Only those in sight exist: a few slots go round,
// and a row that isn't there yet has a guessed height until it is drawn once. New words at the end redraw only the
// last row. The slots are told what they show, one by one: a binding in each of them on one shared number would be
// worked out forty times for every word. It stays at the end while an answer comes in, unless a finger has scrolled up.
Item {
    id: list
    property var marks: null
    property bool busy: false          // an answer is coming
    property string sign: ""
    property bool canRetry: true
    signal pressed(string what, var row)
    clip: true

    // Kept in place and not copied: an answer can have thousands of rows
    property var rows: []
    property var highs: []
    property var tops: []
    property int count: 0
    property real total: 0
    property bool follows: true

    function clear() { list.follows = true; list.count = 0; list.rows = []; list.highs = []; list.tops = []; list.total = 0; flick.contentY = 0; list.show(); }
    function guess(r) {
        const k = r.k;
        if (k === "foot") return 52;
        if (k === "rule") return 25;
        if (k === "note") return 44;
        let n = 0, lines = 1;
        const t = r.text || "";
        if (r.runs) for (const x of r.runs) n += x.t.length; else n = t.length;
        const wide = k === "code" ? 42 : k === "you" ? 38 : 50;
        lines = Math.ceil(n / wide) || 1;
        return lines * 22 + (k === "you" ? 40 : k === "child" ? 70 : k === "table" ? 18 : 12);
    }
    // Rows from `from` on are these now
    function put(from, fresh) {
        const was = list.count;
        for (let i = 0; i < fresh.length; i++) {
            const at = from + i, r = fresh[i], old = at < was ? list.rows[at] : null;
            list.rows[at] = r;
            // The same sort of row keeps its height until it is measured again
            if (!old || old.k !== r.k) list.highs[at] = list.guess(r);
        }
        const n = from + fresh.length;
        if (n < was) { list.rows.length = n; list.highs.length = n; list.tops.length = n; }
        list.count = n;
        list.place(from);
        if (list.follows) list.toEnd();
        list.show();
    }
    function place(from) {
        let y = from > 0 ? list.tops[from - 1] + list.highs[from - 1] : 0;
        for (let i = from; i < list.count; i++) { list.tops[i] = y; y += list.highs[i]; }
        list.total = y;
    }
    // A slot has drawn a row, and it is this high
    function measured(i, h) {
        if (i >= list.count || Math.abs(list.highs[i] - h) < 1) return;
        const before = list.tops[i] < flick.contentY - 1, more = h - list.highs[i];
        list.highs[i] = h;
        list.place(i);
        // What is being read stays where it is
        if (list.follows) list.toEnd(); else if (before) flick.contentY += more;
        if (!list.showing) list.show();
    }
    // While an answer comes in there is room for four more lines under it. Moving the page draws all of it again, so
    // it moves once for four lines and not for each
    readonly property int spare: 88
    readonly property real tall: list.total + 24 + (list.busy ? 44 + list.spare : 0)
    readonly property real need: list.tall - flick.height - (list.busy ? list.spare : 0)
    function toEnd() {
        if (!list.busy) flick.contentY = Math.max(0, list.need);
        else if (flick.contentY < list.need) flick.contentY = list.need + list.spare;
    }
    onTallChanged: if (list.follows) list.toEnd()
    onHeightChanged: { if (list.follows) list.toEnd(); list.show(); }
    Component.onCompleted: list.show()

    // Gives every row in sight its slot, and each slot what is new in it
    property bool showing: false
    property int seenFrom: 0
    property int seenTo: 0             // the rows that have a slot now
    function show() {
        if (slots_.count < list.slots) return;
        list.showing = true;
        const y = flick.contentY - 12, end = flick.contentY + flick.height + 40;
        let a = 0, b = list.count;
        while (a < b) { const m = (a + b) >> 1; if (list.tops[m] + list.highs[m] <= y) a = m + 1; else b = m; }
        let i = a;
        const last = list.count - 1;
        // Slots of rows that went out of sight rest
        for (let k = list.seenFrom; k < list.seenTo; k++) if (k < a || k > last || list.tops[k] >= end) { const slot = slots_.itemAt(k % list.slots); if (slot.i === k) { slot.visible = false; slot.row = null; slot.given = null; slot.i = -1; } }
        for (; i <= last && i < a + list.slots && list.tops[i] < end; i++) {
            const slot = slots_.itemAt(i % list.slots), r = list.rows[i];
            if (slot.i !== i) { slot.i = i; slot.runs = r.runs || []; slot.row = r; slot.visible = true; }
            else if (slot.given !== r) { if (slot.row.k === r.k && list.alike(slot.row, r)) slot.runs = r.runs; else { slot.runs = r.runs || []; slot.row = r; } }
            slot.given = r;
            const at = 12 + list.tops[i];
            if (slot.y !== at) slot.y = at;
            if (slot.newest !== (i === last)) slot.newest = i === last;
            if (slot.high > 0 && Math.abs(slot.high - list.highs[i]) >= 1) settle.restart();
        }
        list.seenFrom = a;
        list.seenTo = i;
        list.showing = false;
    }
    // The same but for its words: then only those are given, and not the whole row
    function alike(a, b) { return !!a.runs && !!b.runs && a.seq === b.seq && a.first === b.first && a.last === b.last && a.n === b.n && a.mark === b.mark && a.lang === b.lang && a.code === b.code; }
    // Heights that were found while the slots were being filled
    Timer { id: settle; interval: 1; onTriggered: { for (let k = list.seenFrom; k < list.seenTo; k++) { const slot = slots_.itemAt(k % list.slots); if (slot.i === k && slot.high > 0) list.measured(k, slot.high); } } }
    readonly property int slots: 40

    Flickable {
        id: flick
        anchors.fill: parent
        contentHeight: list.marks && list.marks.still ? 0 : list.tall
        clip: true
        onContentYChanged: { if (flick.moving) list.follows = flick.contentY >= list.need - 24; if (!list.showing) list.show(); }
        Item {
            width: flick.width
            height: list.tall
            Repeater {
                id: slots_
                model: list.slots
                delegate: PhoneAiRow {
                    id: slot
                    property int i: -1
                    property var given: null
                    visible: false
                    width: flick.width
                    marks: list.marks
                    page: flick
                    pageTall: list.tall
                    canRetry: list.canRetry
                    onHighChanged: if (slot.row !== null) { if (list.showing) settle.restart(); else list.measured(slot.i, slot.high); }
                    onPressed: (what, row) => list.pressed(what, row)
                }
            }
            // At work
            Row {
                visible: list.busy
                x: Theme.space4
                y: 12 + list.total + 8
                spacing: 10
                Rectangle {
                    id: dot
                    anchors.verticalCenter: parent.verticalCenter
                    width: 12
                    height: 12
                    radius: Theme.radiusSm
                    color: Theme.c.accent
                    property bool lit: true
                    opacity: dot.lit ? 1 : 0.35
                }
                Text { text: list.sign || "One moment"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                Timer { interval: 600; repeat: true; running: list.busy && list.visible && Theme.awake; onTriggered: dot.lit = !dot.lit }
            }
        }
    }
    Rectangle {
        visible: !list.follows && list.tall > list.height + 200
        objectName: "ai-to-end"
        Accessible.role: Accessible.Button
        Accessible.name: "To the newest message"
        Accessible.onPressAction: { list.follows = true; list.toEnd(); }
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 12
        width: 48
        height: 48
        radius: 24
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Glyph { anchors.centerIn: parent; name: "down"; size: Theme.iconLg }
        MouseArea { anchors.fill: parent; onClicked: { list.follows = true; list.toEnd(); } }
    }
}
