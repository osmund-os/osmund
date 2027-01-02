import QtQuick
import qs.theme

// A round button with an icon, lit when what it stands for is on.
Rectangle {
    id: b
    property string key: ""
    property string name: ""
    property string icon: ""
    property bool on: false
    property color lit: Theme.c.accent
    property color unlit: Theme.alpha(Theme.c.fg, 0.14)
    property color ink: b.on ? Theme.onColor(b.lit) : Theme.c.fg
    signal pressed()
    signal touched()
    signal letGo()
    objectName: "round-" + b.key
    Accessible.role: Accessible.Button
    Accessible.name: b.name + (b.on ? ", on" : "")
    Accessible.onPressAction: b.pressed()
    width: 64
    height: width
    radius: width / 2
    color: b.on ? b.lit : b.unlit
    opacity: ma.pressed ? 0.6 : 1
    Glyph { anchors.centerIn: parent; name: b.icon; size: Math.round(b.width * 0.44); stroke: 2; ink: b.ink }
    MouseArea { id: ma; anchors.fill: parent; onPressed: b.touched(); onReleased: b.letGo(); onClicked: b.pressed() }
}
