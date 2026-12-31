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

    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string dateText: Qt.formatDate(new Date(), "dddd d MMMM")
    property string mobileLayout: "osmund" // osmund | ios | android (all in OSmund Admiralty theme)
    readonly property bool isIosLayout: mobileLayout === "ios"
    readonly property bool isAndroidLayout: mobileLayout === "android"
    readonly property int gridCols: isAndroidLayout ? 5 : 4
    readonly property int maxHomeApps: isAndroidLayout ? 15 : (isIosLayout ? 12 : 8)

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
    readonly property var apps: {
        const all = DesktopEntries.applications.values.filter(a => a && !a.noDisplay);
        const favs = home.actions ? home.actions.favs : [], recent = home.actions ? home.actions.recent : ({});
        const rank = a => favs.indexOf("app:" + a.id) >= 0 ? 1e6 - favs.indexOf("app:" + a.id) : recent[a.id] ? recent[a.id].n : 0;
        return all.slice().sort((a, b) => rank(b) - rank(a) || a.name.localeCompare(b.name)).slice(0, home.maxHomeApps);
    }
    function launch(a) {
        if (home.actions) home.actions.remember(a.id);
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
        property real from: 0
        onPressed: m => { from = m.y; }
        onReleased: m => { if (from - m.y > 60) home.allApps(); else if (m.y - from > 60) home.pullDown(); }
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
            delegate: Item {
                id: app
                required property var modelData
                objectName: "home-app-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: home.launch(modelData)
                width: Math.floor((home.width - 24) / home.gridCols)
                height: home.isAndroidLayout ? 86 : 96
                Rectangle {
                    id: plate
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: home.isAndroidLayout ? 54 : 60
                    height: home.isAndroidLayout ? 54 : 60
                    radius: home.isAndroidLayout ? 27 : (home.isIosLayout ? 14 : Theme.radiusLg)
                    color: appMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.alpha(Theme.c.surface, 0.82)
                    border.width: 1
                    border.color: appMa.pressed ? Theme.c.accent : Theme.c.border
                    Image {
                        id: appIcon
                        anchors.centerIn: parent
                        width: 40; height: 40
                        visible: status === Image.Ready
                        source: !app.modelData.icon ? "" : app.modelData.icon.startsWith("/") ? "file://" + app.modelData.icon : (Quickshell.iconPath(app.modelData.icon, true) || "")
                        sourceSize.width: 120; sourceSize.height: 120
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                    }
                    Glyph { anchors.centerIn: parent; visible: !appIcon.visible; name: "apps"; size: 28; ink: Theme.c.muted }
                }
                Text {
                    anchors.top: plate.bottom
                    anchors.topMargin: 6
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: parent.width - 8
                    horizontalAlignment: Text.AlignHCenter
                    text: app.modelData.name
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    elide: Text.ElideRight
                }
                MouseArea { id: appMa; anchors.fill: parent; onClicked: home.launch(app.modelData) }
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
        visible: home.canInstall && !home.hasStore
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
        anchors.bottomMargin: home.isIosLayout ? 96 : 88        // clear of the dock
        width: home.isIosLayout ? Math.min(200, parent.width - 96) : (parent.width - 48)
        height: home.isIosLayout ? 36 : Theme.rowH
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

    // Bottom home gesture indicator pill (iOS / Android gesture bar in OSmund Admiralty tone)
    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 8
        width: 120
        height: 4
        radius: 2
        color: Theme.alpha(Theme.c.fg, 0.42)
    }
}
