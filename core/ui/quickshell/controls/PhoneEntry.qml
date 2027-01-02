import QtQuick
import qs.theme
import "TextPlaces.js" as Places

// A box that OSmund's own keyboard types into. The panel holding it passes on the keys. With `marks` (a
// PhoneSelect in the same panel) a finger that is held, or taps twice, picks words in it.
Rectangle {
    id: entry
    property string text: ""
    property string placeholder: ""
    property string icon: ""
    property bool active: false
    property bool numbers: false       // a phone number: nothing else can be pasted
    property int most: 200
    property int lines: 1              // grows up to this many
    property bool centred: false       // one line, in the middle
    property bool atEnd: false         // one line, against the right edge, as sums are written
    signal tapped()
    objectName: "entry-" + entry.placeholder
    Accessible.role: Accessible.EditableText
    Accessible.name: entry.placeholder
    Accessible.onPressAction: entry.tapped()

    // Where the cursor is: a place in the text. Outside changes to the text put it at the end.
    property int cursor: 0
    property bool own: false
    property bool given: false         // the text belongs to someone else, who is told of changes
    signal edited(string next)
    function change(next, at) {
        entry.own = true;
        if (entry.given) entry.edited(next); else entry.text = next;
        entry.cursor = Math.max(0, Math.min(next.length, at));
        entry.own = false;
        entry.follow(entry.cursor);
        beam.on = true;
        blink.restart();
    }
    onTextChanged: if (!entry.own) { entry.cursor = entry.text.length; entry.follow(entry.cursor); }
    onCursorChanged: if (!entry.own && entry.markA === entry.markB) entry.follow(entry.cursor)
    Component.onCompleted: { entry.cursor = entry.text.length; entry.follow(entry.cursor); }

    function type(t) {
        if (entry.markB > entry.markA) { entry.put(entry.markA, entry.markB, t); return; }
        const at = Places.snap(entry.text, entry.cursor), add = Places.fit(entry.clean(t), entry.most - entry.text.length);
        if (add !== "") entry.change(entry.text.slice(0, at) + add + entry.text.slice(at), at + add.length);
    }
    // What this box can hold
    function clean(t) { return entry.numbers ? t.replace(/[^0-9+*#() -]+/g, "") : entry.lines > 1 ? t.replace(/\r/g, "") : t.replace(/[\r\n\t]+/g, " "); }
    function erase() {
        if (entry.markB > entry.markA) { entry.put(entry.markA, entry.markB, ""); return; }
        const at = Places.snap(entry.text, entry.cursor);
        if (at <= 0) return;
        const left = Places.back(entry.text, at);
        entry.change(entry.text.slice(0, left) + entry.text.slice(at), left);
    }

    // ---- Picking. `marks` sets what is picked
    property var marks: null
    property int markA: 0
    property int markB: 0
    readonly property bool editable: true
    readonly property bool secret: false
    property string face: "m"          // one width; or r, s, b: the letters of the page, for writing in it
    property var page: null            // the Flickable it is in, and how tall that really is
    property real pageTall: 0
    readonly property var extras: []
    // Puts `t` where a to b was, as when typing or pasting over what is picked
    function put(a, b, t) {
        if (entry.marks && entry.marks.box === entry) entry.marks.end();
        entry.markA = 0;
        entry.markB = 0;
        const add = Places.fit(entry.clean(t), entry.most - entry.text.length + b - a);
        entry.change(entry.text.slice(0, a) + add + entry.text.slice(b), a + add.length);
    }
    function whole(at) { return Places.word(entry.text, at); }
    function rowAt(y) { return Math.max(0, Math.min(entry.places.length - 1, Math.floor((y - page_.y - entry.slideY) / entry.rowH))); }
    function on(x, y) { return Places.on(entry.places, entry.rowAt(y), x - page_.x - entry.slideX); }
    function near(x, y) { return Places.near(entry.places, entry.rowAt(y), x - page_.x - entry.slideX); }
    // Beyond the end of a line there is no word to pick
    function past(x, y) { return x - page_.x - entry.slideX > Places.widthOf(entry.places, entry.rowAt(y)) + 14; }
    function spot(at) { const s = Places.spot(entry.places, at); return { x: page_.x + entry.slideX + s.x, y: page_.y + entry.slideY + s.row * entry.rowH, h: entry.rowH, row: s.row }; }
    function rowText(row) { const l = entry.places[Math.min(row, entry.places.length - 1)]; return entry.text.slice(l.from, l.to); }
    function rowFrom(row) { return page_.x + entry.slideX; }
    function boxes(a, b) { return Places.runs(entry.places, a, b).map(r => ({ x: page_.x + entry.slideX + r.x, y: page_.y + entry.slideY + r.row * entry.rowH, w: r.w, h: entry.rowH })); }
    function tapAt(x, y) { entry.cursor = entry.near(x, y); entry.tapped(); }

    // ---- Letters of one width, so that a tap finds its place exactly. What the face lacks has the width of
    // the face it is borrowed from
    property int size: Theme.text
    readonly property int rowH: Math.round(entry.size * 1.375)
    property bool bare: false          // no box round it: a line of the page it is in
    readonly property int edge: entry.bare ? 6 : 13
    readonly property int inset: entry.icon !== "" ? 44 : entry.bare ? 0 : 16
    readonly property real room: Math.max(40, entry.width - entry.inset - (entry.bare ? 2 : 18))
    property int known: 0
    readonly property var places: { entry.known; return Places.lines(entry.text, entry.size, entry.lines > 1 ? Math.floor(entry.room) : 0, c => Theme.words ? Theme.words.em(entry.face, c) : 0.6); }
    onPlacesChanged: if (Theme.words) Theme.words.learn(entry.face, entry.text)
    Connections { target: Theme; function onWordsMeasured() { if (entry.face !== "m" || !/^[ -~\n]*$/.test(entry.text)) { entry.known += 1; entry.follow(entry.cursor); } } }

    // One line slides sideways to keep a place in view, several slide up
    property real slideX: 0
    property real slideY: 0
    function follow(at) {
        const s = Places.spot(entry.places, at), wide = Places.widthOf(entry.places, 0);
        if (entry.lines > 1) {
            const y = s.row * entry.rowH, high = entry.lines * entry.rowH, tall = entry.places.length * entry.rowH;
            entry.slideX = 0;
            entry.slideY = Math.min(0, Math.max(high - tall, entry.slideY + y < 0 ? -y : entry.slideY + y + entry.rowH > high ? high - y - entry.rowH : entry.slideY));
        } else if (entry.centred && wide <= entry.room - 2) entry.slideX = Math.round((entry.room - wide) / 2);
        else if (entry.atEnd && wide <= entry.room - 2) entry.slideX = Math.round(entry.room - 2 - wide);
        else entry.slideX = Math.min(0, Math.max(entry.room - 2 - wide, entry.slideX + s.x < 0 ? -s.x : entry.slideX + s.x > entry.room - 2 ? entry.room - 2 - s.x : entry.slideX));
    }
    onWidthChanged: entry.follow(entry.cursor)
    // Once more when the size and the lines have caught up with a new text
    onTextLengthChanged: settle.restart()
    onSizeChanged: settle.restart()
    readonly property int textLength: entry.text.length
    Timer { id: settle; interval: 1; onTriggered: if (entry.markA === entry.markB) entry.follow(entry.cursor) }
    readonly property var beamAt: Places.spot(entry.places, entry.cursor)

    height: Math.max(entry.bare ? 0 : Theme.controlH, Math.min(entry.places.length, entry.lines) * entry.rowH + 2 * entry.edge)
    radius: Theme.radiusLg
    color: entry.bare ? "transparent" : Theme.c.surface
    border.width: entry.bare ? 0 : entry.active ? Theme.focusWidth : 1
    border.color: entry.active ? Theme.focusRing : Theme.c.border
    clip: true
    Glyph { id: pic; visible: entry.icon !== ""; x: 14; anchors.verticalCenter: parent.verticalCenter; name: entry.icon; size: Theme.icon; ink: Theme.c.muted }
    Item {
        x: entry.inset
        id: page_
        y: entry.lines > 1 ? entry.edge : Math.round((entry.height - entry.rowH) / 2)
        width: parent.width - x - (entry.bare ? 0 : 14)
        height: entry.lines > 1 ? parent.height - 2 * entry.edge : entry.rowH
        clip: true
        Repeater {
            model: entry.markB > entry.markA ? Places.runs(entry.places, entry.markA, entry.markB) : []
            delegate: Rectangle { required property var modelData; x: entry.slideX + modelData.x; y: entry.slideY + modelData.row * entry.rowH; width: modelData.w; height: entry.rowH; color: Theme.alpha(Theme.c.accent, 0.38) }
        }
        Repeater {
            model: entry.places.length
            delegate: Text {
                required property int index
                x: entry.slideX
                y: entry.slideY + index * entry.rowH
                height: entry.rowH
                verticalAlignment: Text.AlignVCenter
                text: index < entry.places.length ? entry.text.slice(entry.places[index].from, entry.places[index].to) : ""
                textFormat: Text.PlainText
                color: Theme.c.fg
                font.family: entry.face === "m" ? Theme.mono : Theme.font
                font.pixelSize: entry.size
                font.weight: entry.face === "b" ? Font.Bold : entry.face === "s" ? Font.DemiBold : Font.Normal
            }
        }
        Rectangle {
            id: beam
            property bool on: true
            visible: entry.active && on && entry.markA === entry.markB
            x: entry.slideX + entry.beamAt.x
            y: entry.slideY + entry.beamAt.row * entry.rowH
            width: 2
            height: entry.rowH
            color: Theme.c.accent
        }
        Timer { id: blink; interval: 550; running: entry.active && Theme.awake; repeat: true; onTriggered: beam.on = !beam.on }
    }
    Text {
        visible: entry.text === ""
        x: entry.inset + (entry.active ? 6 : 0)
        anchors.verticalCenter: parent.verticalCenter
        text: entry.placeholder
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    // A tap or a drag puts the cursor there. Held still, or tapped twice, it picks a word
    MouseArea {
        id: ma
        property real pressX: 0
        property real pressY: 0
        property bool wasHeld: false
        property bool strayed: false
        anchors.fill: parent
        function pick() { ma.wasHeld = true; entry.marks.hold(entry, ma.pressX, ma.pressY); }
        onPressed: m => {
            ma.pressX = m.x;
            ma.pressY = m.y;
            ma.wasHeld = false;
            ma.strayed = false;
            entry.cursor = entry.near(m.x, m.y);
            beam.on = true;
            blink.restart();
            if (entry.marks && entry.marks.twice(entry, m.x, m.y) && entry.text !== "") ma.pick();
        }
        onPositionChanged: m => {
            if (!ma.pressed || ma.wasHeld) return;
            if (Math.abs(m.x - ma.pressX) > 10 || Math.abs(m.y - ma.pressY) > 10) ma.strayed = true;
            if (ma.strayed) entry.cursor = entry.near(m.x, m.y);
        }
        onReleased: if (ma.wasHeld && entry.marks) entry.marks.lift()
        onClicked: entry.tapped()
    }
    Timer { interval: 450; running: ma.pressed && !ma.wasHeld && !ma.strayed && entry.marks !== null; onTriggered: ma.pick() }
}
