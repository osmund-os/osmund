import Quickshell
import QtQuick
import qs.controls
import qs.theme

// One app: its icon on a plate, its name below. Used by home and the app list.
Item {
    id: icon
    property var app: ({})
    signal opened()
    objectName: "app-" + (icon.app.id || "")
    Accessible.role: Accessible.Button
    Accessible.name: icon.app.name || ""
    Accessible.onPressAction: icon.opened()
    height: 112
    Rectangle {
        id: plate
        anchors.horizontalCenter: parent.horizontalCenter
        y: 4
        width: 72
        height: 72
        radius: 20
        color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.alpha(Theme.c.surface, 0.88)
        border.width: 1
        border.color: ma.pressed ? Theme.c.accent : Theme.c.border
        Image {
            id: pic
            anchors.centerIn: parent
            width: 48; height: 48
            visible: status === Image.Ready && !icon.app.glyph
            source: icon.app.glyph || !icon.app.icon ? "" : icon.app.icon.startsWith("/") ? "file://" + icon.app.icon : (Quickshell.iconPath(icon.app.icon, true) || "")
            sourceSize.width: 144; sourceSize.height: 144
            fillMode: Image.PreserveAspectFit
        }
        Glyph { anchors.centerIn: parent; visible: !pic.visible; name: icon.app.glyph || "apps"; size: 34; ink: Theme.c.fg }
    }
    Text {
        y: 82
        anchors.horizontalCenter: parent.horizontalCenter
        width: parent.width - 6
        horizontalAlignment: Text.AlignHCenter
        text: icon.app.name || ""
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: 14
        elide: Text.ElideRight
    }
    MouseArea { id: ma; anchors.fill: parent; onClicked: icon.opened() }
}
