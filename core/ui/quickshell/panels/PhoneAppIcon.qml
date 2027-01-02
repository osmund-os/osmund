import Quickshell
import QtQuick
import qs.controls
import qs.theme

// One app: its icon on a plate, its name below. Used by home and the app list.
Item {
    id: icon
    property var app: ({})
    property int badge: 0              // missed calls or new messages; -1 is a dot
    signal opened()
    signal swiped(real across, real up)
    property bool bare: false         // no name: in the dock
    readonly property bool own: !pic.visible   // drawn by us: no picture of its own
    signal held()
    property bool passive: false      // only drawn: home's grid has the hand
    property bool pressed: false
    // Home's tiles come in more sizes: as much plate as goes in, over a name
    property int tall: 0
    property bool large: false
    readonly property int plateSize: icon.tall === 0 ? Theme.phonePlate : Math.max(32, Math.min(icon.large ? 400 : Theme.phonePlate, icon.width - 8, icon.tall - (icon.bare ? 8 : 36)))
    readonly property real k: icon.plateSize / Theme.phonePlate
    readonly property bool down: icon.passive ? icon.pressed : ma.pressed
    objectName: icon.passive ? "" : "app-" + (icon.app.id || "")
    Accessible.ignored: icon.passive
    Accessible.role: Accessible.Button
    Accessible.name: (icon.app.name || "") + (icon.badge > 0 ? ", " + icon.badge + " new" : icon.badge < 0 ? ", new" : "")
    Accessible.onPressAction: icon.opened()
    height: icon.tall > 0 ? icon.tall : icon.bare ? Theme.phonePlate + 8 : Theme.phoneCellH
    Rectangle {
        id: plate
        anchors.horizontalCenter: parent.horizontalCenter
        y: 4
        width: icon.plateSize
        height: icon.plateSize
        radius: Math.round(Theme.phonePlateRadius * icon.k)
        // OSmund: glass. iOS: a colour of its own. Android: one quiet tone for every icon.
        color: Theme.phoneOsmund ? (icon.down ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.alpha(Theme.c.surface, 0.88))
            : Theme.phoneAndroid ? (icon.own ? Theme.c.accent2 : "white") : icon.own ? Theme.phoneTint(icon.app.id || "") : "white"
        opacity: icon.down && !Theme.phoneOsmund ? 0.7 : 1
        border.width: Theme.phoneOsmund ? 1 : 0
        border.color: ma.pressed ? Theme.c.accent : Theme.c.border
        Image {
            id: pic
            anchors.centerIn: parent
            width: Math.round(Theme.phonePicture * icon.k); height: width
            visible: status === Image.Ready && !icon.app.glyph
            source: icon.app.glyph || !icon.app.icon ? "" : icon.app.icon.startsWith("/") ? "file://" + icon.app.icon : (Quickshell.iconPath(icon.app.icon, true) || "")
            sourceSize.width: icon.large ? 512 : 144; sourceSize.height: icon.large ? 512 : 144
            fillMode: Image.PreserveAspectFit
        }
        Glyph { anchors.centerIn: parent; visible: !pic.visible; name: icon.app.glyph || "apps"; size: Math.round((Theme.phoneAndroid ? 30 : Theme.phoneIos ? 42 : 34) * icon.k); stroke: Theme.phoneIos ? 2 : 1.75; ink: Theme.phoneIos ? (icon.own ? "white" : "black") : Theme.phoneAndroid ? (icon.own ? Theme.onColor(Theme.c.accent2) : "black") : Theme.c.fg }
    }
    Rectangle {
        visible: icon.badge > 0
        x: plate.x + plate.width - 16
        y: 0
        width: Math.max(24, many.implicitWidth + 12)
        height: 24
        radius: 12
        color: Theme.phoneIos ? Theme.c.red : Theme.c.accent
        Text { id: many; anchors.centerIn: parent; text: icon.badge > 99 ? "99+" : icon.badge; color: Theme.onAccent; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
    }
    Rectangle { visible: icon.badge < 0; x: plate.x + plate.width - 13; y: 1; width: 16; height: 16; radius: width / 2; color: Theme.phoneIos ? Theme.c.red : Theme.c.accent; border.width: 2; border.color: Theme.c.bg }
    Text {
        visible: !icon.bare
        y: icon.plateSize + 10
        anchors.horizontalCenter: parent.horizontalCenter
        width: parent.width - 6
        horizontalAlignment: Text.AlignHCenter
        text: icon.app.name || ""
        textFormat: Text.PlainText
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.phoneOsmund ? 14 : Theme.textSm
        elide: Text.ElideRight
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        enabled: !icon.passive
        visible: !icon.passive
        property real fromX: 0
        property real fromY: 0
        property real moved: 0
        property bool wasHeld: false
        onPressed: m => { fromX = m.x; fromY = m.y; moved = 0; wasHeld = false; hold.restart(); }
        onPositionChanged: m => { if (Math.abs(m.x - fromX) + Math.abs(m.y - fromY) > 20) hold.stop(); }
        onCanceled: hold.stop()
        onReleased: m => {
            hold.stop();
            const up = fromY - m.y, across = m.x - fromX;
            moved = Math.max(Math.abs(up), Math.abs(across));
            if (moved > 60) icon.swiped(across, up);
        }
        // A drag that ends where it began is not a tap
        onClicked: if (moved < 20 && !wasHeld) icon.opened()
    }
    Timer { id: hold; interval: 450; onTriggered: { ma.wasHeld = true; icon.held(); } }
}
