import QtQuick
import qs.theme

// One of a few, side by side and all in sight.
Row {
    id: row
    property string name: ""
    property var options: []           // { id, name }
    property var chosen: null
    signal picked(var id)
    spacing: Theme.space2
    Repeater {
        model: row.options
        delegate: Rectangle {
            id: pick
            required property var modelData
            readonly property bool on: row.chosen === modelData.id
            width: Math.floor((row.width - (row.options.length - 1) * Theme.space2) / row.options.length)
            height: Theme.controlH
            radius: height / 2
            color: pick.on ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : pickMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent"
            border.width: pick.on ? 2 : 1
            border.color: pick.on ? Theme.focusRing : Theme.c.border
            objectName: row.name.toLowerCase() + "-" + modelData.id
            Accessible.role: Accessible.RadioButton
            Accessible.name: row.name + ", " + modelData.name
            Accessible.checked: pick.on
            Accessible.onPressAction: row.picked(pick.modelData.id)
            Text { anchors.centerIn: parent; text: pick.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: pick.on ? Font.DemiBold : Font.Normal }
            MouseArea { id: pickMa; anchors.fill: parent; onClicked: row.picked(pick.modelData.id) }
        }
    }
}
