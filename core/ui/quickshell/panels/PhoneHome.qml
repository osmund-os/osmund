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
    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: { home.timeText = Qt.formatTime(new Date(), "HH:mm"); home.dateText = Qt.formatDate(new Date(), "dddd d MMMM"); }
    }

    // Favourites first, then the most used, then by name: two rows
    readonly property var apps: {
        const all = DesktopEntries.applications.values.filter(a => a && !a.noDisplay);
        const favs = home.actions ? home.actions.favs : [], recent = home.actions ? home.actions.recent : ({});
        const rank = a => favs.indexOf("app:" + a.id) >= 0 ? 1e6 - favs.indexOf("app:" + a.id) : recent[a.id] ? recent[a.id].n : 0;
        return all.slice().sort((a, b) => rank(b) - rank(a) || a.name.localeCompare(b.name)).slice(0, 8);
    }
    function launch(a) {
        if (home.actions) home.actions.remember(a.id);
        a.execute();
    }

    PhoneBackdrop { id: back; anchors.fill: parent; timeText: home.timeText; dateText: home.dateText }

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
        anchors.bottomMargin: 18
        columns: 4
        rowSpacing: 10
        Repeater {
            model: home.apps
            delegate: Item {
                id: app
                required property var modelData
                objectName: "home-app-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: home.launch(modelData)
                width: Math.floor((home.width - 24) / 4)
                height: 96
                Rectangle {
                    id: plate
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 60; height: 60; radius: Theme.radiusLg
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
        anchors.bottomMargin: 88        // clear of the dock
        width: parent.width - 48
        height: Theme.rowH
        radius: Theme.radiusLg
        color: Theme.alpha(Theme.c.bg, 0.86)
        border.width: 1
        border.color: searchMa.pressed ? Theme.c.accent : Theme.c.border
        Row {
            anchors.verticalCenter: parent.verticalCenter
            x: 16
            spacing: 12
            Glyph { name: "search"; size: 20; ink: Theme.c.muted; anchors.verticalCenter: parent.verticalCenter }
            Text { text: "Search apps, files, settings…"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text; anchors.verticalCenter: parent.verticalCenter }
        }
        MouseArea { id: searchMa; anchors.fill: parent; onClicked: home.search() }
    }
}
