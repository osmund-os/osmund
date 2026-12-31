import Quickshell
import QtQuick
import qs.theme

// Today's date on a card, large.
HomeWidget {
    id: cards
    border.width: 0
    SystemClock { id: tick; precision: SystemClock.Minutes }
    readonly property date now: tick.date
    color: Theme.c.surface
    Accessible.role: Accessible.StaticText
    Accessible.name: Qt.formatDate(cards.now, "dddd d MMMM")
    Text { x: 20; y: 18; text: Qt.formatDate(cards.now, "dddd").toUpperCase(); color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Bold }
    Text { x: 18; y: 34; text: Qt.formatDate(cards.now, "d"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 52; font.weight: Font.Light }
    Text { x: 20; y: 128; text: Qt.formatDate(cards.now, "MMMM yyyy"); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
}
