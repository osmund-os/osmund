import Quickshell
import QtQuick
import qs.controls
import qs.panels
import qs.theme
import "AndroidWords.js" as Words

// Files: the usual places, folders as a list or a grid, search, the Trash, and looking at one file. A
// swipe scrolls, a tap opens, and only a long hold selects. The work is done by /usr/lib/osmund/files.
//
// Other panels can use it to choose: set `choosing` to { title, kinds, many } and listen for `chosen`.
// `kinds` are the service's words for files ("picture", "sound" and so on); none means any file. `folders` lets
// folders be chosen too. `here` asks for the folder that is open, and is what its button says.
Rectangle {
    id: files
    objectName: "phone-files"
    Accessible.role: Accessible.Pane
    Accessible.name: files.choosing ? files.choosing.title : files.defaultTitle
    color: Theme.c.bg

    // ---- Layout mode (osmund | finder | explorer | files | commander)
    readonly property string layoutMode: Theme.fleaLayout || "osmund"
    readonly property bool isFinder: files.layoutMode === "finder"
    readonly property bool isExplorer: files.layoutMode === "explorer"
    readonly property bool isFiles: files.layoutMode === "files"
    readonly property bool isCommander: files.layoutMode === "commander"
    readonly property string defaultTitle: files.isFinder ? "Finder"
        : files.isExplorer ? "Explorer"
        : files.isCommander ? "Commander"
        : "Files"
    readonly property string displayTitle: files.picking
        ? (files.pickedCount === 0 ? "Select items" : files.pickedCount + " selected")
        : (files.where.kind === "start" && !files.choosing ? files.defaultTitle : files.title)
    readonly property string searchPlaceholder: files.isFinder ? "Search Finder"
        : files.isExplorer ? "Search Explorer"
        : files.isCommander ? "Filter or search files"
        : "Search files"
    property string service: "files"   // a chooser needs one of its own, such as "chooser"
    property var choosing: null
    signal chosen(var paths)
    property var chosenRows: ({})      // what is known about them, by path
    signal closeRequested()
    signal openLink(string url)
    signal datesOpened(string path)    // a calendar file
    signal appOpened()                 // another app has the file now
    signal installRequested(string path)   // an Android app was tapped

    // For the bindings below. Set once all is there, or they would never see it
    property var way_in: null

    // ---- Where we are
    property var info: null
    property var where: ({ kind: "start", path: "" })       // start | folder | recent | trash | search | settings
    property var stack: []             // the way back: { kind, path, at }
    property int page: 0               // one more for each place we go: answers for another are late
    property string title: "Files"
    property var crumbs: []
    property string wrong: ""
    property bool loading: false
    property bool write: false
    readonly property bool listing: ["folder", "recent", "trash", "search"].indexOf(files.where.kind) >= 0

    property var rows: ({})            // by number, only those near the screen
    property int count: 0
    property real stamp: 0             // which listing these numbers belong to
    property real backTo: 0            // where the list was when we left it
    property var small: ({})
    property int smallCount: 0

    function clear() { files.rows = ({}); files.count = 0; files.stamp = 0; files.wrong = ""; files.crumbs = []; }
    // Goes somewhere. What it shows until the answer comes is nothing, not the last folder's files
    function show(kind, path, at) {
        files.endPicking();
        files.page += 1;
        files.where = { kind: kind, path: path };
        files.clear();
        files.backTo = at || 0;
        list.put(0);
        files.title = { start: files.choosing ? files.choosing.title : files.defaultTitle, settings: "Settings of Files", recent: "Recent", trash: "Trash" }[kind] || "";
        files.loading = files.listing;
        if (kind === "folder") link.ask({ cmd: "go", page: files.page, path: path });
        else if (kind === "recent" || kind === "trash") link.ask({ cmd: kind, page: files.page });
        else if (kind === "start") link.ask({ cmd: "start" });
    }
    function visit(kind, path) {
        files.stack = files.stack.concat([{ kind: files.where.kind, path: files.where.path, at: list.at }]);
        files.show(kind, path, 0);
    }
    function up() {
        const s = files.stack;
        if (s.length === 0) return false;
        const last = s[s.length - 1];
        files.stack = s.slice(0, s.length - 1);
        files.show(last.kind, last.path, last.at);
        return true;
    }
    function open(path) { files.stack = []; files.show("folder", path, 0); }
    // One that the menu found: a file is shown over the folder it is in
    function openFound(path, folder) {
        files.open(folder ? path : path.slice(0, path.lastIndexOf("/")) || "/");
        if (!folder) link.ask({ cmd: "open", path: path });
    }

    // Back undoes one thing at a time
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (files.viewing) { if (!viewer.goBack()) files.closeView(); return true; }
        if (files.naming) { files.naming = null; return true; }
        if (files.taken) { files.answerTaken("stop"); return true; }
        if (files.sheet) { files.sheet = null; return true; }
        if (files.sure) { files.sure = null; return true; }
        if (files.picking) { files.endPicking(); return true; }
        if (files.searching) { files.endSearch(); return true; }
        if (files.up()) return true;
        if (files.placing) { files.placing = null; return true; }
        return false;
    }

    onVisibleChanged: files.shown()
    Component.onCompleted: files.shown()
    onChoosingChanged: if (files.choosing) { files.stack = []; files.show("start", "", 0); }
    function shown() {
        if (files.way_in === null) files.way_in = link;
        if (!files.visible) { if (files.info) { files.closeView(); link.ask({ cmd: "leave" }); } return; }
        if (files.listing) files.show(files.where.kind === "search" ? "folder" : files.where.kind, files.where.path, list.at);
        else link.ask({ cmd: "start" });
    }
    // A drive comes and goes without asking
    Timer { interval: 4000; repeat: true; running: files.visible && files.where.kind === "start" && !files.viewing; onTriggered: link.ask({ cmd: "start" }) }

    PhoneFilesLink { id: link; page: files.service; onSaid: event => files.heard(event); onEnded: { files.busy = null; files.loading = false; } }
    function heard(e) {
        const k = e.e;
        if (k === "start") files.info = e;
        else if (k === "list") files.listed(e);
        else if (k === "rows") { if (e.v === files.stamp) files.keep(e.from, e.rows, false); }
        else if (k === "wrong") { if (e.page === files.page) { files.clear(); files.loading = false; files.wrong = e.text; files.title = e.title || files.title; files.crumbs = e.crumbs; files.endPicking(); } }
        else if (k === "small") files.smallCame(e);
        else if (k === "gone") files.unpick(e.paths);
        else if (k === "searched") { if (e.page === files.page) files.loading = e.more; }
        else if (k === "note") files.say(e.text, false);
        else if (k === "done") files.done(e);
        else if (k === "work") files.busy = e;
        else if (k === "taken") { files.busy = null; files.taken = e; }
        else if (k === "picked") files.pickedCame(e.paths);
        else if (k === "devices") files.devices = e;
        else if (k === "mounted") files.visit("folder", e.path);
        else if (k === "enter") files.visit("folder", e.path);
        else if (k === "show") files.viewing = { as: e.as, path: e.path, name: e.name };
        else if (k === "link") files.openLink(e.url);
        else if (k === "dates") files.datesOpened(e.path);
        else if (k === "opened") files.appOpened();
        else if (k === "broken") { files.clear(); files.loading = false; files.wrong = e.text; }
        else if (k === "cannot" && !files.viewing) files.sheet = { kind: "cannot", title: e.text, items: [{ id: "share", name: "Share", icon: "share" }, { id: "close", name: "Close", icon: "close" }], paths: [e.path] };
        if (files.viewing) viewer.heard(e);
    }
    function listed(e) {
        if (e.page !== files.page) return;
        files.title = e.title;
        files.crumbs = e.crumbs;
        files.write = e.write;
        files.wrong = "";
        files.loading = false;
        files.count = e.n;
        files.stamp = e.v;
        files.keep(e.from, e.rows, true);
        if (!e.again && files.backTo > 0) list.put(files.backTo);
        files.backTo = 0;
        // Is what was picked still there?
        if (files.picking && !files.everything && e.again) link.ask({ cmd: "still", paths: Object.keys(files.picked) });
        files.near();
    }

    // ---- Rows, as the list needs them
    function keep(from, more, fresh) {
        const all = {}, had = files.rows, first = list.first - 240, last = list.last + 240;
        if (!fresh) Object.keys(had).forEach(k => { const i = Number(k); if (i >= first && i <= last) all[k] = had[k]; });
        for (let i = 0; i < more.length; i++) all[from + i] = more[i];
        files.rows = all;
        looks.restart();
    }
    function near() { if (files.listing && files.count > 0) asks.running = true; }
    // Not for every step of a scroll
    Timer {
        id: asks
        interval: 50
        onTriggered: {
            const a = Math.max(0, list.first - 24), b = Math.min(files.count, list.last + 48);
            let from = a;
            while (from < b && files.rows[from]) from += 1;
            let to = b;
            while (to > from && files.rows[to - 1]) to -= 1;
            // What is in view first; what is only near it can wait until some of it is
            if (from < b && (from < list.last + 12 || to - from > 30)) link.ask({ cmd: "rows", v: files.stamp, from: from, count: Math.max(60, to - from) });
        }
    }
    // Small pictures are for what rests on the screen
    Timer {
        id: looks
        interval: 120
        onTriggered: {
            if (!list.still || !files.listing) return;
            const want = [];
            for (let i = list.first; i < list.last; i++) { const r = files.rows[i]; if (r && r.t && files.small[r.p] === undefined) want.push(r.p); }
            if (want.length > 0) link.ask({ cmd: "small", paths: want, side: list.pictureW * viewer.dots });
        }
    }
    function smallCame(e) {
        const all = files.smallCount > 300 ? {} : Object.assign({}, files.small);
        files.smallCount = files.smallCount > 300 ? 1 : files.smallCount + 1;
        all[e.path] = e.file;
        files.small = all;
    }
    readonly property bool grid: files.info !== null && files.info.grid
    // The other way of showing needs pictures of another size
    onGridChanged: { files.small = ({}); files.smallCount = 0; looks.restart(); }

    // ---- Selecting
    property bool picking: false
    property var picked: ({})          // path -> row
    property int pickedCount: 0
    property bool everything: false    // all but those in `picked`
    property int heldAt: -1
    property var before: ({})
    readonly property bool many: !files.choosing || files.choosing.many === true
    function setPicked(all) {
        files.picked = all;
        const n = Object.keys(all).length;
        files.pickedCount = files.everything ? files.count - n : n;
        if (files.pickedCount <= 0) files.endPicking();
    }
    function endPicking() { files.picking = false; files.everything = false; files.picked = ({}); files.pickedCount = 0; files.heldAt = -1; }
    function toggle(i) {
        const r = files.rows[i];
        if (!r || !files.canPick(r)) return;
        const all = Object.assign({}, files.picked);
        if (all[r.p] !== undefined) delete all[r.p]; else all[r.p] = r;
        files.setPicked(all);
    }
    function hold(i) {
        const r = files.rows[i];
        if (!r || !files.many || files.placing || !files.canPick(r)) return;
        files.closeKeys();
        files.heldAt = i;
        files.before = Object.assign({}, files.picked);
        files.picking = true;
        if (files.everything) { files.heldAt = -1; files.toggle(i); return; }
        const all = Object.assign({}, files.before);
        all[r.p] = r;
        files.before = all;
        files.setPicked(all);
    }
    function reach(i) {
        if (files.heldAt < 0) return;
        const all = Object.assign({}, files.before), a = Math.min(i, files.heldAt), b = Math.max(i, files.heldAt);
        for (let k = a; k <= b; k++) { const r = files.rows[k]; if (r && files.canPick(r)) all[r.p] = r; }
        files.setPicked(all);
    }
    function unpick(paths) {
        const all = Object.assign({}, files.picked);
        paths.forEach(p => { delete all[p]; });
        files.setPicked(all);
    }
    function pickAll() { files.everything = true; files.picking = true; files.setPicked({}); }
    // Every request names what it is about: paths, or everything in this very listing but some
    function about(request) {
        const paths = Object.keys(files.picked);
        return Object.assign(request, files.everything ? { all: true, except: paths, v: files.stamp } : { paths: paths });
    }
    readonly property var theOne: files.pickedCount === 1 && !files.everything ? files.picked[Object.keys(files.picked)[0]] : null

    function canOpen(r) { return !files.choosing || r.d || !files.choosing.kinds || files.choosing.kinds.indexOf(r.k) >= 0; }
    function canPick(r) { return !files.choosing || (!files.choosing.here && (r.d ? files.choosing.folders === true : files.canOpen(r))); }
    function tap(i) {
        const r = files.rows[i];
        if (!r) return;
        if (files.picking) { files.toggle(i); return; }
        files.closeKeys();
        if (files.where.kind === "trash") { files.sheet = { kind: "gone", title: r.n, paths: [r.p], items: [{ id: "restore", name: "Put back", icon: "undo" }, { id: "erase", name: "Delete for good", icon: "trash", danger: true }] }; return; }
        if (r.d) { files.visit("folder", r.p); return; }
        if (files.placing || !files.canOpen(r)) return;
        if (files.choosing) { if (files.choosing.here) return; if (files.choosing.folders) { files.picking = true; files.toggle(i); } else files.chosen([r.p]); return; }
        if (Words.isApk(r.n)) { files.installRequested(r.p); return; }
        link.ask({ cmd: "open", path: r.p });
    }

    // ---- What the bar and the menus do
    property var sheet: null           // { kind, title, items, paths }
    property var sure: null            // { words, yes, go }
    property var naming: null          // { what: folder | rename, path, was }
    property var placing: null         // { move, count, paths }: looking for where they go
    property var taken: null           // names that are there already
    property var busy: null            // { text, part }
    property var wants: null           // what to do with the paths when they come
    function act(what) {
        if (what === "delete") { link.ask(files.about({ cmd: "delete" })); files.endPicking(); }
        else if (what === "copy" || what === "move") { files.wants = { move: what === "move" }; link.ask(files.about({ cmd: "pick" })); }
        else if (what === "rename" && files.theOne) files.name("rename", files.theOne.p, files.theOne.n);
        else if (what === "share") files.share(files.about({}));
        else if (what === "restore") { link.ask(files.about({ cmd: "restore" })); files.endPicking(); }
        else if (what === "erase") { const r = files.about({ cmd: "erase" }); files.sure = { words: "Delete " + files.things(files.pickedCount) + " for good? This can't be undone.", yes: "Delete", request: r }; }
        else if (what === "choose") { files.chosenRows = files.picked; files.wants = { choose: true }; link.ask(files.about({ cmd: "pick" })); }
        else if (what === "more") {
            const one = files.theOne;
            files.sheet = { kind: "more", title: files.things(files.pickedCount), items: [{ id: "all", name: "Select all", icon: "check" }, { id: "clip", name: "Copy for another app", icon: "copy" }]
                .concat(one ? [{ id: "about", name: "Details", icon: "info" }] : []) };
        }
    }
    function things(n) { return n === 1 ? "1 item" : n + " items"; }
    function pickedCame(paths) {
        const w = files.wants;
        files.wants = null;
        if (!w) return;
        files.endPicking();
        if (w.choose) files.chosen(paths);
        else files.placing = { move: w.move, count: paths.length, paths: paths };
    }
    function putHere() {
        const p = files.placing;
        files.placing = null;
        link.ask({ cmd: "put", move: p.move, paths: p.paths, dest: files.where.path });
    }
    function answerTaken(how) { files.taken = null; link.ask({ cmd: "taken", how: how }); }
    property var devices: null
    function share(what) {
        files.devices = null;
        files.sheet = { kind: "share", title: "Share", items: [], request: what };
        link.ask({ cmd: "devices" });
    }
    readonly property var shareItems: {
        const d = files.devices;
        if (!d) return [{ id: "none", name: "Looking for your devices", icon: "restart" }, { id: "clip", name: "Copy for another app", icon: "copy" }];
        const to = d.devices.slice(0, 6).map((x, i) => ({ id: "to-" + i, name: "Send to " + x.name, icon: "send" }));
        return (to.length ? to : [{ id: "none", name: d.on ? "None of your devices is online" : "Tailscale is off", icon: "info" }]).concat([{ id: "clip", name: "Copy for another app", icon: "copy" }]);
    }
    readonly property var sorts: [{ id: "name", name: "Name", up: "A to Z", down: "Z to A" }, { id: "date", name: "Date", up: "oldest first", down: "newest first" },
        { id: "size", name: "Size", up: "smallest first", down: "biggest first" }, { id: "kind", name: "Kind", up: "A to Z", down: "Z to A" }]
    function menu() {
        const i = files.info, k = files.where.kind, items = [];
        if (k === "trash") { files.sheet = { kind: "menu", title: "Trash", items: [{ id: "select", name: "Select", icon: "check" }, { id: "empty", name: "Empty the Trash", icon: "trash", danger: true }] }; return; }
        if (k === "folder" && files.write) items.push({ id: "new", name: "New folder", icon: "plus" });
        if (files.listing && files.count > 0 && files.many && !files.placing) items.push({ id: "select", name: "Select", icon: "check" });
        if (files.listing) items.push({ id: "view", name: i && i.grid ? "Show as a list" : "Show as a grid", icon: i && i.grid ? "rows" : "apps" });
        if (k === "folder") items.push({ id: "sort", name: "Sort by", icon: "down" });
        items.push({ id: "settings", name: "Settings of Files", icon: "settings" });
        files.sheet = { kind: "menu", title: files.title, items: items };
    }
    function set(name, value) { link.ask({ cmd: "set", name: name, value: value }); }
    function sheetChosen(id) {
        const s = files.sheet;
        files.sheet = null;
        if (id === "new") files.name("folder", files.where.path, "");
        else if (id === "select") files.picking = true;
        else if (id === "all") files.pickAll();
        else if (id === "view") files.set("grid", !files.grid);
        else if (id === "sort") files.sheet = { kind: "sorts", title: "Sort by", items: files.sorts.map(x => ({ id: "by-" + x.id, name: x.name + (files.info.sort === x.id ? ", " + (files.info.desc ? x.down : x.up) : ""), icon: files.info.sort === x.id ? "check" : "" })) };
        else if (id.indexOf("by-") === 0) {
            const by = id.slice(3);
            // Newest and biggest first is what people want of those
            const down = files.info.sort === by ? !files.info.desc : by === "date" || by === "size";
            files.set("desc", down);
            if (files.info.sort !== by) files.set("sort", by);
            list.toTop();
        }
        else if (id === "settings") files.visit("settings", "");
        else if (id === "empty") files.sure = { words: "Delete everything in the Trash for good? This can't be undone.", yes: "Empty", request: { cmd: "empty" } };
        else if (id === "restore") link.ask({ cmd: "restore", paths: s.paths });
        else if (id === "erase") files.sure = { words: "Delete “" + s.title + "” for good? This can't be undone.", yes: "Delete", request: { cmd: "erase", paths: s.paths } };
        else if (id === "clip") { link.ask(Object.assign({ cmd: "clip" }, s.request || files.about({}))); files.endPicking(); }
        else if (id === "share") files.share({ paths: s.paths });
        else if (id === "about" && files.theOne) { const r = files.theOne; files.sheet = { kind: "about", title: r.n + "\n" + r.s, items: [{ id: "close", name: "Close", icon: "close" }] }; }
        else if (id.indexOf("to-") === 0) { const d = files.devices.devices[Number(id.slice(3))]; link.ask(Object.assign({ cmd: "send", device: d.to, name: d.name }, s.request)); files.endPicking(); }
    }

    // ---- Names
    function name(what, path, was) {
        files.closeKeys();
        files.naming = { what: what, path: path, was: was };
        box.text = was;
        // The part before the dot is the part people change
        const dot = was.lastIndexOf(".");
        if (dot > 0) box.cursor = dot;
    }
    function named() {
        const n = files.naming, text = box.text.trim();
        if (text === "" || text === n.was) { files.naming = null; return; }
        files.naming = null;
        files.endPicking();
        if (n.what === "folder") link.ask({ cmd: "folder", path: n.path, name: text });
        else link.ask({ cmd: "rename", path: n.path, name: text });
    }

    // ---- Search
    property bool searching: false
    property bool typing: false
    property string searchIn: ""
    function closeKeys() { files.typing = false; }
    function search() {
        files.searchIn = files.where.kind === "folder" ? files.where.path : files.info ? files.info.home : "";
        if (files.searchIn === "") return;
        find.text = "";
        files.searching = true;
        files.typing = true;
    }
    function endSearch() {
        files.searching = false;
        files.typing = false;
        find.text = "";
        if (files.where.kind === "search") files.up();
    }
    function look() {
        const words = find.text.trim();
        if (words === "") { if (files.where.kind === "search") files.up(); return; }
        if (files.where.kind !== "search") files.stack = files.stack.concat([{ kind: files.where.kind, path: files.where.path, at: list.at }]);
        files.endPicking();
        files.page += 1;
        files.where = { kind: "search", path: files.searchIn };
        files.loading = true;
        list.put(0);
        link.ask({ cmd: "search", page: files.page, path: files.searchIn, text: words });
    }
    Timer { id: letters; interval: 140; onTriggered: if (files.searching) files.look() }

    // ---- Words that come and go, with Undo
    property string toast: ""
    property bool toastUndo: false
    function say(words, undo) { files.toast = words; files.toastUndo = undo; toastTimer.restart(); }
    Timer { id: toastTimer; interval: 6000; onTriggered: files.toast = "" }
    function done(e) { files.busy = null; files.taken = null; files.say(e.text, e.undo); }

    // ---- One file
    property var viewing: null
    function closeView() { if (files.viewing) { files.viewing = null; link.ask({ cmd: "shut" }); } }
    function another(step) {
        const p = files.viewing.path;
        let at = -1;
        Object.keys(files.rows).forEach(k => { if (files.rows[k].p === p) at = Number(k); });
        if (at < 0) return;
        for (let i = at + step; files.rows[i]; i += step) {
            const r = files.rows[i];
            if (r.d || r.k !== "picture") continue;
            files.viewing = { as: "picture", path: r.p, name: r.n };
            // So that there is always another one to go to
            list.put(Math.floor(i / list.columns) * list.cellH - list.height / 2);
            return;
        }
    }

    // ================ What it looks like
    readonly property int barH: 64
    readonly property int trailH: files.where.kind === "folder" && (files.isExplorer ? files.crumbs.length > 0 : files.crumbs.length > 1) ? (files.isExplorer ? 40 : 38) : 0
    readonly property int hintH: files.isCommander && files.listing && !files.searching && !files.picking ? 26 : 0
    Item {
        id: top
        width: parent.width
        height: files.barH
        visible: !files.searching
        Item {
            id: backButton
            visible: files.stack.length > 0 || files.picking || files.choosing !== null || files.placing !== null
            width: visible ? 52 : 0
            height: parent.height
            objectName: "files-back"
            Accessible.role: Accessible.Button
            Accessible.name: files.picking ? "Stop selecting" : "Back"
            Accessible.onPressAction: backButton.go()
            function go() { if (!files.goBack()) files.closeRequested(); }
            Glyph { anchors.centerIn: parent; name: files.picking || files.stack.length === 0 ? "close" : "back"; size: 26; ink: files.isFinder || Theme.phoneIos ? Theme.c.accent : Theme.c.fg }
            MouseArea { anchors.fill: parent; onClicked: backButton.go() }
        }
        Text {
            x: backButton.visible ? 54 : 20
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - 116
            horizontalAlignment: files.isFinder && files.stack.length > 0 && !files.picking ? Text.AlignHCenter : Text.AlignLeft
            elide: Text.ElideRight
            text: files.displayTitle
            textFormat: Text.PlainText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: files.stack.length === 0 && !files.picking ? (files.isFinder || Theme.phoneIos ? Theme.textDisplay : Theme.textXl) : Theme.textLg
            font.weight: files.isFiles || Theme.phoneAndroid ? Font.Medium : Font.Bold
        }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 4
            Repeater {
                model: files.picking ? [{ id: "all", icon: "check", name: "Select all" }] : [{ id: "search", icon: "search", name: "Search" }, { id: "menu", icon: "dots", name: "More" }]
                delegate: Item {
                    id: tool
                    required property var modelData
                    visible: !(tool.modelData.id === "search" && files.where.kind === "trash") && files.where.kind !== "settings" && !(tool.modelData.id === "all" && !files.many)
                    width: visible ? 54 : 0
                    height: files.barH
                    objectName: "files-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: tool.go()
                    function go() { if (tool.modelData.id === "search") files.search(); else if (tool.modelData.id === "all") files.pickAll(); else files.menu(); }
                    Rectangle { anchors.centerIn: parent; width: 46; height: 46; radius: 23; color: toolMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent" }
                    Glyph { anchors.centerIn: parent; name: tool.modelData.icon; size: Theme.iconLg; stroke: tool.modelData.icon === "dots" ? 3 : 1.75; ink: files.isFinder || Theme.phoneIos ? Theme.c.accent : Theme.c.fg }
                    MouseArea { id: toolMa; anchors.fill: parent; onClicked: tool.go() }
                }
            }
        }
    }
    Item {
        visible: files.searching
        width: parent.width
        height: files.barH
        PhoneEntry {
            id: find
            x: Theme.space3
            y: 8
            width: parent.width - 2 * Theme.space3 - 84
            radius: files.isFiles || Theme.phoneAndroid ? height / 2 : Theme.radius
            placeholder: files.searchPlaceholder
            icon: "search"
            active: files.typing
            marks: picker
            onTapped: files.typing = true
            onTextChanged: if (files.searching) letters.restart()
        }
        ObButton { height: Theme.controlH; semanticId: "files-search-close"; anchors.right: parent.right; anchors.rightMargin: 8; y: 8; width: 80; kind: "ghost"; text: "Cancel"; onClicked: files.endSearch() }
    }

    // The way here. Each part is a way back
    Item {
        id: trail
        visible: files.trailH > 0
        y: files.barH
        width: parent.width
        height: files.trailH
        clip: true
        Rectangle {
            visible: files.isExplorer
            anchors.fill: parent
            anchors.leftMargin: Theme.space3
            anchors.rightMargin: Theme.space3
            anchors.topMargin: 2
            anchors.bottomMargin: 4
            radius: Theme.radius
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
        }
        Row {
            id: way
            x: Math.min(files.isExplorer ? Theme.space4 : Theme.space3, trail.width - way.width - Theme.space3)
            Repeater {
                model: files.crumbs
                delegate: Item {
                    id: crumb
                    required property var modelData
                    required property int index
                    readonly property bool here: index === files.crumbs.length - 1
                    width: part.x + part.width + 8
                    height: files.trailH
                    objectName: "crumb-" + index
                    Accessible.role: Accessible.Link
                    Accessible.name: modelData.name
                    Accessible.onPressAction: crumb.go()
                    function go() { if (!crumb.here && !files.picking) files.visit("folder", crumb.modelData.path); }
                    Glyph { visible: crumb.index > 0; x: 0; y: 12; name: "next"; size: 14; ink: Theme.c.muted }
                    Text { id: part; x: crumb.index > 0 ? 20 : 8; y: 9; width: Math.min(implicitWidth, 180); elide: Text.ElideRight; text: crumb.modelData.name; textFormat: Text.PlainText; color: crumb.here ? Theme.c.fg : (files.isFinder || Theme.phoneIos ? Theme.c.accent : Theme.c.muted); font.family: files.isExplorer || files.isCommander ? Theme.mono : Theme.font; font.pixelSize: Theme.textMd; font.weight: crumb.here || files.isFinder ? Font.DemiBold : Font.Normal }
                    MouseArea { anchors.fill: parent; onClicked: crumb.go() }
                }
            }
        }
    }

    // Commander keyboard and dual-pane hint strip
    Rectangle {
        id: commanderHint
        visible: files.hintH > 0
        y: files.barH + files.trailH
        width: parent.width
        height: files.hintH
        color: Theme.c.surface
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.c.border }
        Text {
            x: Theme.space3
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - 2 * Theme.space3
            elide: Text.ElideRight
            text: "Tab pane · / search · F7 new folder"
            textFormat: Text.PlainText
            color: Theme.c.muted
            font.family: Theme.mono
            font.pixelSize: Theme.textSm
        }
    }

    PhoneFileStart {
        visible: files.where.kind === "start"
        y: files.barH
        width: parent.width
        height: parent.height - y - (files.placing ? 84 : 0)
        info: files.info
        choosing: files.choosing !== null || files.placing !== null
        onRecent: files.visit("recent", "")
        onFolder: path => files.visit("folder", path)
        onBin: files.visit("trash", "")
        onDrive: drive => { if (drive.path !== "") files.visit("folder", drive.path); else link.ask({ cmd: "mount", id: drive.id }); }
        onUnplug: drive => link.ask({ cmd: "unmount", id: drive.id })
    }

    PhoneFileList {
        id: list
        visible: files.listing
        y: files.barH + files.trailH + files.hintH
        width: parent.width
        height: parent.height - y - (files.typing && files.searching ? keys.height : 0)
        count: files.count
        rows: files.rows
        grid: files.grid
        small: files.small
        selecting: files.picking
        picked: files.picked
        everything: files.everything
        kinds: files.choosing ? files.choosing.kinds || null : null
        foldersOnly: files.placing !== null
        foot: files.picking || files.placing || (files.choosing && files.choosing.here) ? 92 : files.toast !== "" ? 80 : 16
        onFirstChanged: { files.near(); if (files.typing) files.typing = false; }
        onLastChanged: files.near()
        onStillChanged: if (list.still) looks.restart()
        onOpened: i => files.tap(i)
        onHeld: i => files.hold(i)
        onReached: i => files.reach(i)
        onRefreshed: link.ask({ cmd: "again" })
    }
    Text {
        visible: files.listing && (files.wrong !== "" || (files.count === 0 && !files.loading))
        x: 40
        y: Math.round(parent.height * 0.34)
        width: parent.width - 80
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        text: files.wrong !== "" ? files.wrong : { trash: "The Trash is empty", search: "Nothing here has that name", recent: "Files you use will show here" }[files.where.kind] || "This folder is empty"
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }

    // ---- Its own settings
    Column {
        visible: files.where.kind === "settings"
        x: 20
        y: files.barH + 8
        width: parent.width - 40
        spacing: Theme.space2
        PhoneSwitch { objectName: "files-system"; label: "Show system files"; checked: files.info !== null && files.info.system; onToggled: files.set("system", !files.info.system) }
        Text { width: parent.width; wrapMode: Text.WordWrap; text: "Hidden files, and folders that belong to the system. Changing those can stop the phone from working."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
        ObButton { visible: files.info !== null && files.info.system; height: Theme.controlH; semanticId: "files-root"; width: parent.width; text: "Open the whole system"; onClicked: files.visit("folder", "/") }
    }

    // ---- The bar for what is selected
    Rectangle {
        visible: files.picking
        anchors.bottom: parent.bottom
        width: parent.width
        height: 84
        color: Theme.phoneOsmund ? Theme.c.bg : Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Row {
            anchors.fill: parent
            anchors.topMargin: 4
            Repeater {
                id: bar
                readonly property var all: files.choosing ? [{ id: "choose", name: "Choose", icon: "check" }]
                    : files.where.kind === "trash" ? [{ id: "restore", name: "Put back", icon: "undo" }, { id: "erase", name: "Delete for good", icon: "trash" }]
                    : [{ id: "share", name: "Share", icon: "share" }, { id: "copy", name: "Copy", icon: "copy" }, { id: "move", name: "Move", icon: "folder" }, { id: "rename", name: "Rename", icon: "edit" }, { id: "delete", name: "Delete", icon: "trash" }, { id: "more", name: "More", icon: "dots" }]
                model: bar.all
                delegate: Item {
                    id: deed
                    required property var modelData
                    readonly property bool can: files.pickedCount > 0 && (modelData.id !== "rename" || files.theOne !== null)
                    width: Math.floor(files.width / bar.all.length)
                    height: 80
                    opacity: deed.can ? 1 : Theme.disabledOpacity
                    objectName: "do-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: if (deed.can) files.act(deed.modelData.id)
                    Rectangle { anchors.centerIn: parent; width: Math.min(parent.width - 6, 120); height: 68; radius: Theme.radiusLg; color: deedMa.pressed && deed.can ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Glyph { anchors.horizontalCenter: parent.horizontalCenter; y: 14; name: deed.modelData.icon; size: 26; stroke: deed.modelData.icon === "dots" ? 3 : 1.75; ink: Theme.phoneIos ? Theme.c.accent : Theme.c.fg }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 48; text: deed.modelData.name; color: Theme.phoneIos ? Theme.c.accent : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    MouseArea { id: deedMa; anchors.fill: parent; onClicked: if (deed.can) files.act(deed.modelData.id) }
                }
            }
        }
    }
    // Another panel wants this very folder
    Rectangle {
        visible: files.choosing !== null && !!files.choosing.here && !files.searching
        anchors.bottom: parent.bottom
        width: parent.width
        height: 84
        color: Theme.phoneOsmund ? Theme.c.bg : Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        ObButton {
            height: Theme.controlH
            semanticId: "choose-here"
            x: Theme.space3
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - 2 * x
            kind: "primary"
            enabled_: files.where.kind === "folder" && files.wrong === "" && (files.write || !files.choosing || !files.choosing.writes)
            text: enabled_ ? (files.choosing ? files.choosing.here : "") : files.where.kind === "folder" ? "Nothing can be saved in this folder" : "Open a folder first"
            onClicked: files.chosen([files.where.path])
        }
    }
    // Looking for where things go
    Rectangle {
        visible: files.placing !== null && files.naming === null
        anchors.bottom: parent.bottom
        width: parent.width
        height: 84
        color: Theme.phoneOsmund ? Theme.c.bg : Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        ObButton { height: Theme.controlH; semanticId: "place-cancel"; x: Theme.space3; anchors.verticalCenter: parent.verticalCenter; width: 110; text: "Cancel"; onClicked: files.placing = null }
        ObButton {
            height: Theme.controlH
            semanticId: "place-here"
            x: Theme.space3 + 118
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - Theme.space3
            kind: "primary"
            enabled_: files.where.kind === "folder" && files.write && files.wrong === ""
            text: !files.placing ? "" : !enabled_ ? "Open the folder they go to" : (files.placing.move ? "Move " : "Copy ") + files.things(files.placing.count) + " here"
            onClicked: files.putHere()
        }
    }

    // ---- Something is being copied
    Rectangle {
        visible: files.busy !== null
        x: Theme.space3
        width: parent.width - 2 * Theme.space3
        height: 76
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space3
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        MouseArea { anchors.fill: parent }
        Text { x: 16; y: 14; width: parent.width - 130; elide: Text.ElideRight; text: files.busy ? files.busy.text : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
        Rectangle {
            id: track
            x: 16
            y: 48
            width: parent.width - 130
            height: 6
            radius: 3
            color: Theme.c.border
            Rectangle { width: files.busy ? Math.round(track.width * files.busy.part) : 0; height: 6; radius: 3; color: Theme.c.accent }
        }
        ObButton { height: Theme.controlH; semanticId: "work-stop"; anchors.right: parent.right; anchors.rightMargin: 12; anchors.verticalCenter: parent.verticalCenter; width: 88; text: "Stop"; onClicked: link.ask({ cmd: "cancel" }) }
    }
    Rectangle {
        objectName: "files-toast"
        visible: files.toast !== "" && files.busy === null && files.naming === null && files.sheet === null
        x: Theme.space3
        width: parent.width - 2 * Theme.space3
        height: Math.max(60, said.height + 28)
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space3 + (files.picking || files.placing ? 84 : files.typing ? keys.height : 0)
        radius: Theme.phoneIos ? Theme.radius : Theme.radiusLg
        color: Theme.phoneAndroid ? Theme.c.fg : Theme.c.surface
        border.width: Theme.phoneAndroid ? 0 : 1
        border.color: Theme.c.border
        readonly property color ink: Theme.phoneAndroid ? Theme.c.bg : Theme.c.fg
        Accessible.role: Accessible.StaticText
        Accessible.name: files.toast
        MouseArea { anchors.fill: parent; onClicked: files.toast = "" }
        Text { id: said; x: 16; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 32 - (files.toastUndo ? 90 : 0); wrapMode: Text.WordWrap; text: files.toast; textFormat: Text.PlainText; color: parent.ink; font.family: Theme.font; font.pixelSize: Theme.textMd }
        Item {
            visible: files.toastUndo
            anchors.right: parent.right
            width: 92
            height: parent.height
            objectName: "files-undo"
            Accessible.role: Accessible.Button
            Accessible.name: "Undo"
            Accessible.onPressAction: undoMa.go()
            Text { anchors.centerIn: parent; text: "Undo"; color: Theme.phoneIos ? Theme.c.accent : Theme.phoneAndroid ? Theme.c.accent2 : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Bold }
            MouseArea { id: undoMa; anchors.fill: parent; function go() { files.toast = ""; link.ask({ cmd: "undo" }); } onClicked: undoMa.go() }
        }
    }

    PhoneFileView {
        id: viewer
        visible: files.viewing !== null
        anchors.fill: parent
        link: files.way_in
        file: files.viewing
        onCloseRequested: files.closeView()
        onShareRequested: files.share({ paths: [files.viewing.path] })
        onDeleteRequested: { const p = files.viewing.path; files.closeView(); link.ask({ cmd: "delete", paths: [p] }); }
        onOtherRequested: step => files.another(step)
    }

    // ---- Over everything: menus, questions, names
    Rectangle { visible: files.sheet !== null || files.sure !== null || files.taken !== null || files.naming !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6); MouseArea { anchors.fill: parent; onClicked: files.goBack() } }
    PhoneSheet {
        visible: files.sheet !== null
        anchors.fill: parent
        title: files.sheet ? files.sheet.title : ""
        items: !files.sheet ? [] : files.sheet.kind === "share" ? files.shareItems : files.sheet.items
        onChosen: id => { if (id !== "none") files.sheetChosen(id); }
        onCloseRequested: files.sheet = null
    }
    PhoneSheet {
        visible: files.taken !== null
        anchors.fill: parent
        title: files.taken ? files.taken.text : ""
        items: [{ id: "keep", name: "Keep both", icon: "copy" }, { id: "replace", name: "Replace, the old one goes to the Trash", icon: "restart" }, { id: "skip", name: "Leave those out", icon: "minus" }, { id: "stop", name: "Cancel", icon: "close" }]
        onChosen: id => files.answerTaken(id)
        onCloseRequested: files.answerTaken("stop")
    }
    PhoneConfirm {
        visible: files.sure !== null
        question: files.sure ? files.sure.words : ""
        yes: files.sure ? files.sure.yes : ""
        onCancelled: files.sure = null
        onConfirmed: { link.ask(files.sure.request); files.sure = null; files.endPicking(); }
    }
    Rectangle {
        visible: files.naming !== null
        width: parent.width
        height: 156
        anchors.bottom: parent.bottom
        anchors.bottomMargin: keys.height
        color: Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Text { x: Theme.space4; y: 14; text: files.naming && files.naming.what === "folder" ? "New folder" : "New name"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        PhoneEntry { id: box; x: Theme.space4; y: 42; width: parent.width - 2 * Theme.space4; placeholder: "Name"; active: true; marks: picker }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: Theme.space4
            y: 100
            spacing: Theme.space2
            ObButton { height: Theme.controlH; semanticId: "name-cancel"; width: 110; text: "Cancel"; onClicked: files.naming = null }
            ObButton { height: Theme.controlH; semanticId: "name-save"; width: 130; kind: "primary"; text: files.naming && files.naming.what === "folder" ? "Make it" : "Rename"; enabled_: box.text.trim() !== ""; onClicked: files.named() }
        }
    }
    TouchKeyboard {
        id: keys
        visible: files.naming !== null || (files.searching && files.typing)
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: files.naming ? box : find
        // A new folder starts with a capital. A name that is there already is changed letter by letter, with no guessing
        kind: !files.naming ? "search" : files.naming.what === "folder" ? "name" : "text"
        secret: files.naming !== null && files.naming.what === "rename"
        enter: files.naming ? "done" : "search"
        onKeyPressed: t => keys.into.type(t)
        onBackspacePressed: keys.into.erase()
        onEnterPressed: { if (files.naming) files.named(); else files.typing = false; }
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
