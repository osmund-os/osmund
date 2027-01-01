import QtQuick
import qs.theme

// A level from 0 to 1 that fills from the bottom. A finger anywhere on it moves it by as much as the
// finger moves, so touching it never makes the sound jump.
Rectangle {
    id: bar
    property string name: ""
    property string icon: "sound"
    property real level: 0
    property int headroom: 0                // left alone at the top, for a button there
    readonly property bool held: slide.pressed
    signal moved(real level)
    signal released()
    objectName: "volume-" + bar.name.toLowerCase()
    Accessible.role: Accessible.Slider
    Accessible.name: bar.name
    Accessible.description: Math.round(bar.level * 100) + "%"
    radius: width / 2
    clip: true
    color: Theme.c.surface
    border.width: 1
    border.color: Theme.c.border
    Rectangle {
        anchors.bottom: parent.bottom
        width: parent.width
        visible: bar.level > 0
        // Never shorter than round
        height: Math.max(parent.width, Math.round(parent.height * bar.level))
        radius: width / 2
        color: Theme.c.fg
    }
    Glyph {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space4
        name: bar.icon
        size: Theme.iconLg
        ink: bar.level > 0 ? Theme.c.bg : Theme.c.fg
    }
    MouseArea {
        id: slide
        anchors.fill: parent
        anchors.topMargin: bar.headroom
        property real fromY: 0
        property real fromLevel: 0
        onPressed: m => { fromY = m.y; fromLevel = bar.level; }
        onPositionChanged: m => { if (pressed) bar.moved(Math.max(0, Math.min(1, fromLevel + (fromY - m.y) / bar.height))); }
        onReleased: m => bar.released()
    }
}
