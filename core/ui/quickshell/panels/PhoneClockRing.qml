import QtQuick
import qs.controls
import qs.theme

// An alarm or a timer that rings. It fills whatever holds it, over the apps or over the lock screen.
// Snooze is big enough to find half asleep; stopping takes a slide. During a call it is a small card.
Rectangle {
    id: screen
    objectName: "phone-ring"
    Accessible.role: Accessible.AlertMessage
    Accessible.name: screen.title + (screen.label !== "" ? ", " + screen.label : "")
    property var alarms: null          // PhoneAlarms
    property bool small: false
    property string timeText: ""
    // Kept while the window closes, so it never empties on screen
    property var ring: null
    readonly property var front: screen.alarms ? screen.alarms.ring : null
    onFrontChanged: if (screen.front) screen.ring = screen.front
    readonly property bool timer: screen.ring !== null && screen.ring.kind === "timer"
    readonly property bool reminder: screen.ring !== null && screen.ring.kind === "reminder"
    readonly property string label: screen.ring ? screen.ring.label : ""
    readonly property string title: screen.timer ? "Timer finished" : screen.reminder ? "Calendar" : "Alarm " + (screen.ring ? screen.ring.time : "")
    readonly property bool canSnooze: screen.timer || screen.ring !== null && screen.ring.snooze > 0
    readonly property string again: screen.timer ? "1 more minute" : "Snooze " + (screen.ring ? screen.ring.snooze : 10) + " min"
    readonly property int others: screen.alarms ? screen.alarms.rings.length - 1 : 0

    color: screen.small ? Theme.c.surface : Theme.c.bg
    MouseArea { anchors.fill: parent }     // nothing behind it can be pressed

    // ---- The whole screen
    Column {
        visible: !screen.small
        y: DisplaySafeArea.low ? Theme.space4 : DisplaySafeArea.beside(Math.round(screen.height * 0.12), height, 0, screen.height)
        width: parent.width
        spacing: Theme.space2
        Glyph { visible: !DisplaySafeArea.low; anchors.horizontalCenter: parent.horizontalCenter; name: screen.timer ? "timer" : screen.reminder ? "calendar" : "bell"; size: 44; ink: Theme.redText }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: screen.timeText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: DisplaySafeArea.low ? 64 : 112; font.weight: Font.Light }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: screen.title; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
        Text {
            visible: screen.label !== ""
            x: 32
            width: parent.width - 64
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            maximumLineCount: 3
            elide: Text.ElideRight
            text: screen.label
            textFormat: Text.PlainText
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textXl
        }
        Text { visible: screen.others > 0; anchors.horizontalCenter: parent.horizontalCenter; text: screen.others === 1 ? "1 more is ringing" : screen.others + " more are ringing"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
    }
    Rectangle {
        id: snooze
        visible: !screen.small && screen.canSnooze
        x: Theme.space5
        width: parent.width - 2 * Theme.space5
        height: DisplaySafeArea.low ? 96 : 176
        y: DisplaySafeArea.beside(stop.y - height - (DisplaySafeArea.low ? Theme.space4 : 56), height, 0, screen.height)
        radius: 44
        color: snoozeMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
        border.width: 2
        border.color: Theme.c.fg
        objectName: "ring-snooze"
        Accessible.role: Accessible.Button
        Accessible.name: screen.again
        Accessible.onPressAction: screen.alarms.snooze()
        Text { anchors.centerIn: parent; text: screen.again; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textDisplay; font.weight: Font.DemiBold }
        MouseArea { id: snoozeMa; anchors.fill: parent; onClicked: screen.alarms.snooze() }
    }
    PhoneSlide {
        id: stop
        visible: !screen.small
        name: "Stop"
        x: Theme.space5
        width: parent.width - 2 * Theme.space5
        y: DisplaySafeArea.beside(parent.height - height - (DisplaySafeArea.low ? Theme.space5 : 72), height, 0, parent.height)
        onDone: screen.alarms.stop()
    }

    // ---- A card, during a call
    Text {
        visible: screen.small
        x: Theme.space4
        y: 22
        width: parent.width - 2 * Theme.space4 - (later.visible ? later.width + Theme.space2 : 0)
        elide: Text.ElideRight
        text: screen.title + (screen.label !== "" ? ", " + screen.label : "")
        textFormat: Text.PlainText
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
        font.weight: Font.DemiBold
    }
    ObButton { id: later; visible: screen.small && screen.canSnooze; semanticId: "ring-snooze-small"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; width: screen.timer ? 128 : 96; height: Theme.controlH; text: screen.timer ? "1 more minute" : "Snooze"; onClicked: screen.alarms.snooze() }
    PhoneSlide { visible: screen.small; name: "Stop in call"; x: Theme.space3; y: 64; width: parent.width - 2 * Theme.space3; height: 60; onDone: screen.alarms.stop() }
}
