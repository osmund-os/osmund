import QtQuick
import qs.controls
import qs.theme

// A short note, written where it stands. It is kept when you press Enter or go elsewhere.
HomeWidget {
    id: w
    ownTap: true
    readonly property string note: String(w.settings.text || "")
    property bool editing: false
    onTapped: { input.text = w.note; w.editing = true; input.forceActiveFocus(); if (Theme.phone) Theme.fieldTapped(); }
    function done() { if (!w.editing) return; w.editing = false; if (input.text !== w.note) w.save({ text: input.text }); }
    Column {
        anchors.fill: parent
        anchors.margins: Theme.space3
        spacing: Theme.space1
        Text { text: "Note"; color: Theme.c.accent; font.family: Theme.font; font.weight: Font.DemiBold; font.pixelSize: Theme.textSm }
        Text { visible: !w.editing; width: parent.width; height: w.height - 2 * Theme.space3 - Theme.textSm * 2; text: w.note !== "" ? w.note : "Tap to write"; color: w.note !== "" ? Theme.c.fg : Theme.c.muted; wrapMode: Text.Wrap; elide: Text.ElideRight; font.family: Theme.font; font.pixelSize: Theme.textMd }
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
