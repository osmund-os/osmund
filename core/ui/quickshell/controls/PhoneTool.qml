import QtQuick
import qs.theme

// A round button with only an icon, for the top of a page.
Item {
    id: tool
    property string key: ""
    property string name: ""
    property string icon: ""
    property bool on: false
    property color ink: Theme.phoneIos ? Theme.c.accent : Theme.c.fg
    signal pressed()
    width: visible ? 54 : 0
    height: 64
    objectName: tool.key
    Accessible.role: Accessible.Button
    Accessible.name: tool.name + (tool.on ? ", on" : "")
    Accessible.onPressAction: tool.pressed()
    Rectangle { anchors.centerIn: parent; width: 46; height: 46; radius: 23; color: ma.pressed ? Theme.alpha(Theme.c.fg, 0.14) : tool.on ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
    Glyph { anchors.centerIn: parent; name: tool.icon; size: Theme.iconLg; stroke: tool.icon === "dots" ? 3 : 1.75; ink: tool.ink }
    MouseArea { id: ma; anchors.fill: parent; onClicked: tool.pressed() }
}
