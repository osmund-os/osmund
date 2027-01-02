import QtQuick
import qs.theme

// A setting that is on or off. The whole row is the switch, so it is easy to hit.
Item {
    id: row
    property string label: ""
    property bool checked: false
    signal toggled()
    width: parent ? parent.width : 0
    implicitHeight: Math.max(Theme.controlH, toggle.implicitHeight) + Theme.space2
    height: implicitHeight
    Accessible.role: Accessible.Grouping
    Accessible.name: row.label
    MouseArea { anchors.fill: parent; onClicked: row.toggled() }
    Text {
        anchors.left: parent.left
        anchors.right: toggle.left
        anchors.rightMargin: Theme.space3
        anchors.verticalCenter: parent.verticalCenter
        text: row.label
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
        elide: Text.ElideRight
    }
    ObToggle {
        id: toggle
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        label: row.label
        checked: row.checked
        onToggled: row.toggled()
    }
}
