import Quickshell
import QtQuick
import qs.theme

// The picture of the app a notification is from: one of ours, its own, or its first letter.
Item {
    id: icon
    property var from: ({})            // { glyph, icon, name }
    property int size: 22
    width: icon.size
    height: icon.size
    readonly property string line: icon.from.glyph || ""
    readonly property string given: icon.from.icon || ""
    Rectangle {
        anchors.fill: parent
        visible: !pic.visible
        radius: Theme.phoneAndroid ? width / 2 : Math.round(width * 0.28)
        color: Theme.phoneIos ? Theme.phoneTint(icon.from.key || "") : Theme.c.accent2
    }
    Image {
        id: pic
        anchors.fill: parent
        visible: status === Image.Ready && icon.line === ""
        source: icon.line !== "" || icon.given === "" ? "" : icon.given.startsWith("/") ? "file://" + icon.given : (Quickshell.iconPath(icon.given, true) || "")
        sourceSize.width: icon.size * 3
        sourceSize.height: icon.size * 3
        fillMode: Image.PreserveAspectFit
    }
    Glyph { anchors.centerIn: parent; visible: icon.line !== ""; name: icon.line; size: Math.round(icon.size * 0.68); stroke: 2; ink: Theme.phoneIos ? "white" : Theme.onColor(Theme.c.accent2) }
    Text { anchors.centerIn: parent; visible: icon.line === "" && !pic.visible; text: (icon.from.name || "?").slice(0, Theme.letterOn(icon.from.name || "?", 0)).toUpperCase(); textFormat: Text.PlainText; color: Theme.phoneIos ? "white" : Theme.onColor(Theme.c.accent2); font.family: Theme.font; font.pixelSize: Math.round(icon.size * 0.55); font.weight: Font.Bold }
}
