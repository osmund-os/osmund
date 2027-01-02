import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels
import qs.theme

// What Clock, the lock screen and the ringing view share: the state that `clock watch` keeps, asking
// /usr/lib/osmund/clock to do things, and words for times. It shows nothing itself.
Item {
    id: alarms
    visible: false
    property string helper: Quickshell.env("OSMUND_CLOCK_HELPER") || "/usr/lib/osmund/clock"
    property bool awake: true          // the screen is on

    // From clock.json. Moments are milliseconds since 1970, offsets are seconds ahead of UTC.
    property bool loaded: false
    property int offset: 0
    property string city: ""
    property var list: []
    property var next: null
    property var timers: []
    property var stopwatch: ({ since: null, before: 0, laps: [] })
    property var cities: []
    property var rings: []
    property var missed: []
    property var sounds: []
    readonly property var ring: alarms.rings.length ? alarms.rings[0] : null
    // A file that is not there yet can't be watched, and after a start it is not
    Timer { interval: 500; repeat: true; running: !alarms.loaded; onTriggered: file.reload() }
    FileView {
        id: file
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/clock.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { let s = null; try { s = JSON.parse(text()); } catch (e) {} if (s && s.alarms) alarms.heard(s); }
    }
    function heard(s) {
        alarms.offset = s.offset;
        alarms.city = s.city;
        alarms.list = s.alarms;
        alarms.next = s.next;
        alarms.timers = s.timers;
        alarms.stopwatch = s.stopwatch;
        alarms.cities = s.cities;
        alarms.sounds = s.sounds;
        alarms.missed = s.missed;
        alarms.rings = s.rings;
        alarms.loaded = true;
        alarms.look();
    }
    // The watcher belongs to the shell. If it stops, it starts again.
    Process { id: watcher; running: true; command: [alarms.helper, "watch"]; onExited: (code, status) => watchAgain.restart() }
    Timer { id: watchAgain; interval: 3000; onTriggered: watcher.running = true }

    PhoneAsk { id: line; helper: alarms.helper }
    function ask(request, done) { line.ask(request, done); }
    function snooze() { if (alarms.ring) alarms.ask({ cmd: "snooze", kind: alarms.ring.kind, id: alarms.ring.id }); }
    function stop() { if (alarms.ring) alarms.ask({ cmd: "stop", kind: alarms.ring.kind, id: alarms.ring.id }); }
    // The power button while it rings
    function hush() { alarms.ask({ cmd: "hush" }); }

    // ---- Words for times
    property int today: 0              // days since 1970, here
    property int minute: 0             // minutes since 1970
    onAwakeChanged: alarms.look()
    function look() {
        const s = Math.floor(Date.now() / 1000);
        alarms.today = Math.floor((s + alarms.offset) / 86400);
        alarms.minute = Math.floor(s / 60);
        alarms.nextShort = alarms.next ? alarms.brief(alarms.next, alarms.today, alarms.minute) : "";
    }
    // Minutes are all that is shown: it wakes as the next one begins, and within 20 s of the clock being set
    Timer { id: beat; interval: 1000; repeat: true; running: alarms.awake; onTriggered: { alarms.look(); beat.interval = Theme.untilMinute(); } }
    function two(n) { return String(n).padStart(2, "0"); }
    readonly property var dayNames: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
    function weekday(day) { return alarms.dayNames[(day + 3) % 7]; }
    // "Today", "Tomorrow", then the name of the day
    function day(day) { return day === alarms.today ? "Today" : day === alarms.today + 1 ? "Tomorrow" : alarms.weekday(day); }
    // The next alarm, short enough for the lock screen: "07:00", or "Mon 07:00" when it is not within a day
    property string nextShort: ""
    function brief(n, today, minute) {
        const soon = n.day === today || (n.day === today + 1 && n.at / 60000 - minute < 1440);
        return soon ? n.time : alarms.weekday(n.day).slice(0, 3) + " " + n.time;
    }
    function many(n, word) { return n + " " + word + (n === 1 ? "" : "s"); }
    // "in 7 hours 20 minutes"
    function until(at) {
        const m = Math.max(1, Math.ceil((at - Date.now()) / 60000)), h = Math.floor(m / 60), d = Math.floor(h / 24);
        if (m < 60) return "in " + alarms.many(m, "minute");
        if (d > 1) return "in " + alarms.many(d, "day") + (h % 24 ? " " + alarms.many(h % 24, "hour") : "");
        return "in " + alarms.many(h, "hour") + (m % 60 ? " " + alarms.many(m % 60, "minute") : "");
    }
    // 90 is "1:30", 3700 is "1:01:40"
    function clock(s) {
        const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60;
        return (h > 0 ? h + ":" + alarms.two(m) : m) + ":" + alarms.two(s % 60);
    }
    // 90 is "1 min 30 s"
    function length(s) {
        const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60;
        return [h ? h + " h" : "", m ? m + " min" : "", s % 60 ? s % 60 + " s" : ""].filter(t => t !== "").join(" ");
    }
    function days(d) {
        const all = d.join("");
        return all === "" ? "" : all === "1234567" ? "Every day" : all === "12345" ? "Weekdays" : all === "67" ? "Weekends" : d.map(n => alarms.dayNames[n - 1].slice(0, 3)).join(", ");
    }
}
