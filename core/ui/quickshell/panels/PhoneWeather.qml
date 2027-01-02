import QtQuick
import qs.controls
import qs.home
import qs.panels
import qs.theme
import "Days.js" as Days

// Weather: now, the next hours and the days ahead, for places that were typed in. osmund-everyday has the forecast and
// asks its source only when the last answer has run out. This page asks only while it shows on a screen that is on.
Item {
    id: sky
    objectName: "phone-weather"
    Accessible.role: Accessible.Pane
    Accessible.name: "Weather"
    function asked(what) {}

    property var places: []
    property string id_: ""            // the one that shows
    property var shown: null           // { place, weather, source, old, error, got }
    property var source: null
    property bool loaded: false
    property bool choosing: false      // the list of places
    property bool typing: false
    property bool sorting: false
    property var found: []
    readonly property var w: sky.shown ? sky.shown.weather : null

    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (sky.typing) { sky.typing = false; if (find.text === "") return true; }
        if (find.text !== "") { find.text = ""; return true; }
        if (sky.sorting) { sky.sorting = false; return true; }
        if (sky.choosing && sky.places.length > 0) { sky.choosing = false; return true; }
        return false;
    }
    // Seen by someone: the page is open, the screen on and the phone unlocked
    readonly property bool seen: sky.visible && Everyday.awake
    onSeenChanged: sky.look()
    Component.onCompleted: sky.look()
    Timer { interval: 600000; repeat: true; running: sky.seen; onTriggered: sky.look() }

    PhoneAsk { id: line; helper: Everyday.helper }
    function look() {
        if (!sky.seen) { picker.end(); return; }
        if (sky.loaded) { sky.fetch(); return; }
        line.ask({ app: "weather", cmd: "places" }, r => {
            if (!r.ok) { toast.say(r.error); return; }
            sky.loaded = true;
            sky.source = r.source;
            sky.have(r.places);
            if (r.places.length === 0) sky.choosing = true;
        });
    }
    function have(list) {
        sky.places = list;
        if (!list.some(p => p.id === sky.id_)) { sky.id_ = list.length > 0 ? list[0].id : ""; sky.shown = null; }
        sky.fetch();
    }
    function fetch() { if (sky.id_ !== "" && sky.seen) line.ask({ app: "weather", cmd: "forecast", id: sky.id_ }, (r, asked) => { if (asked.id !== sky.id_) return; if (r.ok) { sky.shown = r; sky.source = r.source; } else toast.say(r.error); }); }
    function choose(id) { sky.typing = false; sky.sorting = false; find.text = ""; sky.choosing = false; if (id === sky.id_ && sky.shown) return; sky.id_ = id; sky.shown = null; sky.slid = 0; page.contentY = 0; sky.fetch(); }
    function add(r) { line.ask({ app: "weather", cmd: "add", id: r.id, name: r.name }, (a, asked) => { if (!a.ok) { toast.say(a.error); return; } sky.places = a.places; sky.choose(asked.id); }); }
    function other(step) { const n = sky.places.findIndex(p => p.id === sky.id_) + step; if (n >= 0 && n < sky.places.length) sky.choose(sky.places[n].id); }
    // Only ever what is there now: letters typed while it looks are looked up together
    property bool finding: false
    Timer { id: letters; interval: 140; onTriggered: sky.search() }
    function search() {
        if (sky.finding || find.text === "") return;
        sky.finding = true;
        line.ask({ app: "weather", cmd: "find", text: find.text }, (r, asked) => { sky.finding = false; if (asked.text !== find.text) { sky.search(); return; } if (r.ok) sky.found = r.found; });
    }

    // ---- The weather
    Item {
        visible: !sky.choosing
        anchors.fill: parent
        Item {
            id: title
            width: parent.width - 64
            height: 64
            objectName: "weather-places"
            Accessible.role: Accessible.Button
            Accessible.name: "Places, " + name.text
            Accessible.onPressAction: sky.choosing = true
            Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: "pin"; size: Theme.iconLg; ink: Theme.phoneIos ? Theme.c.accent : Theme.c.fg }
            Text { id: name; x: 52; anchors.verticalCenter: parent.verticalCenter; width: Math.min(implicitWidth, parent.width - 84); elide: Text.ElideRight; text: { const p = sky.places.find(p => p.id === sky.id_); return p ? p.name : ""; } textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
            Glyph { x: name.x + name.width + 6; anchors.verticalCenter: parent.verticalCenter; name: "down"; size: 18; ink: Theme.c.muted }
            MouseArea { anchors.fill: parent; onClicked: sky.choosing = true }
        }
        PhoneTool { anchors.right: parent.right; anchors.rightMargin: 4; key: "weather-again"; name: "Look again"; icon: "restart"; onPressed: sky.fetch() }
        Flickable {
            id: page
            y: 64
            width: parent.width
            height: parent.height - y
            contentHeight: body.height + 24
            clip: true
            Column {
                id: body
                x: Theme.space4
                width: parent.width - 2 * Theme.space4
                spacing: Theme.space3
                Rectangle {
                    visible: sky.source !== null && sky.source.id === "pretend"
                    width: parent.width
                    height: 44
                    radius: Theme.radius
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.yellowText
                    Text { anchors.centerIn: parent; text: "This weather is made up"; color: Theme.yellowText; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                }
                Text { visible: sky.shown !== null && (sky.shown.error !== "" || sky.shown.old); width: parent.width; wrapMode: Text.WordWrap; text: !sky.shown ? "" : (sky.shown.error !== "" ? sky.shown.error + (sky.w ? ". " : "") : "") + (sky.w ? "This is from " + Qt.formatDateTime(new Date(sky.shown.got * 1000), "d MMM, HH:mm") + "." : ""); color: Theme.yellowText; font.family: Theme.font; font.pixelSize: Theme.textMd }
                Item {
                    visible: sky.w !== null
                    width: parent.width
                    height: 148
                    Glyph { x: 8; y: 16; name: sky.w ? sky.w.icon : ""; size: 104; stroke: 1.1; ink: Theme.c.fg }
                    Text { x: 136; y: 0; text: sky.w ? sky.minus(sky.w.temp) + "°" : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 76; font.weight: Font.Light }
                    Text { x: 138; y: 90; width: parent.width - x; elide: Text.ElideRight; text: sky.w ? sky.w.text + (sky.w.away ? ", " + sky.w.time + " there" : "") : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Medium }
                    Text { x: 138; y: 117; width: parent.width - x; elide: Text.ElideRight; text: sky.w ? "Wind " + sky.w.wind + " mph from the " + sky.w.from : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                }
                // Hour by hour. It slides under a finger
                Rectangle {
                    id: strip
                    visible: sky.w !== null && sky.w.hours.length > 0
                    width: parent.width
                    height: 148
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: Theme.phoneOsmund ? 1 : 0
                    border.color: Theme.c.border
                    clip: true
                    readonly property int hourW: 62
                    readonly property int most: sky.w ? Math.max(0, sky.w.hours.length * strip.hourW + 16 - strip.width) : 0
                    Item {
                        x: 8 - sky.slid
                        height: parent.height
                        Repeater {
                            model: sky.w ? sky.w.hours : []
                            delegate: Item {
                                id: hour
                                required property var modelData
                                required property int index
                                x: hour.index * strip.hourW
                                width: strip.hourW
                                height: 148
                                objectName: "hour-" + hour.index
                                Accessible.role: Accessible.StaticText
                                Accessible.name: (hour.modelData.day === 1 ? "Tomorrow " : "") + hour.modelData.time + ", " + sky.minus(hour.modelData.temp) + " degrees, " + hour.modelData.text + (hour.modelData.rain > 0 ? ", " + hour.modelData.rain + " millimetres of rain" : "")
                                Text { anchors.horizontalCenter: parent.horizontalCenter; y: 12; text: hour.index === 0 ? "Now" : hour.modelData.time; color: hour.modelData.time === "00:00" ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: hour.index === 0 || hour.modelData.time === "00:00" ? Font.Bold : Font.Normal }
                                Glyph { anchors.horizontalCenter: parent.horizontalCenter; y: 38; name: hour.modelData.icon; size: 32; stroke: 1.5 }
                                Text { anchors.horizontalCenter: parent.horizontalCenter; y: 80; text: sky.minus(hour.modelData.temp) + "°"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                                Text { visible: hour.modelData.rain > 0; anchors.horizontalCenter: parent.horizontalCenter; y: 114; text: hour.modelData.rain + " mm"; color: Theme.phoneOsmund ? Theme.c.muted : Theme.c.cyan; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                            }
                        }
                    }
                    MouseArea {
                        id: slide
                        objectName: "hours-finger"
                        anchors.fill: parent
                        property real fromX: 0
                        property real fromY: 0
                        property real was: 0
                        property real wasY: 0
                        property string way: ""
                        onPressed: m => { slide.fromX = m.x; slide.fromY = m.y; slide.was = sky.slid; slide.wasY = page.contentY; slide.way = ""; sky.sliding = false; }
                        onPositionChanged: m => {
                            if (!slide.pressed) return;
                            const dx = slide.fromX - m.x, dy = slide.fromY - m.y;
                            if (slide.way === "" && Math.abs(dx) + Math.abs(dy) > 10) slide.way = Math.abs(dx) > Math.abs(dy) ? "across" : "down";
                            if (slide.way === "across") sky.slid = Math.max(0, Math.min(strip.most, slide.was + dx));
                            else if (slide.way === "down") page.contentY = Math.max(0, Math.min(Math.max(0, page.contentHeight - page.height), slide.wasY + dy));
                        }
                        // On to a whole hour
                        onReleased: if (slide.way === "across") { sky.sliding = true; sky.slid = Math.min(strip.most, Math.round((sky.slid + (sky.slid > slide.was ? 20 : -20)) / strip.hourW) * strip.hourW); if (sky.slid < 0) sky.slid = 0; }
                    }
                }
                Repeater {
                    model: sky.w ? sky.w.days : []
                    delegate: Item {
                        id: day
                        required property var modelData
                        required property int index
                        readonly property string called: day.index === 0 && day.modelData.day === sky.w.today ? "Today" : Days.NAMES[Days.weekday(day.modelData.day)]
                        width: body.width
                        height: 56
                        objectName: "day-" + day.index
                        Accessible.role: Accessible.StaticText
                        Accessible.name: day.called + ", " + day.modelData.text + ", " + sky.minus(day.modelData.low) + " to " + sky.minus(day.modelData.high) + " degrees" + (day.modelData.rain > 0 ? ", " + day.modelData.rain + " millimetres of rain" : "")
                        Rectangle { visible: day.index > 0; width: parent.width; height: 1; color: Theme.c.border }
                        Text { x: 4; anchors.verticalCenter: parent.verticalCenter; text: day.called; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Glyph { x: 122; anchors.verticalCenter: parent.verticalCenter; name: day.modelData.icon; size: 30; stroke: 1.5 }
                        Text { x: 162; anchors.verticalCenter: parent.verticalCenter; visible: day.modelData.rain > 0; text: day.modelData.rain + " mm"; color: Theme.phoneOsmund ? Theme.c.muted : Theme.c.cyan; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                        Text { x: 218; width: 36; horizontalAlignment: Text.AlignRight; anchors.verticalCenter: parent.verticalCenter; text: sky.minus(day.modelData.low) + "°"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                        // Where this day is between the coldest and the warmest of them all
                        Rectangle {
                            id: range
                            x: 264
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - 264 - 46
                            height: 6
                            radius: 3
                            color: Theme.c.border
                            Rectangle { x: Math.round(range.width * (day.modelData.low - sky.coldest) / Math.max(1, sky.warmest - sky.coldest)); width: Math.max(6, Math.round(range.width * (day.modelData.high - day.modelData.low) / Math.max(1, sky.warmest - sky.coldest))); height: 6; radius: 3; color: Theme.phoneOsmund ? Theme.c.cyan : Theme.c.accent }
                        }
                        Text { anchors.right: parent.right; anchors.rightMargin: 2; anchors.verticalCenter: parent.verticalCenter; text: sky.minus(day.modelData.high) + "°"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    }
                }
                Text { visible: sky.source !== null; width: parent.width; topPadding: Theme.space2; wrapMode: Text.WordWrap; text: sky.source ? sky.source.text + "\n\n" + sky.source.places : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
        }
    }
    function minus(n) { return n < 0 ? "−" + -n : String(Math.abs(n)); }
    property real slid: 0
    property bool sliding: false
    Behavior on slid { enabled: sky.sliding; NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
    readonly property real coldest: sky.w ? sky.w.days.reduce((n, d) => Math.min(n, d.low), 99) : 0
    readonly property real warmest: sky.w ? sky.w.days.reduce((n, d) => Math.max(n, d.high), -99) : 1

    // ---- The places
    Item {
        visible: sky.choosing
        anchors.fill: parent
        PhoneTool { visible: sky.places.length > 0; key: "places-back"; name: "Back"; icon: "back"; onPressed: if (!sky.goBack()) sky.choosing = false }
        Text { x: sky.places.length > 0 ? 56 : 20; y: 18; text: sky.places.length > 0 ? "Places" : "Weather"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
        ObButton { visible: sky.places.length > 0 && find.text === ""; semanticId: "places-edit"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: 8; height: Theme.controlH; kind: "ghost"; text: sky.sorting ? "Done" : "Edit"; onClicked: sky.sorting = !sky.sorting }
        PhoneRowList {
            id: list
            y: 64
            width: parent.width
            height: parent.height - 64 - 64 - (keys.visible ? keys.height : 0)
            rows: find.text !== "" ? sky.found.map((p, n) => ({ key: "found-" + n, id: p.id, name: p.name, title: p.name, sub: p.of, glyph: "pin" }))
                : sky.places.map((p, n) => ({ key: "place-" + n, id: p.id, name: p.name, title: p.name, sub: p.of, glyph: sky.sorting && n > 0 ? "send" : "pin", action: sky.sorting ? "trash" : "", actionName: "Remove", mine: true }))
            empty: find.text !== "" ? "No place by that name. Try the nearest town." : "Type a town, village or city. It is looked up on the phone."
            onOpened: r => { if (!r.mine) sky.add(r); else if (sky.sorting) line.ask({ app: "weather", cmd: "first", id: r.id }, a => { if (a.ok) sky.places = a.places; }); else sky.choose(r.id); }
            onActed: r => line.ask({ app: "weather", cmd: "remove", id: r.id }, a => { if (a.ok) { sky.have(a.places); if (a.places.length === 0) sky.sorting = false; } else toast.say(a.error); })
        }
        Text { visible: sky.sorting && !keys.visible; anchors.horizontalCenter: parent.horizontalCenter; y: find.y - 30; text: "Tap a place to put it first"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        PhoneEntry { id: find; x: Theme.space3; y: parent.height - 58 - (keys.visible ? keys.height : 0); width: parent.width - 2 * Theme.space3; placeholder: "Town or village"; icon: "search"; most: 60; active: sky.typing; marks: picker; onTapped: sky.typing = true; onTextChanged: { list.toTop(); if (find.text === "") sky.found = []; else letters.restart(); } }
    }
    TouchKeyboard {
        id: keys
        visible: sky.choosing && sky.typing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: find
        kind: "search"
        enter: "search"
        onKeyPressed: t => find.type(t)
        onBackspacePressed: find.erase()
        onEnterPressed: { if (sky.found.length === 1) sky.add(sky.found[0]); else sky.typing = false; }
    }
    PhoneToast { id: toast; lift: keys.visible ? keys.height : 0 }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
