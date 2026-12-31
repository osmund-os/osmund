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
    readonly property int rows: Math.max(1, Math.floor((height - dots.height - dockBar.height) / cellHeight))
    readonly property real cellWidth: width / columns
    property var apps: []              // { id, name, icon or glyph }, every app there is
    property var usual: []             // ids shown until someone changes something
    property var badges: ({})          // new things to see, by app
    property bool canUninstall: true
    property int dockMost: 0           // how many apps the row at the bottom holds; 0 for none
    property var usualDock: []
    signal opened(var app)
    signal uninstallRequested(var app)
    signal swipedUp()
    signal emptyHeld(real x, real y)   // an empty part was held: the page may have more to offer than this menu

    // ---- What is where -------------------------------------------------
    property var items: []
    property var dock: []
    property bool ready: false
    property bool changed: false       // someone arranged it: kept in the file from then on
    property int page: 0
    readonly property int pages: Math.max(Rules.pageCount(grid.items), grid.dragKey !== "" ? Math.min(Rules.pageCount(grid.items) + 1, grid.page + 2) : 1)
    readonly property string configDir: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund"
    property bool fileRead: false
    property bool olderRead: false

    FileView {
        id: file
        path: grid.configDir + "/home-grid.json"
        printErrors: false
        atomicWrites: true
        onLoaded: { grid.fileRead = true; grid.load(); }
        onLoadFailed: { grid.fileRead = true; grid.load(); }
    }
    FileView {
        id: older
        path: grid.form === "phone" ? grid.configDir + "/home.json" : ""
        printErrors: false
        onLoaded: { grid.olderRead = true; grid.load(); }
        onLoadFailed: { grid.olderRead = true; grid.load(); }
    }
    function load() {
        if (!grid.fileRead || (grid.form === "phone" && !grid.olderRead) || grid.width <= 0 || grid.height <= 0) return;
        const row = grid.dockMost > 0 ? Rules.readDock(file.text() || "", grid.form, grid.screenName) : null;
        grid.dock = row !== null ? row.slice(0, grid.dockMost) : grid.dockMost > 0 ? grid.usualDock.slice(0, grid.dockMost) : [];
        const saved = Rules.read(file.text() || "", grid.form === "phone" ? older.text() || "" : "", grid.form, grid.screenName, grid.columns, grid.rows);
        if (saved !== null) { grid.items = saved; grid.changed = true; }
        else {
            const list = [];
            for (let i = 0; i < grid.usual.length; i++) list.push({ kind: "app", id: String(grid.usual[i]) });
            grid.items = Rules.tidy(list, grid.columns, grid.rows);
            grid.changed = false;
        }
        grid.page = Math.min(grid.page, Rules.pageCount(grid.items) - 1);
        grid.ready = true;
    }
    onUsualChanged: if (!grid.changed) grid.load()
    onColumnsChanged: grid.load()
    onRowsChanged: grid.load()
    onDockMostChanged: grid.load()

    // Null leaves everything as it was: there was no room, or it can't be done
    function keep(list, dock) {
        if (list === null || dock === null) return false;
        grid.items = Rules.closeGaps(list);
        if (dock !== undefined) grid.dock = dock;
        grid.changed = true;
        grid.page = Math.min(grid.page, Rules.pageCount(grid.items) - 1);
        const text = Rules.write(file.text() || "", grid.form, grid.screenName, grid.items, grid.dockMost > 0 ? grid.dock : null);
        if (text !== null) file.setText(text);
        return true;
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
    function addApp(id) { return grid.isOnHome(id) || grid.keep(Rules.add(grid.items, { kind: "app", id: id, w: 1, h: 1 }, grid.columns, grid.rows, grid.page)); }
    function addWidget(id) {
        const size = Widgets.sizeOf(id);
        const done = grid.keep(Rules.add(grid.items, { kind: "widget", id: id, w: size.w, h: size.h }, grid.columns, grid.rows, grid.page));
        if (done) grid.page = grid.items[grid.items.length - 1].page;
        return done;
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
        height: grid.rows * grid.cellHeight
        clip: true
        Item {
            id: strip
            property real pull: 0
            width: sheet.width * grid.pages
            height: sheet.height
            x: -grid.page * sheet.width + strip.pull
            Behavior on x { enabled: hand.how !== "swipe"; NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }

            // Where the tile being dragged would land
            Rectangle {
                visible: grid.dragKey !== "" && (grid.dropX >= 0)
                x: grid.page * sheet.width + grid.dropX * grid.cellWidth + Theme.space1
                y: grid.dropY * grid.cellHeight + Theme.space1
                width: grid.dropW * grid.cellWidth - Theme.space2
                height: grid.dropH * grid.cellHeight - Theme.space2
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
                    y: grid.dragKey === modelData.key ? grid.dragY : modelData.y * grid.cellHeight
                    width: modelData.w * grid.cellWidth
                    height: modelData.h * grid.cellHeight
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
        anchors.bottom: dockBar.top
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
        anchors.leftMargin: Theme.space2
        anchors.rightMargin: Theme.space2
        height: visible ? 88 : 0
        radius: Theme.radiusLg
        color: Theme.alpha(Theme.c.surface, grid.overDock ? 0.9 : 0.6)
        border.width: 1
        border.color: grid.overDock ? Theme.c.accent : Theme.c.border
        Repeater {
            model: grid.dock
            delegate: Item {
                id: slot
                required property string modelData
                required property int index
                readonly property var app: grid.appNamed(slot.modelData)
                readonly property string title: slot.app ? slot.app.name : slot.modelData
                width: dockBar.width / grid.dockMost
                height: dockBar.height
                x: slot.index * width + (dockBar.width - grid.dock.length * width) / 2
                visible: grid.dragKey !== "dock:" + slot.modelData
                Behavior on x { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                objectName: "home-dock-" + slot.modelData
                Accessible.role: Accessible.Button
                Accessible.name: slot.title + ((grid.badges[slot.modelData] || 0) > 0 ? ", " + grid.badges[slot.modelData] + " new" : "")
                Accessible.onPressAction: if (slot.app) grid.opened(slot.app)
                HomeIcon { anchors.centerIn: parent; app: slot.app; size: 48 }
                Rectangle { visible: (grid.badges[slot.modelData] || 0) > 0; x: parent.width / 2 + 16; y: 14; width: Theme.space3; height: width; radius: width / 2; color: Theme.c.accent }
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
    function dockPlace(x) { return Math.round((x - dockBar.x - (dockBar.width - grid.dock.length * dockBar.width / grid.dockMost) / 2) / (dockBar.width / grid.dockMost) - 0.5); }
    function inDock(y) { return grid.dockMost > 0 && y >= dockBar.y - Theme.space2; }
    function aim(x, y) {
        const fromDock = grid.dragKey.indexOf("dock:") === 0;
        const it = fromDock ? { kind: "app", w: 1, h: 1 } : grid.tileNamed(grid.dragKey);
        if (!it) return;
        grid.dragX = x - hand.gripX;
        grid.dragY = y - hand.gripY;
        grid.overDock = grid.inDock(y) && it.kind === "app";
        if (grid.overDock) { grid.dropX = -1; grid.joining = false; turn.way = 0; turn.stop(); return; }
        const cx = Math.floor(x / grid.cellWidth), cy = Math.floor(y / grid.cellHeight);
        const under = Rules.at(grid.items, grid.page, cx, cy);
        // The middle of an app is a folder, its edge is a place beside it
        const inX = x / grid.cellWidth - cx, inY = y / grid.cellHeight - cy;
        grid.joining = !!under && inX > 0.2 && inX < 0.8 && inY > 0.15 && inY < 0.85 && (fromDock ? under.kind !== "widget" : Rules.canJoin(grid.items, grid.dragKey, under.key));
        grid.dropW = grid.joining ? under.w : it.w;
        grid.dropH = grid.joining ? under.h : it.h;
        grid.dropX = grid.joining ? under.x : Math.max(0, Math.min(grid.columns - it.w, fromDock ? cx : Math.round(grid.dragX / grid.cellWidth)));
        grid.dropY = grid.joining ? under.y : Math.max(0, Math.min(grid.rows - it.h, fromDock ? cy : Math.round(grid.dragY / grid.cellHeight)));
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
        if (into) { grid.keep(Rules.remove(grid.items, key), Rules.dockPut(grid.dock, it.id, grid.dockPlace(x), grid.dockMost)); return; }
        if (grid.joining) {
            const onto = Rules.at(grid.items, grid.page, grid.dropX, grid.dropY);
            if (onto) grid.keep(Rules.join(grid.items, key, onto.key, "Folder"));
        } else grid.keep(Rules.settle(grid.items, key, grid.page, grid.dropX, grid.dropY, it.w, it.h, grid.columns, grid.rows));
        grid.joining = false;
        grid.dropX = -1;
    }
    function dropFromDock(id, x, into) {
        const left = Rules.dockTake(grid.dock, id);
        if (into) { grid.keep(grid.items, Rules.dockPut(grid.dock, id, grid.dockPlace(x), grid.dockMost)); return; }
        if (grid.dropX < 0) return;
        // First a tile somewhere, then to where it was let go
        const added = Rules.add(grid.items, { kind: "app", id: id, w: 1, h: 1 }, grid.columns, grid.rows, grid.page);
        if (added === null) return;
        const key = added[added.length - 1].key;
        const onto = grid.joining ? Rules.at(grid.items, grid.page, grid.dropX, grid.dropY) : null;
        grid.keep(onto ? Rules.join(added, key, onto.key, "Folder") : Rules.settle(added, key, grid.page, grid.dropX, grid.dropY, 1, 1, grid.columns, grid.rows), left);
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
            if (hand.key !== "") { grid.selected = hand.key; menu.show(hand.key, hand.fromX, hand.fromY); }
            else { grid.emptyHeld(hand.fromX, hand.fromY); menu.show("", hand.fromX, hand.fromY); }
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
            const under = low ? null : Rules.at(grid.items, grid.page, Math.floor(m.x / grid.cellWidth), Math.floor(m.y / grid.cellHeight));
            grid.byKeys = false;
            hand.how = "";
            hand.key = under ? under.key : place >= 0 && place < grid.dock.length ? "dock:" + grid.dock[place] : "";
            hand.fromX = m.x; hand.fromY = m.y;
            hand.gripX = under ? m.x - under.x * grid.cellWidth : 26;
            hand.gripY = under ? m.y - under.y * grid.cellHeight : 26;
            grid.finishMoving(true);
            if (m.button === Qt.RightButton) { hand.how = "held"; grid.selected = hand.key; menu.show(hand.key, m.x, m.y); }
            else hold.restart();
        }
        onPositionChanged: m => {
            const dx = m.x - hand.fromX, dy = m.y - hand.fromY;
            if (hand.how === "drag") { grid.aim(m.x, m.y); return; }
            if (hand.how === "swipe") { strip.pull = dx; return; }
            if (Math.abs(dx) + Math.abs(dy) < 14) return;
            hold.stop();
            // A finger has to hold first, or no page could be turned; a mouse takes a tile right away
            if (hand.key !== "" && (hand.how === "held" || !Theme.phone)) { menu.close(); hand.how = "drag"; grid.dragKey = hand.key; grid.aim(m.x, m.y); }
            else if (hand.how === "" && Math.abs(dx) > Math.abs(dy)) hand.how = "swipe";
        }
        onReleased: m => {
            hold.stop();
            const dx = m.x - hand.fromX, dy = m.y - hand.fromY, how = hand.how;
            hand.how = "";
            if (how === "drag") grid.drop(m.x);
            else if (how === "swipe") {
                strip.pull = 0;
                if (Math.abs(dx) > grid.cellWidth * 0.5) grid.page = Math.max(0, Math.min(grid.pages - 1, grid.page + (dx < 0 ? 1 : -1)));
            } else if (how === "") {
                if (dy < -60 && Math.abs(dx) < -dy) grid.swipedUp();
                else if (Math.abs(dx) + Math.abs(dy) < 14 && hand.key !== "") grid.openKey(hand.key);
            }
        }
        onCanceled: { hold.stop(); hand.how = ""; strip.pull = 0; turn.stop(); grid.dragKey = ""; grid.joining = false; grid.overDock = false; grid.dropX = -1; }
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
        activeFocusOnTab: true
        onActiveFocusChanged: if (activeFocus && !grid.tileNamed(grid.selected)) grid.select(0, 0)
        Keys.onPressed: ev => grid.pressed(ev)
    }
    function takeKeys() { keysPlace.forceActiveFocus(); }
    function startMoving(key) { grid.selected = key; grid.movingKey = key; grid.beforeMoving = grid.items; grid.takeKeys(); }
    function finishMoving(yes) {
        if (grid.movingKey === "") return;
        if (!yes) grid.keep(grid.beforeMoving);
        grid.movingKey = "";
        grid.beforeMoving = null;
    }
    // The nearest tile in a direction; the first on the page for (0, 0)
    function select(dx, dy) {
        const from = grid.tileNamed(grid.selected);
        let best = null, least = 1e9;
        for (let i = 0; i < grid.items.length; i++) {
            const t = grid.items[i];
            if (from && dx !== 0 && t.key === from.key) continue;
            const x = t.page * grid.columns + t.x, y = t.y;
            let far = 0;
            if (!from || (dx === 0 && dy === 0)) { if (t.page !== grid.page) continue; far = y * grid.columns + x; }
            else {
                const ax = x - (from.page * grid.columns + from.x), ay = y - from.y;
                if (dx * ax + dy * ay <= 0 || (dy !== 0 && t.page !== from.page)) continue;
                far = Math.abs(ax) * (dx !== 0 ? 1 : 3) + Math.abs(ay) * (dy !== 0 ? 1 : 3);
            }
            if (far < least) { least = far; best = t; }
        }
        if (best) { grid.selected = best.key; grid.page = best.page; }
    }
    function pressed(ev) {
        grid.byKeys = true;
        const dx = ev.key === Qt.Key_Left ? -1 : ev.key === Qt.Key_Right ? 1 : 0;
        const dy = ev.key === Qt.Key_Up ? -1 : ev.key === Qt.Key_Down ? 1 : 0;
        if (grid.movingKey !== "") {
            if (dx || dy) {
                if (grid.keep(Rules.step(grid.items, grid.movingKey, dx, dy, grid.columns, grid.rows))) grid.page = grid.tileNamed(grid.movingKey).page;
            } else if (Theme.isActivate(ev)) grid.finishMoving(true);
            else if (ev.key === Qt.Key_Escape) grid.finishMoving(false);
            else return;
        } else if (dx || dy) grid.select(dx, dy);
        else if (ev.key === Qt.Key_PageDown) grid.page = Math.min(grid.pages - 1, grid.page + 1);
        else if (ev.key === Qt.Key_PageUp) grid.page = Math.max(0, grid.page - 1);
        else if (Theme.isActivate(ev)) grid.open(grid.tileNamed(grid.selected));
        else if (ev.key === Qt.Key_Menu || (ev.key === Qt.Key_F10 && (ev.modifiers & Qt.ShiftModifier))) grid.menuFor(grid.selected);
        else return;
        ev.accepted = true;
    }
    function menuFor(key) {
        const it = grid.tileNamed(key);
        if (it) menu.show(key, (it.x + it.w / 2) * grid.cellWidth, (it.y + it.h / 2) * grid.cellHeight);
        else menu.show("", grid.width / 2, grid.height / 3);
    }

    readonly property alias menu: menu
    readonly property alias folder: folder
    readonly property alias chooser: chooser
    HomeFolder { id: folder; home: grid; anchors.fill: parent; z: 10 }
    HomeAdd { id: chooser; home: grid; anchors.fill: parent; z: 11 }
    HomeMenu { id: menu; home: grid; anchors.fill: parent; z: 12 }

    Accessible.role: Accessible.Pane
    Accessible.name: "Home, page " + (grid.page + 1) + " of " + grid.pages
}
