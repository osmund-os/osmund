import QtQuick
import qs.theme

// A box that OSmund's own keyboard types into. The panel holding it passes on the keys.
Rectangle {
    id: entry
    property string text: ""
    property string placeholder: ""
    property string icon: ""
    property bool active: false
    property bool numbers: false       // a phone number: the keyboard opens on digits
    property int most: 200
    property int lines: 1              // grows up to this many
    signal tapped()
    objectName: "entry-" + entry.placeholder
    Accessible.role: Accessible.EditableText
    Accessible.name: entry.placeholder
    Accessible.onPressAction: entry.tapped()

    // Where the cursor is: letters before it. Outside changes to the text put it at the end.
    property int cursor: 0
    property bool own: false
    property bool given: false         // the text belongs to someone else, who is told of changes
    signal edited(string next)
    function change(next, at) {
        entry.own = true;
        if (entry.given) entry.edited(next); else entry.text = next;
        entry.cursor = Math.max(0, Math.min(next.length, at));
        entry.own = false;
        beam.on = true;
        blink.restart();
    }
    onTextChanged: if (!entry.own) entry.cursor = entry.text.length
    Component.onCompleted: entry.cursor = entry.text.length

    function type(t) {
        const add = t.slice(0, Math.max(0, entry.most - entry.text.length)), at = Math.min(entry.cursor, entry.text.length);
        if (add !== "") entry.change(entry.text.slice(0, at) + add + entry.text.slice(at), at + add.length);
    }
    function erase() {
        const at = Math.min(entry.cursor, entry.text.length);
        if (at <= 0) return;
        // A pair that makes one character goes together
        const size = at > 1 && /[\uDC00-\uDFFF]/.test(entry.text[at - 1]) ? 2 : 1;
        const left = entry.text.slice(0, at - size);
        entry.change(left + entry.text.slice(at), left.length);   // counted again: our engine counts bytes, and é has two
    }

    // Letters of one width, so a tap finds its place exactly and the lines break where we say
    readonly property int size: Theme.text
    readonly property real cell: size * 0.6
    readonly property int rowH: 22
    readonly property int columns: Math.max(4, Math.floor((width - (icon !== "" ? 44 : 16) - 18) / cell))
    readonly property var rows: entry.lines > 1 ? entry.broken(entry.text, entry.columns) : [0]
    readonly property int row: { let r = 0; for (let i = 0; i < rows.length; i++) if (rows[i] <= cursor) r = i; return r; }
    // One line slides sideways to keep the cursor in view, several slide up
    readonly property real slideX: entry.lines > 1 ? 0 : Math.min(0, (columns - 1 - cursor) * cell)
    readonly property real slideY: Math.min(0, (entry.lines - 1 - row) * rowH)
    function broken(t, wide) {
        const at = [0];
        let start = 0, gap = -1;
        for (let i = 0; i < t.length; i++) {
            if (t[i] === "\n") { start = i + 1; at.push(start); gap = -1; continue; }
            if (i - start >= wide) { start = gap >= start ? gap + 1 : i; at.push(start); gap = -1; }
            if (t[i] === " ") gap = i;
        }
        return at;
    }
    function lineText(i) { return entry.text.slice(entry.rows[i], i + 1 < entry.rows.length ? entry.rows[i + 1] : entry.text.length).replace("\n", ""); }
    function place(x, y) {
        const r = Math.max(0, Math.min(entry.rows.length - 1, Math.floor((y - entry.slideY) / entry.rowH)));
        const end = r + 1 < entry.rows.length ? entry.rows[r + 1] - 1 : entry.text.length;
        entry.cursor = Math.max(entry.rows[r], Math.min(end, entry.rows[r] + Math.round((x - entry.slideX) / entry.cell)));
        beam.on = true;
        blink.restart();
    }

    height: Math.max(Theme.controlH, Math.min(entry.rows.length, entry.lines) * entry.rowH + 26)
    radius: Theme.radiusLg
    color: Theme.c.surface
    border.width: entry.active ? Theme.focusWidth : 1
    border.color: entry.active ? Theme.focusRing : Theme.c.border
    clip: true
    Glyph { id: pic; visible: entry.icon !== ""; x: 14; anchors.verticalCenter: parent.verticalCenter; name: entry.icon; size: Theme.icon; ink: Theme.c.muted }
    Item {
        x: entry.icon !== "" ? 44 : 16
        id: page
        y: 13
        width: parent.width - x - 14
        height: parent.height - 26
        clip: true
        Repeater {
            model: entry.rows.length
            delegate: Text {
                required property int index
                x: entry.slideX
                y: entry.slideY + index * entry.rowH
                height: entry.rowH
                verticalAlignment: Text.AlignVCenter
                text: entry.lineText(index)
                textFormat: Text.PlainText
                color: Theme.c.fg
                font.family: Theme.mono
                font.pixelSize: entry.size
            }
        }
        Rectangle {
            id: beam
            property bool on: true
            visible: entry.active && on
            x: entry.slideX + (entry.cursor - entry.rows[entry.row]) * entry.cell
            y: entry.slideY + entry.row * entry.rowH
            width: 2
            height: entry.rowH
            color: Theme.c.accent
        }
        Timer { id: blink; interval: 550; running: entry.active; repeat: true; onTriggered: beam.on = !beam.on }
    }
    Text {
        visible: entry.text === ""
        x: (entry.icon !== "" ? 44 : 16) + (entry.active ? 6 : 0)
        anchors.verticalCenter: parent.verticalCenter
        text: entry.placeholder
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    // A tap or a drag puts the cursor there
    MouseArea {
        anchors.fill: parent
        onPressed: m => entry.place(m.x - page.x, m.y - page.y)
        onPositionChanged: m => { if (pressed) entry.place(m.x - page.x, m.y - page.y); }
        onClicked: entry.tapped()
    }
}
