import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Home: the clock in the OSmund ring, your apps, and the search box that opens the same menu as
// Super+Space on the desktop. Swipe up for all apps, down for quick settings.
Item {
    id: home
    objectName: "home-screen"
    Accessible.role: Accessible.Pane
    Accessible.name: "Home"
    property var actions: null         // LauncherActions: favourites and recent apps
    property var badges: ({})          // new things to see, by app
    signal search()
    signal talk()
    signal allApps()
    signal pullDown()
    signal openApp(string id)
    signal appLaunched(string id, string command)
    signal menuRequested(string id)    // an app's id, or empty for home itself

    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string dateText: Qt.formatDate(new Date(), "dddd d MMMM")
    property int barH: 0               // the status bar and the navigation bar lie over the wallpaper
    property int navH: 0

    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: { home.timeText = Qt.formatTime(new Date(), "HH:mm"); home.dateText = Qt.formatDate(new Date(), "dddd d MMMM"); }
    }

    // Favourites first, then the most used, then by name
    readonly property var builtIn: [
        { id: "dialer", name: "Phone", glyph: "phone" },
        { id: "messages", name: "Messages", glyph: "chat" },
        { id: "contacts", name: "Contacts", glyph: "user" },
        { id: "camera", name: "Camera", glyph: "camera" },
        { id: "clock", name: "Clock", glyph: "clock" },
        { id: "settings", name: "Settings", glyph: "settings" },
        { id: "terminal", name: "Terminal", glyph: "terminal" },
        { id: "files", name: "Files", glyph: "folder" },
        { id: "tailscale", name: "Tailscale", icon: "/usr/share/osmund/mobile/tailscale.png", own: true }
    ]
    // OSmund's own apps first, then every installed Linux app
    readonly property var allAppsList: {
        const own = ["foot", "footclient", "foot-server", "thunar", "thunar-bulk-rename", "thunar-settings"];
        const all = DesktopEntries.applications.values.filter(a => a && !a.noDisplay && own.indexOf(String(a.id).toLowerCase()) < 0);
        const favs = home.actions ? home.actions.favs : [], recent = home.actions ? home.actions.recent : ({});
        const first = ["firefox", "zen", "claude-code", "t3-code", "x"];
        const rank = a => first.indexOf(String(a.id)) >= 0 ? 2e6 - first.indexOf(String(a.id)) : favs.indexOf("app:" + a.id) >= 0 ? 1e6 - favs.indexOf("app:" + a.id) : recent[a.id] ? recent[a.id].n : 0;
        return home.builtIn.concat(all.slice().sort((a, b) => rank(b) - rank(a) || a.name.localeCompare(b.name)), [{ id: "assistant", name: "Assistant", glyph: "mic" }]);
    }
    // What is on home, in order. Until someone changes it: the first apps of the list. The file is
    // {"version": 1, "items": [{"kind": "app", "id": "dialer"}]}, and kinds we don't know are kept.
    property var items: null
    FileView {
        id: itemsFile
        path: Quickshell.env("HOME") + "/.config/osmund/home.json"
        printErrors: false
        onLoaded: { try { const p = JSON.parse(text()); if (p.version === 1 && Array.isArray(p.items)) home.items = p.items; } catch (e) {} }
    }
    readonly property var apps: {
        const all = home.allAppsList;
        if (home.items === null) return all.slice(0, Theme.phoneUsualApps);
        return home.items.filter(i => i.kind === "app").map(i => all.find(a => String(a.id) === i.id)).filter(a => a).slice(0, Theme.phoneMostApps);
    }
    property string moving: ""         // the app that goes where the next tap lands
    function onHome(id) { return home.apps.some(a => String(a.id) === id); }
    function appNamed(id) { return home.allAppsList.find(a => String(a.id) === id) || null; }
    function keepItems(list) { home.items = list; itemsFile.setText(JSON.stringify({ version: 1, items: list }) + "\n"); }
    function current() { return home.items !== null ? home.items.slice() : home.apps.map(a => ({ kind: "app", id: String(a.id) })); }
    // False when home is full
    function add(id) {
        if (home.onHome(id)) return true;
        if (home.apps.length >= Theme.phoneMostApps) return false;
        home.keepItems(home.current().filter(i => i.id !== id).concat([{ kind: "app", id: id }]));
        return true;
    }
    function remove(id) { home.keepItems(home.current().filter(i => i.kind !== "app" || i.id !== id)); }
    function moveTo(id, place) {
        const list = home.current(), from = list.findIndex(i => i.id === id), to = list.findIndex(i => i.id === place);
        if (from < 0 || to < 0 || from === to) return;
        const rest = list.filter(i => i.id !== id);
        home.keepItems(rest.slice(0, to).concat([list[from]], rest.slice(to)));
    }
    function usual() { home.items = null; itemsFile.setText("{}\n"); }
    // A tap opens an app, or puts the one being moved in its place
    function tapped(a) {
        if (home.moving === "") { home.launch(a); return; }
        const id = home.moving;
        home.moving = "";
        home.moveTo(id, String(a.id));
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
        timeText: Theme.phoneOsmund ? home.timeText : ""
        dateText: Theme.phoneOsmund ? home.dateText : ""
    }

    PhoneWidgets { visible: Theme.phoneIos; live: visible && home.visible; x: 28; y: home.barH + 16; width: parent.width - 56 }

    // Android: the date at a glance
    Text {
        visible: Theme.phoneAndroid
        x: 28
        y: home.barH + 28
        text: Qt.formatDate(new Date(), "ddd, d MMM") + (home.dateText === "" ? " " : "")
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textXl
    }

    MouseArea {
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        onPressed: m => { fromX = m.x; fromY = m.y; holdHome.restart(); }
        onPositionChanged: m => { if (Math.abs(m.x - fromX) + Math.abs(m.y - fromY) > 20) holdHome.stop(); }
        onCanceled: holdHome.stop()
        onReleased: m => {
            holdHome.stop();
            home.moving = "";
            home.swiped(m.x - fromX, fromY - m.y);
        }
    }

    Timer { id: holdHome; interval: 450; onTriggered: home.menuRequested("") }

    PhoneIconGrid {
        id: grid
        home: home
        apps: home.apps.slice(Theme.phoneDockApps)
        x: 12
        width: parent.width - 24
        // iOS fills home from the top, the others from the thumb up
        y: Theme.phoneIos ? home.barH + 212 : (Theme.phoneAndroid ? dock.y - 14 : searchBox.y - 18) - height
        rowSpacing: Theme.phoneOsmund ? 10 : 4
    }

    // The dock: iOS on a glass shelf at the very bottom, Android above the search box
    Rectangle {
        visible: Theme.phoneIos
        x: 12
        y: dock.y - 14
        width: parent.width - 24
        height: dock.height + 28
        radius: 36
        color: Theme.dark ? Qt.rgba(0.32, 0.33, 0.38, 0.55) : Qt.rgba(1, 1, 1, 0.5)
    }
    PhoneIconGrid {
        id: dock
        visible: !Theme.phoneOsmund
        bare: true
        home: home
        apps: home.apps.slice(0, Theme.phoneDockApps)
        x: Theme.phoneIos ? 20 : 12
        width: parent.width - 2 * x
        y: Theme.phoneIos ? parent.height - home.navH - 98 : searchBox.y - 86
    }

    Rectangle {
        id: searchBox
        objectName: "home-search"
        Accessible.role: Accessible.Button
        Accessible.name: "Search apps, files and settings"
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
            Text { text: Theme.phoneIos ? "Search" : Theme.phoneAndroid ? "Search" : "Search apps…"; color: Theme.phoneIos ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.phoneIos ? Theme.textSm : Theme.text; anchors.verticalCenter: parent.verticalCenter }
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
