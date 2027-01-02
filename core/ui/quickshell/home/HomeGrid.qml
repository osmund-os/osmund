import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules
import "Widgets.js" as Widgets

// Home: apps, folders and widgets on pages of cells, for the phone and the desktop alike.
// Hold a tile (right click with a mouse) for its menu, and drag to move it: onto an app or folder to put it in there,
// to the side edge for the next page. Arrow keys, Enter and the Menu key do the same.
// The page that shows it says which apps there are and what opening one means; where things are is kept in
// ~/.config/osmund/home-grid.json, apart for phone and desktop.
FocusScope {
    id: grid
    property string form: Theme.phone ? "phone" : "desktop"
    property string screenName: ""
    property int columns: 4
    property int cellHeight: 112
    property real fullHeight: height   // all the height it could have, if the page gives it less until someone wants more
    // The size someone chose for it, or is trying out: { columns, rows }. None: the page's own columns, and as many rows as go in
    property var chosen: null
    property var trial: null
    // One chosen on a taller screen, or before part of this one broke, can have more rows than go in here. Then it is
    // the usual grid, and the choice is kept for when there is room again
    readonly property var size: grid.trial || (grid.chosen && Rules.isRoomy(grid.chosen, grid.width, grid.fullHeight - grid.extras) ? grid.chosen : null)
    readonly property int extras: dots.height + dockBar.height + (dockMost > 0 ? dockGap : 0)
    readonly property int across: grid.size ? grid.size.columns : grid.columns
    readonly property int rows: grid.size ? grid.size.rows : Math.max(1, Math.floor((height - grid.extras) / cellHeight))
    readonly property int cellHigh: grid.size ? Math.max(1, Math.floor((height - grid.extras) / grid.size.rows)) : grid.cellHeight
    readonly property real cellWidth: width / grid.across
    readonly property int topY: 0
    readonly property var usualSize: ({ columns: grid.columns, rows: Math.max(1, Math.floor((grid.fullHeight - grid.extras) / grid.cellHeight)) })
    // How high the page should make it in `space`: whole rows of the usual size, or everything for a chosen one
    function snug(space) { return grid.size ? space : Math.max(1, Math.floor((space - grid.extras) / grid.cellHeight)) * grid.cellHeight + grid.extras; }
    // What home was before it filled the page: so many rows at the bottom, and a widget above them
    property int lowRows: 0
    property string lowWidget: ""
    property var apps: []              // { id, name, icon or glyph }, every app there is
    property var usual: []             // shown until someone changes something: ids, or tiles with their places (y: -1 is the last row)
    property var badges: ({})          // new things to see, by app
    property bool canUninstall: true
    property int dockMost: 0           // how many apps the row at the bottom holds; 0 for none
    property var usualDock: []
    property int dockHeight: 88
    property int dockGap: 0            // room between the dots and the dock, for something of the page's own
    property int dockInset: Theme.space2
    property int dockRadius: Theme.radiusLg
    property color dockColor: Theme.alpha(Theme.c.surface, 0.6)
    property bool dockLine: true
    // Dead patches of the screen, in this grid's own points: { x, y, width, height }. Nothing is put in a cell one
    // touches, on any page or in the dock. What would lie there shows in the nearest free place, and only a change
    // by hand saves that. Give a grid with holes a screenName of its own, or that change is the one without holes too.
    property var holes: []
    readonly property var blocked: grid.holes.length > 0 ? Rules.cellsUnder(grid.holes, grid.across, grid.rows, grid.cellWidth, grid.cellHigh) : []
    // The same on the page, and what of the page is free of bars: for what opens over it
    readonly property var pageHoles: grid.holes.map(o => ({ x: o.x + grid.pageX, y: o.y + grid.pageY, width: o.width, height: o.height }))
    readonly property var pageArea: ({ x: 0, y: grid.overTop + Theme.space2, width: grid.pageWidth, height: grid.pageHeight - grid.overTop - grid.overBottom - 2 * Theme.space2 })
    readonly property string blockedKey: JSON.stringify(grid.blocked) + (grid.dockSlots ? grid.dockSlots.join() : "")
    onBlockedKeyChanged: grid.load()
    signal opened(var app)
    signal appAsked(string id, string what)   // a widget opens one of our own apps
    signal uninstallRequested(var app)
    signal swiped(real across, real up)   // a swipe that turned no page
    signal emptyChosen(string id)
    property var emptyRows: []         // more for the menu of an empty part: { id, name }
    property Component face: null      // how an app looks: gets app, badge, bare and pressed
    readonly property string pressedKey: hand.pressed && (hand.how === "" || hand.how === "held") ? hand.key : ""

    // ---- What is where -------------------------------------------------
    property var items: []
    property var dock: []
    property bool ready: false
    property bool changed: false       // someone arranged it: kept in the file from then on
    property int page: 0
    // The page it is on, if that is bigger: an item it lies in directly. Bars along its top and bottom stay free
    property Item over: null
    property int overTop: 0
    property int overBottom: 0
    readonly property real pageX: grid.over ? grid.x : 0
    readonly property real pageY: grid.over ? grid.y : 0
    readonly property real pageWidth: grid.over ? grid.over.width : grid.width
    readonly property real pageHeight: grid.over ? grid.over.height : grid.height
    property bool spare: false         // an empty page after the last, made by swiping past it. Gone again when it is left empty
    onPageChanged: if (grid.spare && grid.page < Rules.pageCount(grid.items)) grid.spare = false
    readonly property int pages: Math.max(Rules.pageCount(grid.items) + (grid.spare ? 1 : 0), grid.dragKey !== "" ? Math.min(Rules.pageCount(grid.items) + 1, grid.page + 2) : 1)
    property bool awake: true          // it can be seen: nothing on it looks things up otherwise
    property var saved: []             // as it was arranged; `items` is how that fits here
    property bool olderRead: false
    Connections { target: HomeStore; function onReadyChanged() { grid.load(); } }
    Component.onCompleted: grid.load()
    FileView {
        id: older
        path: grid.form === "phone" ? HomeStore.configDir + "/home.json" : ""
        printErrors: false
        onLoaded: { grid.olderRead = true; grid.load(); }
        onLoadFailed: { grid.olderRead = true; grid.load(); }
    }
    property bool loading: false
    function load() {
        if (grid.loading) return;
        if (!HomeStore.ready || (grid.form === "phone" && !grid.olderRead) || grid.width <= 0 || grid.height <= 0) return;
        const row = grid.dockMost > 0 ? Rules.readDock(HomeStore.said, grid.form, grid.screenName) : null;
        const was = grid.form === "phone" ? older.text() || "" : "";
        const wasDock = row === null && grid.dockMost > 0 ? Rules.olderDock(was, grid.dockMost) : null;
        grid.dock = row !== null ? row.slice(0, grid.dockMost) : wasDock !== null ? wasDock : grid.dockMost > 0 ? grid.usualDock.slice(0, grid.dockMost) : [];
        // A hole in the dock leaves fewer places: the last ones show as tiles
        const room = grid.dockSlots ? grid.dockSlots.length : grid.dockMost, pushed = grid.dock.slice(room);
        if (pushed.length > 0) grid.dock = grid.dock.slice(0, room);
        const saved = Rules.readSaved(HomeStore.said, was, grid.form, grid.screenName);
        const size = Rules.readSize(HomeStore.said, grid.form, grid.screenName);
        grid.loading = true;
        if (JSON.stringify(grid.chosen) !== JSON.stringify(size.grid)) grid.chosen = size.grid;
        grid.loading = false;
        if (saved !== null) {
            grid.saved = wasDock !== null ? Rules.without(saved, wasDock) : saved;
            if (size.cells === null && grid.lowRows > 0) grid.saved = grid.raised(grid.saved);
            grid.items = Rules.fit(grid.saved, grid.across, grid.rows, grid.blocked);
            grid.changed = true;
        }
        else {
            const list = [];
            for (let i = 0; i < grid.usual.length; i++) { const u = grid.usual[i]; list.push(typeof u === "string" ? { kind: "app", id: u } : u); }
            grid.items = Rules.tidy(Rules.fromBottom(list, grid.rows), grid.across, grid.rows, grid.blocked);
            grid.changed = false;
        }
        for (let i = 0; i < pushed.length; i++) grid.items = Rules.add(grid.items, { kind: "app", id: pushed[i], w: 1, h: 1 }, grid.across, grid.rows, 0, grid.blocked) || grid.items;
        grid.page = Math.min(grid.page, Rules.pageCount(grid.items) - (grid.spare ? 0 : 1));
        grid.ready = true;
    }
    onUsualChanged: if (!grid.changed) grid.load()
    onAcrossChanged: grid.load()
    onRowsChanged: grid.load()
    onDockMostChanged: grid.load()
    // The files can be read before there is a size to place anything in
    onWidthChanged: if (!grid.ready) grid.load()
    onHeightChanged: if (!grid.ready) grid.load()
    onScreenNameChanged: grid.load()
    // Three rows at the bottom under a clock: they stay where they are, and the clock becomes a tile above them
    function raised(list) {
        const low = Rules.lowRows(Rules.lower(list, grid.rows - grid.lowRows), grid.across, grid.rows, grid.lowRows), room = Math.min(3, grid.rows - grid.lowRows);
        if (grid.lowWidget === "" || room < 1) return low;
        return low.concat([{ key: Rules.nextKey(low), kind: "widget", id: grid.lowWidget, page: 0, x: 0, y: 0, w: grid.across, h: room }]);
    }
    // What was there before anyone changed anything
    function putUsualBack() {
        const list = [];
        for (let i = 0; i < grid.usual.length; i++) { const u = grid.usual[i]; list.push(typeof u === "string" ? { kind: "app", id: u } : u); }
        grid.page = 0;
        const all = Rules.tidy(Rules.fromBottom(list, grid.rows), grid.across, grid.rows, grid.blocked);
        grid.keep(all, grid.usualDock.slice(0, grid.dockMost), all);
    }
    // Back and Home: stops what is under way. False when there was nothing.
    function cancel() {
        if (grid.dragKey !== "") { hand.how = "gone"; grid.letGo(); return true; }
        if (menu.visible) { menu.close(); return true; }
        if (folder.visible) { folder.close(); return true; }
        if (chooser.visible) { chooser.close(); return true; }
        if (screens.visible) { screens.close(); return true; }
        if (sizes.visible) { sizes.close(); return true; }
        if (handles.key !== "") { handles.key = ""; return true; }
        if (grid.movingKey !== "") { grid.finishMoving(false); return true; }
        return false;
    }
    function letGo() { hold.stop(); strip.pull = 0; turn.stop(); turn.way = 0; grid.dragKey = ""; grid.joining = false; grid.overDock = false; grid.dropX = -1; }

    // Null leaves everything as it was: there was no room, or it can't be done
    // `saved` says what goes into the file, where that isn't worked out from the change
    function keep(list, dock, saved) {
        if (list === null || dock === null) return false;
        const now = Rules.rekey(grid.saved, grid.items, Rules.closeGaps(list));
        grid.saved = saved !== undefined ? saved : grid.changed ? Rules.carry(grid.saved, grid.items, now) : now;
        grid.items = now;
        if (dock !== undefined) grid.dock = dock;
        grid.changed = true;
        // The new screen has something on it: now it is one like the others
        if (grid.spare && grid.page < Rules.pageCount(now)) grid.spare = false;
        grid.page = Math.min(grid.page, Rules.pageCount(grid.items) - (grid.spare ? 0 : 1));
        const text = Rules.write(HomeStore.said, grid.form, grid.screenName, grid.saved, grid.dockMost > 0 ? grid.dock : null, { columns: grid.across, rows: grid.rows }, grid.chosen);
        if (text !== null) HomeStore.put(text);
        return true;
    }
    // A tile to another place and size at once; what is in the way makes room
    function place(key, b) { return grid.keep(Rules.settle(grid.items, key, grid.page, b.x, b.y, b.w, b.h, grid.across, grid.rows, grid.blocked)); }
    function addScreen() { grid.spare = true; grid.page = Rules.pageCount(grid.items); }
    function trySize(size) { grid.trial = size; }
    // Keeps the size being tried, with everything where it found room in it
    function keepSize() {
        if (!grid.trial) return;
        const size = grid.trial, usual = grid.usualSize;
        grid.loading = true;
        grid.chosen = size.columns === usual.columns && size.rows === usual.rows ? null : size;
        grid.trial = null;
        grid.loading = false;
        grid.keep(Rules.fit(grid.saved, grid.across, grid.rows, grid.blocked), undefined, Rules.fit(grid.saved, grid.across, grid.rows, grid.blocked));
    }
    function appNamed(id) {
        for (let i = 0; i < grid.apps.length; i++) if (String(grid.apps[i].id) === id) return grid.apps[i];
        return null;
    }
    function tileNamed(key) { return Rules.find(grid.items, key); }
    function nameOf(item) {
        if (!item) return "";
        if (item.kind === "folder") return item.name;
        if (item.kind === "widget") return Widgets.nameOf(item.id);
        const app = grid.appNamed(item.id);
        return app ? app.name : item.id;
    }
    function isOnHome(id) {
        if (grid.dock.indexOf(id) >= 0) return true;
        for (let i = 0; i < grid.items.length; i++) {
            const it = grid.items[i];
            if ((it.kind === "app" && it.id === id) || (it.kind === "folder" && it.apps.indexOf(id) >= 0)) return true;
        }
        return false;
    }
    function addApp(id) { return grid.isOnHome(id) || grid.keep(Rules.add(grid.items, { kind: "app", id: id, w: 1, h: 1 }, grid.across, grid.rows, grid.page, grid.blocked)); }
    function addWidget(id) {
        const size = Widgets.sizeOf(id);
        const done = grid.keep(Rules.add(grid.items, { kind: "widget", id: id, w: size.w, h: size.h }, grid.across, grid.rows, grid.page, grid.blocked));
        if (done) grid.page = grid.items[grid.items.length - 1].page;
        return done;
    }
    // Wherever it is: a tile, in a folder or in the dock
    function removeApp(id) {
        let list = grid.items;
        for (let i = 0; i < grid.items.length; i++) {
            const it = grid.items[i];
            if (it.kind === "app" && it.id === id) list = Rules.remove(list, it.key);
            else if (it.kind === "folder" && it.apps.indexOf(id) >= 0) list = Rules.leaveFolder(list, it.key, id);
        }
        return grid.keep(list, Rules.dockTake(grid.dock, id));
    }
    function removeTile(key) { grid.selected = ""; return grid.keep(Rules.remove(grid.items, key)); }
    function saveSettings(key, settings) {
        const list = Rules.copyAll(grid.items);
        const it = Rules.find(list, key);
        if (!it) return;
        it.settings = settings;
        grid.keep(list);
    }
    function openKey(key) {
        if (key.indexOf("dock:") !== 0) { grid.open(grid.tileNamed(key)); return; }
        const app = grid.appNamed(key.slice(5));
        if (app) grid.opened(app);
    }
    function open(item) {
        if (!item) return;
        if (item.kind === "folder") folder.show(item.key);
        else if (item.kind === "widget") { const t = grid.tileItem(item.key); if (t) t.activate(); }
        else { const app = grid.appNamed(item.id); if (app) grid.opened(app); }
    }
    function tileItem(key) {
        for (let i = 0; i < tiles.count; i++) { const t = tiles.itemAt(i); if (t && t.item.key === key) return t; }
        return null;
    }
    // One plain list of what shows, for tests and for people who can't see it
    function describe(): string {
        const out = [];
        for (let i = 0; i < grid.items.length; i++) { const t = grid.items[i]; out.push(t.kind + ":" + grid.nameOf(t) + "@" + t.page + "," + t.x + "," + t.y + " " + t.w + "x" + t.h); }
        return "page " + (grid.page + 1) + " of " + grid.pages + "; " + out.join("; ") + (grid.dockMost > 0 ? "; dock:" + grid.dock.join(",") : "");
    }

    // ---- Pages ---------------------------------------------------------
    Item {
        id: sheet
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: grid.rows * grid.cellHigh
        clip: true
        Item {
            id: strip
            property real pull: 0
            width: sheet.width * grid.pages
            height: sheet.height
            x: -grid.page * sheet.width + strip.pull
            Behavior on x { enabled: hand.how !== "swipe"; NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }

            // The cells, while something is being moved
            Repeater {
                model: grid.dragKey !== "" || grid.movingKey !== "" || handles.to ? grid.across * grid.rows : 0
                delegate: Rectangle {
                    required property int index
                    visible: !Rules.isBlocked(grid.blocked, index % grid.across, Math.floor(index / grid.across), 1, 1)
                    x: grid.page * sheet.width + (index % grid.across) * grid.cellWidth + Theme.space1
                    y: Math.floor(index / grid.across) * grid.cellHigh + Theme.space1
                    width: grid.cellWidth - Theme.space2
                    height: grid.cellHigh - Theme.space2
                    radius: Theme.radiusLg
                    color: "transparent"
                    border.width: 1
                    border.color: Theme.alpha(Theme.c.fg, 0.16)
                }
            }
            // Where the tile being dragged would land
            Rectangle {
                visible: grid.dragKey !== "" && (grid.dropX >= 0)
                x: grid.page * sheet.width + grid.dropX * grid.cellWidth + Theme.space1
                y: grid.dropY * grid.cellHigh + Theme.space1
                width: grid.dropW * grid.cellWidth - Theme.space2
                height: grid.dropH * grid.cellHigh - Theme.space2
                radius: Theme.radiusLg
                color: Theme.alpha(Theme.c.accent, grid.joining ? Theme.pressAlpha : Theme.selectedAlpha)
                border.width: 1
                border.color: Theme.c.accent
            }
            Repeater {
                id: tiles
                model: grid.items
                delegate: HomeTile {
                    required property var modelData
                    item: modelData
                    home: grid
                    x: grid.dragKey === modelData.key ? grid.page * sheet.width + grid.dragX : modelData.page * sheet.width + modelData.x * grid.cellWidth
                    y: grid.dragKey === modelData.key ? grid.dragY : modelData.y * grid.cellHigh
                    width: modelData.w * grid.cellWidth
                    height: modelData.h * grid.cellHigh
                    lifted: grid.dragKey === modelData.key
                    picked: grid.byKeys && keysPlace.activeFocus && grid.selected === modelData.key
                    moving: grid.movingKey === modelData.key
                    z: grid.dragKey === modelData.key ? 2 : 1
                    visible: Math.abs(modelData.page - grid.page) <= 1 || grid.dragKey === modelData.key
                }
            }
        }
    }

    // Pages as dots; the list of them is for the keyboard too
    Row {
        id: dots
        anchors.horizontalCenter: parent.horizontalCenter
        // Over the dock, or at the bottom where there is none
        y: grid.height - dockBar.height - (grid.dockMost > 0 ? grid.dockGap : 0) - height
        height: Theme.space4
        spacing: Theme.space2
        visible: grid.pages > 1
        Repeater {
            model: grid.pages
            delegate: Rectangle {
                required property int index
                width: index === grid.page ? Theme.space4 : Theme.space2
                height: Theme.space2
                radius: height / 2
                color: index === grid.page ? Theme.c.fg : Theme.alpha(Theme.c.fg, 0.35)
                Accessible.role: Accessible.PageTab
                Accessible.name: "Page " + (index + 1) + " of " + grid.pages
                Accessible.onPressAction: grid.page = index
            }
        }
    }

    // ---- The dock ------------------------------------------------------
    Rectangle {
        id: dockBar
        visible: grid.dockMost > 0
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: grid.dockInset
        anchors.rightMargin: grid.dockInset
        height: visible ? grid.dockHeight : 0
        radius: grid.dockRadius
        color: grid.overDock ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : grid.dockColor
        border.width: grid.overDock || grid.dockLine ? 1 : 0
        border.color: grid.overDock ? Theme.c.accent : Theme.c.border
        Repeater {
            model: grid.dock
            delegate: Item {
                id: slot
                required property string modelData
                required property int index
                readonly property var app: grid.appNamed(slot.modelData)
                readonly property string title: slot.app ? slot.app.name : slot.modelData
                width: grid.slotW
                height: dockBar.height
                x: grid.dockX(slot.index)
                visible: grid.dragKey !== "dock:" + slot.modelData
                Behavior on x { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                objectName: "home-dock-" + slot.modelData
                Accessible.role: Accessible.Button
                Accessible.name: slot.title + ((grid.badges[slot.modelData] || 0) > 0 ? ", " + grid.badges[slot.modelData] + " new" : grid.badges[slot.modelData] ? ", new" : "")
                Accessible.onPressAction: if (slot.app) grid.opened(slot.app)
                Rectangle {
                    visible: grid.byKeys && keysPlace.activeFocus && grid.selected === "dock:" + slot.modelData
                    anchors.fill: parent
                    anchors.margins: Theme.space1 / 2
                    radius: Theme.radiusLg
                    color: "transparent"
                    border.width: Theme.focusWidth
                    border.color: Theme.focusRing
                }
                HomeFace { visible: !!grid.face; anchors.horizontalCenter: parent.horizontalCenter; y: Math.round((parent.height - height) / 2); width: parent.width; home: grid; app: slot.app; badge: grid.badges[slot.modelData] || 0; bare: true; pressed: grid.pressedKey === "dock:" + slot.modelData }
                HomeIcon { visible: !grid.face; anchors.centerIn: parent; app: slot.app; size: 48 }
                Rectangle { visible: !grid.face && (grid.badges[slot.modelData] || 0) > 0; x: parent.width / 2 + 16; y: 14; width: Theme.space3; height: width; radius: width / 2; color: Theme.c.accent }
            }
        }
    }
    // An app on its way from the dock has no tile of its own yet
    HomeIcon {
        visible: grid.dragKey.indexOf("dock:") === 0
        app: visible ? grid.appNamed(grid.dragKey.slice(5)) : null
        size: 52
        x: grid.dragX
        y: grid.dragY
        z: 3
        opacity: 0.86
    }

    // ---- The hand ------------------------------------------------------
    property string dragKey: ""
    property real dragX: 0             // where the lifted tile is on the page
    property real dragY: 0
    property int dropX: -1
    property int dropY: -1
    property int dropW: 1
    property int dropH: 1
    property bool joining: false
    property bool overDock: false
    readonly property real slotW: dockBar.width / Math.max(1, grid.dockMost)
    // The places a hole leaves in the dock, counted from the left; null when it is whole
    readonly property var dockSlots: {
        const near = grid.dockMost > 0 ? grid.holes.filter(o => o.width > 0 && o.y < dockBar.y + dockBar.height && o.y + o.height > dockBar.y && o.x < dockBar.x + dockBar.width && o.x + o.width > dockBar.x) : [];
        if (near.length === 0) return null;
        const out = [];
        for (let i = 0; i < grid.dockMost; i++) { const x = dockBar.x + i * grid.slotW; if (!near.some(o => o.x < x + grid.slotW && o.x + o.width > x)) out.push(i); }
        return out;
    }
    readonly property int dockRoom: grid.dockSlots ? grid.dockSlots.length : grid.dockMost
    // Whole: in the middle, side by side. With a hole: each in a place that is left
    function dockX(i) { return grid.dockSlots ? (grid.dockSlots[i] || 0) * grid.slotW : i * grid.slotW + (dockBar.width - grid.dock.length * grid.slotW) / 2; }
    function dockPlace(x) {
        if (!grid.dockSlots) return Math.round((x - dockBar.x - (dockBar.width - grid.dock.length * grid.slotW) / 2) / grid.slotW - 0.5);
        const at = Math.floor((x - dockBar.x) / grid.slotW);
        let n = 0;
        while (n < grid.dockSlots.length && grid.dockSlots[n] < at) n++;
        return n;
    }
    function inDock(y) { return grid.dockMost > 0 && y >= dockBar.y - Theme.space2; }
    function aim(x, y) {
        const fromDock = grid.dragKey.indexOf("dock:") === 0;
        const it = fromDock ? { kind: "app", w: 1, h: 1 } : grid.tileNamed(grid.dragKey);
        if (!it) return;
        grid.dragX = x - hand.gripX;
        grid.dragY = y - hand.gripY;
        grid.overDock = grid.inDock(y) && it.kind === "app";
        if (grid.overDock) { grid.dropX = -1; grid.joining = false; turn.way = 0; turn.stop(); return; }
        const cx = Math.floor(x / grid.cellWidth), cy = Math.floor(y / grid.cellHigh);
        const under = Rules.at(grid.items, grid.page, cx, cy);
        // The middle of an app is a folder, its edge is a place beside it
        const inX = x / grid.cellWidth - cx, inY = y / grid.cellHigh - cy;
        grid.joining = !!under && inX > 0.2 && inX < 0.8 && inY > 0.15 && inY < 0.85 && (fromDock ? under.kind !== "widget" : Rules.canJoin(grid.items, grid.dragKey, under.key));
        grid.dropW = grid.joining ? under.w : it.w;
        grid.dropH = grid.joining ? under.h : it.h;
        grid.dropX = grid.joining ? under.x : Math.max(0, Math.min(grid.across - it.w, fromDock ? cx : Math.round(grid.dragX / grid.cellWidth)));
        grid.dropY = grid.joining ? under.y : Math.max(0, Math.min(grid.rows - it.h, fromDock ? cy : Math.round(grid.dragY / grid.cellHigh)));
        // Nowhere to put it down: it goes back to where it was
        if (!grid.joining && Rules.isBlocked(grid.blocked, grid.dropX, grid.dropY, grid.dropW, grid.dropH)) grid.dropX = -1;
        const edge = x < grid.cellWidth * 0.25 ? -1 : x > grid.width - grid.cellWidth * 0.25 ? 1 : 0;
        if (edge !== turn.way) { turn.way = edge; if (edge === 0) turn.stop(); else turn.restart(); }
    }
    function drop(x) {
        const key = grid.dragKey, into = grid.overDock;
        turn.stop();
        turn.way = 0;
        grid.dragKey = "";
        grid.overDock = false;
        if (key.indexOf("dock:") === 0) { grid.dropFromDock(key.slice(5), x, into); grid.joining = false; grid.dropX = -1; return; }
        const it = grid.tileNamed(key);
        if (!it) return;
        if (into) { grid.keep(Rules.remove(grid.items, key), Rules.dockPut(grid.dock, it.id, grid.dockPlace(x), grid.dockRoom)); return; }
        if (grid.joining) {
            const onto = Rules.at(grid.items, grid.page, grid.dropX, grid.dropY);
            if (onto) grid.keep(Rules.join(grid.items, key, onto.key, "Folder"));
        } else grid.keep(Rules.settle(grid.items, key, grid.page, grid.dropX, grid.dropY, it.w, it.h, grid.across, grid.rows, grid.blocked));
        grid.joining = false;
        grid.dropX = -1;
    }
    function dropFromDock(id, x, into) {
        const left = Rules.dockTake(grid.dock, id);
        if (into) { grid.keep(grid.items, Rules.dockPut(grid.dock, id, grid.dockPlace(x), grid.dockRoom)); return; }
        if (grid.dropX < 0) return;
        // First a tile somewhere, then to where it was let go
        const added = Rules.add(grid.items, { kind: "app", id: id, w: 1, h: 1 }, grid.across, grid.rows, grid.page, grid.blocked);
        if (added === null) return;
        const key = added[added.length - 1].key;
        const onto = grid.joining ? Rules.at(grid.items, grid.page, grid.dropX, grid.dropY) : null;
        grid.keep(onto ? Rules.join(added, key, onto.key, "Folder") : Rules.settle(added, key, grid.page, grid.dropX, grid.dropY, 1, 1, grid.across, grid.rows, grid.blocked), left);
    }
    Timer {
        id: turn
        property int way: 0
        interval: 600
        repeat: true
        onTriggered: grid.page = Math.max(0, Math.min(grid.pages - 1, grid.page + turn.way))
    }
    Timer {
        id: hold
        interval: 450
        onTriggered: {
            hand.how = "held";
            if (hand.key !== "") { grid.selected = hand.key; handles.key = grid.tileNamed(hand.key) ? hand.key : ""; menu.show(hand.key, hand.fromX, hand.fromY); }
            else menu.show("", hand.fromX, hand.fromY);
        }
    }
    MouseArea {
        id: hand
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        property string how: ""         // "", held, drag, swipe
        property string key: ""
        property real fromX: 0
        property real fromY: 0
        property real gripX: 0
        property real gripY: 0
        onPressed: m => {
            const low = grid.inDock(m.y), place = low ? grid.dockPlace(m.x) : -1;
            const under = low ? null : Rules.at(grid.items, grid.page, Math.floor(m.x / grid.cellWidth), Math.floor(m.y / grid.cellHigh));
            grid.byKeys = false;
            hand.how = "";
            hand.key = under ? under.key : place >= 0 && place < grid.dock.length ? "dock:" + grid.dock[place] : "";
            hand.fromX = m.x; hand.fromY = m.y;
            hand.gripX = under ? m.x - under.x * grid.cellWidth : 26;
            hand.gripY = under ? m.y - under.y * grid.cellHigh : 26;
            grid.finishMoving(true);
            // A tap beside a tile with handles only puts them away
            if (handles.key !== "") { handles.key = ""; hand.how = "gone"; return; }
            if (m.button === Qt.RightButton) { hand.how = "held"; grid.selected = hand.key; handles.key = grid.tileNamed(hand.key) ? hand.key : ""; menu.show(hand.key, m.x, m.y); }
            else hold.restart();
        }
        onPositionChanged: m => {
            const dx = m.x - hand.fromX, dy = m.y - hand.fromY;
            if (hand.how === "drag") { grid.aim(m.x, m.y); return; }
            if (hand.how === "gone" || hand.how === "up") return;
            if (hand.how === "swipe") { strip.pull = grid.pages > 1 ? dx : 0; return; }
            if (Math.abs(dx) + Math.abs(dy) < 14) return;
            hold.stop();
            // A finger has to hold first, or no page could be turned; a mouse takes a tile right away
            if (hand.key !== "" && (hand.how === "held" || !Theme.phone)) { handles.key = ""; menu.close(); hand.how = "drag"; grid.dragKey = hand.key; grid.aim(m.x, m.y); }
            else if (hand.how === "" && Math.abs(dx) > Math.abs(dy)) hand.how = "swipe";
            else if (hand.how === "") hand.how = "up";
        }
        onReleased: m => {
            hold.stop();
            const dx = m.x - hand.fromX, dy = m.y - hand.fromY, how = hand.how;
            hand.how = "";
            if (how === "drag") grid.drop(m.x);
            else if (how === "swipe") {
                strip.pull = 0;
                const next = grid.page + (dx < 0 ? 1 : -1);
                if (Math.abs(dx) > 60 && next >= 0 && next < grid.pages) grid.page = next;
                else if (Theme.phone && !Theme.phoneIos && dx < -60 && next === grid.pages && !grid.spare) { grid.spare = true; grid.page = next; }
                else grid.swiped(dx, -dy);
            } else if (how === "" || how === "up") {
                if (Math.abs(dy) > 60 && Math.abs(dx) < Math.abs(dy)) grid.swiped(dx, -dy);
                else if (Math.abs(dx) + Math.abs(dy) < 14 && hand.key !== "") grid.openKey(hand.key);
            }
        }
        onCanceled: { hand.how = ""; grid.letGo(); }
    }

    // ---- Keys ----------------------------------------------------------
    property string selected: ""
    property bool byKeys: false        // the ring is for who uses them
    property string movingKey: ""      // the arrow keys move this one
    property var beforeMoving: null
    // The tiles' own place for the keyboard: a scope hands it to whatever had it last, even a closed menu
    Item {
        id: keysPlace
        focus: true
        activeFocusOnTab: !grid.covers      // Tab stays in an open folder
        onActiveFocusChanged: if (activeFocus && !grid.isThere(grid.selected)) grid.select(0, 0)
        Keys.onPressed: ev => grid.pressed(ev)
    }
    function takeKeys() { keysPlace.forceActiveFocus(); }
    function startMoving(key) { grid.selected = key; grid.movingKey = key; grid.beforeMoving = { items: grid.items, saved: grid.saved }; grid.takeKeys(); }
    function finishMoving(yes) {
        if (grid.movingKey === "") return;
        if (!yes) grid.keep(grid.beforeMoving.items, undefined, grid.beforeMoving.saved);
        grid.movingKey = "";
        grid.beforeMoving = null;
    }
    function isThere(key) { return key.indexOf("dock:") === 0 ? grid.dock.indexOf(key.slice(5)) >= 0 : !!grid.tileNamed(key); }
    // Along the dock, and up from it to the lowest tile above
    function selectFromDock(dx, dy) {
        const at = grid.dock.indexOf(grid.selected.slice(5));
        if (dx !== 0) { const to = grid.dock[at + dx]; if (to !== undefined) grid.selected = "dock:" + to; return; }
        if (dy > 0) return;
        const across = (at + 0.5) / grid.dock.length * grid.across;
        let best = null, least = 1e9;
        for (let i = 0; i < grid.items.length; i++) {
            const t = grid.items[i];
            if (t.page !== grid.page) continue;
            const far = (grid.rows - t.y - t.h) * 100 + Math.abs(t.x + t.w / 2 - across);
            if (far < least) { least = far; best = t; }
        }
        if (best) grid.selected = best.key;
    }
    // The nearest tile in a direction; the first on the page for (0, 0). Below the last row is the dock
    function select(dx, dy) {
        if (grid.selected.indexOf("dock:") === 0 && grid.isThere(grid.selected)) { grid.selectFromDock(dx, dy); return; }
        const from = grid.tileNamed(grid.selected);
        let best = null, least = 1e9;
        for (let i = 0; i < grid.items.length; i++) {
            const t = grid.items[i];
            if (from && dx !== 0 && t.key === from.key) continue;
            const x = t.page * grid.across + t.x, y = t.y;
            let far = 0;
            if (!from || (dx === 0 && dy === 0)) { if (t.page !== grid.page) continue; far = y * grid.across + x; }
            else {
                const ax = x - (from.page * grid.across + from.x), ay = y - from.y;
                if (dx * ax + dy * ay <= 0 || (dy !== 0 && t.page !== from.page)) continue;
                far = Math.abs(ax) * (dx !== 0 ? 1 : 3) + Math.abs(ay) * (dy !== 0 ? 1 : 3);
            }
            if (far < least) { least = far; best = t; }
        }
        if (best) { grid.selected = best.key; grid.page = best.page; }
        else if (grid.dock.length > 0 && (dy > 0 || !from)) grid.selected = "dock:" + grid.dock[from ? Math.min(grid.dock.length - 1, Math.floor((from.x + from.w / 2) / grid.across * grid.dock.length)) : 0];
    }
    function pressed(ev) {
        grid.byKeys = true;
        const dx = ev.key === Qt.Key_Left ? -1 : ev.key === Qt.Key_Right ? 1 : 0;
        const dy = ev.key === Qt.Key_Up ? -1 : ev.key === Qt.Key_Down ? 1 : 0;
        if (grid.movingKey !== "") {
            if (dx || dy) {
                if (grid.keep(Rules.step(grid.items, grid.movingKey, dx, dy, grid.across, grid.rows, grid.blocked))) grid.page = grid.tileNamed(grid.movingKey).page;
            } else if (Theme.isActivate(ev)) grid.finishMoving(true);
            else if (ev.key === Qt.Key_Escape) grid.finishMoving(false);
            else return;
        } else if (dx || dy) grid.select(dx, dy);
        else if (ev.key === Qt.Key_PageDown) grid.page = Math.min(grid.pages - 1, grid.page + 1);
        else if (ev.key === Qt.Key_PageUp) grid.page = Math.max(0, grid.page - 1);
        else if (Theme.isActivate(ev)) grid.openKey(grid.selected);
        else if (ev.key === Qt.Key_Menu || (ev.key === Qt.Key_F10 && (ev.modifiers & Qt.ShiftModifier))) grid.menuFor(grid.selected);
        else return;
        ev.accepted = true;
    }
    function menuFor(key) {
        const it = grid.tileNamed(key);
        if (it) menu.show(key, (it.x + it.w / 2) * grid.cellWidth, (it.y + it.h / 2) * grid.cellHigh);
        else if (key.indexOf("dock:") === 0 && grid.isThere(key)) menu.show(key, dockBar.x + (grid.dock.indexOf(key.slice(5)) + 0.5) / grid.dock.length * dockBar.width, dockBar.y);
        else menu.show("", grid.width / 2, grid.height / 3);
    }

    readonly property alias menu: menu
    Text {
        visible: grid.spare && grid.page >= Rules.pageCount(grid.items) && !grid.covers && grid.dragKey === ""
        anchors.horizontalCenter: parent.horizontalCenter
        y: Math.round(parent.height / 3)
        width: parent.width - 48
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        text: "A new screen. Hold here to add apps and widgets"
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    // Something of the grid's lies over everything: the page keeps its own buttons under it then
    readonly property bool covers: menu.visible || folder.visible || chooser.visible || screens.visible || sizes.visible
    readonly property alias folder: folder
    readonly property alias chooser: chooser
    // They lie over the whole page the grid is on, not only over the grid: a tap anywhere beside them closes them
    HomeFolder { id: folder; home: grid; x: -grid.pageX; y: -grid.pageY; width: grid.pageWidth; height: grid.pageHeight; z: 10 }
    HomeAdd { id: chooser; home: grid; x: -grid.pageX; y: -grid.pageY; width: grid.pageWidth; height: grid.pageHeight; z: 11 }
    HomeScreens { id: screens; home: grid; x: -grid.pageX; y: -grid.pageY; width: grid.pageWidth; height: grid.pageHeight; z: 11 }
    readonly property alias screens: screens
    HomeSizes { id: sizes; home: grid; x: -grid.pageX; y: -grid.pageY; width: grid.pageWidth; height: grid.pageHeight; z: 11 }
    readonly property alias sizes: sizes
    HomeMenu { id: menu; home: grid; x: -grid.pageX; y: -grid.pageY; width: grid.pageWidth; height: grid.pageHeight; z: 12 }
    HomeHandles { id: handles; home: grid; anchors.fill: parent; z: 13 }
    readonly property alias handles: handles

    Accessible.role: Accessible.Pane
    Accessible.name: "Home, page " + (grid.page + 1) + " of " + grid.pages
}
