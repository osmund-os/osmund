import QtQuick
import qs.theme
import "../panels/Days.js" as Days

// What the calendar has for the days to come, for the widgets that show it. It draws nothing, and looks only while
// its widget can be seen.
Item {
    id: dates
    visible: false
    property bool awake: true
    property int days: 8               // 42: the whole month too
    property var marks: ({})
    property var free: ({})
    property var next: []              // not over yet, soonest first
    property int today: 0
    readonly property int version: Everyday.dates
    onVersionChanged: dates.look()
    onAwakeChanged: dates.look()
    Component.onCompleted: dates.look()
    Connections { target: Everyday; function onThereChanged() { dates.look(); } }
    // What is over goes, and a new day comes
    Timer { interval: 300000; repeat: true; running: dates.awake && Everyday.there; onTriggered: dates.look() }
    function look() {
        if (!dates.awake || !Everyday.there) return;
        const d = new Date(), today = Days.dayOf(d.getFullYear(), d.getMonth() + 1, d.getDate());
        const from = dates.days > 31 ? today - d.getDate() + 1 : today;
        Everyday.ask({ app: "calendar", cmd: "span", from: from, to: dates.days > 31 ? from + 41 : today + dates.days - 1 }, r => {
            if (!r.ok) return;
            const d = new Date(), now = Days.two(d.getHours()) + ":" + Days.two(d.getMinutes()), marks = {}, free = {};
            for (const e of r.events) for (let k = Math.max(e.day, r.from); k <= Math.min(e.last, r.to); k++) marks[k] = true;
            for (const h of r.holidays) free[h.day] = true;
            dates.today = r.today;
            dates.marks = marks;
            dates.free = free;
            dates.next = r.events.filter(e => e.last > r.today || e.last === r.today && (e.all || e.end > now || e.end === "00:00"));
        });
    }
}
