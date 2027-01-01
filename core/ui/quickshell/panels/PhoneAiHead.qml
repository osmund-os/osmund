import QtQuick
import qs.controls
import qs.theme

// The bar over a page of the AI app: back, its name, and up to two things to do.
Item {
    id: bar
    property string title: ""
    property string sub: ""
    property bool canBack: true
    property var tools: []             // [ { id, name, icon } ]
    signal back()
    signal used(string id)
    signal titled()
    width: parent ? parent.width : 0
    height: 64
    Item {
        id: backButton
        visible: bar.canBack
        objectName: "ai-back"
        Accessible.role: Accessible.Button
        Accessible.name: "Back"
        Accessible.onPressAction: bar.back()
        x: 4
        y: 8
        width: 48
        height: 48
        Glyph { anchors.centerIn: parent; name: "back"; size: Theme.iconLg; ink: backMa.pressed ? Theme.c.accent : Theme.c.fg }
        MouseArea { id: backMa; anchors.fill: parent; onClicked: bar.back() }
    }
    Text { x: bar.canBack ? 56 : Theme.space4; y: bar.sub !== "" ? 11 : 19; width: parent.width - x - row.width - 8; elide: Text.ElideRight; text: bar.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: bar.canBack ? Theme.textLg : 24; font.weight: Font.Bold }
    Text { visible: bar.sub !== ""; x: bar.canBack ? 56 : Theme.space4; y: 36; width: parent.width - x - row.width - 8; elide: Text.ElideRight; text: bar.sub; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    MouseArea { x: 56; width: parent.width - 56 - row.width; height: parent.height; onClicked: bar.titled() }
    Row {
        id: row
        anchors.right: parent.right
        anchors.rightMargin: 4
        y: 8
        Repeater {
            model: bar.tools
            delegate: Item {
                id: tool
                required property var modelData
                objectName: "ai-tool-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: bar.used(tool.modelData.id)
                width: 48
                height: 48
                Glyph { anchors.centerIn: parent; name: tool.modelData.icon; size: Theme.iconLg; stroke: tool.modelData.icon === "more" ? 3 : 1.75; ink: toolMa.pressed ? Theme.c.accent : Theme.c.fg }
                MouseArea { id: toolMa; anchors.fill: parent; onClicked: bar.used(tool.modelData.id) }
            }
        }
    }
}
