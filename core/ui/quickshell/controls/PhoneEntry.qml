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

    function type(t) { entry.text = (entry.text + t).slice(0, entry.most); }
    function erase() { entry.text = Array.from(entry.text).slice(0, -1).join(""); }

    height: Math.max(Theme.controlH, Math.min(words.implicitHeight, entry.lines * 21) + 26)
    radius: Theme.radiusLg
    color: Theme.c.surface
    border.width: entry.active ? Theme.focusWidth : 1
    border.color: entry.active ? Theme.focusRing : Theme.c.border
    clip: true
    Glyph { id: pic; visible: entry.icon !== ""; x: 14; anchors.verticalCenter: parent.verticalCenter; name: entry.icon; size: Theme.icon; ink: Theme.c.muted }
    Item {
        x: entry.icon !== "" ? 44 : 16
        y: 13
        width: parent.width - x - 14
        height: parent.height - 26
        clip: true
        Text {
            id: words
            width: parent.width
            // The end stays in view: that is where typing happens
            anchors.bottom: parent.bottom
            text: entry.text + (entry.active ? "|" : "")
            textFormat: Text.PlainText
            wrapMode: entry.lines > 1 ? Text.Wrap : Text.NoWrap
            elide: entry.lines > 1 ? Text.ElideNone : Text.ElideLeft
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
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
    MouseArea { anchors.fill: parent; onClicked: entry.tapped() }
}
