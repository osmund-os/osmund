import QtQuick
import qs.controls
import qs.theme

// A note of the Notes app: the one it was given, else the pinned or newest one. A tap opens it there. Where there is
// no Notes app, as on a computer, it is a short note of its own, written where it stands.
HomeWidget {
    id: w
    ownTap: true
    readonly property string note: String(w.settings.text || "")
    property bool editing: false
    property var shown: null           // { name, title, lines }
    readonly property int version: Everyday.notes
    onVersionChanged: w.look()
    onAwakeChanged: if (w.awake) w.look()
    Component.onCompleted: w.look()
    Connections {
        target: Everyday
        function onThereChanged() { w.look(); }
        function onNoteMoved(from, to) { if (w.settings.note === from) w.save({ note: to }); }
    }
    function look() {
        if (!Everyday.there || !w.awake) return;
        // What was written on the widget before there was an app becomes a note like the others
        if (w.note !== "") { Everyday.ask({ app: "notes", cmd: "save", name: "", text: w.note }, r => { if (r.ok) { w.save({ note: r.name }); Everyday.notes += 1; } }); return; }
        Everyday.ask({ app: "notes", cmd: "glance", name: String(w.settings.note || "") }, r => { if (r.ok) w.shown = r.note; });
    }
    onTapped: {
        if (Everyday.there) { w.open("notes", w.shown ? w.shown.name : "new"); return; }
        input.text = w.note;
        w.editing = true;
        input.forceActiveFocus();
        if (Theme.phone) Theme.fieldTapped();
    }
    function done() { if (!w.editing) return; w.editing = false; if (input.text !== w.note) w.save({ text: input.text }); }
    Column {
        anchors.fill: parent
        anchors.margins: Theme.space3
        spacing: Theme.space1
        Text { width: parent.width; elide: Text.ElideRight; text: w.shown ? w.shown.title || "Note" : "Note"; textFormat: Text.PlainText; color: w.shown ? Theme.c.fg : Theme.c.accent; font.family: Theme.font; font.weight: Font.DemiBold; font.pixelSize: w.shown ? Theme.textMd : Theme.textSm }
        Text { visible: !w.editing && !w.shown; width: parent.width; height: w.height - 2 * Theme.space3 - Theme.textSm * 2; text: w.note !== "" ? w.note : "Tap to write"; textFormat: Text.PlainText; color: w.note !== "" ? Theme.c.fg : Theme.c.muted; wrapMode: Text.Wrap; elide: Text.ElideRight; font.family: Theme.font; font.pixelSize: Theme.textMd }
        Repeater {
            model: w.shown ? w.shown.lines.slice(0, Math.max(0, Math.floor((w.height - 2 * Theme.space3 - 20) / 21))) : []
            delegate: Item {
                required property var modelData
                width: w.width - 2 * Theme.space3
                height: 17
                Rectangle { visible: modelData.box; y: 1; width: 14; height: 14; radius: Theme.radiusXs; color: modelData.on ? Theme.c.accent : "transparent"; border.width: 1; border.color: modelData.on ? Theme.c.accent : Theme.c.muted
                    Glyph { visible: modelData.on; anchors.centerIn: parent; name: "check"; size: 12; stroke: 3; ink: Theme.onAccent } }
                Text { x: modelData.box ? 20 : 0; width: parent.width - x; elide: Text.ElideRight; text: modelData.t; textFormat: Text.PlainText; color: modelData.on ? Theme.c.muted : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
        }
        TextInput {
            id: input
            visible: w.editing
            width: parent.width
            color: Theme.c.fg
            clip: true
            maximumLength: 500
            font.family: Theme.font
            font.pixelSize: Theme.textMd
            onAccepted: w.done()
            onActiveFocusChanged: if (!activeFocus) w.done()
            objectName: "home-note"
            Accessible.role: Accessible.EditableText
            Accessible.name: "Note"
        }
    }
}
