import QtQuick
import qs.theme

// One line of text with a cursor, for use with the on-screen keyboard. Tap or drag to put the cursor
// where you want it; typing and deleting happen there. Every letter is the same width, so a tap lands
// between the right two, and 0 and O or 1 and l look different in a password.
Item {
    id: line
    property string text: ""
    property int cursor: 0             // letters before the cursor
    property bool hidden: false        // show dots
    property string placeholder: ""
    property int limit: 64
    property int size: 18
    signal edited()

    readonly property real cell: size * 0.6          // JetBrains Mono: every letter is 0.6 of its size
    readonly property int margin: 12
    // Long text slides so the cursor stays in view
    readonly property real slide: Math.min(0, width - margin - cursor * cell)

    implicitHeight: 48
    clip: true
    Accessible.role: Accessible.EditableText
    Accessible.name: placeholder
    Accessible.passwordEdit: hidden

    function insert(t) {
        const room = line.limit - line.text.length;
        if (room <= 0) return;
        const add = t.slice(0, room), at = line.cursor;
        line.text = line.text.slice(0, at) + add + line.text.slice(at);
        line.cursor = at + add.length;
        blink.restart();
        beam.on = true;
        line.edited();
    }
    function erase() {
        if (line.cursor <= 0) return;
        const at = line.cursor;
        const from = Theme.letterBefore(line.text, at);
        line.text = line.text.slice(0, from) + line.text.slice(at);
        line.cursor = from;
        blink.restart();
        beam.on = true;
        line.edited();
    }
    function clear() { line.text = ""; line.cursor = 0; }
    function place(x) {
        line.cursor = Math.max(0, Math.min(line.text.length, Math.round((x - line.slide) / line.cell)));
        blink.restart();
        beam.on = true;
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
        text: line.hidden ? "•".repeat(line.text.length) : line.text
        color: Theme.c.fg
        font.family: Theme.mono
        font.pixelSize: line.size
    }
    Rectangle {
        id: beam
        property bool on: true
        visible: on
        x: line.slide + line.cursor * line.cell
        anchors.verticalCenter: parent.verticalCenter
        width: 2
        height: line.size + 10
        radius: 1
        color: Theme.c.accent
    }
    Timer { id: blink; interval: 550; running: line.visible; repeat: true; onTriggered: beam.on = !beam.on }
    MouseArea {
        anchors.fill: parent
        onPressed: m => line.place(m.x)
        onPositionChanged: m => { if (pressed) line.place(m.x); }
    }
}
