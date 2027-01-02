import QtQuick
import qs.controls
import qs.theme

// Settings, Notifications: when they may disturb, what the lock screen shows, and each app.
Column {
    id: page
    property var notes: null           // PhoneNotes
    readonly property var quiet: page.notes ? page.notes.quiet : ({ on: false, hours: false, from: "22:00", to: "07:00" })
    spacing: Theme.space2 + 2
    function half(time, step) {
        const p = time.split(":"), m = (Number(p[0]) * 60 + Number(p[1]) + step + 1440) % 1440;
        return String(Math.floor(m / 60)).padStart(2, "0") + ":" + String(m % 60).padStart(2, "0");
    }
    PhoneSwitch { label: "Do not disturb"; checked: page.quiet.on; onToggled: page.notes.setQuiet(!page.quiet.on) }
    PhoneSwitch { label: "At set hours"; checked: page.quiet.hours; onToggled: page.notes.set("hours", !page.quiet.hours) }
    Repeater {
        model: page.quiet.hours ? [ { id: "from", name: "From", time: page.quiet.from }, { id: "to", name: "Until", time: page.quiet.to } ] : []
        delegate: Item {
            id: hour
            required property var modelData
            width: page.width
            height: Theme.controlH
            Text { anchors.verticalCenter: parent.verticalCenter; text: hour.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Row {
                anchors.right: parent.right
                spacing: Theme.space2
                PhoneRound { key: "quiet-" + hour.modelData.id + "-less"; name: hour.modelData.name + ", half an hour earlier"; icon: "minus"; width: Theme.controlH; onPressed: page.notes.set(hour.modelData.id, page.half(hour.modelData.time, -30)) }
                Text { width: 72; height: Theme.controlH; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: hour.modelData.time; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                PhoneRound { key: "quiet-" + hour.modelData.id + "-more"; name: hour.modelData.name + ", half an hour later"; icon: "plus"; width: Theme.controlH; onPressed: page.notes.set(hour.modelData.id, page.half(hour.modelData.time, 30)) }
            }
        }
    }
    Text { width: parent.width; wrapMode: Text.WordWrap; text: "No cards, sound or vibration. Calls, alarms and timers still come through, and everything waits in the list."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    Text { text: "On the lock screen"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
    PhoneChoice { width: parent.width; name: "Lock screen"; options: [ { id: "all", name: "Everything" }, { id: "names", name: "App name" }, { id: "none", name: "Nothing" } ]; chosen: page.notes ? page.notes.lock.how : "names"; onPicked: id => page.notes.set("lock", id) }
    Text { width: parent.width; wrapMode: Text.WordWrap; text: "App name says how many, never who or what. Codes are never shown there."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    Text { text: "Apps"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
    Repeater {
        model: page.notes && page.visible ? page.notes.apps : []
        delegate: Item {
            id: app
            required property var modelData
            width: page.width
            height: Theme.controlH + 6
            PhoneNoteIcon { anchors.verticalCenter: parent.verticalCenter; from: app.modelData; size: 30 }
            Text { x: 42; width: parent.width - 42 - 216; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; text: app.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            PhoneChoice { anchors.right: parent.right; width: 208; name: app.modelData.key; options: [ { id: "on", name: "On" }, { id: "quiet", name: "Quiet" }, { id: "off", name: "Off" } ]; chosen: app.modelData.how; onPicked: id => page.notes.set("app", id, app.modelData.key) }
        }
    }
    Text { width: parent.width; wrapMode: Text.WordWrap; text: "Quiet: only in the list. An app is added here when it first sends something. One that is out of sight is frozen and sends nothing, unless it plays sound or is a terminal at work."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
}
