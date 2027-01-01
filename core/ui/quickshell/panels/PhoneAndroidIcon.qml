import Quickshell
import QtQuick
import qs.controls
import qs.theme
import "AndroidWords.js" as Words

// An app's own picture, or the first letter of its name. Never bigger than its place, whatever is in the file.
Item {
    id: face
    property string name: ""
    property string icon: ""           // a picture on this phone, or a name from the icon theme
    property string glyph: ""
    property int size: 48
    width: face.size
    height: face.size
    clip: true
    readonly property string from: face.glyph !== "" || face.icon === "" ? "" : face.icon.charAt(0) === "/" ? (Words.pictureOf(face.icon) !== "" ? "file://" + face.icon : "") : (Quickshell.iconPath(face.icon, true) || "")
    Rectangle {
        anchors.fill: parent
        radius: Theme.phoneAndroid ? face.size / 2 : Math.round(face.size * 0.26)
        color: Theme.phoneOsmund ? Theme.c.surface : Theme.c.accent2
        border.width: Theme.phoneOsmund ? 1 : 0
        border.color: Theme.c.border
        Text { anchors.centerIn: parent; visible: face.glyph === "" && !pic.visible; text: Words.letterOf(face.name); textFormat: Text.PlainText; color: Theme.phoneOsmund ? Theme.c.fg : Theme.onColor(Theme.c.accent2); font.family: Theme.font; font.pixelSize: Math.round(face.size * 0.46); font.weight: Font.DemiBold }
        Glyph { anchors.centerIn: parent; visible: face.glyph !== ""; name: face.glyph; size: Math.round(face.size * 0.56); ink: Theme.phoneOsmund ? Theme.c.fg : Theme.onColor(Theme.c.accent2) }
    }
    Image {
        id: pic
        // On a plate, as on home. Our engine calls a broken picture ready, and then the plate is what shows
        anchors.centerIn: parent
        width: Math.round(face.size * (Theme.phoneAndroid ? 0.64 : 0.8))
        height: width
        visible: status === Image.Ready && face.from !== ""
        source: face.from
        sourceSize.width: 288
        sourceSize.height: 288
        fillMode: Image.PreserveAspectFit
        asynchronous: true
    }
}
