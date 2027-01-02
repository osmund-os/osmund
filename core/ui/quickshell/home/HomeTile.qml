import Quickshell
import QtQuick
import qs.controls
import qs.theme
import "Widgets.js" as Widgets

// One tile on home: an app, a folder or a widget. Taps, holds and drags are HomeGrid's; screen readers press here.
Item {
    id: tile
    required property var item
    required property var home
    property bool lifted: false
    property bool picked: false
    property bool moving: false
    readonly property var app: tile.item.kind === "app" ? tile.home.appNamed(tile.item.id) : null
    readonly property bool isWidget: tile.item.kind === "widget"
    readonly property string file: tile.isWidget ? Widgets.fileOf(tile.item.id) : ""
    readonly property string title: tile.home.nameOf(tile.item)
    readonly property int badge: tile.item.kind === "app" ? tile.home.badges[tile.item.id] || 0 : 0
    readonly property bool large: tile.item.w > 1 || tile.item.h > 1
    readonly property int plate: Math.min(tile.large ? 400 : 72, tile.width - Theme.space4, tile.height - Theme.space5 - Theme.space2)
    // A widget is told its size and what it saved whenever its tile changes
    function feed() {
        if (!widget.item) return;
        widget.item.span = { w: tile.item.w, h: tile.item.h };
        widget.item.settings = tile.item.settings || ({});
        widget.item.awake = tile.awake;
    }
    // Whether anybody can see it: a page beside this one is there too, for the swipe
    readonly property bool awake: tile.home.awake && tile.item.page === tile.home.page
    onAwakeChanged: if (widget.item) widget.item.awake = tile.awake
    onItemChanged: tile.feed()
    function activate() { if (widget.item) widget.item.activate(); }

    objectName: "home-" + tile.item.kind + "-" + (tile.item.id || tile.item.key)
    Accessible.role: Accessible.Button
    Accessible.name: tile.title + (tile.badge > 0 ? ", " + tile.badge + " new" : tile.badge < 0 ? ", new" : "")
    Accessible.description: tile.moving ? "Moving. Arrow keys move it, Enter puts it down" : tile.item.kind === "folder" ? "Folder with " + tile.item.apps.length + " apps" : ""
    Accessible.focusable: true
    Accessible.onPressAction: tile.home.open(tile.item)
    scale: tile.lifted ? 1.06 : 1
    opacity: tile.lifted ? 0.86 : 1
    Behavior on scale { NumberAnimation { duration: Theme.fast } }

    // The keyboard's place, and the tile the arrow keys move
    Rectangle {
        visible: tile.picked || tile.moving
        anchors.fill: parent
        anchors.margins: Theme.space1 / 2
        radius: Theme.radiusLg
        color: tile.moving ? Theme.alpha(Theme.c.accent, Theme.activeAlpha) : "transparent"
        border.width: Theme.focusWidth
        border.color: Theme.focusRing
    }

    HomeFace { visible: !!tile.home.face && tile.item.kind === "app"; width: parent.width; tall: parent.height; large: tile.large; home: tile.home; app: tile.app || ({ id: tile.item.id, name: tile.item.id }); badge: tile.badge; pressed: tile.home.pressedKey === tile.item.key }

    // App or folder: a plate with its name below
    Item {
        visible: !tile.isWidget && !(tile.home.face && tile.item.kind === "app")
        anchors.fill: parent
        Rectangle {
            id: plateBox
            anchors.horizontalCenter: parent.horizontalCenter
            y: Theme.space1
            width: tile.plate
            height: tile.plate
            radius: Theme.radiusLg
            color: Theme.alpha(Theme.c.surface, 0.88)
            border.width: 1
            border.color: Theme.c.border
            HomeIcon { visible: tile.item.kind === "app"; anchors.centerIn: parent; app: tile.app; size: Math.round(tile.plate * 0.66) }
            Grid {
                visible: tile.item.kind === "folder"
                anchors.centerIn: parent
                columns: 2
                spacing: Theme.space1
                Repeater {
                    model: tile.item.kind === "folder" ? tile.item.apps.slice(0, 4) : []
                    delegate: HomeIcon { required property string modelData; app: tile.home.appNamed(modelData); size: Math.round(tile.plate * 0.34) }
                }
            }
        }
        Text {
            anchors.top: plateBox.bottom
            anchors.topMargin: Theme.space1
            anchors.horizontalCenter: parent.horizontalCenter
            width: parent.width - Theme.space2
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            text: tile.title
            textFormat: Text.PlainText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textSm
        }
        Rectangle {
            visible: tile.badge > 0
            x: plateBox.x + plateBox.width - width / 2
            y: 0
            width: Math.max(height, many.implicitWidth + Theme.space2)
            height: Theme.chipH * 0.7
            radius: height / 2
            color: Theme.c.accent
            Text { id: many; anchors.centerIn: parent; text: tile.badge > 99 ? "99+" : String(tile.badge); color: Theme.onAccent; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
        }
    }

    Loader {
        id: widget
        active: tile.file !== ""
        anchors.fill: parent
        anchors.margins: Theme.space1 + 2
        source: tile.file
        onLoaded: tile.feed()
        Connections {
            target: widget.item
            ignoreUnknownSignals: true
            function onSave(settings) { tile.home.saveSettings(tile.item.key, settings); }
            function onOpenRequested(app, what) { tile.home.appAsked(app, what); }
        }
    }
    // From a newer version, or a widget that has gone: it keeps its place
    Rectangle {
        visible: tile.isWidget && tile.file === "" || (tile.item.kind !== "app" && tile.item.kind !== "folder" && !tile.isWidget)
        anchors.fill: parent
        anchors.margins: Theme.space1 + 2
        radius: Theme.radiusLg
        color: Theme.alpha(Theme.c.surface, 0.5)
        Text { anchors.centerIn: parent; width: parent.width - Theme.space3; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: "Not available: " + (tile.item.id || tile.item.kind); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
    }
}
