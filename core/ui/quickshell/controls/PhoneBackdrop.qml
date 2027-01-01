import QtQuick
import qs.theme

// The brand wallpaper behind home, lock and setup. On a phone the OSmund ring is as wide as
// the screen, so the clock sits inside it, above the scarlet sweep.
Item {
    id: back
    property string timeText: ""       // empty: no clock
    property string dateText: ""

    // Where the ring is on this screen (it is centred 32% down the 1080 x 2340 picture)
    readonly property real k: Math.max(width / 1080, height / 2340)
    readonly property real ringY: (height - 2340 * k) / 2 + 749 * k
    readonly property real sweepBottom: ringY + 250 * k

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    Image {
        anchors.fill: parent
        source: Theme.phoneWallpaper
        fillMode: Image.PreserveAspectCrop
        smooth: true
    }
    Column {
        visible: back.timeText !== ""
        anchors.horizontalCenter: parent.horizontalCenter
        // In a part of the screen too low for the ring, right under the status bar; and never on a dead line
        y: DisplaySafeArea.low ? Theme.phoneBarH : DisplaySafeArea.beside(Math.round(back.ringY - 355 * back.k), height, Theme.phoneBarH, back.height)
        spacing: -2
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: back.timeText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: DisplaySafeArea.low ? 56 : Math.round(185 * back.k)
            font.weight: Font.Light
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: back.dateText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
    }
}
