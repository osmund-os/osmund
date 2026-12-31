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
    signal search()
    signal allApps()
    signal pullDown()
    signal openApp(string id)
    signal appLaunched()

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
        { id: "camera", name: "Camera", glyph: "camera" },
        { id: "settings", name: "Settings", glyph: "settings" },
        { id: "terminal", name: "Terminal", glyph: "terminal" },
        { id: "files", name: "Files", glyph: "folder" },
        { id: "about", name: "About", glyph: "info" }
    ]
    // OSmund's own apps first, then every installed Linux app
    readonly property var allAppsList: {
        const own = ["foot", "footclient", "foot-server", "thunar", "thunar-bulk-rename", "thunar-settings"];
        const all = DesktopEntries.applications.values.filter(a => a && !a.noDisplay && own.indexOf(String(a.id).toLowerCase()) < 0);
        const favs = home.actions ? home.actions.favs : [], recent = home.actions ? home.actions.recent : ({});
        const first = ["firefox", "claude-code"];
        const rank = a => first.indexOf(String(a.id)) >= 0 ? 2e6 - first.indexOf(String(a.id)) : favs.indexOf("app:" + a.id) >= 0 ? 1e6 - favs.indexOf("app:" + a.id) : recent[a.id] ? recent[a.id].n : 0;
        return home.builtIn.concat(all.slice().sort((a, b) => rank(b) - rank(a) || a.name.localeCompare(b.name)));
    }
    readonly property var apps: home.allAppsList.slice(0, home.maxHomeApps)
    function launch(a) {
        if (!a) return;
        if (a.glyph) { home.openApp(a.id); return; }
        if (home.actions) home.actions.remember(a.id);
        home.appLaunched();
        a.execute();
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
        onPressed: m => { fromX = m.x; fromY = m.y; }
        onReleased: m => {
            // The shade opens only from the top status edge, which sits above this home view.
            if (fromY >= home.height - 72 && fromY - m.y > 60) home.allApps();
        }
    }

    Grid {
        id: grid
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: store.visible ? store.top : searchBox.top
        anchors.bottomMargin: home.isIosLayout ? 14 : 18
        columns: home.gridCols
        rowSpacing: home.isAndroidLayout ? 8 : 10
        Repeater {
            model: home.apps
            delegate: PhoneAppIcon {
                required property var modelData
                app: modelData
                width: Math.floor((home.width - 24) / home.gridCols)
                onOpened: home.launch(modelData)
            }
        }
    }

    // Until the Android side is installed, one plain way to get it (only when this image can do it)
    readonly property bool hasStore: !!DesktopEntries.byId("waydroid.org.fdroid.fdroid")
    property bool canInstall: false
    Process { running: true; command: ["test", "-x", "/usr/lib/osmund/android-apps"]; onExited: (code, status) => home.canInstall = code === 0 }
    Process {
        id: androidSetup
        property string line: ""
        property bool failed: false
        command: ["sudo", "-n", "/usr/lib/osmund/android-apps", "install"]
        stdout: SplitParser { onRead: line => androidSetup.line = line }
        onExited: (code, status) => { androidSetup.failed = code !== 0; }
    }
    ObButton {
        id: store
        visible: home.canInstall && !home.hasStore && !androidSetup.failed
        semanticId: "get-android-apps"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: searchBox.top
        anchors.bottomMargin: 12
        width: parent.width - 48
        text: androidSetup.running ? androidSetup.line || "Starting" : androidSetup.failed ? androidSetup.line + ". Tap to retry" : "Get Android apps with F-Droid"
        onClicked: if (!androidSetup.running) { androidSetup.failed = false; androidSetup.line = ""; androidSetup.running = true; }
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
        MouseArea { id: searchMa; anchors.fill: parent; onClicked: home.search() }
    }
}
