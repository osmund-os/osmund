import QtQuick
import qs.theme
import "TextPlaces.js" as Places

// Words to read that a finger can also pick from: hold or tap twice for a word, then the handles and the bar
// of `marks` (a PhoneSelect in the same panel). With `linked`, addresses and numbers in it can be tapped.
// The engine draws and wraps the text; the lines are worked out here the same way only when a finger asks.
Item {
    id: txt
    Accessible.role: Accessible.StaticText
    Accessible.name: txt.text
    property var marks: null
    property string text: ""
    property color color: Theme.c.fg
    property string face: "r"          // r regular, s semibold, b bold
    property int size: Theme.text
    property int align: Text.AlignLeft
    property int most: 0               // lines, when there is a limit
    property color tint: Theme.alpha(Theme.c.accent, 0.38)
    property bool linked: false
    property int reach: 0              // how far around it a finger still means it
    property var page: null            // the Flickable it is in, and how tall that really is
    property real pageTall: 0
    property var extras: []            // more to do with it: [ { id, name, icon } ]
    signal extra(string id)
    signal tapped()                    // and no link was there
    readonly property bool editable: false
    readonly property bool secret: false
    readonly property bool touched: ma.pressed
    readonly property real naturalWidth: said.implicitWidth
    implicitHeight: said.implicitHeight
    height: implicitHeight

    // ---- What is picked, set by `marks`
    property int markA: 0
    property int markB: 0

    // ---- Where the letters are
    property var places: null
    onTextChanged: { txt.places = null; txt.spans = []; txt.unders = []; txt.readFor = ""; }
    onWidthChanged: { txt.places = null; txt.underline(); }
    function lay() {
        if (txt.places === null) txt.places = Places.lines(txt.text, txt.size, Math.floor(said.width), c => Theme.words ? Theme.words.em(txt.face, c) : 0.6);
        // Worked out here and not bound: a binding isn't up to date yet in the middle of a script
        const n = txt.places.length;
        txt.rowH = said.implicitHeight / (txt.most > 0 ? Math.min(txt.most, n) : n);
        return txt.places;
    }
    property real rowH: 20
    function startOf(row) {
        const free = said.width - Math.floor(Places.widthOf(txt.places, row) + 0.999);
        return txt.align === Text.AlignHCenter ? Math.trunc(free / 2) : txt.align === Text.AlignRight ? free : 0;
    }
    function rowAt(y) { return Math.max(0, Math.min(txt.places.length - 1, Math.floor(y / txt.rowH))); }
    function on(x, y) { txt.lay(); const r = txt.rowAt(y); return Places.on(txt.places, r, x - txt.startOf(r)); }
    function near(x, y) { txt.lay(); const r = txt.rowAt(y); return Places.near(txt.places, r, x - txt.startOf(r)); }
    function past(x, y) { return false; }
    function spot(at) { txt.lay(); const s = Places.spot(txt.places, at); return { x: txt.startOf(s.row) + s.x, y: s.row * txt.rowH, h: txt.rowH, row: s.row }; }
    function rowText(row) { const l = txt.lay()[row]; return txt.text.slice(l.from, l.to); }
    function rowFrom(row) { return txt.startOf(row); }
    function boxes(a, b, tight) { txt.lay(); return Places.runs(txt.places, a, b, tight === true).map(r => ({ x: txt.startOf(r.row) + r.x, y: r.row * txt.rowH, w: r.w, h: txt.rowH })); }
    // A link or a number is picked whole. A word of an address is enough for the whole address
    function whole(at) {
        const s = txt.spans.find(s => at >= s.a && at < s.b);
        return s && s.act.id !== "maps" ? { a: s.a, b: s.b } : Places.word(txt.text, at);
    }
    function follow(at) {}

    // ---- Links
    property var spans: []             // { a, b, act }
    property var unders: []
    // In a list, text and linked get their values after the item is made and without a word, so this looks at them
    property string readFor: ""
    Timer { interval: 1; running: txt.linked && txt.text !== txt.readFor; onTriggered: txt.findLinks() }
    Connections {
        target: Theme
        function onWordsLinked() { if (txt.linked && txt.spans.length === 0) txt.findLinks(); }
        function onWordsMeasured() { txt.places = null; txt.underline(); }
    }
    function findLinks() {
        if (!txt.linked || txt.text === "" || !Theme.words) return;
        txt.readFor = txt.text;
        const pieces = Theme.words.linksOf(txt.text);
        if (!pieces || pieces.length === 0) return;
        const out = [];
        let at = 0;
        for (const p of pieces) { if (p.act) out.push({ a: at, b: at + p.text.length, act: p.act }); at += p.text.length; }
        txt.spans = out;
        Theme.words.learn(txt.face, txt.text);
        txt.underline();
    }
    function underline() {
        if (txt.spans.length === 0 || said.width <= 0) return;
        let out = [];
        for (const s of txt.spans) out = out.concat(txt.boxes(s.a, s.b, true));
        txt.unders = out;
    }

    // ---- Seen
    Repeater {
        model: txt.markB > txt.markA && txt.marks ? txt.boxes(txt.markA, txt.markB) : []
        delegate: Rectangle { required property var modelData; x: modelData.x; y: modelData.y; width: modelData.w; height: modelData.h; color: txt.tint }
    }
    Text {
        id: said
        width: txt.width
        horizontalAlignment: txt.align
        wrapMode: Text.Wrap
        maximumLineCount: txt.most > 0 ? txt.most : 10000
        elide: txt.most > 0 ? Text.ElideRight : Text.ElideNone
        text: txt.text
        textFormat: Text.PlainText
        color: txt.color
        font.family: Theme.font
        font.pixelSize: txt.size
        font.weight: txt.face === "b" ? Font.Bold : txt.face === "s" ? Font.DemiBold : Font.Normal
    }
    Repeater {
        model: txt.unders
        delegate: Rectangle { required property var modelData; x: modelData.x; y: modelData.y + modelData.h - 2; width: modelData.w; height: 1; color: txt.color }
    }

    // ---- Touched. No onPositionChanged here, so a finger that moves still scrolls the page
    property bool wasHeld: false
    property real pressX: 0
    property real pressY: 0
    MouseArea {
        id: ma
        anchors.fill: parent
        anchors.margins: -txt.reach
        onPressed: m => {
            txt.pressX = m.x - txt.reach;
            txt.pressY = m.y - txt.reach;
            txt.wasHeld = false;
            if (!txt.marks || txt.text === "") return;
            if (Theme.words) Theme.words.learn(txt.face, txt.text);
            if (txt.marks.twice(txt, txt.pressX, txt.pressY)) { txt.wasHeld = true; txt.marks.hold(txt, txt.pressX, txt.pressY); }
        }
        onReleased: if (txt.wasHeld) txt.marks.lift()
        onClicked: {
            if (txt.wasHeld) return;
            const at = txt.spans.length > 0 ? txt.on(txt.pressX, txt.pressY) : -1, s = txt.spans.find(s => at >= s.a && at < s.b);
            if (s) Theme.words.act(s.act); else txt.tapped();
        }
    }
    Timer { interval: 450; running: ma.pressed && !txt.wasHeld && txt.marks !== null && txt.text !== ""; onTriggered: { txt.wasHeld = true; txt.marks.hold(txt, txt.pressX, txt.pressY); } }
}
