import QtQuick
import qs.theme

// A few words at the bottom of a page that go by themselves, with Undo when what they say can be undone.
Rectangle {
    id: toast
    property string text: ""
    property bool undo: false
    property int lift: 0               // over the keyboard or a bar
    signal undone()
    function say(words, undo) { toast.text = words; toast.undo = undo === true; away.restart(); }
    function hide() { toast.text = ""; }
    Timer { id: away; interval: toast.undo ? 8000 : 4000; onTriggered: toast.text = "" }
    objectName: "toast"
    Accessible.role: Accessible.StaticText
    Accessible.name: toast.text
    visible: toast.text !== ""
    x: Theme.space3
    width: parent.width - 2 * Theme.space3
    height: Math.max(60, said.height + 28)
    y: parent.height - height - Theme.space3 - toast.lift
    radius: Theme.phoneIos ? Theme.radius : Theme.radiusLg
    color: Theme.phoneAndroid ? Theme.c.fg : Theme.c.surface
    border.width: Theme.phoneAndroid ? 0 : 1
    border.color: Theme.c.border
    readonly property color ink: Theme.phoneAndroid ? Theme.c.bg : Theme.c.fg
    MouseArea { anchors.fill: parent; onClicked: toast.text = "" }
    Text { id: said; x: 16; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 32 - (toast.undo ? 90 : 0); wrapMode: Text.WordWrap; text: toast.text; textFormat: Text.PlainText; color: toast.ink; font.family: Theme.font; font.pixelSize: Theme.textMd }
    Item {
        visible: toast.undo
        anchors.right: parent.right
        width: 92
        height: parent.height
        objectName: "toast-undo"
        Accessible.role: Accessible.Button
        Accessible.name: "Undo"
        Accessible.onPressAction: undoMa.go()
        Text { anchors.centerIn: parent; text: "Undo"; color: Theme.phoneIos ? Theme.c.accent : Theme.phoneAndroid ? Theme.c.accent2 : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Bold }
        MouseArea { id: undoMa; anchors.fill: parent; function go() { toast.text = ""; toast.undone(); } onClicked: undoMa.go() }
    }
}
