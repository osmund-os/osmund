import QtQuick
import qs.controls
import qs.theme

// One alarm: its time on two wheels, the days, a label, its sound and its snooze.
Item {
    id: editor
    objectName: "alarm-editor"
    Accessible.role: Accessible.Pane
    Accessible.name: editor.id_ ? "Edit alarm" : "New alarm"
    property var alarms: null          // PhoneAlarms
    signal closed(string words)
    property int keysH: 0              // Clock's keyboard, which types into `box`
    readonly property var box: label
    property var marks: null           // Clock's PhoneSelect
    function timeIs(hour, minute) { hours.show(hour); minutes.show(minute); }

    property int id_: 0                // 0 is a new one
    property var days: []
    property string sound: "sunrise"
    property int snooze: 10
    property string note: ""
    property bool typing: false
    property bool confirming: false

    function open(a) {
        const now = new Date((Math.floor(Date.now() / 1000) + editor.alarms.offset) * 1000);
        editor.id_ = a ? a.id : 0;
        hours.show(a ? a.hour : (now.getUTCHours() + 1) % 24);
        minutes.show(a ? a.minute : 0);
        editor.days = a ? a.days : [];
        editor.sound = a ? a.sound : "sunrise";
        editor.snooze = a ? a.snooze : 10;
        label.text = a ? a.label : "";
        editor.note = "";
        editor.typing = false;
        editor.confirming = false;
        sheet.contentY = 0;
    }
    function goBack() {
        if (editor.typing) editor.typing = false;
        else if (editor.confirming) editor.confirming = false;
        else editor.close("");
        return true;
    }
    function close(words) { editor.typing = false; editor.alarms.ask({ cmd: "sound-stop" }); editor.closed(words); }
    function save() {
        editor.alarms.ask({ cmd: "alarm-save", id: editor.id_, hour: hours.value, minute: minutes.value, days: editor.days, label: label.text, sound: editor.sound, snooze: editor.snooze }, r => {
            if (r.ok) editor.close("Rings " + editor.alarms.until(r.at)); else editor.note = r.error;
        });
    }
    function flipDay(d) { editor.days = (editor.days.indexOf(d) >= 0 ? editor.days.filter(x => x !== d) : editor.days.concat([d])).sort((a, b) => a - b); }

    ObButton { semanticId: "alarm-cancel"; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Cancel"; onClicked: editor.close("") }
    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: editor.id_ ? "Edit alarm" : "New alarm"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
    ObButton { semanticId: "alarm-save"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; kind: "primary"; text: "Save"; onClicked: editor.save() }

    Flickable {
        id: sheet
        y: 64
        width: parent.width
        height: parent.height - 64 - (editor.typing ? editor.keysH : 0)
        contentHeight: editor.marks && editor.marks.still ? 0 : form.height + Theme.space5
        clip: true
        Column {
            id: form
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space3
            Text { visible: editor.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: editor.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Item {
                visible: !editor.typing
                width: parent.width
                height: hours.height
                PhoneWheel { id: hours; name: "Hours"; count: 24; size: 40; width: 160; anchors.right: colon.left; anchors.rightMargin: Theme.space2 }
                Text { id: colon; anchors.centerIn: parent; text: ":"; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: 40; font.weight: Font.DemiBold }
                PhoneWheel { id: minutes; name: "Minutes"; count: 60; step: 5; size: 40; width: 160; anchors.left: colon.right; anchors.leftMargin: Theme.space2 }
            }
            Row {
                width: parent.width
                spacing: Math.floor((width - 7 * 54) / 6)
                Repeater {
                    model: 7
                    delegate: Rectangle {
                        id: day
                        required property int index
                        readonly property bool on: editor.days.indexOf(index + 1) >= 0
                        width: 54
                        height: 54
                        radius: 27
                        color: day.on ? Theme.c.accent : "transparent"
                        border.width: 1
                        border.color: day.on ? Theme.c.accent : Theme.c.border
                        objectName: "day-" + (index + 1)
                        Accessible.role: Accessible.CheckBox
                        Accessible.name: editor.alarms ? editor.alarms.dayNames[index] : ""
                        Accessible.checked: day.on
                        Accessible.onPressAction: editor.flipDay(day.index + 1)
                        Text { anchors.centerIn: parent; text: "MTWTFSS".charAt(day.index); color: day.on ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        MouseArea { anchors.fill: parent; onClicked: editor.flipDay(day.index + 1) }
                    }
                }
            }
            Text { text: !editor.alarms || editor.days.length === 0 ? "Rings once" : "Repeats: " + editor.alarms.days(editor.days); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            PhoneEntry { id: label; width: parent.width; placeholder: "Label"; most: 60; marks: editor.marks; page: sheet; pageTall: form.height + Theme.space5; active: editor.typing; onTapped: editor.typing = true }
            Text { text: "Sound"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
            PhoneChoice { width: parent.width; name: "Sound"; options: editor.alarms ? editor.alarms.sounds : []; chosen: editor.sound; onPicked: id => { editor.sound = id; editor.alarms.ask({ cmd: "sound-try", sound: id }); } }
            Text { text: "Snooze"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
            PhoneChoice { width: parent.width; name: "Snooze"; options: [ { id: 0, name: "Off" }, { id: 5, name: "5 min" }, { id: 10, name: "10 min" }, { id: 15, name: "15 min" }, { id: 30, name: "30 min" } ]; chosen: editor.snooze; onPicked: id => editor.snooze = id }
            Text { text: "Alarm volume, for every alarm"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
            PhoneSlider { name: "Alarm volume"; icon: "bell"; read: ["/usr/lib/osmund/volume", "get"]; field: "alarm"; write: ["/usr/lib/osmund/volume", "set", "alarm"]; least: 0.3; width: parent.width }
            ObButton { visible: editor.id_ > 0; semanticId: "alarm-delete"; width: parent.width; height: Theme.controlH; text: "Delete alarm"; onClicked: editor.confirming = true }
        }
    }
    PhoneConfirm {
        visible: editor.confirming
        question: "Delete this alarm?"
        yes: "Delete"
        onCancelled: editor.confirming = false
        onConfirmed: editor.alarms.ask({ cmd: "alarm-delete", id: editor.id_ }, r => { if (r.ok) editor.close("Alarm deleted"); else { editor.confirming = false; editor.note = r.error; } })
    }
}
