import QtQuick
import qs.theme

// A short list of things to do, from the bottom of the screen. A tap outside puts it away.
Item {
    id: sheet
    property string title: ""
    property var items: []             // [ { id, name, icon, danger } ]
    property string note: ""           // what to know first, in full
    signal chosen(string id)
    signal closeRequested()
    Accessible.role: Accessible.PopupMenu
    Accessible.name: sheet.title
    MouseArea { anchors.fill: parent; onClicked: sheet.closeRequested() }
    Rectangle {
        x: 12
        width: parent.width - 24
        height: list.height + 24
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 68
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.panelBg
        border.width: 1
        border.color: Theme.panelBorder
        MouseArea { anchors.fill: parent }
        Column {
            id: list
            x: 12
            y: 12
            width: parent.width - 24
            Text { height: 40; verticalAlignment: Text.AlignVCenter; width: parent.width; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight; text: sheet.title; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            Text { visible: sheet.note !== ""; x: 12; width: parent.width - 24; bottomPadding: Theme.space3; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap; text: sheet.note; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Repeater {
                model: sheet.items
                delegate: Rectangle {
                    id: row
                    required property var modelData
                    objectName: "sheet-" + modelData.id
                    Accessible.role: Accessible.MenuItem
                    Accessible.name: modelData.name
                    Accessible.onPressAction: sheet.chosen(row.modelData.id)
                    width: parent.width
                    height: 56
                    radius: Theme.radius
                    color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent"
                    Glyph { x: 14; anchors.verticalCenter: parent.verticalCenter; name: row.modelData.icon; size: Theme.iconLg; ink: row.modelData.danger ? Theme.redText : Theme.c.fg }
                    Text { x: 56; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 68; elide: Text.ElideRight; text: row.modelData.name; textFormat: Text.PlainText; color: row.modelData.danger ? Theme.redText : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg }
                    MouseArea { id: rowMa; anchors.fill: parent; onClicked: sheet.chosen(row.modelData.id) }
                }
            }
        }
    }
}
