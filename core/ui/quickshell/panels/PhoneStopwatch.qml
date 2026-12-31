import QtQuick
import qs.controls
import qs.theme

// The stopwatch. It runs in `clock watch`, so it goes on when this is closed; here it is only drawn,
// ten times a second at most, and only the digits.
Item {
    id: watch
    objectName: "phone-stopwatch"
    Accessible.role: Accessible.Pane
    Accessible.name: "Stopwatch"
    property var alarms: null          // PhoneAlarms
    readonly property var kept: watch.alarms ? watch.alarms.stopwatch : { since: null, before: 0, laps: [] }
    readonly property bool runs: kept.since !== null
    readonly property var laps: kept.laps
    property int total: 0              // milliseconds
    function look() { watch.total = watch.kept.before + (watch.runs ? Math.max(0, Date.now() - watch.kept.since) : 0); }
    onKeptChanged: watch.look()
    onVisibleChanged: if (visible) watch.look()
    Timer { interval: 100; repeat: true; running: watch.visible && watch.runs && watch.alarms.awake; onTriggered: watch.look() }

    // Tenths while it runs, hundredths when they can be read
    function words(ms, fine) {
        const s = Math.floor(ms / 1000), h = Math.floor(s / 3600);
        return (h ? h + ":" : "") + watch.alarms.two(Math.floor(s / 60) % 60) + ":" + watch.alarms.two(s % 60) + "." + (fine ? watch.alarms.two(Math.floor(ms / 10) % 100) : Math.floor(ms / 100) % 10);
    }
    // Shown at once, and counted from the touch itself
    function press(what) {
        const at = Date.now(), k = watch.kept, total = k.before + (k.since === null ? 0 : at - k.since);
        const next = what === "start" ? { since: at, before: k.before, laps: k.laps } : what === "stop" ? { since: null, before: total, laps: k.laps }
            : what === "lap" ? { since: k.since, before: k.before, laps: k.laps.concat([total]) } : { since: null, before: 0, laps: [] };
        watch.alarms.stopwatch = next;
        watch.alarms.ask({ cmd: "stopwatch-" + what, at: at });
    }

    Text {
        id: digits
        // Centred for the hundredths too, so nothing jumps when it stops
        x: Math.round((parent.width - (text.length + (watch.runs ? 1 : 0)) * font.pixelSize * 0.6) / 2)
        y: Math.round(parent.height * 0.11)
        text: watch.alarms ? watch.words(watch.total, !watch.runs) : ""
        color: Theme.c.fg
        font.family: Theme.mono
        font.pixelSize: watch.total >= 3600000 ? 60 : 76
        font.weight: Font.Light
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // ---- Laps, the newest first. Only those in sight are drawn
    readonly property var best: {
        let low = -1, high = -1;
        const l = watch.laps, own = i => l[i] - (i ? l[i - 1] : 0);
        for (let i = 0; i < l.length; i++) { if (low < 0 || own(i) < own(low)) low = i; if (high < 0 || own(i) > own(high)) high = i; }
        return l.length > 2 ? { low: low, high: high } : { low: -1, high: -1 };
    }
    Text { id: running; visible: watch.laps.length > 0; x: 28; y: digits.y + 116; text: "Lap " + (watch.laps.length + 1); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
    Text { visible: running.visible; x: 190; y: running.y - 1; text: running.visible ? watch.words(Math.max(0, watch.total - watch.laps[watch.laps.length - 1]), !watch.runs) : ""; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: Theme.text }
    Flickable {
        id: flick
        y: running.y + 32
        width: parent.width
        height: buttons.y - y - Theme.space4
        contentHeight: watch.laps.length * 48
        clip: true
        readonly property int from: Math.max(0, Math.floor(contentY / 192) * 4)
        Item {
            width: flick.width
            height: watch.laps.length * 48
            Repeater {
                model: Math.min(watch.laps.length - flick.from, Math.ceil(flick.height / 48) + 5)
                delegate: Item {
                    id: lap
                    required property int index
                    readonly property int n: watch.laps.length - 1 - flick.from - index
                    readonly property color ink: n === watch.best.low ? Theme.greenText : n === watch.best.high ? Theme.redText : Theme.c.fg
                    y: (flick.from + index) * 48
                    width: flick.width
                    height: 48
                    Accessible.role: Accessible.StaticText
                    Accessible.name: "Lap " + (n + 1) + ", " + own.text
                    Rectangle { x: 28; width: parent.width - 56; height: 1; color: Theme.c.border }
                    Text { x: 28; anchors.verticalCenter: parent.verticalCenter; text: "Lap " + (lap.n + 1) + (lap.n === watch.best.low ? ", fastest" : lap.n === watch.best.high ? ", slowest" : ""); color: lap.ink; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    Text { id: own; x: 190; anchors.verticalCenter: parent.verticalCenter; text: lap.n < 0 ? "" : watch.words(watch.laps[lap.n] - (lap.n ? watch.laps[lap.n - 1] : 0), true); color: lap.ink; font.family: Theme.mono; font.pixelSize: Theme.text }
                    Text { anchors.right: parent.right; anchors.rightMargin: 28; anchors.verticalCenter: parent.verticalCenter; text: lap.n < 0 ? "" : watch.words(watch.laps[lap.n], true); color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.text }
                }
            }
        }
    }

    Item {
        id: buttons
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space5
        width: parent.width
        height: 116
        Repeater {
            model: [ watch.runs ? { id: "lap", name: "Lap" } : { id: "reset", name: "Reset" }, watch.runs ? { id: "stop", name: "Stop" } : { id: "start", name: watch.total > 0 ? "Resume" : "Start" } ]
            delegate: Rectangle {
                id: button
                required property var modelData
                required property int index
                readonly property bool can: modelData.id !== "reset" || watch.total > 0
                readonly property color fill: modelData.id === "start" ? Theme.c.green : modelData.id === "stop" ? Theme.c.red : Theme.c.surface
                x: index === 0 ? 48 : buttons.width - 48 - width
                width: 116
                height: 116
                radius: 58
                opacity: button.can ? 1 : Theme.disabledOpacity
                color: buttonMa.pressed ? Qt.darker(button.fill, 1.2) : button.fill
                border.width: index === 0 ? 1 : 0
                border.color: Theme.c.border
                objectName: "stopwatch-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: if (button.can) watch.press(button.modelData.id)
                Text { anchors.centerIn: parent; text: button.modelData.name; color: button.index === 0 ? Theme.c.fg : Theme.onColor(button.fill); font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                // On the way down, not up: the time is that of the touch
                MouseArea { id: buttonMa; anchors.fill: parent; onPressed: if (button.can) watch.press(button.modelData.id) }
            }
        }
    }
}
