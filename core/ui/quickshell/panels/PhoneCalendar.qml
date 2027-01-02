import Quickshell
import QtQuick
import qs.controls
import qs.home
import qs.panels
import qs.theme
import "Days.js" as Days

// Calendar: a month, a week by the hour, and everything to come in a list. Each event is an .ics file in Documents,
// Calendar, which osmund-everyday reads and writes; the clock rings its reminders.
Item {
    id: dates
    objectName: "phone-calendar"
    Accessible.role: Accessible.Pane
    Accessible.name: "Calendar"

    property string tab: "month"       // month | week | list
    property int today: Days.dayOf(new Date().getFullYear(), new Date().getMonth() + 1, new Date().getDate())
    property int day: dates.today      // the one that is looked at
    property var events: []
    property var free: ({})            // holidays, by day
    property var freeList: []
    property string country: "england"
    property bool loaded: false
    property var seen: null            // an event that is open
    property bool editing: false
    property var sheet: null
    property var found: null           // a file from someone else: { path, count, first, reminders }
    property bool choosing: false

    // From a widget, or a calendar file opened in Files
    function asked(what) { if (what !== "") dates.look_at(what); }
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (dates.choosing) { if (!chooser.item || !chooser.item.goBack()) dates.choosing = false; return true; }
        if (dates.found) { dates.found = null; return true; }
        if (dates.sheet) { dates.sheet = null; return true; }
        if (dates.editing) return editor.goBack();
        if (dates.seen) { dates.seen = null; return true; }
        if (dates.folded) { dates.fold = false; return true; }
        if (dates.typing || find.text !== "") { dates.typing = false; find.text = ""; return true; }
        return false;
    }
    onVisibleChanged: { picker.end(); dates.typing = false; if (dates.visible) { dates.now(); dates.look(); } }
    Component.onCompleted: if (dates.visible) dates.look()
    function now() {
        const d = new Date(), t = Days.dayOf(d.getFullYear(), d.getMonth() + 1, d.getDate());
        if (t === dates.today) return;
        // Whoever looked at today still does
        if (dates.day === dates.today) dates.day = t;
        dates.today = t;
    }
    Timer { interval: 30000; repeat: true; running: dates.visible; onTriggered: { dates.now(); dates.minute = new Date().getHours() * 60 + new Date().getMinutes(); } }
    property int minute: new Date().getHours() * 60 + new Date().getMinutes()

    // ---- What is on. Asked for each page, and only the answer for the page that shows counts
    PhoneAsk { id: line; helper: Everyday.helper }
    readonly property var spot: Days.date(dates.day)
    readonly property int from: dates.tab === "month" ? Days.pageOf(dates.spot.y, dates.spot.m) : dates.tab === "week" ? Days.monday(dates.day) : find.text !== "" ? dates.today - 400 : dates.today
    readonly property int to: dates.from + (dates.tab === "month" ? 41 : dates.tab === "week" ? 6 : find.text !== "" ? 1200 : 400)
    onFromChanged: if (dates.visible) dates.look()
    onTabChanged: { dates.typing = false; if (dates.visible) dates.look(); }
    property bool stale: false
    function look() {
        if (line.busy) { dates.stale = true; return; }
        dates.stale = false;
        line.ask({ app: "calendar", cmd: "span", from: dates.from, to: dates.to, find: dates.tab === "list" ? find.text : "" }, (r, asked) => dates.came(r, asked));
    }
    function came(r, asked) {
        if (dates.stale || asked.from !== dates.from || asked.to !== dates.to || asked.find !== (dates.tab === "list" ? find.text : "")) { dates.look(); return; }
        if (!r.ok) { toast.say(r.error); return; }
        const free = {};
        for (const h of r.holidays) free[h.day] = free[h.day] ? free[h.day] + ", " + h.name : h.name;
        dates.free = free;
        dates.freeList = r.holidays;
        dates.country = r.settings.holidays;
        dates.events = r.events;
        dates.loaded = true;
    }
    function changed() { Everyday.dates += 1; dates.look(); }
    readonly property var marks: { const m = {}; for (const e of dates.events) for (let d = Math.max(e.day, dates.from); d <= Math.min(e.last, dates.to); d++) m[d] = (m[d] || 0) + 1; return m; }
    function on(day) { return dates.events.filter(e => e.day <= day && e.last >= day); }

    // ---- Opening, adding, changing
    function open(e) { dates.typing = false; line.ask({ app: "calendar", cmd: "event", file: e.file, n: e.n, key: e.key }, r => { if (r.ok) { dates.seen = r; page.contentY = 0; } else toast.say(r.error); }); }
    function add(day, minute) { dates.typing = false; dates.now(); editor.open(null, day, minute); dates.editing = true; }
    // The next whole hour today, nine in the morning on another day
    function addHere() { dates.add(dates.tab === "list" ? dates.today : dates.day, dates.tab === "list" || dates.day === dates.today ? Math.min(1380, (Math.floor(dates.minute / 60) + 1) * 60) : 540); }
    property var waiting: null
    function save(q) {
        // A repeated one asks which of them is meant
        if (q.file !== "" && dates.seen && dates.seen.every !== "" && !q.how) {
            dates.waiting = q;
            dates.sheet = { kind: "save", title: "Change which ones?", items: [{ id: "one", name: "Only this one", icon: "calendar" }, { id: "all", name: "All of them", icon: "repeat" }, { id: "no", name: "Go back", icon: "close" }] };
            return;
        }
        line.ask(q, (r, asked) => {
            if (!r.ok) { toast.say(r.error); return; }
            dates.editing = false;
            dates.seen = null;
            dates.day = asked.day;
            toast.say(r.warning || "Saved");
            dates.changed();
        });
    }
    property var undo: null
    function drop(how) {
        const e = dates.seen;
        line.ask({ app: "calendar", cmd: "delete", file: e.file, n: e.n, key: e.key, how: how }, r => {
            if (!r.ok) { toast.say(r.error); return; }
            dates.undo = r.held ? { held: r.held } : { file: r.file, was: r.was };
            dates.seen = null;
            toast.say("Deleted", true);
            dates.changed();
        });
    }
    // A calendar file, from here or from Files. It is looked at first; nothing is added until someone says so
    function look_at(path) { line.ask({ app: "calendar", cmd: "peek", path: path }, (r, asked) => { if (r.ok) dates.found = Object.assign({}, r, { path: asked.path }); else toast.say(r.error); }); }
    function menu() {
        dates.typing = false;
        const c = { england: "England and Wales", scotland: "Scotland", ni: "Northern Ireland", off: "None" }[dates.country];
        dates.sheet = { kind: "menu", title: "Calendar", items: [{ id: "today", name: "Go to today", icon: "calendar" }, { id: "file", name: "Open a calendar file", icon: "folder" }, { id: "give", name: "Save everything as one file", icon: "download" }, { id: "country", name: "Bank holidays: " + c, icon: "sun" }] };
    }
    function chosen(id) {
        const s = dates.sheet;
        dates.sheet = null;
        if (s.kind === "save") { if (id !== "no") dates.save(Object.assign({}, dates.waiting, { how: id })); return; }
        if (s.kind === "delete") { if (id !== "no") dates.drop(id); return; }
        if (s.kind === "country") { line.ask({ app: "calendar", cmd: "set", holidays: id }, r => { if (!r.ok) toast.say(r.error); dates.changed(); }); return; }
        if (id === "today") dates.day = dates.today;
        else if (id === "file") dates.choosing = true;
        else if (id === "give") dates.give("");
        else if (id === "country") dates.sheet = { kind: "country", title: "Bank holidays in", items: [["england", "England and Wales"], ["scotland", "Scotland"], ["ni", "Northern Ireland"], ["off", "Show none"]].map(c => ({ id: c[0], name: c[1], icon: c[0] === dates.country ? "check" : "" })) };
    }
    function give(file) { line.ask({ app: "calendar", cmd: "give", file: file }, r => toast.say(r.ok ? "Saved as " + r.name + " in Downloads" : r.error)); }
    function turn(by) {
        if (dates.tab === "week") { dates.day += 7 * by; return; }
        const n = Days.addMonths(dates.spot.y, dates.spot.m, by);
        // The same day of the next month, or the first when it is not this one
        dates.day = n.y === Days.date(dates.today).y && n.m === Days.date(dates.today).m ? dates.today : Days.dayOf(n.y, n.m, 1);
    }
    function row(e, day, n) {
        const from = e.all || e.day < day ? "" : e.start, part = e.day === e.last ? "" : " · day " + (day - e.day + 1) + " of " + (e.last - e.day + 1);
        return { key: "event-" + n, e: e, title: e.title, sub: (from === "" ? (e.all ? "All day" : e.last === day ? "Until " + e.end : "All day") : e.start === e.end ? e.start : e.start + " to " + e.end) + part + (e.place !== "" ? " · " + e.place : ""), glyph: e.repeats ? "repeat" : "calendar" };
    }

    // ---- The top, and the tabs
    // Half a screen: the month folds to one week when a day is picked, so that the day's events have a place
    readonly property bool low: dates.height < 560
    property bool fold: false
    readonly property bool folded: dates.low && dates.fold && dates.tab === "month"
    readonly property int roomH: dates.height - 64 - tabs.height
    Item {
        width: parent.width
        height: 64
        PhoneTool { visible: dates.tab !== "list"; key: "dates-before"; name: dates.tab === "week" ? "The week before" : "The month before"; icon: "back"; onPressed: dates.turn(-1) }
        Text {
            x: dates.tab === "list" ? 20 : 56
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - (dates.low ? 170 : 116)
            elide: Text.ElideRight
            text: dates.tab === "list" ? "What’s on" : dates.tab === "month" ? Days.monthName(dates.spot.y, dates.spot.m) : Days.brief(dates.from, dates.today) + " to " + Days.brief(dates.to, dates.today)
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: dates.tab === "week" ? Theme.textLg : Theme.textXl
            font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold
        }
        // The whole month again
        MouseArea { objectName: "dates-unfold"; visible: dates.folded; x: 56; width: parent.width - 226; height: 64; onClicked: dates.fold = false }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 4
            PhoneTool { visible: dates.low; key: "event-new"; name: "New event"; icon: "plus"; onPressed: dates.addHere() }
            PhoneTool { visible: dates.tab !== "list"; key: "dates-after"; name: dates.tab === "week" ? "The week after" : "The month after"; icon: "next"; onPressed: dates.turn(1) }
            PhoneTool { key: "dates-menu"; name: "More"; icon: "dots"; onPressed: dates.menu() }
        }
    }

    // ---- A month, and the day that is picked in it
    Item {
        id: monthRoom
        visible: dates.tab === "month"
        y: 64
        width: parent.width
        height: dates.roomH
        clip: true
        PhoneMonth {
            id: month
            x: 8
            y: dates.folded ? -26 - Math.floor((dates.day - month.first) / 7) * month.cellH : 0
            width: parent.width - 16
            year: dates.spot.y
            m: dates.spot.m
            today: dates.today
            picked: dates.day
            marks: dates.marks
            free: dates.free
            // Half a screen: the weeks closer together, and the day's events still have a place
            cellH: Math.max(48, Math.min(56, Math.floor((dates.roomH - 26 - 150) / 6)))
            onChosen: d => { dates.day = d; dates.fold = true; }
            onTurned: by => { if (dates.folded) dates.day += 7 * by; else dates.turn(by); }
        }
        readonly property int listY: dates.folded ? month.cellH + 4 : month.height + 4
        Rectangle { visible: dates.folded; y: month.cellH; width: parent.width; height: parent.height - y; color: Theme.c.bg }
        PhoneRowList {
            y: monthRoom.listY
            width: parent.width
            height: Math.max(0, parent.height - y)
            rows: dates.tab !== "month" ? [] : [{ head: Days.full(dates.day, dates.today) + (dates.free[dates.day] ? ", " + dates.free[dates.day] : "") }].concat(dates.on(dates.day).map((e, n) => dates.row(e, dates.day, n)))
            onOpened: r => dates.open(r.e)
        }
        Text { visible: dates.loaded && !dates.marks[dates.day]; x: 16; y: monthRoom.listY + 44; text: "Nothing on"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
    }

    // ---- A week, by the hour
    Item {
        id: week
        visible: dates.tab === "week"
        y: 64
        width: parent.width
        height: dates.roomH
        readonly property int gutter: 44
        readonly property real dayW: (week.width - week.gutter - 4) / 7
        readonly property int hourH: 52
        // Whole days, and what goes on past midnight for a day or more, above the hours
        readonly property var whole: dates.tab !== "week" ? [] : dates.events.filter(e => e.all || e.last - e.day > 1)
        readonly property var blocks: {
            if (dates.tab !== "week") return [];
            const out = [];
            for (let d = 0; d < 7; d++) {
                const day = dates.from + d, list = [];
                for (const e of dates.events) {
                    if (e.all || e.last - e.day > 1 || e.day > day || e.last < day) continue;
                    const at = t => Number(t.slice(0, 2)) * 60 + Number(t.slice(3, 5));
                    const from = e.day < day ? 0 : at(e.start), to = e.last > day ? 1440 : at(e.end) || (e.day < day ? 0 : 1440);
                    list.push({ e: e, d: d, from: from, to: Math.min(1440, Math.max(from + 28, to)) });
                }
                for (const b of Days.lanes(list)) out.push(b);
            }
            return out;
        }
        readonly property int wholeH: Math.min(3, week.lines) * 24 + (week.lines > 0 ? 6 : 0)
        readonly property var stacked: Days.lanes(week.whole.map(e => ({ e: e, from: Math.max(0, e.day - dates.from), to: Math.min(7, e.last - dates.from + 1) })))
        readonly property int lines: week.stacked.reduce((n, b) => Math.max(n, b.lane + 1), 0)
        Repeater {
            model: 7
            delegate: Item {
                id: name
                required property int index
                readonly property int day: dates.from + name.index
                readonly property bool now: name.day === dates.today
                x: week.gutter + name.index * week.dayW
                width: week.dayW
                height: 56
                objectName: "week-day-" + name.index
                Accessible.role: Accessible.Button
                Accessible.name: Days.full(name.day, dates.today) + (dates.free[name.day] ? ", " + dates.free[name.day] : "")
                Accessible.onPressAction: { dates.day = name.day; dates.tab = "month"; }
                Text { width: parent.width; y: 2; horizontalAlignment: Text.AlignHCenter; text: Days.NAMES[name.index].slice(0, 3); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                Rectangle { visible: name.now; anchors.horizontalCenter: parent.horizontalCenter; y: 19; width: 34; height: 34; radius: Theme.phoneOsmund ? Theme.radius : 17; color: Theme.c.accent }
                Text { width: parent.width; y: 19; height: 34; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: Days.date(name.day).d; color: name.now ? Theme.onAccent : dates.free[name.day] || name.index > 4 ? Theme.redText : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Medium }
                MouseArea { anchors.fill: parent; onClicked: { dates.day = name.day; dates.tab = "month"; } }
            }
        }
        Repeater {
            model: week.stacked.filter(b => b.lane < 3)
            delegate: Rectangle {
                id: bar
                required property var modelData
                x: week.gutter + bar.modelData.from * week.dayW + 1
                y: 58 + bar.modelData.lane * 24
                width: (bar.modelData.to - bar.modelData.from) * week.dayW - 2
                height: 22
                radius: Theme.radiusSm
                color: Theme.alpha(Theme.c.accent, 0.3)
                clip: true
                Accessible.role: Accessible.Button
                Accessible.name: bar.modelData.e.title + ", all day"
                Accessible.onPressAction: dates.open(bar.modelData.e)
                Text { x: 5; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 8; elide: Text.ElideRight; text: bar.modelData.e.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                MouseArea { anchors.fill: parent; onClicked: dates.open(bar.modelData.e) }
            }
        }
        Rectangle { y: 58 + week.wholeH; width: parent.width; height: 1; color: Theme.c.border }
        Flickable {
            id: hours
            y: 59 + week.wholeH
            width: parent.width
            height: parent.height - y
            contentHeight: 24 * week.hourH + 12
            clip: true
            // From seven in the morning, or the first thing there is
            contentY: 7 * week.hourH - 10
            Repeater {
                model: 24
                delegate: Item {
                    required property int index
                    y: index * week.hourH + 6
                    width: hours.width
                    height: 1
                    Text { visible: index > 0; x: 0; y: -8; width: 38; horizontalAlignment: Text.AlignRight; text: Days.two(index) + ":00"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
                    Rectangle { x: week.gutter; width: parent.width - x; height: 1; color: Theme.alpha(Theme.c.border, 0.6) }
                }
            }
            // A tap on an hour with nothing in it begins an event there
            MouseArea { objectName: "week-finger"; x: week.gutter; width: parent.width - x; height: 24 * week.hourH; onClicked: m => dates.add(dates.from + Math.max(0, Math.min(6, Math.floor(m.x / week.dayW))), Math.max(0, Math.min(23, Math.floor((m.y - 6) / week.hourH))) * 60) }
            Repeater {
                model: week.blocks.slice(0, 150)
                delegate: Rectangle {
                    id: block
                    required property var modelData
                    readonly property real laneW: (week.dayW - 2) / block.modelData.lanes
                    x: week.gutter + block.modelData.d * week.dayW + 1 + block.modelData.lane * block.laneW
                    y: 6 + block.modelData.from * week.hourH / 60
                    width: block.laneW - 1
                    height: (block.modelData.to - block.modelData.from) * week.hourH / 60 - 1
                    radius: Theme.radiusSm
                    color: blockMa.pressed ? Theme.c.accent : Theme.phoneOsmund ? Theme.c.accent2 : Theme.alpha(Theme.c.accent, 0.36)
                    border.width: Theme.phoneOsmund ? 1 : 0
                    border.color: Theme.c.border
                    clip: true
                    objectName: "week-event-" + block.modelData.e.title
                    Accessible.role: Accessible.Button
                    Accessible.name: block.modelData.e.title + ", " + block.modelData.e.start + " to " + block.modelData.e.end
                    Accessible.onPressAction: dates.open(block.modelData.e)
                    Text { x: 4; y: 3; width: parent.width - 6; height: parent.height - 4; wrapMode: Text.Wrap; elide: Text.ElideRight; maximumLineCount: Math.max(1, Math.floor((block.height - 4) / 15)); text: block.modelData.e.title; textFormat: Text.PlainText; color: Theme.phoneOsmund ? Theme.onColor(Theme.c.accent2) : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                    MouseArea { id: blockMa; anchors.fill: parent; onClicked: dates.open(block.modelData.e) }
                }
            }
            Rectangle { visible: dates.today >= dates.from && dates.today <= dates.to; x: week.gutter + (dates.today - dates.from) * week.dayW; y: 6 + dates.minute * week.hourH / 60; width: week.dayW; height: 2; color: Theme.c.red }
        }
    }

    // ---- Everything to come
    property bool typing: false
    PhoneRowList {
        id: all
        visible: dates.tab === "list"
        y: 64
        width: parent.width
        height: dates.roomH - 64 - (keys.visible ? keys.height - tabs.height : 0)
        rows: {
            if (dates.tab !== "list") return [];
            const out = [], finding = find.text !== "", days = {};
            for (const e of dates.events) { if (!finding && e.last < dates.today) continue; const d = finding ? e.day : Math.max(e.day, dates.today); (days[d] = days[d] || []).push(e); }
            if (!finding) for (const h of dates.freeList) if (h.day >= dates.today) days[h.day] = days[h.day] || [];
            let n = 0;
            for (const d of Object.keys(days).map(Number).sort((a, b) => a - b)) {
                const near = Days.near(d, dates.today);
                out.push({ head: (near !== "" ? near + ", " : "") + Days.full(d, dates.today) });
                if (dates.free[d] && !finding) out.push({ key: "free-" + d, title: dates.free[d], sub: "Bank holiday", glyph: "sun", day: d });
                for (const e of days[d]) out.push(dates.row(e, d, n++));
            }
            return out;
        }
        empty: !dates.loaded ? "" : find.text !== "" ? "Nothing has those words" : "Nothing is planned for the coming year."
        onOpened: r => { if (r.e) dates.open(r.e); else { dates.day = r.day; dates.tab = "month"; } }
    }
    PhoneEntry {
        id: find
        visible: dates.tab === "list"
        x: Theme.space3
        y: all.y + all.height + 6
        width: parent.width - 2 * Theme.space3 - (dates.low ? 0 : 60)
        placeholder: "Search events"
        icon: "search"
        most: 80
        active: dates.typing
        marks: picker
        onTapped: dates.typing = true
        onTextChanged: { all.toTop(); letters.restart(); }
    }
    Timer { id: letters; interval: 160; onTriggered: dates.look() }
    Rectangle {
        visible: !dates.low
        anchors.right: parent.right
        anchors.rightMargin: Theme.space3
        y: dates.tab === "list" ? find.y - 2 : dates.height - tabs.height - 64
        width: 52
        height: 52
        radius: Theme.phoneOsmund ? Theme.radiusLg : Theme.phoneIos ? 26 : Theme.radius
        color: addMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent
        objectName: "event-new"
        Accessible.role: Accessible.Button
        Accessible.name: "New event"
        Accessible.onPressAction: dates.addHere()
        Glyph { anchors.centerIn: parent; name: "plus"; size: 28; stroke: 2.25; ink: Theme.onAccent }
        MouseArea { id: addMa; anchors.fill: parent; onClicked: dates.addHere() }
    }
    Rectangle {
        id: tabs
        anchors.bottom: parent.bottom
        width: parent.width
        height: 64
        color: Theme.c.bg
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        PhoneChoice { x: Theme.space3; y: 8; width: parent.width - 2 * Theme.space3; name: "Show"; options: [{ id: "month", name: "Month" }, { id: "week", name: "Week" }, { id: "list", name: "List" }]; chosen: dates.tab; onPicked: id => dates.tab = id }
    }

    // ---- One event
    Rectangle {
        visible: dates.seen !== null && !dates.editing
        anchors.fill: parent
        color: Theme.c.bg
        MouseArea { anchors.fill: parent }
        PhoneTool { key: "event-back"; name: "Back"; icon: "back"; onPressed: dates.seen = null }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 4
            PhoneTool { key: "event-give"; name: "Save as a file"; icon: "download"; onPressed: dates.give(dates.seen.file) }
            PhoneTool { key: "event-edit"; name: "Edit"; icon: "edit"; onPressed: { editor.open(dates.seen, 0, 0); dates.editing = true; } }
            PhoneTool {
                key: "event-delete"
                name: "Delete"
                icon: "trash"
                onPressed: {
                    if (dates.seen.every === "") { dates.drop("all"); return; }
                    dates.sheet = { kind: "delete", title: "Delete which ones?", items: [{ id: "one", name: "Only this one", icon: "calendar" }, { id: "after", name: "This and all later ones", icon: "go" }, { id: "all", name: "All of them", icon: "repeat", danger: true }, { id: "no", name: "Keep them", icon: "close" }] };
                }
            }
        }
        Flickable {
            id: page
            y: 64
            width: parent.width
            height: parent.height - 64
            readonly property int tall: told.height + 40
            contentHeight: picker.still ? 0 : page.tall
            clip: true
            Column {
                id: told
                x: 24
                y: 8
                width: parent.width - 48
                spacing: Theme.space4
                readonly property var e: dates.seen || ({ title: "", place: "", notes: "", every: "", remind: [], day: 0, last: 0, minute: 0, until_minute: 0, until: null, all: false })
                PhoneText { width: parent.width; text: told.e.title; size: Theme.textXl; face: "b"; reach: 6; marks: picker; page: page; pageTall: page.tall }
                Text { width: parent.width; wrapMode: Text.WordWrap; text: dates.seen ? Days.when({ all: told.e.all, day: told.e.day, last: told.e.last, start: Days.time(told.e.minute), end: Days.time(told.e.until_minute) }, dates.today) : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                Row { visible: told.e.every !== ""; spacing: 10; Glyph { name: "repeat"; size: Theme.icon; ink: Theme.c.muted } Text { width: told.width - 34; wrapMode: Text.WordWrap; text: ({ day: "Every day", weekdays: "Every weekday", week: "Every week", fortnight: "Every other week", month: "Every month", monthday: "Every month, on this weekday", year: "Every year", keep: "Repeats" }[told.e.every] || "") + (told.e.until ? ", until " + Days.full(told.e.until, dates.today) : ""); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text } }
                Row { visible: told.e.odd === true; spacing: 10; Glyph { name: "info"; size: Theme.icon; ink: Theme.c.muted } Text { width: told.width - 34; wrapMode: Text.WordWrap; text: "This event repeats in a way this calendar doesn’t know, so only the first one shows."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd } }
                Row { visible: told.e.remind.length > 0; spacing: 10; Glyph { name: "bell"; size: Theme.icon; ink: Theme.c.muted } Text { width: told.width - 34; wrapMode: Text.WordWrap; text: { const was = editor.all; return told.e.remind.map(m => told.e.all ? (m <= 0 ? "At " + Days.time(-m) + " on the day" : Math.ceil(m / 1440) === 1 ? "At " + Days.time(1440 - m) + " the day before" : Math.ceil(m / 1440) + " days before") : editor.earlyName(m)).join("\n"); } color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text } }
                Row { visible: told.e.place !== ""; spacing: 10; Glyph { name: "pin"; size: Theme.icon; ink: Theme.c.muted } PhoneText { width: told.width - 34; text: told.e.place; linked: true; reach: 6; marks: picker; page: page; pageTall: page.tall } }
                PhoneText { visible: told.e.notes !== ""; width: parent.width; text: told.e.notes; linked: true; reach: 6; marks: picker; page: page; pageTall: page.tall }
            }
        }
    }
    Rectangle {
        visible: dates.editing
        anchors.fill: parent
        color: Theme.c.bg
        MouseArea { anchors.fill: parent }
        PhoneCalendarEdit { id: editor; anchors.fill: parent; today: dates.today; keysH: keys.height; marks: picker; onClosed: dates.editing = false; onSaved: q => dates.save(q) }
    }

    // ---- A file from someone else
    Rectangle {
        visible: dates.found !== null
        anchors.fill: parent
        color: Theme.c.bg
        MouseArea { anchors.fill: parent }
        PhoneTool { key: "file-back"; name: "Back"; icon: "close"; onPressed: dates.found = null }
        Text { x: 56; y: 18; text: !dates.found ? "" : dates.found.count === 1 ? "1 event in this file" : dates.found.count + " events in this file"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
        PhoneRowList {
            y: 64
            width: parent.width
            height: parent.height - 64 - 112
            rows: !dates.found ? [] : dates.found.first.map((e, n) => ({ key: "new-" + n, title: e.title || "No title", sub: Days.full(e.day, dates.today) + (e.all ? "" : ", " + Days.time(e.minute)) + (e.place !== "" ? " · " + e.place : ""), glyph: e.repeats ? "repeat" : "calendar" })).concat(dates.found.count > dates.found.first.length ? [{ head: "and " + (dates.found.count - dates.found.first.length) + " more" }] : [])
        }
        Text { x: 20; y: parent.height - 104; width: parent.width - 40; text: !dates.found || dates.found.reminders === 0 ? "" : dates.found.reminders === 1 ? "1 of them has a reminder, which rings." : dates.found.reminders + " of them have reminders, which ring."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
        ObButton {
            semanticId: "file-add"
            x: Theme.space3
            y: parent.height - 68
            width: parent.width - 2 * Theme.space3
            height: 56
            kind: "primary"
            text: "Add to the calendar"
            onClicked: {
                const path = dates.found.path;
                dates.found = null;
                line.ask({ app: "calendar", cmd: "take", path: path }, r => { toast.say(!r.ok ? r.error : (r.added === 1 ? "1 event added" : r.added + " events added") + (r.known > 0 ? ". " + r.known + (r.known === 1 ? " was" : " were") + " here already" : "")); dates.changed(); });
            }
        }
    }
    Loader {
        id: chooser
        active: dates.choosing
        anchors.fill: parent
        sourceComponent: PhoneFiles {
            service: "datechooser"
            choosing: ({ title: "Choose a calendar file", kinds: ["dates"], many: false })
            onChosen: paths => { dates.choosing = false; dates.look_at(paths[0]); }
            onCloseRequested: dates.choosing = false
        }
    }

    readonly property var box: dates.editing ? editor.box : dates.typing && dates.tab === "list" ? find : null
    TouchKeyboard {
        id: keys
        visible: dates.box !== null && !dates.choosing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: dates.box
        kind: dates.editing ? "text" : "search"
        lines: dates.editing && dates.box !== null && dates.box.lines > 1
        enter: dates.editing ? (keys.lines ? "" : "done") : "search"
        onKeyPressed: t => dates.box.type(t)
        onBackspacePressed: dates.box.erase()
        onEnterPressed: { if (!dates.editing) dates.typing = false; else if (keys.lines) dates.box.type("\n"); else editor.box = null; }
    }
    PhoneToast { id: toast; lift: keys.visible ? keys.height : 128; onUndone: line.ask(Object.assign({ app: "calendar", cmd: "undo" }, dates.undo), r => { toast.say(r.ok ? "It is back" : r.error); dates.changed(); }) }
    Rectangle { visible: dates.sheet !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6) }
    PhoneSheet { visible: dates.sheet !== null; anchors.fill: parent; title: dates.sheet ? dates.sheet.title : ""; items: dates.sheet ? dates.sheet.items : []; onChosen: id => dates.chosen(id); onCloseRequested: dates.sheet = null }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
