import QtQuick
import qs.theme

// One notification. A tap opens the app, a swipe sideways puts it away. One that has just dropped in can also be
// swiped up: then it stays in the list. All of its words are plain text.
Item {
    id: card
    property var note: ({})
    property string when: ""
    property bool headed: true         // says which app; the next ones of the same app don't
    property bool dropped: false       // it came from the top by itself
    property int lines: 3
    property bool buttons: true
    property color ground: Theme.c.surface
    signal opened()
    signal gone()
    signal lifted()
    signal pressed(string action)

    readonly property var actions: card.buttons && card.note.actions ? card.note.actions : []
    readonly property bool pictured: !!card.note.picture
    readonly property bool grave: card.note.urgency === 2
    property real across: 0
    property real up: 0
    property bool held: false
    readonly property int which: card.note.id || 0
    onWhichChanged: { card.held = true; card.across = 0; card.up = 0; card.held = false; }
    height: plate.height
    objectName: (card.dropped ? "card-" : "note-") + card.note.id
    Accessible.role: Accessible.Button
    Accessible.name: card.note.name + ": " + card.note.title + (card.note.body ? ". " + card.note.body : "")
    Accessible.onPressAction: card.opened()

    // It stays where it is while the plate moves, or each place would be measured from one that has moved already
    MouseArea {
        id: touch
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        property real moved: 0
        preventStealing: card.across !== 0 || card.dropped
        onPressed: m => { fromX = m.x; fromY = m.y; moved = 0; card.held = true; }
        // A quick flick may come as a press and a release with nothing between, so the release counts as a move too
        function moveTo(mx, my) {
            const dx = mx - fromX, dy = my - fromY;
            moved = Math.max(moved, Math.abs(dx), Math.abs(dy));
            if (card.up === 0 && (card.across !== 0 || (Math.abs(dx) > 14 && Math.abs(dx) > 1.5 * Math.abs(dy)))) card.across = dx;
            else if (card.dropped && card.across === 0 && dy < -8) card.up = dy;
        }
        onPositionChanged: m => moveTo(m.x, m.y)
        onCanceled: { card.held = false; card.across = 0; card.up = 0; }
        onReleased: m => {
            moveTo(m.x, m.y);
            card.held = false;
            const off = Math.abs(card.across) > card.width * 0.3, lift = card.up < -24;
            // Out of sight the way it was going; the next one starts in the middle again
            card.across = off ? (card.across > 0 ? card.width : -card.width) : 0;
            card.up = 0;
            if (off) card.gone(); else if (lift) card.lifted();
        }
        onClicked: if (moved < 14) card.opened()
    }
    Rectangle {
        id: plate
        width: parent.width
        height: words.height + 2 * Theme.space3 + (card.actions.length > 0 ? row.height + Theme.space2 : 0)
        x: card.across
        y: card.up
        opacity: 1 - Math.min(0.7, Math.abs(card.across) / Math.max(1, card.width))
        Behavior on x { enabled: !card.held; NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
        Behavior on y { enabled: !card.held; NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
        radius: card.dropped && !Theme.phoneOsmund ? Theme.radiusLg : Theme.radius + 4
        color: touch.pressed && card.across === 0 ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : card.ground
        border.width: Theme.phoneOsmund || card.dropped ? 1 : 0
        border.color: card.grave ? Theme.c.red : Theme.c.border

        Column {
            id: words
            x: Theme.space4
            y: Theme.space3
            width: parent.width - 2 * Theme.space4 - (card.pictured ? 68 : 0)
            spacing: 3
            Row {
                visible: card.headed
                width: parent.width
                height: 22
                spacing: Theme.space2
                PhoneNoteIcon { from: card.note; size: 22 }
                Text { anchors.verticalCenter: parent.verticalCenter; width: Math.min(implicitWidth, parent.width - 110); elide: Text.ElideRight; text: card.note.name || ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                Text { anchors.verticalCenter: parent.verticalCenter; text: card.when; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
            Text { width: parent.width; elide: Text.ElideRight; text: (card.note.title || "") + (card.note.count > 1 && card.note.key === "messages" ? " (" + card.note.count + ")" : ""); textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            Text { visible: text !== ""; width: parent.width; wrapMode: Text.Wrap; maximumLineCount: card.lines; elide: Text.ElideRight; text: card.note.body || ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
        }
        Image {
            visible: card.pictured && status === Image.Ready
            x: parent.width - Theme.space4 - 56
            y: Theme.space3
            width: 56
            height: 56
            source: card.pictured ? "file://" + card.note.picture : ""
            fillMode: Image.PreserveAspectFit
        }
        Row {
            id: row
            visible: card.actions.length > 0
            x: Theme.space3
            y: words.y + words.height + Theme.space2
            width: parent.width - 2 * Theme.space3
            height: Theme.controlH
            spacing: Theme.space2
            Repeater {
                model: card.actions
                delegate: Rectangle {
                    id: button
                    required property var modelData
                    objectName: "note-action-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: card.pressed(button.modelData.id)
                    width: Math.floor((row.width - (card.actions.length - 1) * row.spacing) / card.actions.length)
                    height: Theme.controlH
                    radius: Theme.phoneOsmund ? Theme.radiusMd : height / 2
                    color: Theme.alpha(Theme.c.fg, buttonMa.pressed ? Theme.pressAlpha : Theme.hoverAlpha)
                    Text { anchors.centerIn: parent; width: Math.min(implicitWidth, parent.width - 16); elide: Text.ElideRight; text: button.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                    MouseArea { id: buttonMa; anchors.fill: parent; onClicked: card.pressed(button.modelData.id) }
                }
            }
        }
    }
}
