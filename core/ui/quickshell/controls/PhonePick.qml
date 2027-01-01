import QtQuick
import qs.theme

// One line of a list to choose from: a ring when only one can be on, a box when several can.
Item {
    id: pick
    property string text: ""
    property string semanticId: ""
    property bool on: false
    property bool many: false
    signal picked()
    height: 52
    objectName: pick.semanticId
    Accessible.role: pick.many ? Accessible.CheckBox : Accessible.RadioButton
    Accessible.name: pick.text
    Accessible.checked: pick.on
    Accessible.onPressAction: pick.picked()
    Rectangle { anchors.fill: parent; radius: Theme.radius; color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : pick.on ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
    Rectangle {
        x: 12
        anchors.verticalCenter: parent.verticalCenter
        width: 24
        height: 24
        radius: pick.many ? 7 : 12
        color: pick.on && pick.many ? Theme.c.accent : "transparent"
        border.width: 2
        border.color: pick.on ? Theme.c.accent : Theme.c.muted
        Rectangle { visible: pick.on && !pick.many; anchors.centerIn: parent; width: 12; height: 12; radius: Theme.radiusSm; color: Theme.c.accent }
        Glyph { visible: pick.on && pick.many; anchors.centerIn: parent; name: "check"; size: 18; ink: Theme.onAccent }
    }
    Text { x: 50; width: parent.width - 62; anchors.verticalCenter: parent.verticalCenter; text: pick.text; textFormat: Text.PlainText; elide: Text.ElideRight; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: pick.on ? Font.DemiBold : Font.Normal }
    MouseArea { id: ma; anchors.fill: parent; onClicked: pick.picked() }
}
