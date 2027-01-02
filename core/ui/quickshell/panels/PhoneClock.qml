import QtQuick
import qs.controls
import qs.panels
import qs.theme

// Clock: alarms, world times, a stopwatch and timers. The state is PhoneAlarms'; each tab only draws it.
Item {
    id: clock
    objectName: "phone-clock"
    Accessible.role: Accessible.Pane
    Accessible.name: "Clock"
    property var alarms: null          // PhoneAlarms
    property string tab: "alarm"       // alarm | world | stopwatch | timer
    property bool editing: false       // an alarm
    property bool adding: false        // a city
    property bool sorting: false       // the cities
    property string note: ""

    // From a time or a length of time picked in some text. Nothing is set until it is saved or started
    function alarmAt(hour, minute) { picker.end(); clock.adding = false; clock.tab = "alarm"; clock.edit(null); editor.timeIs(hour, minute); }
    function timerFor(seconds) { picker.end(); clock.editing = false; clock.adding = false; clock.tab = "timer"; timers.setting = true; timers.set(seconds); }
    onVisibleChanged: if (!clock.visible) picker.end()
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (clock.editing) return editor.goBack();
        if (clock.adding) { clock.adding = false; return true; }
        if (clock.sorting) { clock.sorting = false; return true; }
        if (clock.tab === "timer") return timers.goBack();
        return false;
    }
    function edit(a) { clock.note = ""; clock.editing = true; editor.open(a); }
    function said(words) { clock.note = words; noteTimer.restart(); }
    function tell(r) { if (!r.ok) clock.said(r.error); }
    Timer { id: noteTimer; interval: 5000; onTriggered: clock.note = "" }
    readonly property int room: clock.height - tabs.height

    // ---- Alarms
    Item {
        id: alarmPage
        visible: clock.tab === "alarm" && !clock.editing
        width: parent.width
        height: clock.room
        readonly property var next: clock.alarms ? clock.alarms.next : null
        readonly property var missed: clock.alarms ? clock.alarms.missed : []
        // The words follow the minute, not the second
        readonly property string nextWords: { const m = clock.alarms ? clock.alarms.minute : 0; return m && alarmPage.next ? (alarmPage.next.snoozed ? "Rings again " : "Next alarm ") + clock.alarms.until(alarmPage.next.at) : ""; }
        Text {
            x: 20
            y: 20
            width: parent.width - 40
            elide: Text.ElideRight
            text: clock.note !== "" ? clock.note : alarmPage.next ? alarmPage.nextWords : "No alarm is set"
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: Font.DemiBold
        }
        Rectangle {
            id: missedCard
            visible: alarmPage.missed.length > 0
            x: Theme.space3
            y: 60
            width: parent.width - 2 * Theme.space3
            height: visible ? Math.max(64, missedText.height + 28) : 0
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.yellowText
            Text {
                id: missedText
                x: 14
                y: 14
                width: parent.width - 100
                wrapMode: Text.WordWrap
                text: alarmPage.missed.slice(-3).map(m => "Missed " + (m.kind === "timer" ? "timer " : m.kind === "reminder" ? "reminder " : "alarm ") + m.time + (m.label !== "" ? ", " + m.label : "") + (m.rang ? ": nobody stopped it" : ": the phone was off")).join("\n")
                textFormat: Text.PlainText
                color: Theme.yellowText
                font.family: Theme.font
                font.pixelSize: Theme.textMd
            }
            ObButton { semanticId: "missed-ok"; anchors.right: parent.right; anchors.rightMargin: Theme.space2; anchors.verticalCenter: parent.verticalCenter; text: "OK"; onClicked: clock.alarms.ask({ cmd: "missed-seen" }, clock.tell) }
        }
        Flickable {
            y: missedCard.visible ? missedCard.y + missedCard.height + Theme.space3 : 64
            width: parent.width
            height: parent.height - y - 80
            contentHeight: cards.height
            clip: true
            Column {
                id: cards
                x: Theme.space3
                width: parent.width - 2 * Theme.space3
                spacing: Theme.space2
                Repeater {
                    model: clock.alarms ? clock.alarms.list : []
                    delegate: Rectangle {
                        id: card
                        required property var modelData
                        readonly property string under: [modelData.snoozed ? "Snoozed until " + modelData.snoozed.time : clock.alarms.days(modelData.days) || (modelData.next ? clock.alarms.day(modelData.next.day) : "Once"), modelData.label].filter(t => t !== "").join(" · ")
                        width: cards.width
                        height: 100
                        radius: Theme.radiusLg
                        color: cardMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.c.surface
                        border.width: 1
                        border.color: Theme.c.border
                        objectName: "alarm-" + modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: "Alarm " + clock.alarms.two(modelData.hour) + ":" + clock.alarms.two(modelData.minute) + ", " + card.under + (modelData.on ? ", on" : ", off")
                        Accessible.onPressAction: clock.edit(modelData)
                        Text { x: Theme.space4; y: 10; text: clock.alarms.two(card.modelData.hour) + ":" + clock.alarms.two(card.modelData.minute); color: card.modelData.on ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: 44; font.weight: card.modelData.on ? Font.Medium : Font.Light }
                        Text { x: Theme.space4; y: 68; width: parent.width - 120; elide: Text.ElideRight; text: card.under; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                        MouseArea { id: cardMa; anchors.fill: parent; onClicked: clock.edit(card.modelData) }
                        Item {
                            anchors.right: parent.right
                            width: 96
                            height: parent.height
                            function flip() {
                                const on = !card.modelData.on;
                                clock.alarms.ask({ cmd: "alarm-set", id: card.modelData.id, on: on }, r => clock.said(!r.ok ? r.error : on ? "Rings " + clock.alarms.until(r.at) : ""));
                            }
                            id: flipper
                            objectName: "alarm-switch-" + card.modelData.id
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: "Alarm " + clock.alarms.two(card.modelData.hour) + ":" + clock.alarms.two(card.modelData.minute)
                            Accessible.checked: card.modelData.on
                            Accessible.onPressAction: flipper.flip()
                            Rectangle {
                                anchors.centerIn: parent
                                width: 56
                                height: 32
                                radius: 16
                                color: card.modelData.on ? Theme.c.accent : "transparent"
                                border.width: 2
                                border.color: card.modelData.on ? Theme.c.accent : Theme.c.muted
                                Rectangle { x: card.modelData.on ? 28 : 5; anchors.verticalCenter: parent.verticalCenter; width: card.modelData.on ? 24 : 20; height: width; radius: width / 2; color: card.modelData.on ? Theme.onAccent : Theme.c.muted }
                            }
                            MouseArea { anchors.fill: parent; onClicked: flipper.flip() }
                        }
                    }
                }
            }
        }
        Text {
            visible: clock.alarms !== null && clock.alarms.loaded && clock.alarms.list.length === 0
            anchors.horizontalCenter: parent.horizontalCenter
            y: Math.round(parent.height * 0.4)
            text: "Add one, and it rings even when the phone is on Silent."
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
        ObButton { semanticId: "alarm-add"; x: Theme.space3; y: parent.height - 68; width: parent.width - 2 * Theme.space3; height: 56; kind: "primary"; text: "Add alarm"; onClicked: clock.edit(null) }
    }
    PhoneAlarmEdit {
        marks: picker
        id: editor
        visible: clock.tab === "alarm" && clock.editing
        anchors.fill: parent
        alarms: clock.alarms
        keysH: keys.height
        onClosed: words => { clock.editing = false; if (words !== "") clock.said(words); }
    }

    // ---- World times
    Item {
        id: world
        visible: clock.tab === "world" && !clock.adding
        width: parent.width
        height: clock.room
        // Seconds into the day there, days from here, and how far ahead
        function there(offset, minute) {
            const s = minute * 60 + offset, ahead = offset - clock.alarms.offset, away = Math.abs(ahead);
            const day = Math.floor(s / 86400) - Math.floor((minute * 60 + clock.alarms.offset) / 86400);
            const m = Math.floor(s / 60) % 1440, h = Math.floor(away / 3600), half = Math.round(away / 60) % 60;
            const length = [h ? clock.alarms.many(h, "hour") : "", half ? half + " minutes" : ""].filter(t => t !== "").join(" ");
            return { time: clock.alarms.two(Math.floor(m / 60)) + ":" + clock.alarms.two(m % 60), words: (day < 0 ? "Yesterday" : day > 0 ? "Tomorrow" : "Today") + ", " + (away === 0 ? "same time as here" : length + (ahead > 0 ? " ahead" : " behind")) };
        }
        Text { x: 20; y: 16; text: clock.alarms ? clock.alarms.city : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
        Text { x: 20; y: 36; text: clock.alarms ? world.there(clock.alarms.offset, clock.alarms.minute).time : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 56; font.weight: Font.Light }
        ObButton { visible: clock.alarms !== null && clock.alarms.cities.length > 0; semanticId: "world-edit"; width: 76; height: Theme.controlH; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: 48; kind: "ghost"; text: clock.sorting ? "Done" : "Edit"; onClicked: clock.sorting = !clock.sorting }
        Flickable {
            y: 116
            width: parent.width
            height: parent.height - y - 80
            contentHeight: places.height
            clip: true
            Column {
                id: places
                width: parent.width
                Repeater {
                    model: clock.alarms ? clock.alarms.cities : []
                    delegate: Item {
                        id: place
                        required property var modelData
                        required property int index
                        readonly property var at: modelData.offset === null ? { time: "", words: "This city is not known any more" } : world.there(modelData.offset, clock.alarms.minute)
                        width: places.width
                        height: 84
                        objectName: "city-" + modelData.zone
                        Accessible.role: Accessible.StaticText
                        Accessible.name: modelData.city + ", " + place.at.time + ", " + place.at.words
                        Rectangle { x: 20; width: parent.width - 40; height: 1; color: Theme.c.border }
                        Text { x: 20; y: 16; width: parent.width - 180; elide: Text.ElideRight; text: place.modelData.city; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                        Text { x: 20; y: 45; width: parent.width - 180; elide: Text.ElideRight; text: place.at.words; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                        Text { visible: !clock.sorting; anchors.right: parent.right; anchors.rightMargin: 20; anchors.verticalCenter: parent.verticalCenter; text: place.at.time; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 40; font.weight: Font.Light }
                        Row {
                            visible: clock.sorting
                            anchors.right: parent.right
                            anchors.rightMargin: Theme.space2
                            anchors.verticalCenter: parent.verticalCenter
                            Repeater {
                                model: [ { id: "up", name: "Move up", glyph: "send" }, { id: "delete", name: "Remove", glyph: "close" } ]
                                delegate: Item {
                                    id: tool
                                    required property var modelData
                                    readonly property bool can: modelData.id === "delete" || place.index > 0
                                    function go() {
                                        if (!tool.can) return;
                                        clock.alarms.ask(tool.modelData.id === "up" ? { cmd: "city-move", zone: place.modelData.zone, to: place.index - 1 } : { cmd: "city-delete", zone: place.modelData.zone }, clock.tell);
                                    }
                                    width: 60
                                    height: 60
                                    objectName: "city-" + modelData.id + "-" + place.modelData.zone
                                    Accessible.role: Accessible.Button
                                    Accessible.name: modelData.name + " " + place.modelData.city
                                    Accessible.onPressAction: tool.go()
                                    Glyph { anchors.centerIn: parent; name: tool.modelData.glyph; size: Theme.iconLg; ink: tool.can ? Theme.c.fg : Theme.alpha(Theme.c.muted, 0.4) }
                                    MouseArea { anchors.fill: parent; onClicked: tool.go() }
                                }
                            }
                        }
                    }
                }
            }
        }
        Text { visible: clock.alarms !== null && clock.alarms.loaded && clock.alarms.cities.length === 0; anchors.horizontalCenter: parent.horizontalCenter; y: Math.round(parent.height * 0.4); text: "Add a city to see its time beside yours."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
        ObButton { semanticId: "city-add"; x: Theme.space3; y: parent.height - 68; width: parent.width - 2 * Theme.space3; height: 56; kind: "primary"; text: "Add city"; onClicked: { find.text = ""; clock.sorting = false; clock.adding = true; if (search.all.length === 0) search.load(); } }
    }
    Item {
        id: search
        visible: clock.tab === "world" && clock.adding
        anchors.fill: parent
        property var all: []
        function load() { clock.alarms.ask({ cmd: "cities" }, r => { if (r.ok) search.all = r.cities; else clock.said(r.error); }); }
        readonly property var found: {
            if (!search.visible) return [];
            const words = find.text.toLowerCase().split(" ").filter(w => w !== "");
            const hits = words.length === 0 ? search.all : search.all.filter(c => words.every(w => c.find.indexOf(" " + w) >= 0));
            // A city called that comes before places in a country called that
            const first = words.length ? hits.filter(c => c.city.toLowerCase().indexOf(words[0]) === 0) : hits;
            return (first.length === hits.length ? hits : first.concat(hits.filter(c => first.indexOf(c) < 0))).map(c => ({ key: c.zone, zone: c.zone, title: c.city, sub: c.country, letter: c.city.charAt(0) }));
        }
        ObButton { semanticId: "city-back"; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Cancel"; onClicked: clock.adding = false }
        Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: "Add city"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
        PhoneRowList {
            id: hits
            y: 64
            width: parent.width
            height: parent.height - 64 - 64 - keys.height
            rows: search.found
            empty: search.all.length === 0 ? "" : "No city by that name. Try the country, or the nearest big city."
            onOpened: r => { clock.adding = false; clock.alarms.ask({ cmd: "city-add", zone: r.zone }, clock.tell); }
        }
        PhoneEntry { id: find; x: Theme.space3; y: parent.height - keys.height - 56; width: parent.width - 2 * Theme.space3; placeholder: "City or country"; icon: "search"; most: 40; active: search.visible; marks: picker; onTextChanged: hits.toTop() }
    }

    PhoneStopwatch { visible: clock.tab === "stopwatch"; width: parent.width; height: clock.room; alarms: clock.alarms }
    PhoneTimers { id: timers; visible: clock.tab === "timer"; width: parent.width; height: clock.height; bar: tabs.height; keysH: keys.height; alarms: clock.alarms; marks: picker }

    // ---- One keyboard for whichever box is typed in
    readonly property var box: !clock.visible ? null : clock.tab === "alarm" && clock.editing && editor.typing ? editor.box : clock.tab === "world" && clock.adding ? find : clock.tab === "timer" && timers.typing ? timers.box : null
    TouchKeyboard {
        id: keys
        visible: clock.box !== null
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: clock.box
        kind: clock.adding ? "search" : "text"
        enter: clock.adding ? "" : "done"
        onKeyPressed: t => clock.box.type(t)
        onBackspacePressed: clock.box.erase()
        onEnterPressed: { if (clock.adding) { if (search.found.length === 1) hits.opened(search.found[0]); } else { editor.typing = false; timers.typing = false; } }
    }

    // ---- Tabs
    Rectangle {
        id: tabs
        visible: !clock.editing && !clock.adding && !timers.typing
        anchors.bottom: parent.bottom
        width: parent.width
        height: 68
        color: Theme.c.bg
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Row {
            anchors.fill: parent
            Repeater {
                model: [ { id: "alarm", name: "Alarm", glyph: "bell" }, { id: "world", name: "World clock", glyph: "globe" }, { id: "stopwatch", name: "Stopwatch", glyph: "stopwatch" }, { id: "timer", name: "Timer", glyph: "timer" } ]
                delegate: Item {
                    id: tab
                    required property var modelData
                    readonly property bool on: clock.tab === modelData.id
                    function go() { clock.note = ""; clock.sorting = false; clock.tab = tab.modelData.id; }
                    width: Math.floor(clock.width / 4)
                    height: 68
                    objectName: "tab-" + modelData.id
                    Accessible.role: Accessible.PageTab
                    Accessible.name: modelData.name
                    Accessible.onPressAction: tab.go()
                    Rectangle { anchors.horizontalCenter: parent.horizontalCenter; y: 7; width: 64; height: 32; radius: 16; color: tab.on ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Glyph { anchors.horizontalCenter: parent.horizontalCenter; y: 11; name: tab.modelData.glyph; size: Theme.iconLg; ink: tab.on ? Theme.c.fg : Theme.c.muted }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 43; text: tab.modelData.name; color: tab.on ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: tab.on ? Font.DemiBold : Font.Normal }
                    MouseArea { anchors.fill: parent; onClicked: tab.go() }
                }
            }
        }
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
