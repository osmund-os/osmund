import QtQuick
import qs.controls
import qs.theme

// Open apps, newest first. Tap one to go back to it, or its cross to close it.
Item {
    id: recents
    objectName: "open-apps"
    Accessible.role: Accessible.Pane
    Accessible.name: "Open apps"
    property var apps: []
    property var called: null          // function(app id): an Android app's own name
    signal show(int id)
    signal close(int id)

    readonly property var names: ({ foot: "Terminal", footclient: "Terminal", firefox: "Firefox", zen: "Zen" })
    function nameOf(a) { return String(a.app).indexOf("android.") === 0 ? (recents.called && recents.called(a.app)) || "Android app" : a.title === "Claude" ? "Claude" : recents.names[String(a.app).toLowerCase()] || a.app || a.title || "App"; }

    // iOS and Android: big cards side by side. Swipe one up to close it.
    PhoneBackdrop { visible: !Theme.phoneOsmund; y: -Theme.phoneBarH; width: parent.width; height: parent.height + Theme.phoneBarH + Theme.phoneNavH }
    Rectangle { visible: !Theme.phoneOsmund; anchors.fill: parent; color: Theme.phoneVeil }
    Flickable {
        id: deck
        visible: !Theme.phoneOsmund
        readonly property int cardW: 316
        y: Math.round((parent.height - height) / 2) - 24
        width: parent.width
        height: 736
        contentWidth: strip.width + 2 * strip.x
        contentHeight: height
        Row {
            id: strip
            x: Math.round((recents.width - deck.cardW) / 2)
            spacing: Theme.phoneIos ? 18 : 22
            Repeater {
                model: Theme.phoneOsmund ? [] : recents.apps
                delegate: Item {
                    id: big
                    required property var modelData
                    objectName: "open-app-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: recents.nameOf(modelData)
                    Accessible.onPressAction: recents.show(big.modelData.id)
                    width: deck.cardW
                    height: 736
                    Text {
                        x: Theme.phoneIos ? 12 : 0
                        y: 10
                        width: parent.width - 2 * x
                        horizontalAlignment: Theme.phoneIos ? Text.AlignLeft : Text.AlignHCenter
                        text: recents.nameOf(big.modelData)
                        textFormat: Text.PlainText
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Rectangle {
                        y: 44
                        width: parent.width
                        height: 656
                        radius: 30
                        clip: true
                        color: Theme.c.surface
                        opacity: bigMa.pressed ? 0.8 : 1
                        Image {
                            anchors.fill: parent
                            visible: big.modelData.shot !== ""
                            source: big.modelData.shot === "" ? "" : "file://" + big.modelData.shot
                            fillMode: Image.PreserveAspectCrop
                        }
                    }
                    Text {
                        visible: text !== ""
                        y: 710
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        text: big.modelData.busy !== "" ? "Running: " + big.modelData.busy : ""
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                        elide: Text.ElideRight
                    }
                    MouseArea {
                        id: bigMa
                        anchors.fill: parent
                        property real from: 0
                        property bool flung: false
                        onPressed: m => { from = m.y; flung = false; }
                        onReleased: m => { if (from - m.y > 100) { flung = true; recents.close(big.modelData.id); } }
                        onClicked: if (!flung) recents.show(big.modelData.id)
                    }
                }
            }
        }
    }
    ObButton {
        visible: Theme.phoneAndroid && recents.apps.length > 0
        semanticId: "close-all-apps"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 24
        text: "Close all"
        onClicked: { for (const a of recents.apps) recents.close(a.id); }
    }

    Text { visible: Theme.phoneOsmund; x: 20; y: 14; text: "Open apps"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 26; font.weight: Font.Bold }
    Text {
        visible: recents.apps.length === 0
        anchors.centerIn: parent
        text: "Nothing is open"
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: 18
    }
    Flickable {
        visible: Theme.phoneOsmund
        x: 12
        y: 64
        width: parent.width - 24
        height: parent.height - 72
        contentHeight: cards.height
        clip: true
        Grid {
            id: cards
            width: parent.width
            columns: 2
            columnSpacing: 12
            rowSpacing: 12
            Repeater {
                model: Theme.phoneOsmund ? recents.apps : []
                delegate: Rectangle {
                    id: card
                    required property var modelData
                    objectName: "open-app-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: recents.nameOf(modelData)
                    width: Math.floor((cards.width - 12) / 2)
                    height: 400
                    radius: 18
                    color: Theme.c.surface
                    border.width: 1
                    border.color: cardMa.pressed ? Theme.c.accent : Theme.c.border
                    Image {
                        x: 8
                        y: 50
                        width: parent.width - 16
                        height: 306
                        visible: card.modelData.shot !== ""
                        source: card.modelData.shot === "" ? "" : "file://" + card.modelData.shot
                        fillMode: Image.PreserveAspectFit
                    }
                    MouseArea { id: cardMa; anchors.fill: parent; onClicked: recents.show(card.modelData.id) }
                    Text {
                        x: 14
                        y: 15
                        width: parent.width - 60
                        text: recents.nameOf(card.modelData)
                        textFormat: Text.PlainText
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: 16
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Text {
                        x: 14
                        y: 368
                        width: parent.width - 28
                        text: card.modelData.frozen ? "Paused" : card.modelData.busy !== "" ? "Running: " + card.modelData.busy : "Active"
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        elide: Text.ElideRight
                    }
                    Item {
                        anchors.right: parent.right
                        width: 48
                        height: 48
                        Glyph { anchors.centerIn: parent; name: "close"; size: 20; ink: Theme.c.muted }
                        MouseArea { anchors.fill: parent; onClicked: recents.close(card.modelData.id) }
                    }
                }
            }
        }
    }
}
