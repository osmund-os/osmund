import QtQuick
import qs.controls
import qs.theme

// Every app on the phone, with a search box. OSmund: most used first. Android: A to Z. iOS: the App
// Library, in groups, and one list while searching.
Item {
    id: all
    objectName: "all-apps"
    Accessible.role: Accessible.Pane
    Accessible.name: "Apps"
    property var home: null            // PhoneHome: the app list and how to open one
    property bool typing: false
    property string group: ""          // one opened group of the App Library
    signal closeRequested()
    onVisibleChanged: if (!visible) { picker.end(); all.typing = false; all.group = ""; find.text = ""; }
    function search() { all.typing = true; }
    // Back: the keyboard first, then what was looked for
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (all.typing) { all.typing = false; return true; }
        if (find.text !== "" || all.group !== "") { find.text = ""; all.group = ""; return true; }
        return false;
    }

    readonly property string wanted: find.text.trim().toLowerCase()
    readonly property var byName: (all.home ? all.home.allAppsList : []).slice().sort((a, b) => a.name.localeCompare(b.name))
    readonly property var shown: all.wanted !== "" ? all.byName.filter(a => a.name.toLowerCase().indexOf(all.wanted) >= 0)
        : all.group !== "" ? (all.groups.find(g => g.name === all.group) || { apps: [] }).apps
        : Theme.phoneOsmund ? (all.home ? all.home.allAppsList : []) : all.byName
    readonly property bool library: Theme.phoneIos && all.wanted === "" && !all.typing && all.group === ""

    readonly property var kinds: [
        { name: "Social", ids: ["dialer", "messages", "contacts"], words: ["InstantMessaging", "Chat", "Telephony", "ContactManagement", "Email"] },
        { name: "Internet", ids: ["tailscale", "x"], words: ["WebBrowser", "Network"] },
        { name: "Creativity", ids: ["camera"], words: ["Graphics", "Photography", "AudioVideo", "Audio", "Video"] },
        { name: "Work", ids: ["claude-code", "t3-code"], words: ["Development", "Office", "Education", "Science"] },
        { name: "Games", ids: [], words: ["Game"] },
        { name: "Utilities", ids: [], words: [] }
    ]
    readonly property var groups: {
        const got = all.kinds.map(k => ({ name: k.name, apps: [] }));
        for (const a of all.byName) {
            const words = a.categories || [];
            let at = all.kinds.findIndex(k => k.ids.indexOf(String(a.id)) >= 0);
            if (at < 0 && !a.glyph) at = all.kinds.findIndex(k => k.words.some(w => words.indexOf(w) >= 0));
            got[at < 0 ? got.length - 1 : at].apps.push(a);
        }
        return got.filter(g => g.apps.length > 0);
    }

    PhoneBackdrop { visible: Theme.phoneIos; y: -Theme.phoneBarH; width: parent.width; height: parent.height + Theme.phoneBarH + Theme.phoneNavH }
    Rectangle { visible: Theme.phoneIos; anchors.fill: parent; color: Theme.phoneVeil }

    PhoneEntry {
        id: find
        x: 16
        y: 10
        width: parent.width - 32 - (cancel.visible ? cancel.width + 10 : 0)
        radius: Theme.phoneIos ? 14 : height / 2
        icon: "search"
        placeholder: Theme.phoneIos ? "App Library" : "Search apps"
        active: all.typing
        marks: picker
        onTapped: all.typing = true
    }
    ObButton {
        id: cancel
        visible: Theme.phoneOsmund || all.typing || all.wanted !== "" || all.group !== ""
        anchors.right: parent.right
        anchors.rightMargin: 16
        y: 10
        height: Theme.controlH
        text: Theme.phoneOsmund ? "Done" : "Cancel"
        onClicked: { if (Theme.phoneOsmund || !all.goBack()) all.closeRequested(); else { all.typing = false; find.text = ""; all.group = ""; } }
    }
    Text { id: title; visible: all.group !== ""; x: 22; y: 74; text: all.group; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.Bold }

    Flickable {
        x: 8
        y: title.visible ? 116 : 76
        width: parent.width - 16
        height: parent.height - y - (all.typing ? keys.height : 0)
        contentHeight: all.library ? pods.height + 16 : grid.height + 16
        clip: true
        Grid {
            id: grid
            visible: !all.library
            width: parent.width
            columns: Theme.phoneColumns
            Repeater {
                model: all.library ? [] : all.shown
                delegate: PhoneAppIcon {
                    required property var modelData
                    app: modelData
                    badge: all.home.badges[modelData.id] || 0
                    width: Math.floor(grid.width / Theme.phoneColumns)
                    onOpened: all.home.launch(modelData)
                    onHeld: all.home.menuRequested(String(modelData.id))
                }
            }
        }
        Grid {
            id: pods
            visible: all.library
            x: 14
            width: parent.width - 28
            columns: 2
            columnSpacing: 20
            rowSpacing: 14
            Repeater {
                model: all.library ? all.groups : []
                delegate: Item {
                    id: pod
                    required property var modelData
                    width: Math.floor((pods.width - 20) / 2)
                    height: 226
                    Rectangle {
                        width: parent.width
                        height: 196
                        radius: Theme.radiusLg
                        color: Theme.dark ? Qt.rgba(0.32, 0.33, 0.38, 0.55) : Qt.rgba(1, 1, 1, 0.5)
                        Grid {
                            x: 9
                            y: 9
                            columns: 2
                            columnSpacing: 0
                            rowSpacing: 8
                            Repeater {
                                model: pod.modelData.apps.slice(0, pod.modelData.apps.length > 4 ? 3 : 4)
                                delegate: PhoneAppIcon {
                                    required property var modelData
                                    bare: true
                                    app: modelData
                                    badge: all.home.badges[modelData.id] || 0
                                    width: Math.floor((pod.width - 18) / 2)
                                    onOpened: all.home.launch(modelData)
                                    onHeld: all.home.menuRequested(String(modelData.id))
                                }
                            }
                        }
                        // More than four: the last place opens the whole group
                        Rectangle {
                            visible: pod.modelData.apps.length > 4
                            objectName: "group-" + pod.modelData.name
                            Accessible.role: Accessible.Button
                            Accessible.name: "All " + pod.modelData.name + " apps"
                            Accessible.onPressAction: all.group = pod.modelData.name
                            x: Math.round(9 + (pod.width - 18) * 0.75 - width / 2)
                            y: 101
                            width: Theme.phonePlate
                            height: Theme.phonePlate
                            radius: Theme.phonePlateRadius
                            color: moreMa.pressed ? Theme.alpha(Theme.c.fg, Theme.pressAlpha) : Theme.alpha(Theme.c.fg, 0.1)
                            Text { anchors.centerIn: parent; text: "+" + (pod.modelData.apps.length - 3); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                            MouseArea { id: moreMa; anchors.fill: parent; onClicked: all.group = pod.modelData.name }
                        }
                    }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 203; text: pod.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
                }
            }
        }
    }
    Text {
        visible: all.wanted !== "" && all.shown.length === 0
        anchors.horizontalCenter: parent.horizontalCenter
        y: 150
        text: "No app called that"
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    TouchKeyboard {
        id: keys
        visible: all.typing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: find
        kind: "search"
        onKeyPressed: t => find.type(t)
        onBackspacePressed: find.erase()
        // Enter opens the first one found
        onEnterPressed: { if (all.wanted !== "" && all.shown.length > 0) all.home.launch(all.shown[0]); else all.typing = false; }
        onHideRequested: all.typing = false
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
