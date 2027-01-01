import QtQuick
import qs.theme
import "TextPlaces.js" as Places

// One line of text with a cursor, for use with the on-screen keyboard. Tap or drag to put the cursor
// where you want it; typing and deleting happen there. Every letter is the same width, so a tap lands
// between the right two, and 0 and O or 1 and l look different in a password. With `marks` (a PhoneSelect in
// the same panel) a finger that is held picks words. What is hidden is only picked whole, and never copied.
Item {
    id: line
    property bool shown: true          // its page is open. `visible` is its own only, and the beam would blink behind closed pages
    property string text: ""
    property int cursor: 0             // a place in the text
    property bool hidden: false        // show dots
    property bool guarded: line.hidden // a password, also while it shows: it is never copied
    property string placeholder: ""
    property int limit: 64
    property int size: 18
    signal edited()

    readonly property int margin: 12
    property int known: 0
    readonly property string seen: line.hidden ? "•".repeat(Places.letters(line.text).length) : line.text
    readonly property var places: { line.known; return Places.lines(line.seen, line.size, 0, c => c !== "•" && Theme.words ? Theme.words.em("m", c) : 0.6); }
    onPlacesChanged: if (Theme.words && !line.hidden) Theme.words.learn("m", line.text)
    Connections { target: Theme; function onWordsMeasured() { if (!line.hidden) line.known += 1; } }
    // From a place in the text to one in what is seen, and back: a dot isn't as long as its letter
    function dots(at) { return line.hidden ? "•".repeat(Places.letters(line.text.slice(0, at)).length).length : at; }
    function undots(at) {
        if (!line.hidden) return at;
        const n = Places.letters(line.seen.slice(0, at)).length, all = Places.letters(line.text);
        return n < all.length ? all[n].at : line.text.length;
    }
    // Long text slides so that the cursor, or the handle that moves, stays in view
    property int inView: line.cursor
    function follow(at) { line.inView = at; }
    onCursorChanged: line.inView = line.cursor
    readonly property real slide: Math.min(0, width - margin - Places.spot(line.places, line.dots(line.inView)).x)

    implicitHeight: 48
    clip: true
    Accessible.role: Accessible.EditableText
    Accessible.name: placeholder
    Accessible.passwordEdit: hidden

    function insert(t) {
        const a = line.markB > line.markA ? line.markA : line.cursor;
        line.put(a, line.markB > line.markA ? line.markB : a, t);
    }
    function erase() {
        if (line.markB > line.markA) { line.put(line.markA, line.markB, ""); return; }
        if (line.cursor > 0) line.put(Places.back(line.text, line.cursor), line.cursor, "");
    }
    function clear() { line.text = ""; line.cursor = 0; }
    function place(x) {
        line.cursor = line.near(x, 0);
        blink.restart();
        beam.on = true;
    }

    // ---- Picking
    property var marks: null
    property int markA: 0
    property int markB: 0
    readonly property bool editable: true
    readonly property bool secret: line.guarded
    readonly property string face: "m"
    readonly property var page: null
    readonly property real pageTall: 0
    readonly property var extras: []
    function put(a, b, t) {
        if (line.marks && line.marks.box === line) line.marks.end();
        line.markA = 0;
        line.markB = 0;
        const add = Places.fit(t.replace(/[\r\n\t]+/g, ""), line.limit - line.text.length + b - a);
        if (add === "" && a === b) return;
        line.text = line.text.slice(0, a) + add + line.text.slice(b);
        line.cursor = a + add.length;
        blink.restart();
        beam.on = true;
        line.edited();
    }
    readonly property real rowH: line.size + 10
    readonly property real rowY: Math.round((line.height - line.rowH) / 2)
    function whole(at) { return Places.word(line.text, at); }
    function on(x, y) { return line.undots(Places.on(line.places, 0, x - line.slide)); }
    function near(x, y) { return line.undots(Places.near(line.places, 0, x - line.slide)); }
    function past(x, y) { return x - line.slide > Places.widthOf(line.places, 0) + 14; }
    function spot(at) { return { x: line.slide + Places.spot(line.places, line.dots(at)).x, y: line.rowY, h: line.rowH, row: 0 }; }
    function rowText(row) { return line.seen; }
    function rowFrom(row) { return line.slide; }
    function boxes(a, b) { return Places.runs(line.places, line.dots(a), line.dots(b)).map(r => ({ x: line.slide + r.x, y: line.rowY, w: r.w, h: line.rowH })); }
    function tapAt(x, y) { line.place(x); }

    Repeater {
        model: line.markB > line.markA ? line.boxes(line.markA, line.markB) : []
        delegate: Rectangle { required property var modelData; x: modelData.x; y: modelData.y; width: modelData.w; height: modelData.h; color: Theme.alpha(Theme.c.accent, 0.38) }
    }
    Text {
        visible: line.text === ""
        x: 6
        anchors.verticalCenter: parent.verticalCenter
        text: line.placeholder
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: line.size
    }
    Text {
        x: line.slide
        anchors.verticalCenter: parent.verticalCenter
        text: line.seen
        textFormat: Text.PlainText
        color: Theme.c.fg
        font.family: Theme.mono
        font.pixelSize: line.size
    }
    Rectangle {
        id: beam
        property bool on: true
        visible: on && line.markA === line.markB
        x: line.slide + Places.spot(line.places, line.dots(line.cursor)).x
        anchors.verticalCenter: parent.verticalCenter
        width: 2
        height: line.size + 10
        radius: 1
        color: Theme.c.accent
    }
    Timer { id: blink; interval: 550; running: line.visible && line.shown && Theme.awake; repeat: true; onTriggered: beam.on = !beam.on }
    MouseArea {
        id: ma
        property real pressX: 0
        property bool wasHeld: false
        property bool strayed: false
        anchors.fill: parent
        function pick() { ma.wasHeld = true; line.marks.hold(line, ma.pressX, line.height / 2); }
        onPressed: m => {
            ma.pressX = m.x;
            ma.wasHeld = false;
            ma.strayed = false;
            line.place(m.x);
            if (line.marks && line.marks.twice(line, m.x, 0) && line.text !== "") ma.pick();
        }
        onPositionChanged: m => {
            if (!ma.pressed || ma.wasHeld) return;
            if (Math.abs(m.x - ma.pressX) > 10) ma.strayed = true;
            if (ma.strayed) line.place(m.x);
        }
        onReleased: if (ma.wasHeld && line.marks) line.marks.lift()
    }
    Timer { interval: 450; running: ma.pressed && !ma.wasHeld && !ma.strayed && line.marks !== null; onTriggered: ma.pick() }
}
