import QtQuick
import qs.controls
import qs.theme

// Something attached to a message: a small picture, or a name and what it is.
Rectangle {
    id: tile
    property var file: null            // { name, kind, small, text }
    property bool removable: false
    signal removed()
    width: 84
    height: 84
    radius: Theme.radiusMd
    color: Theme.c.surface
    border.width: 1
    border.color: Theme.c.border
    clip: true
    Accessible.role: Accessible.StaticText
    Accessible.name: tile.file ? tile.file.name : ""
    readonly property bool pictured: tile.file !== null && tile.file.small !== ""
    Image { visible: tile.pictured; anchors.fill: parent; source: tile.pictured ? "file://" + tile.file.small : ""; fillMode: Image.PreserveAspectCrop }
    Glyph { visible: !tile.pictured; x: 10; y: 10; name: tile.file && tile.file.kind === "text" ? "words" : "file"; size: Theme.iconLg; ink: Theme.c.muted }
    Text { visible: !tile.pictured; x: 8; y: 42; width: parent.width - 14; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; text: !tile.file ? "" : tile.file.kind === "text" ? tile.file.text : tile.file.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs }
    Item {
        visible: tile.removable
        objectName: "ai-untray"
        Accessible.role: Accessible.Button
        Accessible.name: "Take off " + (tile.file ? tile.file.name : "")
        Accessible.onPressAction: tile.removed()
        anchors.right: parent.right
        width: 48
        height: 48
        Rectangle { x: 20; y: 4; width: 24; height: 24; radius: 12; color: Theme.c.bg; border.width: 1; border.color: Theme.c.border; Glyph { anchors.centerIn: parent; name: "close"; size: 14 } }
        MouseArea { anchors.fill: parent; onClicked: tile.removed() }
    }
}
