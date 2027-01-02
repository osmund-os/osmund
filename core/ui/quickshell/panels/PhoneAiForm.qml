import QtQuick
import qs.controls
import qs.theme

// One thing to type: a name, a key, a password, an address, or a few lines of rules.
Item {
    id: form
    objectName: "ai-form"
    Accessible.role: Accessible.Pane
    Accessible.name: form.ask ? form.ask.title : ""
    property var ask: null             // { id, title, note, value, lines, hidden, hint, yes, kind, most }
    property string wrong: ""
    signal done(var ask, string text)
    signal closeRequested()
    visible: form.ask !== null
    readonly property bool many: form.ask !== null && form.ask.lines > 1
    readonly property bool hidden: form.ask !== null && form.ask.hidden === true
    onAskChanged: {
        form.wrong = "";
        one.clear();
        box.text = "";
        picker.end();
        if (!form.ask) return;
        if (form.ask.lines > 1) box.text = form.ask.value || ""; else one.insert(form.ask.value || "");
    }
    function goBack() { if (picker.box) { picker.end(); return true; } if (!form.ask) return false; form.closeRequested(); return true; }
    function send() { const a = form.ask; form.done(a, a.lines > 1 ? box.text : one.text); }
    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    MouseArea { anchors.fill: parent }
    PhoneAiHead { id: bar; title: form.ask ? form.ask.title : ""; onBack: form.closeRequested() }
    Column {
        x: Theme.space4
        y: bar.height + 4
        width: parent.width - 2 * Theme.space4
        spacing: Theme.space3
        Text { visible: text !== ""; width: parent.width; wrapMode: Text.WordWrap; text: form.ask && form.ask.note ? form.ask.note : ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
        Rectangle {
            visible: !form.many
            width: parent.width
            height: 60
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: Theme.focusWidth
            border.color: Theme.focusRing
            EditLine {
                id: one
                shown: form.ask !== null
                x: Theme.space3
                width: parent.width - 2 * Theme.space3
                height: parent.height
                objectName: form.hidden ? "ai-field-password" : "ai-field"
                placeholder: form.ask ? form.ask.hint || "" : ""
                limit: form.ask && form.ask.most ? form.ask.most : 400
                size: 16
                hidden: form.hidden
                marks: picker
            }
        }
        PhoneEntry { id: box; visible: form.many; width: parent.width; lines: 9; most: 8000; active: true; placeholder: form.ask ? form.ask.hint || "" : ""; marks: picker }
        Text { visible: form.wrong !== ""; width: parent.width; wrapMode: Text.WordWrap; text: form.wrong; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.text }
        Row {
            spacing: Theme.space2
            ObButton { semanticId: "ai-form-yes"; kind: "primary"; height: Theme.controlH; text: form.ask && form.ask.yes ? form.ask.yes : "Save"; onClicked: form.send() }
            ObButton { semanticId: "ai-form-no"; height: Theme.controlH; text: "Cancel"; onClicked: form.closeRequested() }
        }
    }
    TouchKeyboard {
        id: keys
        visible: form.visible
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: implicitHeight
        into: form.many ? box : one
        kind: form.hidden ? "password" : form.ask && form.ask.kind ? form.ask.kind : "text"
        secret: form.hidden
        lines: form.many
        enter: form.many ? "" : "done"
        onKeyPressed: t => { if (form.many) box.type(t); else one.insert(t); }
        onBackspacePressed: { if (form.many) box.erase(); else one.erase(); }
        onEnterPressed: { if (form.many) box.type("\n"); else form.send(); }
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
