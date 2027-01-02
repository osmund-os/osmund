import QtQuick
import qs.controls
import qs.theme
import "Days.js" as Days

// One event, to fill in: what, when, how often, what to be reminded of, where, and anything else.
Item {
    id: form
    objectName: "event-editor"
    Accessible.role: Accessible.Pane
    Accessible.name: form.old ? "Edit event" : "New event"
    property int today: 0
    property int keysH: 0
    property var marks: null           // the calendar's PhoneSelect
    signal saved(var request)
    signal closed()

    property var old: null             // what was opened: file, n, key and the rest
    property bool all: false
    property int day: 0
    property int last: 0
    property int minute: 540
    property int until: 600            // the minute it ends
    property string every: ""
    property var stop: null            // the day it stops repeating
    property var remind: []
    property string note: ""
    property string open_: ""          // day | minute | last | until | stop: what is being chosen
    property var sheet: null
    property var box: null             // what is typed in
    readonly property bool typing: form.box !== null

    function open(e, day, minute) {
        form.old = e;
        form.all = e ? e.all : false;
        form.day = e ? e.day : day;
        form.last = e ? e.last : day;
        form.minute = e ? e.minute : minute;
        form.until = e ? e.until_minute : Math.min(1439, minute + 60);
        form.every = e ? e.every : "";
        form.stop = e && e.until !== null ? e.until : null;
        form.remind = e ? e.remind : [];
        what.text = e ? e.title : "";
        where.text = e ? e.place : "";
        more.text = e ? e.notes : "";
        form.note = e && e.zone !== "" ? "This event is kept in the time of " + e.zone.split("/").pop().replace(/_/g, " ") + ". Saving it here keeps it in yours." : "";
        form.open_ = "";
        form.sheet = null;
        form.box = e ? null : what;
        sheetPage.contentY = 0;
    }
    function goBack() {
        if (form.sheet) form.sheet = null;
        else if (form.typing) form.box = null;
        else if (form.open_ !== "") form.open_ = "";
        else form.closed();
        return true;
    }
    function save() {
        form.box = null;
        form.saved({ app: "calendar", cmd: "save", file: form.old ? form.old.file : "", n: form.old ? form.old.n : 0, key: form.old ? form.old.key : "", title: what.text, place: where.text, notes: more.text,
            all: form.all, day: form.day, last: form.last, minute: form.minute, until_minute: form.until, every: form.every, until: form.every === "" ? null : form.stop, remind: form.remind });
    }
    // The end keeps its distance from the beginning
    function move(day, minute) {
        const span = (form.last - form.day) * 1440 + (form.all ? 0 : form.until - form.minute);
        form.day = day;
        form.minute = minute;
        const end = day * 1440 + (form.all ? 0 : minute) + Math.max(0, span);
        form.last = Math.floor(end / 1440);
        if (!form.all) form.until = end % 1440;
    }
    readonly property var ways: {
        const d = Days.date(form.day), name = Days.NAMES[Days.weekday(form.day)], nth = d.d > 28 ? "last" : ["first", "second", "third", "fourth"][Math.floor((d.d - 1) / 7)];
        return [{ id: "", name: "Never" }, { id: "day", name: "Every day" }, { id: "weekdays", name: "Every weekday" }, { id: "week", name: "Every " + name }, { id: "fortnight", name: "Every other " + name },
            { id: "month", name: "Every month on the " + d.d + form.th(d.d) }, { id: "monthday", name: "Every month on the " + nth + " " + name }, { id: "year", name: "Every year on " + d.d + " " + Days.MONTHS[d.m - 1] }]
            .concat(form.old && form.old.every === "keep" ? [{ id: "keep", name: "As it is now" }] : []);
    }
    function th(n) { return n % 10 === 1 && n !== 11 ? "st" : n % 10 === 2 && n !== 12 ? "nd" : n % 10 === 3 && n !== 13 ? "rd" : "th"; }
    readonly property var early: form.all ? [{ m: -540, name: "At 09:00 on the day" }, { m: 360, name: "At 18:00 the day before" }, { m: 900, name: "At 09:00 the day before" }, { m: 9540, name: "A week before, at 09:00" }]
        : [{ m: 0, name: "When it starts" }, { m: 10, name: "10 minutes before" }, { m: 30, name: "30 minutes before" }, { m: 60, name: "An hour before" }, { m: 120, name: "2 hours before" }, { m: 1440, name: "A day before" }, { m: 10080, name: "A week before" }]
    function earlyName(m) {
        const e = form.early.find(e => e.m === m);
        return e ? e.name : m < 0 ? "At " + Days.time(-m) + " on the day" : m % 1440 === 0 ? m / 1440 + " days before" : m % 60 === 0 ? m / 60 + " hours before" : m + " minutes before";
    }
    function chosen(id) {
        const s = form.sheet;
        if (s.kind === "every") { form.every = id.slice(6); form.sheet = null; if (form.every === "") form.stop = null; return; }
        if (s.kind === "stop") { form.sheet = null; if (id === "never") form.stop = null; else { if (form.stop === null) form.stop = form.day + 30; form.choose("stop"); } return; }
        if (id === "done") { form.sheet = null; return; }
        if (id === "none") { form.remind = []; form.sheet = null; return; }
        const m = Number(id.slice(1)), has = form.remind.indexOf(m) >= 0;
        form.remind = has ? form.remind.filter(x => x !== m) : form.remind.concat([m]).slice(-5);
        form.sheet = { kind: "remind" };
    }
    readonly property var items: !form.sheet ? [] : form.sheet.kind === "every" ? form.ways.map(w => ({ id: "every-" + w.id, name: w.name, icon: w.id === form.every ? "check" : "" }))
        : form.sheet.kind === "stop" ? [{ id: "never", name: "It goes on", icon: form.stop === null ? "check" : "" }, { id: "day", name: "On a day", icon: form.stop !== null ? "check" : "" }]
        : [{ id: "none", name: "No reminder", icon: form.remind.length === 0 ? "check" : "" }].concat(form.early.map(e => ({ id: "m" + e.m, name: e.name, icon: form.remind.indexOf(e.m) >= 0 ? "check" : "" })), [{ id: "done", name: "Done", icon: "close" }])
    function choose(what) {
        form.box = null;
        if (form.open_ === what) { form.open_ = ""; return; }
        form.open_ = what;
        const day = what === "last" ? form.last : what === "stop" ? form.stop : form.day, d = Days.date(day);
        month.year = d.y;
        month.m = d.m;
        const at = what === "until" ? form.until : form.minute;
        hours.show(Math.floor(at / 60));
        minutes.show(at % 60);
    }
    function pickDay(d) {
        if (form.open_ === "day") form.move(d, form.minute);
        else if (form.open_ === "last") { form.last = Math.max(d, form.day); }
        else form.stop = Math.max(d, form.day);
    }
    function pickTime() {
        const at = hours.value * 60 + minutes.value;
        if (form.open_ === "minute") form.move(form.day, at);
        else { form.until = at; if (form.last === form.day && at < form.minute) form.last = form.day + 1; else if (form.last === form.day + 1 && at >= form.minute && !form.old) form.last = form.day; }
    }

    component Pick: Rectangle {
        id: pick
        property string what: ""
        property string text: ""
        property string name: ""
        height: Theme.controlH
        radius: Theme.phoneOsmund ? Theme.radius : height / 2
        color: form.open_ === pick.what ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : pickMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.c.surface
        border.width: form.open_ === pick.what ? 2 : 1
        border.color: form.open_ === pick.what ? Theme.focusRing : Theme.c.border
        objectName: "pick-" + pick.what
        Accessible.role: Accessible.Button
        Accessible.name: pick.name + ", " + pick.text
        Accessible.onPressAction: form.choose(pick.what)
        Text { anchors.centerIn: parent; text: pick.text; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
        MouseArea { id: pickMa; anchors.fill: parent; onClicked: form.choose(pick.what) }
    }
    component Choice: Item {
        id: choice
        property string key: ""
        property string name: ""
        property string value: ""
        property string icon: ""
        signal pressed()
        width: parent ? parent.width : 0
        height: 56
        objectName: choice.key
        Accessible.role: Accessible.Button
        Accessible.name: choice.name + ", " + choice.value
        Accessible.onPressAction: choice.pressed()
        Rectangle { anchors.fill: parent; radius: Theme.radius; color: choiceMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
        Glyph { x: 4; anchors.verticalCenter: parent.verticalCenter; name: choice.icon; size: Theme.iconLg; ink: Theme.c.muted }
        Text { x: 40; y: 8; text: choice.name; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        Text { x: 40; y: 27; width: parent.width - 72; elide: Text.ElideRight; text: choice.value; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
        Glyph { anchors.right: parent.right; anchors.rightMargin: 6; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: 18; ink: Theme.c.muted }
        MouseArea { id: choiceMa; anchors.fill: parent; onClicked: choice.pressed() }
    }

    ObButton { semanticId: "event-cancel"; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Cancel"; onClicked: form.closed() }
    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: form.old ? "Edit event" : "New event"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
    ObButton { semanticId: "event-save"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; kind: "primary"; text: "Save"; onClicked: form.save() }
    Flickable {
        id: sheetPage
        y: 64
        width: parent.width
        height: parent.height - 64 - (form.typing ? form.keysH : 0)
        readonly property int tall: rows.height + Theme.space5
        contentHeight: form.marks && form.marks.still ? 0 : sheetPage.tall
        clip: true
        Column {
            id: rows
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space3
            Text { visible: form.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: form.note; textFormat: Text.PlainText; color: Theme.yellowText; font.family: Theme.font; font.pixelSize: Theme.textMd }
            PhoneEntry { id: what; width: parent.width; placeholder: "What is it?"; most: 200; marks: form.marks; page: sheetPage; pageTall: sheetPage.tall; active: form.box === what; onTapped: form.box = what }
            PhoneSwitch { objectName: "event-all"; label: "All day"; checked: form.all; onToggled: { form.all = !form.all; form.open_ = ""; form.remind = form.remind.length === 0 ? [] : form.all ? [-540] : [30]; if (!form.all && form.last === form.day && form.until <= form.minute) form.until = Math.min(1439, form.minute + 60); } }
            Row {
                width: parent.width
                spacing: Theme.space2
                Text { width: 56; height: Theme.controlH; verticalAlignment: Text.AlignVCenter; text: "Starts"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                Pick { what: "day"; name: "Starts on"; width: parent.width - 64 - (form.all ? 0 : 104); text: Days.brief(form.day, form.today) }
                Pick { visible: !form.all; what: "minute"; name: "Starts at"; width: 96; text: Days.time(form.minute) }
            }
            Row {
                width: parent.width
                spacing: Theme.space2
                Text { width: 56; height: Theme.controlH; verticalAlignment: Text.AlignVCenter; text: "Ends"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                Pick { what: "last"; name: "Ends on"; width: parent.width - 64 - (form.all ? 0 : 104); text: Days.brief(form.last, form.today) }
                Pick { visible: !form.all; what: "until"; name: "Ends at"; width: 96; text: Days.time(form.until) }
            }
            Rectangle {
                visible: ["day", "last", "stop"].indexOf(form.open_) >= 0
                width: parent.width
                height: monthRow.height + month.height + 12
                radius: Theme.radiusLg
                color: Theme.c.surface
                Item {
                    id: monthRow
                    width: parent.width
                    height: 52
                    Text { anchors.centerIn: parent; text: Days.monthName(month.year, month.m); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    PhoneTool { key: "month-before"; name: "The month before"; icon: "back"; height: 52; onPressed: month.turned(-1) }
                    PhoneTool { anchors.right: parent.right; key: "month-after"; name: "The month after"; icon: "next"; height: 52; onPressed: month.turned(1) }
                }
                PhoneMonth {
                    id: month
                    x: 8
                    y: 52
                    width: parent.width - 16
                    cellH: 48
                    today: form.today
                    picked: form.open_ === "last" ? form.last : form.open_ === "stop" && form.stop !== null ? form.stop : form.day
                    onChosen: d => form.pickDay(d)
                    onTurned: by => { const n = Days.addMonths(month.year, month.m, by); month.year = n.y; month.m = n.m; }
                }
            }
            Item {
                visible: form.open_ === "minute" || form.open_ === "until"
                width: parent.width
                height: hours.height
                PhoneWheel { id: hours; name: "Hours"; count: 24; rowH: 48; size: 32; width: 120; anchors.right: colon.left; anchors.rightMargin: Theme.space2; onPicked: form.pickTime() }
                Text { id: colon; anchors.centerIn: parent; text: ":"; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: 32; font.weight: Font.DemiBold }
                PhoneWheel { id: minutes; name: "Minutes"; count: 60; step: 5; rowH: 48; size: 32; width: 120; anchors.left: colon.right; anchors.leftMargin: Theme.space2; onPicked: form.pickTime() }
            }
            Choice { key: "event-every"; icon: "repeat"; name: "Repeats"; value: (form.ways.find(w => w.id === form.every) || form.ways[0]).name; onPressed: { form.box = null; form.sheet = { kind: "every" }; } }
            Choice { visible: form.every !== "" && form.every !== "keep"; key: "event-stop"; icon: "calendar"; name: "Until"; value: form.stop === null ? "It goes on" : Days.full(form.stop, form.today); onPressed: { form.box = null; form.sheet = { kind: "stop" }; } }
            Choice { key: "event-remind"; icon: "bell"; name: "Reminder, which rings like an alarm"; value: form.remind.length === 0 ? "No reminder" : form.remind.map(m => form.earlyName(m)).join(", "); onPressed: { form.box = null; form.sheet = { kind: "remind" }; } }
            PhoneEntry { id: where; width: parent.width; placeholder: "Where"; icon: "pin"; most: 300; marks: form.marks; page: sheetPage; pageTall: sheetPage.tall; active: form.box === where; onTapped: form.box = where }
            PhoneEntry { id: more; width: parent.width; placeholder: "Notes"; most: 10000; lines: 8; marks: form.marks; page: sheetPage; pageTall: sheetPage.tall; active: form.box === more; onTapped: form.box = more }
        }
    }
    // What is typed in stays over the keyboard
    onBoxChanged: follow.restart()
    Timer { id: follow; interval: 60; onTriggered: if (form.box) { const y = form.box.y, high = sheetPage.height; if (y + form.box.height + 12 > sheetPage.contentY + high) sheetPage.contentY = y + form.box.height + 12 - high; else if (y < sheetPage.contentY) sheetPage.contentY = Math.max(0, y - 8); } }
    Rectangle { visible: form.sheet !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6) }
    PhoneSheet { visible: form.sheet !== null; anchors.fill: parent; title: !form.sheet ? "" : form.sheet.kind === "every" ? "Repeats" : form.sheet.kind === "stop" ? "Until" : "Remind me"; items: form.items; onChosen: id => form.chosen(id); onCloseRequested: form.sheet = null }
}
