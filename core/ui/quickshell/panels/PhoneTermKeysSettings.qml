import QtQuick
import qs.controls
import qs.theme

// Settings, Keyboard, Terminal keys: which keys, and in what order. Tap one to pick it up, then move it, take it
// out, or tap one from below to put that in after it.
Column {
    id: page
    property string which: "terminal_keys"
    property var rows: [[], []]
    property int row: -1
    property int at: -1
    readonly property string picked: page.row >= 0 && page.rows[page.row] ? page.rows[page.row][page.at] || "" : ""
    spacing: 10
    TermKeys { id: keys }
    function look() { page.rows = keys.rows(Theme.keys ? Theme.keys.set : null, page.which); }
    function drop() { page.row = -1; page.at = -1; }
    onVisibleChanged: { page.drop(); page.look(); }
    onWhichChanged: { page.drop(); page.look(); }
    Component.onCompleted: page.look()
    function keep(rows) { const what = {}; what[page.which] = rows; if (Theme.keys) Theme.keys.choose(what); page.rows = rows; }
    function without(r, i) { return page.rows.map((row, n) => n !== r ? row : row.filter((k, j) => j !== i)); }
    function into(rows, r, i, k) { return rows.map((row, n) => n !== r ? row : row.slice(0, i).concat([k], row.slice(i))); }
    function shift(by) {
        const k = page.picked, to = page.at + by;
        if (k === "" || to < 0 || to >= page.rows[page.row].length) return;
        page.keep(page.into(page.without(page.row, page.at), page.row, to, k));
        page.at = to;
    }
    function other() {
        const k = page.picked, to = 1 - page.row;
        if (k === "" || page.rows[to].length >= keys.most) return;
        const end = Math.min(page.at, page.rows[to].length);
        page.keep(page.into(page.without(page.row, page.at), to, end, k));
        page.row = to;
        page.at = end;
    }
    function add(k) {
        const r = page.row >= 0 ? page.row : page.rows[0].length <= page.rows[1].length ? 0 : 1;
        if (page.rows[r].length >= keys.most) return;
        const i = page.row >= 0 ? page.at + 1 : page.rows[r].length;
        page.keep(page.into(page.rows, r, i, k));
        page.row = r;
        page.at = i;
    }

    component Words: Text { width: page.width; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; wrapMode: Text.WordWrap }
    component Cap: Rectangle {
        id: cap
        property string key: ""
        property bool on: false
        signal used()
        height: 44
        radius: Theme.radiusMd
        color: on ? Theme.c.accent : capMa.pressed ? Theme.alpha(Theme.c.fg, 0.24) : Theme.alpha(Theme.c.fg, 0.1)
        Accessible.role: Accessible.Button
        Accessible.name: keys.say(key)
        Accessible.onPressAction: cap.used()
        readonly property string pic: keys.pics[key] || ""
        Text { visible: cap.pic === ""; anchors.centerIn: parent; text: keys.face(cap.key); color: cap.on ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: cap.key.length > 3 ? Theme.textXs : Theme.textMd }
        Glyph { visible: cap.pic !== ""; anchors.centerIn: parent; name: cap.pic; size: Theme.icon; ink: cap.on ? Theme.onAccent : Theme.c.fg }
        MouseArea { id: capMa; anchors.fill: parent; onClicked: cap.used() }
    }

    PhoneChoice { width: page.width; name: "Which keys"; options: [{ id: "terminal_keys", name: "Terminals" }, { id: "claude_keys", name: "Claude Code" }]; chosen: page.which; onPicked: id => page.which = id }
    Repeater {
        model: 2
        delegate: Row {
            id: line
            required property int index
            readonly property var keysHere: page.rows[index] || []
            width: page.width
            height: 44
            spacing: 3
            Repeater {
                model: line.keysHere
                delegate: Cap {
                    required property int index
                    required property string modelData
                    objectName: "termkey-" + line.index + "-" + index
                    key: modelData
                    on: page.row === line.index && page.at === index
                    width: (page.width - 3 * (line.keysHere.length - 1)) / line.keysHere.length
                    onUsed: { if (on) page.drop(); else { page.row = line.index; page.at = index; } }
                }
            }
        }
    }
    Row {
        width: page.width
        spacing: 6
        opacity: page.picked === "" ? Theme.disabledOpacity : 1
        Repeater {
            model: [{ id: "left", name: "Left" }, { id: "right", name: "Right" }, { id: "row", name: "Other row" }, { id: "out", name: "Take out" }]
            delegate: ObButton {
                required property var modelData
                semanticId: "termkeys-" + modelData.id
                width: (page.width - 18) / 4
                text: modelData.name
                onClicked: {
                    if (page.picked === "") return;
                    if (modelData.id === "row") page.other();
                    else if (modelData.id === "out") { page.keep(page.without(page.row, page.at)); page.drop(); }
                    else page.shift(modelData.id === "left" ? -1 : 1);
                }
            }
        }
    }
    Words { text: "Tap a key above to move it or take it out. Tap one below to put it in. A row holds " + keys.most + "." }
    Flow {
        width: page.width
        spacing: 4
        Repeater {
            model: keys.all.filter(k => page.rows[0].indexOf(k) < 0 && page.rows[1].indexOf(k) < 0)
            delegate: Cap {
                required property string modelData
                objectName: "termkey-add-" + modelData
                key: modelData
                width: (page.width - 28) / 8
                onUsed: page.add(modelData)
            }
        }
    }
    ObButton { semanticId: "termkeys-usual"; width: page.width; kind: "ghost"; text: "Back to the usual keys"; onClicked: { const what = {}; what[page.which] = null; if (Theme.keys) Theme.keys.choose(what); page.drop(); page.look(); } }
}
