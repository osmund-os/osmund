import QtQuick
import qs.controls
import qs.panels
import qs.theme

// Photos: every picture and video on the phone by month, newest first. The service of Files does the work, in a copy of
// its own: it makes small pictures, puts things in the Trash and sends them on. This page only ever has the few
// pictures that are on the screen.
Rectangle {
    id: photos
    objectName: "phone-photos"
    Accessible.role: Accessible.Pane
    Accessible.name: "Photos"
    color: Theme.c.bg
    signal openLink(string url)
    signal appOpened()
    // From the camera, or a file someone wants to see: its path. It opens in the page, with the others beside it
    property string wanted: ""
    property int wantedAt: -1
    function asked(what) { if (what === "") return; photos.close(); photos.editing = false; photos.wanted = what; link.ask({ cmd: "photos", path: what }); }

    property int count: 0
    property real stamp: -1            // which list these numbers belong to
    property var months: []            // { name, n, from, y }
    property var rows: ({})            // by number, only those near the screen: { n, k, w, p }
    property var small: ({})
    property int smallCount: 0
    property bool loaded: false
    property int viewing: -1           // the number of the one that is looked at
    property var seen: null
    property bool editing: false
    property bool picking: false
    property var picked: ({})          // path -> true
    property int pickedCount: 0
    property var sheet: null
    property var devices: null
    property string wrong: ""
    property var way: null             // the link, once all is there

    function goBack() {
        if (photos.sheet) { photos.sheet = null; return true; }
        if (photos.editing) { photos.editing = false; return true; }
        if (photos.viewing >= 0) { if (!viewer.goBack()) photos.close(); return true; }
        if (photos.picking) { photos.endPicking(); return true; }
        return false;
    }
    onVisibleChanged: photos.shown()
    Component.onCompleted: photos.shown()
    function shown() {
        photos.way = link;
        if (photos.visible) { link.ask({ cmd: "photos" }); return; }
        photos.editing = false;
        photos.close();
        if (photos.loaded) link.ask({ cmd: "leave" });
    }
    PhoneFilesLink { id: link; page: "photos"; onSaid: e => photos.heard(e); onEnded: { photos.stamp = -1; photos.awaited = 0; } }
    function heard(e) {
        if (e.e === "photos") photos.listed(e);
        else if (e.e === "shots") { photos.awaited = 0; if (e.v === photos.stamp) photos.keep(e.from, e.rows); asks.running = true; }
        else if (e.e === "small") {
            const all = photos.smallCount > 400 ? {} : Object.assign({}, photos.small);
            photos.smallCount = photos.smallCount > 400 ? 1 : photos.smallCount + 1;
            all[e.path] = e.file;
            photos.small = all;
            if (photos.smallCount === 1) looks.restart();
        }
        else if (e.e === "done") { toast.say(e.text, e.undo); link.ask({ cmd: "photos" }); }
        else if (e.e === "note") toast.say(e.text);
        else if (e.e === "edited") {
            photos.editing = false;
            toast.say(e.ok ? "Saved as a copy" : e.text);
            if (e.ok) { photos.close(); link.ask({ cmd: "photos" }); }
        }
        else if (e.e === "devices") photos.devices = e;
        else if (e.e === "link") photos.openLink(e.url);
        else if (e.e === "opened") photos.appOpened();
        else if (e.e === "broken") photos.wrong = e.text;
        else if (e.e === "cannot" && photos.viewing < 0) toast.say(e.text);
        if (photos.viewing >= 0) viewer.heard(e);
    }
    function listed(e) {
        const same = e.v === photos.stamp, want = photos.wanted;
        photos.loaded = true;
        photos.wrong = "";
        if (!same) {
            photos.rows = ({});
            photos.stamp = e.v;
            photos.count = e.n;
            let y = 0, from = 0;
            const out = [];
            for (const m of e.months) { out.push({ name: m.name, n: m.n, from: from, y: y }); y += photos.headH + Math.ceil(m.n / photos.columns) * photos.cell + 10; from += m.n; }
            photos.months = out;
            photos.tall = y;
        }
        if (want !== "" && e.at >= 0) { photos.wanted = ""; photos.wantedAt = e.at; glide.go(photos.placeOf(e.at).y - photos.headH); photos.showWanted(); }
        else if (want !== "" && e.asked === want) { photos.wanted = ""; toast.say("That picture is not in Photos"); }
        asks.restart();
    }
    function showWanted() {
        const i = photos.wantedAt;
        if (i < 0) return;
        if (!photos.rows[i]) { link.ask({ cmd: "shots", v: photos.stamp, from: Math.max(0, i - 30), count: 61 }); return; }
        photos.wantedAt = -1;
        if (photos.rows[i].k === "picture") photos.look(i);
    }

    // ---- Where each one is. Worked out from the months: no list of five thousand places
    readonly property int columns: photos.width > 700 ? 7 : 4
    readonly property int cell: Math.floor((photos.width - 2) / photos.columns)
    readonly property int headH: 44
    property int tall: 0
    readonly property int roomH: photos.height - 64
    // The first one that can be seen, and after the last one
    function at(y) {
        const all = photos.months;
        let a = 0, b = all.length;
        while (a < b) { const m = Math.floor((a + b) / 2); if (all[m].y <= y) a = m + 1; else b = m; }
        if (a === 0) return 0;
        const m = all[a - 1];
        return m.from + Math.min(m.n, Math.max(0, Math.floor((y - m.y - photos.headH) / photos.cell)) * photos.columns);
    }
    function monthOf(i) { const all = photos.months; let a = 0, b = all.length; while (a < b) { const m = Math.floor((a + b) / 2); if (all[m].from <= i) a = m + 1; else b = m; } return all[a - 1]; }
    function placeOf(i) { const m = photos.monthOf(i), k = i - m.from; return { x: (k % photos.columns) * photos.cell, y: m.y + photos.headH + Math.floor(k / photos.columns) * photos.cell }; }
    readonly property int first: photos.at(glide.at)
    readonly property int last: Math.min(photos.count, photos.first + photos.slots)
    readonly property int slots: photos.roomH > 0 ? (Math.ceil(photos.roomH / photos.cell) + 1) * photos.columns : 0
    onFirstChanged: asks.running = true
    function keep(from, more) {
        const all = {}, had = photos.rows;
        Object.keys(had).forEach(k => { const i = Number(k); if (i >= photos.first - 200 && i <= photos.last + 200 || photos.viewing >= 0 && Math.abs(i - photos.viewing) < 60 || i === photos.wantedAt) all[k] = had[k]; });
        for (let i = 0; i < more.length; i++) all[from + i] = more[i];
        photos.rows = all;
        looks.restart();
        photos.showWanted();
        if (photos.going !== 0) { const g = photos.going; photos.going = 0; photos.another(g); }
    }
    property real awaited: 0           // when rows were asked for
    Timer {
        id: asks
        interval: 50
        onTriggered: {
            // One at a time: a long throw passes hundreds, and only where it is now matters. An answer that never comes isn't waited for
            if (photos.awaited > 0 && Date.now() - photos.awaited < 3000) { asks.restart(); return; }
            let a = Math.max(0, photos.first - photos.columns * 6), b = Math.min(photos.count, photos.last + photos.columns * 12);
            while (a < b && photos.rows[a]) a += 1;
            while (b > a && photos.rows[b - 1]) b -= 1;
            if (a < b) { photos.awaited = Date.now(); link.ask({ cmd: "shots", v: photos.stamp, from: a, count: Math.max(80, b - a) }); }
        }
    }
    // Small pictures are for what rests on the screen
    Timer {
        id: looks
        interval: 90
        onTriggered: {
            if (!glide.still || photos.viewing >= 0) return;
            const want = [];
            for (let i = photos.first; i < photos.last; i++) { const r = photos.rows[i]; if (r && photos.small[r.p] === undefined && r.k !== "photo" && r.k !== "video") want.push(r.p); }
            if (want.length > 0) link.ask({ cmd: "small", paths: want, side: Math.round(photos.cell * Math.min(2, viewer.dots)) });
        }
    }

    // ---- Opening and picking
    function tap(i) {
        const r = photos.rows[i];
        if (!r) return;
        if (photos.picking) { photos.toggle(r.p); return; }
        if (r.k !== "picture") { link.ask({ cmd: "open", path: r.p }); return; }
        photos.look(i);
    }
    function look(i) { const r = photos.rows[i]; photos.viewing = i; photos.seen = { as: "picture", path: r.p, name: r.w }; }
    function close() { if (photos.viewing < 0) return; photos.viewing = -1; photos.seen = null; link.ask({ cmd: "shut" }); looks.restart(); }
    property int going: 0
    function another(step) {
        for (let i = photos.viewing + step; i >= 0 && i < photos.count; i += step) {
            const r = photos.rows[i];
            if (!r) { photos.going = step; link.ask({ cmd: "shots", v: photos.stamp, from: Math.max(0, i - (step < 0 ? 60 : 0)), count: 61 }); return; }
            if (r.k !== "picture") continue;
            photos.look(i);
            // The page is at it when it closes
            const y = photos.placeOf(i).y;
            if (y < glide.at || y + photos.cell > glide.at + photos.roomH) glide.go(y - photos.roomH / 2);
            return;
        }
    }
    function toggle(p) {
        const all = Object.assign({}, photos.picked);
        if (all[p]) delete all[p]; else all[p] = true;
        photos.picked = all;
        photos.pickedCount = Object.keys(all).length;
        if (photos.pickedCount === 0) photos.endPicking();
    }
    function endPicking() { photos.picking = false; photos.picked = ({}); photos.pickedCount = 0; }
    readonly property var paths: photos.viewing >= 0 && photos.seen ? [photos.seen.path] : Object.keys(photos.picked)
    function drop() {
        const all = photos.paths;
        photos.close();
        photos.endPicking();
        link.ask({ cmd: "delete", paths: all });
    }
    function share() { photos.devices = null; photos.sheet = { title: "Share", paths: photos.paths }; link.ask({ cmd: "devices" }); }
    readonly property var shareItems: {
        const d = photos.devices, clip = [{ id: "clip", name: "Copy for another app", icon: "copy" }];
        if (!d) return [{ id: "none", name: "Looking for your devices", icon: "restart" }].concat(clip);
        const to = d.devices.slice(0, 6).map((x, i) => ({ id: "to-" + i, name: "Send to " + x.name, icon: "send" }));
        return (to.length ? to : [{ id: "none", name: d.on ? "None of your devices is online" : "Tailscale is off", icon: "info" }]).concat(clip);
    }
    function chosen(id) {
        if (id === "none") return;
        const s = photos.sheet;
        photos.sheet = null;
        if (id === "clip") link.ask({ cmd: "clip", paths: s.paths });
        else { const d = photos.devices.devices[Number(id.slice(3))]; link.ask({ cmd: "send", device: d.to, name: d.name, paths: s.paths }); }
        photos.endPicking();
    }

    // ================ What it looks like
    Text { visible: !photos.picking; x: 20; y: 14; text: "Photos"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.phoneIos ? Theme.textDisplay : Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
    Text { visible: !photos.picking && photos.count > 0; anchors.right: parent.right; anchors.rightMargin: 20; y: 26; text: photos.count === 1 ? "1 picture or video" : photos.count.toLocaleString(Qt.locale("en_GB"), "f", 0) + " pictures and videos"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    Row {
        visible: photos.picking
        PhoneTool { key: "photos-stop"; name: "Stop selecting"; icon: "close"; onPressed: photos.endPicking() }
        Text { height: 64; verticalAlignment: Text.AlignVCenter; text: photos.pickedCount + " selected"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
    }
    Row {
        visible: photos.picking
        anchors.right: parent.right
        anchors.rightMargin: 4
        PhoneTool { key: "photos-share"; name: "Share"; icon: "share"; onPressed: photos.share() }
        PhoneTool { key: "photos-delete"; name: "Delete"; icon: "trash"; onPressed: photos.drop() }
    }
    Item {
        id: room
        y: 64
        width: parent.width
        height: photos.roomH
        clip: true
        Item {
            y: -glide.at
            width: parent.width
            height: 1
            Repeater {
                // A month's name is there while the month is in sight
                model: photos.months.filter(m => m.y < photos.near + photos.roomH * 2 && m.y + photos.headH + Math.ceil(m.n / photos.columns) * photos.cell > photos.near - photos.roomH)
                delegate: Text { required property var modelData; x: 14; y: modelData.y + 12; text: modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            }
            Repeater {
                model: photos.slots
                delegate: Item {
                    id: slot
                    required property int index
                    readonly property int i: photos.first + (((slot.index - photos.first) % photos.slots) + photos.slots) % photos.slots
                    readonly property bool there: slot.i < photos.count
                    readonly property var row: slot.there ? photos.rows[slot.i] || null : null
                    readonly property var place: slot.there && photos.months.length > 0 ? photos.placeOf(slot.i) : ({ x: 0, y: 0 })
                    readonly property string picture: slot.row !== null ? photos.small[slot.row.p] || "" : ""
                    readonly property bool film: slot.row !== null && (slot.row.k === "video" || slot.row.k === "film")
                    readonly property bool on: slot.row !== null && photos.picking && photos.picked[slot.row.p] === true
                    visible: slot.there
                    x: 2 + slot.place.x
                    y: slot.place.y
                    width: photos.cell
                    height: photos.cell
                    objectName: "photo-" + slot.i
                    Accessible.role: photos.picking ? Accessible.CheckBox : Accessible.Button
                    Accessible.name: slot.row !== null ? (slot.film ? "Video, " : "Picture, ") + slot.row.w : "Loading"
                    Accessible.checked: slot.on
                    Accessible.onPressAction: photos.tap(slot.i)
                    Rectangle { width: parent.width - 2; height: parent.height - 2; color: Theme.c.surface }
                    Glyph { visible: slot.row !== null && slot.picture === ""; anchors.centerIn: parent; name: slot.film ? "film" : "image"; size: 36; stroke: 1.25; ink: Theme.c.muted }
                    Image { visible: slot.picture !== ""; width: parent.width - 2; height: parent.height - 2; source: slot.picture === "" ? "" : "file://" + slot.picture; fillMode: Image.PreserveAspectCrop }
                    Rectangle { visible: slot.film && slot.picture !== ""; x: 6; y: parent.height - 34; width: 26; height: 26; radius: 13; color: "#8c000000"; Glyph { anchors.centerIn: parent; name: "play"; size: 16; ink: "white" } }       // lint-ok: over a picture
                    Rectangle { visible: slot.on; width: parent.width - 2; height: parent.height - 2; color: Theme.alpha(Theme.c.accent, 0.35); border.width: 3; border.color: Theme.c.accent }
                    Rectangle { visible: photos.picking; x: parent.width - 34; y: 6; width: 26; height: 26; radius: 13; color: slot.on ? Theme.c.accent : "#60000000"; border.width: slot.on ? 0 : 2; border.color: "white"; Glyph { visible: slot.on; anchors.centerIn: parent; name: "check"; size: 18; stroke: 2.5; ink: Theme.onAccent } }       // lint-ok: over a picture
                }
            }
        }
        PhoneGlide {
            id: glide
            objectName: "photos-glide"
            anchors.fill: parent
            most: Math.max(0, photos.tall + (photos.picking ? 20 : 80) - height)
            pulls: true
            onPulled: link.ask({ cmd: "photos" })
            onStillChanged: if (glide.still) { looks.restart(); linger.restart(); }
            function under(x, y) { const at = y + glide.at, i = photos.at(at), m = i < photos.count ? photos.placeOf(i) : null, k = i + Math.floor(x / photos.cell); return m && at >= m.y && at < m.y + photos.cell && k < photos.count && photos.placeOf(k).y === m.y ? k : -1; }
            onTapped: (x, y) => { const i = glide.under(x, y); if (i >= 0) photos.tap(i); }
            onHeld: (x, y) => { const i = glide.under(x, y), r = i >= 0 ? photos.rows[i] : null; if (!r) return; photos.picking = true; if (!photos.picked[r.p]) photos.toggle(r.p); }
        }
        // A long way in one go, with the month beside the finger
        readonly property real run: room.height - 64
        Rectangle { visible: photos.tall > room.height * 4 && (grip.pressed || !glide.still || linger.running); x: parent.width - (grip.pressed ? 12 : 8); y: 4 + room.run * Math.min(1, glide.at / Math.max(1, glide.most)); width: grip.pressed ? 8 : 5; height: 48; radius: width / 2; color: grip.pressed ? Theme.c.accent : Theme.c.muted }
        Rectangle { visible: grip.pressed && photos.months.length > 0; x: parent.width - width - 44; y: Math.max(4, Math.min(room.height - 52, 4 + room.run * Math.min(1, glide.at / Math.max(1, glide.most)))); width: monthName.implicitWidth + 32; height: 48; radius: 24; color: Theme.c.surface; border.width: 1; border.color: Theme.c.border
            Text { id: monthName; anchors.centerIn: parent; text: grip.pressed && photos.first < photos.count ? photos.monthOf(photos.first).name : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold } }
        Timer { id: linger; interval: 1200 }
        MouseArea {
            id: grip
            objectName: "photos-grip"
            visible: photos.tall > room.height * 4 && (grip.pressed || !glide.still || linger.running)
            anchors.right: parent.right
            width: 36
            height: parent.height
            function to(y) { glide.go(Math.round((y - 28) / room.run * glide.most)); }
            onPressed: m => grip.to(m.y)
            onPositionChanged: m => { if (grip.pressed) grip.to(m.y); }
            onReleased: { linger.restart(); looks.restart(); }
        }
    }
    // For the months: it moves in steps, so that a scroll seldom changes which are there
    readonly property int near: Math.floor(glide.at / 400) * 400
    Text {
        visible: photos.wrong !== "" || photos.loaded && photos.count === 0
        x: 40
        y: Math.round(parent.height * 0.34)
        width: parent.width - 80
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        text: photos.wrong !== "" ? photos.wrong : "Pictures you take, and those in Pictures, Videos and Downloads, show here."
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }

    PhoneFileView {
        id: viewer
        visible: photos.viewing >= 0
        // Not by anchors: our engine gives a hidden item no size, and the picture is asked for before it shows
        width: photos.width
        height: photos.height
        link: photos.way
        file: photos.seen
        tools: [ { id: "crop", name: "Turn and crop" }, { id: "share", name: "Share" }, { id: "trash", name: "Delete" } ]
        onCloseRequested: photos.close()
        onShareRequested: photos.share()
        onDeleteRequested: photos.drop()
        onOtherRequested: step => photos.another(step)
        onToolPressed: id => { cutter.begin(); photos.editing = true; }
    }
    PhonePhotoEdit {
        id: cutter
        visible: photos.editing
        anchors.fill: parent
        source: viewer.source
        wide: viewer.wide
        high: viewer.high
        onClosed: photos.editing = false
        onSaved: (quarters, part) => link.ask({ cmd: "edit", path: photos.seen.path, turn: quarters, part: part })
    }
    PhoneToast { id: toast; onUndone: link.ask({ cmd: "undo" }) }
    Rectangle { visible: photos.sheet !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6) }
    PhoneSheet { visible: photos.sheet !== null; anchors.fill: parent; title: "Share"; items: photos.sheet ? photos.shareItems : []; onChosen: id => photos.chosen(id); onCloseRequested: photos.sheet = null }
}
