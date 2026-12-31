import Quickshell
import QtQuick
import qs.controls
import qs.theme

// One app: its icon on a plate, its name below. Used by home and the app list.
Item {
    id: icon
    property var app: ({})
    property int badge: 0              // missed calls or new messages
    signal opened()
    signal swipedUp()
    signal held()
    property bool marked: false       // the one being moved
    objectName: "app-" + (icon.app.id || "")
    Accessible.role: Accessible.Button
    Accessible.name: (icon.app.name || "") + (icon.badge > 0 ? ", " + icon.badge + " new" : "")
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
        border.color: ma.pressed || icon.marked ? Theme.c.accent : Theme.c.border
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
    Rectangle {
        visible: icon.badge > 0
        x: plate.x + plate.width - 16
        y: 0
        width: Math.max(24, many.implicitWidth + 12)
        height: 24
        radius: 12
        color: Theme.c.accent
        Text { id: many; anchors.centerIn: parent; text: icon.badge > 99 ? "99+" : icon.badge; color: Theme.onAccent; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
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
    MouseArea {
        id: ma
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        property real moved: 0
        property bool wasHeld: false
        onPressed: m => { fromX = m.x; fromY = m.y; moved = 0; wasHeld = false; hold.restart(); }
        onPositionChanged: m => { if (Math.abs(m.x - fromX) + Math.abs(m.y - fromY) > 20) hold.stop(); }
        onCanceled: hold.stop()
        onReleased: m => {
            hold.stop();
            const up = fromY - m.y, across = Math.abs(m.x - fromX);
            moved = Math.max(Math.abs(up), across);
            if (up > 60 && across < up) icon.swipedUp();
        }
        // A drag that ends where it began is not a tap
        onClicked: if (moved < 20 && !wasHeld) icon.opened()
    }
    Timer { id: hold; interval: 450; onTriggered: { ma.wasHeld = true; icon.held(); } }
}
