import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.home
import qs.theme
import "AndroidWords.js" as Words

// Home: the clock in the OSmund ring, your apps, and the search box that opens the same menu as
// Super+Space on the desktop. Swipe up for all apps, down for quick settings.
Item {
    id: home
    objectName: "home-screen"
    Accessible.role: Accessible.Pane
    Accessible.name: "Home"
    property var actions: null         // LauncherActions: favourites and recent apps
    property var badges: ({})          // new things to see, by app
    property bool awake: true          // on the screen, with nothing over it
    // From the search box down everything has to work, and it can't go round a patch: how tall that is
    readonly property int buttonsTall: Math.round(home.height - searchBox.y) + 8
    signal search()
    signal talk()
    signal allApps()
    signal pullDown()
    signal openApp(string id)
    signal appAsked(string id, string what)
    signal appLaunched(string id, string command)
    signal menuRequested(string id)    // an app held in the list of all apps
    signal uninstallRequested(string id, string name)

    property int barH: 0               // the status bar and the navigation bar lie over the wallpaper
    property int navH: 0

    // Favourites first, then the most used, then by name
    readonly property var builtIn: [
        { id: "dialer", name: "Phone", glyph: "phone" },
        { id: "messages", name: "Messages", glyph: "chat" },
        { id: "contacts", name: "Contacts", glyph: "user" },
        { id: "ai", name: "OSmund AI", glyph: "spark" },
        { id: "camera", name: "Camera", glyph: "camera" },
        { id: "clock", name: "Clock", glyph: "clock" },
        { id: "settings", name: "Settings", glyph: "settings" },
        { id: "terminal", name: "Terminal", glyph: "terminal" },
        { id: "files", name: "Files", glyph: "folder" },
        { id: "tailscale", name: "Tailscale", icon: "/usr/share/osmund/mobile/tailscale.png", own: true }
    ].concat(home.everyday)
    // These start on the second screen of home, and never take the place of what people had on the first
    readonly property var everyday: [
        { id: "photos", name: "Photos", glyph: "photos" },
        { id: "calendar", name: "Calendar", glyph: "calendar" },
        { id: "notes", name: "Notes", glyph: "note" },
        { id: "weather", name: "Weather", glyph: "suncloud" },
        { id: "calculator", name: "Calculator", glyph: "calculator" }
    ]
    // OSmund's own apps first, then every installed Linux app
    readonly property var allAppsList: {
        const own = ["foot", "footclient", "foot-server", "thunar", "thunar-bulk-rename", "thunar-settings"];
        const all = DesktopEntries.applications.values.filter(a => a && !a.noDisplay && own.indexOf(String(a.id).toLowerCase()) < 0)
            // A name from an APK is a stranger's: shown short, and without tricks
            .map(a => String(a.id).indexOf("android.") !== 0 ? a : { id: String(a.id), name: Words.nameOf(a), icon: a.icon, execString: "", categories: a.categories, android: true });
        const favs = home.actions ? home.actions.favs : [], recent = home.actions ? home.actions.recent : ({});
        const first = ["firefox", "zen", "claude-code", "t3-code", "x"];
        const rank = a => first.indexOf(String(a.id)) >= 0 ? 2e6 - first.indexOf(String(a.id)) : favs.indexOf("app:" + a.id) >= 0 ? 1e6 - favs.indexOf("app:" + a.id) : recent[a.id] ? recent[a.id].n : 0;
        return home.builtIn.concat(all.slice().sort((a, b) => rank(b) - rank(a) || a.name.localeCompare(b.name)));
    }
    // What is on home is the grid's to know (home/HomeGrid.qml)
    function onHome(id) { return grid.isOnHome(id); }
    function appNamed(id) { return home.allAppsList.find(a => String(a.id) === id) || null; }
    function add(id) { return grid.addApp(id); }      // false when home is full
    function remove(id) { grid.removeApp(id); }
    readonly property alias grid: grid
    // An app of ours that came after someone had arranged home is put there once. Taken off, it stays off
    FileView {
        id: came
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/home-came.json"
        printErrors: false
        atomicWrites: true
        onLoaded: home.cameRead = true
        onLoadFailed: home.cameRead = true
    }
    property bool cameRead: false
    Timer {
        interval: 400
        running: home.cameRead && grid.ready && !home.cameDone
        onTriggered: {
            home.cameDone = true;
            let had = [];
            try { had = JSON.parse(came.text()); } catch (e) {}
            const fresh = ["ai"].concat(home.everyday.map(a => a.id)).filter(id => had.indexOf(id) < 0);
            if (fresh.length === 0) return;
            // Without room on home an app is still in the list of all apps
            if (grid.changed) for (const id of fresh) if (!grid.isOnHome(id)) grid.addApp(id);
            came.setText(JSON.stringify(had.concat(fresh)));
        }
    }
    property bool cameDone: false
    function cancel() { return grid.cancel(); }       // Back and Home: a drag or menu under way
    function describe() { return grid.describe() + "; menu " + grid.menu.describe(); }
    readonly property var usualDock: Theme.phoneOsmund ? [] : home.builtIn.filter(a => a.id !== "ai").slice(0, Theme.phoneDockApps).map(a => a.id)
    // Until someone changes it: iOS with its two cards on top, Android with the date there and the apps at the thumb
    readonly property var usual: {
        const ids = home.allAppsList.map(a => String(a.id)).filter(id => home.usualDock.indexOf(id) < 0 && !home.everyday.some(e => e.id === id)).slice(0, Theme.phoneUsualApps - home.usualDock.length);
        const more = home.everyday.map((a, n) => ({ kind: "app", id: a.id, page: 1, x: n % Theme.phoneColumns, y: Math.floor(n / Theme.phoneColumns) }));
        if (Theme.phoneIos) return [{ kind: "widget", id: "today", page: 0, x: 0, y: 0, w: 2, h: 2 }, { kind: "widget", id: "analog", page: 0, x: 2, y: 0, w: 2, h: 2 }].concat(ids, more);
        if (Theme.phoneAndroid) return [{ kind: "widget", id: "date", page: 0, x: 0, y: 0, w: 3, h: 1 }].concat(ids.map((id, n) => ({ kind: "app", id: id, page: 0, x: n % 5, y: -1 })), more);
        // OSmund: the clock in the ring, and the apps in three rows at the thumb
        const above = grid.usualSize.rows - 3;
        const apps = ids.map((id, n) => ({ kind: "app", id: id, page: 0, x: n % 4, y: Math.floor(n / 4) - Math.min(3, grid.usualSize.rows) }));
        return above < 1 ? apps.concat(more) : [{ kind: "widget", id: "bigclock", page: 0, x: 0, y: 0, w: 4, h: Math.min(3, above) }].concat(apps, more);
    }
    // OSmund and Android: up for every app. iOS: down to search, left for the App Library.
    function swiped(across, up) {
        const flat = Math.abs(across) > Math.abs(up);
        if (!Theme.phoneIos) { if (!flat && up > 60) home.allApps(); }
        else if (flat && across < -60) home.allApps();
        else if (!flat && up < -60) home.search();
    }
    function launch(a) {
        if (!a) return;
        if (a.glyph || a.own) { home.openApp(a.id); return; }
        if (home.actions) home.actions.remember(a.id);
        // The command from the app's own file, without the marks that stand for files to open
        home.appLaunched(String(a.id), String(a.execString || "").replace(/%[a-zA-Z]/g, "").trim());
    }

    PhoneBackdrop {
        id: back
        anchors.fill: parent
    }

    // Beside the grid: the wallpaper above it in the OSmund style
    MouseArea {
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        onPressed: m => { fromX = m.x; fromY = m.y; holdHome.restart(); }
        onPositionChanged: m => { if (Math.abs(m.x - fromX) + Math.abs(m.y - fromY) > 20) holdHome.stop(); }
        onCanceled: holdHome.stop()
        onReleased: m => { holdHome.stop(); home.swiped(m.x - fromX, fromY - m.y); }
    }
    Timer { id: holdHome; interval: 450; onTriggered: grid.menuFor("") }

    HomeGrid {
        id: grid
        z: grid.covers || grid.dragKey !== "" ? 2 : 0
        form: "phone"
        awake: home.awake
        over: home
        overTop: home.barH
        overBottom: home.navH
        // A dead patch or a line across: no tile lies on it, and what is arranged then is apart from the usual. Spots and
        // upright lines stay, a tile works with one of those on it
        holes: {
            const out = [], all = DisplaySafeArea.pieces, x = DisplaySafeArea.left + grid.x, y = DisplaySafeArea.top + grid.y;
            for (let i = 0; i < all.length; i++) {
                if (all[i].kind === "line") out.push({ x: 0, y: all[i].round.y - y - 2, width: grid.width, height: all[i].round.height + 4 });
                if (all[i].kind === "patch") for (let k = 0; k < all[i].rects.length; k++) { const r = all[i].rects[k]; out.push({ x: r.x - x, y: r.y - y, width: r.width, height: r.height }); }
            }
            return out;
        }
        screenName: Theme.phoneId + (grid.holes.length > 0 ? "@patch" : DisplaySafeArea.partH < DisplaySafeArea.screenH ? "@part" : "")
        apps: home.allAppsList
        usual: home.usual
        badges: home.badges
        columns: Theme.phoneColumns
        cellHeight: Theme.phoneCellH
        face: Component { PhoneAppIcon { passive: true } }
        dockMost: Theme.phoneDockApps
        usualDock: home.usualDock
        x: 12
        width: parent.width - 24
        // All there is between the top bar and the search box or the dock. OSmund's rows count from the thumb up
        readonly property int areaTop: home.barH + 8
        readonly property int areaEnd: Theme.phoneIos ? home.height - home.navH - 4 : searchBox.y - (Theme.phoneOsmund ? 14 : 16)
        fullHeight: grid.areaEnd - grid.areaTop
        height: Theme.phoneOsmund ? grid.snug(grid.areaEnd - grid.areaTop) : grid.areaEnd - grid.areaTop
        y: grid.areaEnd - grid.height
        // Before it filled the page there were three rows under the clock; fewer or more in a part of a screen
        lowRows: !Theme.phoneOsmund ? 0 : DisplaySafeArea.low ? Math.max(1, Math.floor((searchBox.y - 162) / Theme.phoneCellH)) : 3
        lowWidget: Theme.phoneOsmund && !DisplaySafeArea.low ? "bigclock" : ""
        // iOS: on a glass shelf with the search button above it. Android: straight on the wallpaper
        dockInset: 0
        dockHeight: Theme.phoneIos ? 108 : Theme.phonePlate + 8
        dockGap: Theme.phoneIos ? 48 : Theme.space2
        dockRadius: Theme.phoneIos ? 36 : Theme.radiusLg
        dockLine: false
        dockColor: Theme.phoneIos ? (Theme.dark ? Qt.rgba(0.32, 0.33, 0.38, 0.55) : Qt.rgba(1, 1, 1, 0.5)) : "transparent"
        emptyRows: [{ id: "settings", name: "Settings" }]
        onEmptyChosen: id => home.openApp(id)
        onOpened: app => home.launch(app)
        onAppAsked: (id, what) => home.appAsked(id, what)
        onUninstallRequested: app => home.uninstallRequested(String(app.id), app.name)
        onSwiped: (across, up) => home.swiped(across, up)
    }

    Rectangle {
        id: searchBox
        objectName: "home-search"
        Accessible.role: Accessible.Button
        Accessible.name: "Search everything"
        Accessible.onPressAction: home.search()
        anchors.horizontalCenter: parent.horizontalCenter
        y: parent.height - home.navH - height - (Theme.phoneIos ? 122 : 20)
        width: Theme.phoneIos ? 136 : parent.width - 40
        height: Theme.phoneIos ? 34 : 56
        radius: Theme.phoneOsmund ? Theme.radiusLg : height / 2
        color: Theme.phoneIos ? (Theme.dark ? Qt.rgba(0.32, 0.33, 0.38, 0.55) : Qt.rgba(1, 1, 1, 0.5)) : Theme.phoneAndroid ? Theme.c.surface : Theme.alpha(Theme.c.bg, 0.86)
        border.width: Theme.phoneOsmund ? 1 : 0
        border.color: searchMa.pressed ? Theme.c.accent : Theme.c.border
        Row {
            y: Math.round((parent.height - height) / 2)
            x: Theme.phoneIos ? 16 : 18
            spacing: Theme.phoneIos ? 5 : 12
            Glyph { name: "search"; size: Theme.phoneIos ? 15 : 22; ink: Theme.phoneOsmund ? Theme.c.muted : Theme.c.fg; anchors.verticalCenter: parent.verticalCenter }
            Text { text: Theme.phoneIos ? "Search" : Theme.phoneAndroid ? "Search" : "Search everything"; color: Theme.phoneIos ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.phoneIos ? Theme.textSm : Theme.text; anchors.verticalCenter: parent.verticalCenter }
        }
        MouseArea { id: searchMa; anchors.fill: parent; onReleased: home.search() }
        Item {
            objectName: "home-assistant"
            Accessible.role: Accessible.Button
            Accessible.name: "Assistant"
            Accessible.onPressAction: home.talk()
            anchors.right: parent.right
            width: Theme.phoneIos ? 46 : 56
            height: parent.height
            Glyph { anchors.centerIn: parent; name: "mic"; size: Theme.phoneIos ? 16 : 20; ink: talkMa.pressed ? Theme.c.accent : Theme.c.fg }
            MouseArea { id: talkMa; anchors.fill: parent; onClicked: home.talk() }
        }
    }
}
