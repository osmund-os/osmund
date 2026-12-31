import Quickshell
import QtQuick
import qs.controls
import qs.theme

// An app's picture, or a line icon while there is none.
Item {
    id: icon
    property var app: null
    property int size: 48
    readonly property string given: icon.app ? String(icon.app.icon || "") : ""
    readonly property string line: icon.app && icon.app.glyph ? icon.app.glyph : ""
    width: icon.size
    height: icon.size
    Image {
        id: pic
        anchors.fill: parent
        visible: status === Image.Ready && icon.line === ""
        source: icon.line !== "" || icon.given === "" ? "" : icon.given.startsWith("/") ? "file://" + icon.given : (Quickshell.iconPath(icon.given, true) || "")
        sourceSize.width: icon.size * 3
        sourceSize.height: icon.size * 3
        fillMode: Image.PreserveAspectFit
    }
    Glyph { anchors.centerIn: parent; visible: !pic.visible; name: icon.line || "apps"; size: Math.round(icon.size * 0.72); ink: Theme.c.fg }
}
