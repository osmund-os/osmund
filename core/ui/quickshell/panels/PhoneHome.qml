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
    property string mobileLayout: "osmund" // osmund | ios | android (all in OSmund Admiralty theme)
    readonly property bool isIosLayout: mobileLayout === "ios"
    readonly property bool isAndroidLayout: mobileLayout === "android"
    readonly property int gridCols: isAndroidLayout ? 5 : 4
    readonly property int maxHomeApps: isAndroidLayout ? 15 : (isIosLayout ? 12 : 12)

    FileView {
        path: Quickshell.env("HOME") + "/.config/osmund/mobile-layout.json"
        printErrors: false
        watchChanges: true
        onLoaded: home.applyLayoutJson(text())
        onFileChanged: reload()
    }
    function applyLayoutJson(raw) {
        try {
            const p = JSON.parse(raw);
            if (p && (p.layout === "osmund" || p.layout === "ios" || p.layout === "android")) {
                home.mobileLayout = p.layout;
            }
        } catch (e) {}
    }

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
        if (home.items === null) return all.slice(0, home.maxHomeApps);
        return home.items.filter(i => i.kind === "app").map(i => all.find(a => String(a.id) === i.id)).filter(a => a).slice(0, home.maxHomeApps);
    }
    property string moving: ""         // the app that goes where the next tap lands
    function onHome(id) { return home.apps.some(a => String(a.id) === id); }
    function appNamed(id) { return home.allAppsList.find(a => String(a.id) === id) || null; }
    function keepItems(list) { home.items = list; itemsFile.setText(JSON.stringify({ version: 1, items: list }) + "\n"); }
    function current() { return home.items !== null ? home.items.slice() : home.apps.map(a => ({ kind: "app", id: String(a.id) })); }
    // False when home is full
    function add(id) {
        if (home.onHome(id)) return true;
        if (home.apps.length >= home.maxHomeApps) return false;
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
        timeText: home.mobileLayout === "osmund" ? home.timeText : ""
        dateText: home.mobileLayout === "osmund" ? home.dateText : ""
    }

    // iOS-style top Admiralty Glass widget card (date + clock + OSmund crest)
    Rectangle {
        visible: home.isIosLayout
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        anchors.topMargin: 56
        width: parent.width - 40
        height: 112
        radius: Theme.radiusLg
        color: Theme.alpha(Theme.c.surface, 0.84)
        border.width: 1
        border.color: Theme.c.border
        Column {
            anchors.left: parent.left
            anchors.leftMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            spacing: 4
            Text { text: home.dateText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Text { text: home.timeText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 40; font.weight: Font.Bold }
        }
        OsmundMark { anchors.right: parent.right; anchors.rightMargin: 20; anchors.verticalCenter: parent.verticalCenter; size: 42 }
    }

    // Android-style "At a Glance" top-left date + clock header
    Column {
        visible: home.isAndroidLayout
        x: 24
        y: 56
        width: parent.width - 48
        spacing: 2
        Text { text: home.dateText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
        Text { text: home.timeText + " · OSmund Mobile"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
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
            // Up anywhere on home for every app; the shade opens only from the status bar above
            if (fromY - m.y > 60 && Math.abs(m.x - fromX) < fromY - m.y) home.allApps();
        }
    }

    Timer { id: holdHome; interval: 450; onTriggered: home.menuRequested("") }

    Grid {
        id: grid
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: searchBox.top
        anchors.bottomMargin: home.isIosLayout ? 14 : 18
        columns: home.gridCols
        rowSpacing: home.isAndroidLayout ? 8 : 10
        Repeater {
            model: home.apps
            delegate: PhoneAppIcon {
                required property var modelData
                app: modelData
                badge: home.badges[modelData.id] || 0
                width: Math.floor((home.width - 24) / home.gridCols)
                marked: home.moving !== "" && home.moving === String(modelData.id)
                onOpened: { if (home.moving === "") home.launch(modelData); else { const id = home.moving; home.moving = ""; home.moveTo(id, String(modelData.id)); } }
                onSwipedUp: home.allApps()
                onHeld: home.menuRequested(String(modelData.id))
            }
        }
    }

    Rectangle {
        id: searchBox
        objectName: "home-search"
        Accessible.role: Accessible.Button
        Accessible.name: "Search apps, files and settings"
        Accessible.onPressAction: home.search()
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 72        // clear of the navigation bar
        width: home.isIosLayout ? Math.min(240, parent.width - 72) : (parent.width - 40)
        height: home.isIosLayout ? 48 : 56
        radius: home.isIosLayout ? 18 : Theme.radiusLg
        color: Theme.alpha(Theme.c.bg, 0.86)
        border.width: 1
        border.color: searchMa.pressed ? Theme.c.accent : Theme.c.border
        Row {
            anchors.verticalCenter: parent.verticalCenter
            anchors.horizontalCenter: home.isIosLayout ? parent.horizontalCenter : undefined
            x: home.isIosLayout ? 0 : 16
            spacing: 10
            Glyph { name: "search"; size: home.isIosLayout ? 16 : 20; ink: Theme.c.muted; anchors.verticalCenter: parent.verticalCenter }
            Text { text: home.isIosLayout ? "Search" : "Search apps, files, settings…"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: home.isIosLayout ? Theme.textSm : Theme.text; anchors.verticalCenter: parent.verticalCenter }
        }
        // A tap searches and a swipe up lists every app: the same page
        MouseArea { id: searchMa; anchors.fill: parent; onReleased: home.search() }
        Item {
            objectName: "home-assistant"
            Accessible.role: Accessible.Button
            Accessible.name: "Assistant"
            Accessible.onPressAction: home.talk()
            anchors.right: parent.right
            width: 56
            height: parent.height
            Glyph { anchors.centerIn: parent; name: "mic"; size: 20; ink: talkMa.pressed ? Theme.c.accent : Theme.c.fg }
            MouseArea { id: talkMa; anchors.fill: parent; onClicked: home.talk() }
        }
    }
}
