import QtQuick
import qs.theme
import "TextPlaces.js" as Places

// Words in more than one face, with links: what PhoneText is for plain ones, and a finger can pick from it the same
// way. `runs` is [ { t, f, u } ]: the words, r plain, b bold, s semibold or m code, and where a link goes.
// One face is left to the engine. For more, the lines are worked out here, and each piece of a line is drawn alone.
// Words that are added at the end, as when an answer comes in, only touch the last line.
Item {
    id: rich
    property var runs: []
    property var marks: null
    property color color: Theme.c.fg
    property int size: Theme.text
    property color tint: Theme.alpha(Theme.c.accent, 0.38)
    property var page: null
    property real pageTall: 0
    property var extras: []
    signal extra(string id)
    signal tapped()
    readonly property bool editable: false
    readonly property bool secret: false
    // Worked out from `runs` in one go, in take(): a binding isn't up to date yet in the middle of a script
    property bool single: true
    property string face: "r"
    property string text: ""
    property var spans: []             // which face each letter has: { a, b, f, u }
    Accessible.role: Accessible.StaticText
    Accessible.name: rich.text
    implicitHeight: rich.single ? said.implicitHeight : rich.places.length * rich.rowH
    height: implicitHeight

    property int markA: 0
    property int markB: 0

    // ---- Which face each letter has
    function spanAt(at) { for (const s of rich.spans) if (at < s.b) return s; return rich.spans[rich.spans.length - 1]; }
    function learn() { if (Theme.words && rich.text !== "") for (const r of rich.runs) Theme.words.learn(r.f, r.t); }
    function take() {
        const runs = rich.runs, out = [];
        let t = "";
        for (const r of runs) { out.push({ a: t.length, b: (t + r.t).length, f: r.f, u: r.u || "" }); t += r.t; }
        const single = runs.length === 0 || (runs.length === 1 && !runs[0].u);
        rich.asked = false;
        rich.spans = out;
        rich.single = single;
        rich.face = single && runs.length === 1 ? runs[0].f : "r";
        rich.text = t;
        rich.learn();
        rich.relay(false);
    }
    onRunsChanged: rich.take()
    onWidthChanged: rich.relay(true)
    Component.onCompleted: rich.take()
    Connections { target: Theme; function onWordsMeasured() { rich.relay(true); } }

    // ---- Where the letters are
    readonly property real rowH: probe.implicitHeight
    Text { id: probe; visible: false; text: "Ag"; font.family: Theme.font; font.pixelSize: rich.size }
    property var places: []
    property var parts: []             // the pieces of each line
    property string laidText: ""
    property var laidSpans: []
    // How wide a letter is, by where it is
    function lines(from) {
        const wide = Math.floor(rich.width), words = Theme.words, spans = rich.spans, single = rich.single, face = rich.face;
        let k = 0;
        return Places.lines(from > 0 ? rich.text.slice(from) : rich.text, rich.size, wide, (c, at) => {
            if (single) return words ? words.em(face, c) : 0.6;
            const x = at + from;
            if (k > 0 && x < spans[k].a) k = 0;
            while (k < spans.length - 1 && x >= spans[k].b) k++;
            return words ? words.em(spans[k].f, c) : 0.6;
        });
    }
    // The first line that can be different now
    function kept() {
        const old = rich.places, n = old.length;
        if (n < 2) return 0;
        const at = old[n - 1].from;
        if (rich.text.length < at || rich.text.slice(0, at) !== rich.laidText.slice(0, at)) return 0;
        for (let i = 0; i < rich.laidSpans.length && rich.laidSpans[i].a < at; i++) {
            const x = rich.laidSpans[i], y = rich.spans[i];
            if (!y || x.a !== y.a || x.f !== y.f || x.u !== y.u || x.b < at && x.b !== y.b) return 0;
        }
        return n - 1;
    }
    function relay(all) {
        if (rich.single || rich.width <= 0) { if (rich.places.length > 0) { rich.places = []; rich.parts = []; } rich.laidText = ""; return; }
        const keep = all ? 0 : rich.kept(), from = keep > 0 ? rich.places[keep].from : 0;
        const fresh = rich.lines(from);
        if (from > 0) for (const l of fresh) { l.from += from; l.to += from; for (let i = 0; i < l.ats.length; i++) l.ats[i] += from; }
        const ls = keep > 0 ? rich.places.slice(0, keep).concat(fresh) : fresh, ps = rich.parts.slice(0, keep);
        for (let n = keep; n < ls.length; n++) ps.push(rich.cut(ls[n]));
        rich.laidText = rich.text;
        rich.laidSpans = rich.spans;
        rich.parts = ps;
        rich.places = ls;
        for (let n = keep; n < ls.length && n < rows_.count; n++) { const it = rows_.itemAt(n); if (it) it.pieces = ps[n]; }
    }
    // Plain words are measured only when a finger asks
    property bool asked: false
    function lay() { if (rich.single && !rich.asked && rich.width > 0) { rich.asked = true; rich.places = rich.lines(0); } return rich.places; }
    readonly property real lineH: rich.single && rich.places.length > 0 ? said.implicitHeight / rich.places.length : rich.rowH
    function rowAt(y) { return Math.max(0, Math.min(rich.places.length - 1, Math.floor(y / rich.lineH))); }
    function on(x, y) { rich.lay(); return Places.on(rich.places, rich.rowAt(y), x); }
    function near(x, y) { rich.lay(); return Places.near(rich.places, rich.rowAt(y), x); }
    function past(x, y) { return false; }
    function spot(at) { rich.lay(); const s = Places.spot(rich.places, at); return { x: s.x, y: s.row * rich.lineH, h: rich.lineH, row: s.row }; }
    function rowText(row) { const l = rich.lay()[row]; return l ? rich.text.slice(l.from, l.to) : ""; }
    function rowFrom(row) { return 0; }
    function boxes(a, b, tight) { rich.lay(); return Places.runs(rich.places, a, b, tight === true).map(r => ({ x: r.x, y: r.row * rich.lineH, w: r.w, h: rich.lineH })); }
    function whole(at) { const s = rich.spanAt(at); return s && s.u !== "" ? { a: s.a, b: s.b } : Places.word(rich.text, at); }
    function follow(at) {}

    // Each stretch of one face on a line
    function cut(l) {
        const out = [];
        let i = 0;
        for (const s of rich.spans) {
            if (s.b <= l.from) continue;
            if (s.a >= l.to) break;
            const a = Math.max(s.a, l.from), b = Math.min(s.b, l.to);
            while (i < l.ats.length - 1 && l.ats[i] < a) i++;
            const x = l.xs[i];
            let e = i;
            while (e < l.ats.length - 1 && l.ats[e] < b) e++;
            out.push({ x: x, w: l.xs[e] - x, t: rich.text.slice(a, b), f: s.f, u: s.u });
        }
        return out;
    }

    // ---- Seen
    Repeater {
        model: rich.markB > rich.markA && rich.marks ? rich.boxes(rich.markA, rich.markB) : []
        delegate: Rectangle { required property var modelData; x: modelData.x; y: modelData.y; width: modelData.w; height: modelData.h; color: rich.tint }
    }
    Text {
        id: said
        visible: rich.single
        width: rich.width
        wrapMode: Text.Wrap
        text: rich.single ? rich.text : ""
        textFormat: Text.PlainText
        color: rich.color
        font.family: rich.face === "m" ? Theme.mono : Theme.font
        font.pixelSize: rich.size
        font.weight: rich.face === "b" ? Font.Bold : rich.face === "s" ? Font.DemiBold : Font.Normal
    }
    Repeater {
        id: rows_
        model: rich.parts.length
        delegate: Item {
          id: row_
          required property int index
          property var pieces: rich.parts[row_.index] || []
          y: row_.index * rich.rowH
          width: rich.width
          height: rich.rowH
          Repeater {
           model: row_.pieces
           delegate: Item {
            id: piece
            required property var modelData
            x: modelData.x
            width: modelData.w
            height: rich.rowH
            Rectangle { visible: piece.modelData.f === "m"; x: -2; y: 1; width: parent.width + 4; height: parent.height - 2; radius: Theme.radiusSm; color: Theme.alpha(rich.color, 0.1) }
            Text {
                text: piece.modelData.t
                textFormat: Text.PlainText
                color: rich.color
                font.family: piece.modelData.f === "m" ? Theme.mono : Theme.font
                font.pixelSize: rich.size
                font.weight: piece.modelData.f === "b" ? Font.Bold : piece.modelData.f === "s" ? Font.DemiBold : Font.Normal
            }
            Rectangle { visible: piece.modelData.u !== ""; y: parent.height - 2; width: parent.width; height: 1; color: rich.color }
           }
          }
        }
    }

    // ---- Touched, as PhoneText is
    property bool wasHeld: false
    property real pressX: 0
    property real pressY: 0
    MouseArea {
        id: ma
        anchors.fill: parent
        onPressed: m => {
            rich.pressX = m.x;
            rich.pressY = m.y;
            rich.wasHeld = false;
            if (!rich.marks || rich.text === "") return;
            rich.lay();
            if (rich.marks.twice(rich, m.x, m.y)) { rich.wasHeld = true; rich.marks.hold(rich, m.x, m.y); }
        }
        onReleased: if (rich.wasHeld) rich.marks.lift()
        onClicked: {
            if (rich.wasHeld) return;
            const s = rich.single ? null : rich.spanAt(rich.on(rich.pressX, rich.pressY));
            if (s && s.u !== "") rich.openLink(s.u, rich.text.slice(s.a, s.b)); else rich.tapped();
        }
    }
    Timer { interval: 450; running: ma.pressed && !rich.wasHeld && rich.marks !== null && rich.text !== ""; onTriggered: { rich.wasHeld = true; rich.marks.hold(rich, rich.pressX, rich.pressY); } }
    // Words that hide where they lead are asked about, with the address shown
    function openLink(url, words) {
        if (!Theme.words) return;
        Theme.words.ask({ cmd: "link", url: url, words: words }, (r, asked) => {
            if (!r.ok || !r.act) { Theme.words.said("That isn't a web address"); return; }
            const act = Object.assign({}, r.act);
            if (asked.words !== asked.url) act.warnings = (act.warnings || []).concat(["The AI wrote this link, and its words don't show where it goes."]);
            Theme.words.act(act);
        });
    }
}
