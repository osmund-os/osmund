import QtQuick
import qs.controls
import qs.theme

// The notifications in the pull-down: by app, the newest first. Long groups show their newest two until asked.
Item {
    id: view
    objectName: "notifications"
    Accessible.role: Accessible.Pane
    Accessible.name: "Notifications"
    property var notes: null           // PhoneNotes
    property bool swap: false          // the switches are on a page of their own
    property color ground: Theme.c.surface
    property var open: ({})            // groups shown whole
    readonly property int wanted: head.height + Theme.space2 + (rows.length === 0 ? 64 : col.height)
    signal opened(var note)
    signal pressed(var note, string action)
    signal switchesRequested()
    signal settingsRequested()
    signal closeRequested()

    readonly property var rows: {
        const out = [], all = view.notes ? view.notes.groups : [];
        for (let i = 0; i < all.length; i++) {
            const g = all[i], whole = g.notes.length <= 3 || view.open[g.key] === true, shown = whole ? g.notes : g.notes.slice(0, 2);
            for (let k = 0; k < shown.length; k++) out.push({ note: shown[k], first: k === 0, gap: k === 0 && i > 0 ? Theme.space2 : 0, more: 0, key: g.key });
            if (!whole) out.push({ note: null, first: false, gap: 0, more: g.notes.length - 2, key: g.key });
        }
        return out;
    }
    Item {
        id: head
        width: parent.width
        height: Theme.controlH
        PhoneRound { id: back; visible: view.swap; key: "switches"; name: "Switches"; icon: "apps"; width: Theme.controlH; unlit: view.ground; onPressed: view.switchesRequested() }
        Text { x: view.swap ? back.width + Theme.space3 : Theme.space1; anchors.verticalCenter: parent.verticalCenter; width: tools.x - x - Theme.space2; elide: Text.ElideRight; text: view.notes && view.notes.quiet.on ? "Do not disturb" : "Notifications"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        Row {
            id: tools
            anchors.right: parent.right
            spacing: Theme.space2
            PhoneRound { key: "quiet"; name: "Do not disturb"; icon: view.notes && view.notes.quiet.on ? "mute-bell" : "bell"; width: Theme.controlH; unlit: view.ground; on: !!view.notes && view.notes.quiet.on; onPressed: view.notes.setQuiet(!view.notes.quiet.on) }
            PhoneRound { key: "note-settings"; name: "Notification settings"; icon: "settings"; width: Theme.controlH; unlit: view.ground; onPressed: view.settingsRequested() }
            ObButton { semanticId: "notes-clear"; visible: view.rows.length > 0; width: 92; height: Theme.controlH; text: "Clear all"; onClicked: view.notes.clear("") }
        }
    }
    Text { visible: view.rows.length === 0; x: Theme.space1; y: head.height + Theme.space4; text: "Nothing new"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
    Flickable {
        id: flick
        visible: view.rows.length > 0
        y: head.height + Theme.space2
        width: parent.width
        height: Math.max(0, parent.height - y)
        contentHeight: col.height
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        Column {
            id: col
            width: parent.width
            spacing: Theme.space1
            Repeater {
                model: view.rows
                delegate: Item {
                    id: slot
                    required property var modelData
                    width: col.width
                    height: slot.modelData.gap + (slot.modelData.note ? one.height : Theme.controlH)
                    PhoneNote {
                        id: one
                        visible: slot.modelData.note !== null
                        y: slot.modelData.gap
                        width: parent.width
                        note: slot.modelData.note || ({})
                        headed: slot.modelData.first
                        when: view.visible && slot.modelData.note ? view.notes.when(slot.modelData.note.at) : ""
                        ground: view.ground
                        onOpened: view.opened(slot.modelData.note)
                        onGone: view.notes.away(slot.modelData.note.id)
                        onPressed: action => view.pressed(slot.modelData.note, action)
                    }
                    ObButton {
                        visible: slot.modelData.note === null
                        semanticId: "notes-more-" + slot.modelData.key
                        width: parent.width
                        height: Theme.controlH
                        kind: "ghost"
                        text: slot.modelData.more + " more"
                        onClicked: { const o = Object.assign({}, view.open); o[slot.modelData.key] = true; view.open = o; }
                    }
                }
            }
        }
    }
}
