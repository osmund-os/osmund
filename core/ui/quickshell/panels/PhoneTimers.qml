import QtQuick
import qs.controls
import qs.theme

// Timers, as many as are needed at once, and the wheels to set a new one.
Item {
    id: page
    objectName: "phone-timers"
    Accessible.role: Accessible.Pane
    Accessible.name: "Timers"
    property var alarms: null          // PhoneAlarms
    property int bar: 0                // the tabs below
    property int keysH: 0              // Clock's keyboard, which types into `box`
    readonly property var box: label
    property var marks: null           // Clock's PhoneSelect
    property bool setting: false
    property bool typing: false
    property string note: ""
    readonly property var list: page.alarms ? page.alarms.timers : []
    readonly property bool fresh: page.setting || page.list.length === 0
    readonly property int picked: hours.value * 3600 + minutes.value * 60 + seconds.value
    onVisibleChanged: if (!visible) { page.typing = false; page.setting = false; }

    function goBack() {
        if (page.typing) { page.typing = false; return true; }
        if (page.setting) { page.setting = false; return true; }
        return false;
    }
    function set(s) { hours.show(Math.floor(s / 3600)); minutes.show(Math.floor(s / 60) % 60); seconds.show(s % 60); }
    function start() {
        page.typing = false;
        page.alarms.ask({ cmd: "timer-add", seconds: page.picked, label: label.text, at: Date.now() }, r => {
            page.note = r.ok ? "" : r.error;
            if (!r.ok) return;
            page.setting = false;
            label.text = "";
        });
    }
    function act(cmd, id) { page.alarms.ask({ cmd: "timer-" + cmd, id: id }, r => page.note = r.ok ? "" : r.error); }

    // The time left, for every timer that runs. A text only changes when its second does
    property real now: Date.now()
    readonly property bool counts: page.visible && !page.fresh && page.alarms.awake && page.list.some(t => t.state === "running")
    onCountsChanged: page.now = Date.now()
    onListChanged: page.now = Date.now()
    Timer { interval: 200; repeat: true; running: page.counts; onTriggered: page.now = Date.now() }

    // ---- A new one
    Item {
        visible: page.fresh
        width: parent.width
        height: parent.height - (page.typing ? page.keysH : page.bar)
        ObButton { visible: page.list.length > 0; semanticId: "timer-cancel"; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Cancel"; onClicked: { page.typing = false; page.setting = false; } }
        Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: "New timer"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
        Row {
            id: heads
            visible: !page.typing
            anchors.horizontalCenter: parent.horizontalCenter
            y: 84
            spacing: Theme.space3
            Repeater {
                model: ["Hours", "Minutes", "Seconds"]
                delegate: Text { required property string modelData; width: 132; horizontalAlignment: Text.AlignHCenter; text: modelData; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }
        }
        Row {
            id: wheels
            visible: !page.typing
            anchors.horizontalCenter: parent.horizontalCenter
            y: 108
            spacing: Theme.space3
            PhoneWheel { id: hours; name: "Hours"; count: 100; width: 132 }
            PhoneWheel { id: minutes; name: "Minutes"; count: 60; value: 5; at: 5; width: 132 }
            PhoneWheel { id: seconds; name: "Seconds"; count: 60; step: 5; width: 132 }
        }
        PhoneChoice {
            id: usual
            visible: !page.typing
            x: Theme.space4
            y: wheels.y + wheels.height + Theme.space5
            width: parent.width - 2 * Theme.space4
            name: "Minutes"
            options: [ { id: 60, name: "1 min" }, { id: 180, name: "3 min" }, { id: 600, name: "10 min" }, { id: 900, name: "15 min" }, { id: 1800, name: "30 min" } ]
            chosen: page.picked
            onPicked: s => page.set(s)
        }
        PhoneEntry { id: label; x: Theme.space4; y: page.typing ? 84 : usual.y + 64; width: parent.width - 2 * Theme.space4; placeholder: "Label"; most: 60; marks: page.marks; active: page.typing; onTapped: page.typing = true }
        Text { visible: page.note !== ""; x: 20; y: label.y + 60; width: parent.width - 40; wrapMode: Text.WordWrap; text: page.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
        ObButton { semanticId: "timer-start"; x: Theme.space3; y: parent.height - 76; width: parent.width - 2 * Theme.space3; height: 64; kind: "primary"; enabled_: page.picked > 0; text: page.picked > 0 && page.alarms ? "Start " + page.alarms.length(page.picked) : "Start"; onClicked: page.start() }
    }

    // ---- Those there are
    Flickable {
        visible: !page.fresh
        y: Theme.space3
        width: parent.width
        height: parent.height - page.bar - y - 80
        contentHeight: cards.height
        clip: true
        Column {
            id: cards
            x: Theme.space3
            width: parent.width - 2 * Theme.space3
            spacing: Theme.space3
            Text { visible: page.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: page.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Repeater {
                model: page.list
                delegate: Rectangle {
                    id: card
                    required property var modelData
                    readonly property string state_: modelData.state
                    readonly property int secondsLeft: state_ === "running" ? Math.max(0, Math.ceil((modelData.ends - page.now) / 1000)) : state_ === "ringing" ? 0 : Math.ceil(modelData.left / 1000)
                    readonly property string title: modelData.label !== "" ? modelData.label : page.alarms.length(Math.round(modelData.length / 1000)) + " timer"
                    width: cards.width
                    height: 176
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: card.state_ === "ringing" ? Theme.redText : Theme.c.border
                    objectName: "timer-" + modelData.id
                    Accessible.role: Accessible.Grouping
                    Accessible.name: card.title + ", " + page.alarms.clock(card.secondsLeft) + " left, " + card.state_
                    Text { x: Theme.space4; y: 14; width: parent.width - 90; elide: Text.ElideRight; text: card.title; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                    Text { x: Theme.space4; y: 36; text: page.alarms.clock(card.secondsLeft); color: card.state_ === "paused" ? Theme.c.muted : Theme.c.fg; font.family: Theme.mono; font.pixelSize: 48; font.weight: Font.Light }
                    Rectangle {
                        x: Theme.space4
                        y: 101
                        width: parent.width - 2 * Theme.space4
                        height: 4
                        radius: 2
                        color: Theme.c.border
                        Rectangle { height: 4; radius: 2; width: Math.round(parent.width * Math.min(1, card.secondsLeft * 1000 / card.modelData.length)); color: Theme.c.accent }
                    }
                    Item {
                        anchors.right: parent.right
                        width: 64
                        height: 64
                        objectName: "timer-delete-" + card.modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: "Delete " + card.title
                        Accessible.onPressAction: page.act("delete", card.modelData.id)
                        Glyph { anchors.centerIn: parent; name: "close"; size: Theme.icon; ink: Theme.c.muted }
                        MouseArea { anchors.fill: parent; onClicked: page.act("delete", card.modelData.id) }
                    }
                    Row {
                        x: Theme.space3
                        y: 117
                        spacing: Theme.space2
                        readonly property int each: Math.floor((card.width - 2 * Theme.space3 - 2 * Theme.space2) / 3)
                        ObButton { semanticId: "timer-go-" + card.modelData.id; width: parent.each; height: Theme.controlH; kind: card.state_ === "running" ? "secondary" : "primary"
                            text: card.state_ === "running" ? "Pause" : card.state_ === "ringing" ? "Stop" : card.state_ === "paused" ? "Resume" : "Start"
                            onClicked: page.act(card.state_ === "running" ? "pause" : card.state_ === "ringing" ? "reset" : "resume", card.modelData.id) }
                        ObButton { semanticId: "timer-more-" + card.modelData.id; width: parent.each; text: "+ 1 min"; onClicked: page.act("more", card.modelData.id) }
                        ObButton { semanticId: "timer-reset-" + card.modelData.id; width: parent.each; height: Theme.controlH; enabled_: card.state_ !== "ready"; text: "Reset"; onClicked: page.act("reset", card.modelData.id) }
                    }
                }
            }
        }
    }
    ObButton { visible: !page.fresh; semanticId: "timer-add"; x: Theme.space3; y: parent.height - page.bar - 68; width: parent.width - 2 * Theme.space3; height: 56; kind: "primary"; text: "Add timer"; onClicked: { page.note = ""; page.setting = true; } }
}
