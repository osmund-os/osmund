import Quickshell
import QtQuick
import qs.theme

// The date in one plain line, straight on the wallpaper, and what is next today below it. A tap opens the Calendar.
HomeWidget {
    id: w
    ownTap: Everyday.there
    onTapped: w.open("calendar", "")
    WidgetDates { id: dates; awake: w.awake; days: 1 }
    readonly property var e: dates.next.length > 0 ? dates.next[0] : null
    color: "transparent"
    border.width: 0
    SystemClock { id: now; precision: SystemClock.Minutes }
    Text { x: Theme.space3; y: Math.round((parent.height - height) / 2) - (w.e ? 12 : 0); text: Qt.formatDate(now.date, "ddd, d MMM"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl }
    Text { visible: w.e !== null; x: Theme.space3; y: Math.round((parent.height - height) / 2) + 16; width: parent.width - 2 * x; elide: Text.ElideRight; text: !w.e ? "" : (w.e.all || w.e.day < dates.today ? "" : w.e.start + "  ") + w.e.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
}
