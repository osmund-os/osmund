import QtQuick
import qs.theme

// A setting that is on or off. The whole row is the switch, so it is easy to hit.
Item {
    id: row
    property string label: ""
    property bool checked: false
    signal toggled()
    width: parent ? parent.width : 0
    height: Theme.controlH + 8
    Accessible.role: Accessible.CheckBox
    Accessible.name: row.label
    Accessible.checked: row.checked
    Accessible.onPressAction: row.toggled()
    Text {
        anchors.verticalCenter: parent.verticalCenter
        width: parent.width - Theme.phoneSwitchW - 24
        text: row.label
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
        elide: Text.ElideRight
    }
    ObToggle { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; width: Theme.phoneSwitchW; height: Theme.phoneSwitchH; checked: row.checked }
    MouseArea { anchors.fill: parent; onClicked: row.toggled() }
}
