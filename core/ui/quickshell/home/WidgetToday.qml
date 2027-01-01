import Quickshell
import QtQuick
import qs.theme

// Today's date on a card, large, with what is next under it. A tap opens the Calendar.
HomeWidget {
    id: cards
    border.width: 0
    ownTap: Everyday.there
    onTapped: cards.open("calendar", "")
    WidgetDates { id: dates; awake: cards.awake; days: 8 }
    SystemClock { id: tick; precision: SystemClock.Minutes }
    readonly property date now: tick.date
    color: Theme.c.surface
    Accessible.role: Accessible.StaticText
    Accessible.name: Qt.formatDate(cards.now, "dddd d MMMM")
    Text { x: 20; y: 18; text: Qt.formatDate(cards.now, "dddd").toUpperCase(); color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Bold }
    Text { x: 18; y: 34; text: Qt.formatDate(cards.now, "d"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 52; font.weight: Font.Light }
    WidgetNext { visible: dates.next.length > 0; x: 20; y: 100; width: parent.width - 32; height: parent.height - y - 12; list: dates.next; today: dates.today }
    Text { visible: dates.next.length === 0; x: 20; y: 128; text: Qt.formatDate(cards.now, "MMMM yyyy"); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
}
