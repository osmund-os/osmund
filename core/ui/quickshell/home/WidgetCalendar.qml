import Quickshell
import QtQuick
import qs.theme
import "../panels/Days.js" as Days

// This month, or only today in a small one. Weeks begin on Monday. Days with something on have a dot, and a wide one
// has what is next beside the month. A tap opens the Calendar.
HomeWidget {
    id: w
    ownTap: Everyday.there
    onTapped: w.open("calendar", "")
    readonly property bool beside: w.month && w.span.w > 3
    WidgetDates { id: dates; awake: w.awake; days: 42 }
    readonly property int first: Days.dayOf(now.date.getFullYear(), now.date.getMonth() + 1, 1)
    SystemClock { id: now; precision: SystemClock.Hours }
    readonly property int day: now.date.getDate()
    readonly property int days: new Date(now.date.getFullYear(), now.date.getMonth() + 1, 0).getDate()
    readonly property int before: (new Date(now.date.getFullYear(), now.date.getMonth(), 1).getDay() + 6) % 7
    readonly property bool month: w.span.w > 1 && w.span.h > 1
    Column {
        visible: !w.month
        anchors.centerIn: parent
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: Qt.formatDate(now.date, "ddd"); color: Theme.c.accent; font.family: Theme.font; font.weight: Font.DemiBold; font.pixelSize: Theme.textSm }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: String(w.day); color: Theme.c.fg; font.family: Theme.font; font.weight: Font.Bold; font.pixelSize: Theme.textDisplay }
    }
    Column {
        visible: w.month
        x: Theme.space3
        y: Theme.space3
        width: parent.width - 2 * Theme.space3
        spacing: Theme.space1
        Text { text: Qt.formatDate(now.date, "MMMM yyyy"); color: Theme.c.fg; font.family: Theme.font; font.weight: Font.DemiBold; font.pixelSize: Theme.textMd }
        Grid {
            id: cells
            columns: 7
            readonly property real side: ((w.beside ? w.width / 2 : w.width) - 2 * Theme.space3) / 7
            readonly property real high: (w.height - 2 * Theme.space3 - Theme.textMd * 1.6) / 7
            Repeater {
                model: 7 + w.before + w.days
                delegate: Item {
                    id: cell
                    required property int index
                    readonly property int number: cell.index - 7 - w.before + 1
                    width: cells.side
                    height: cells.high
                    Rectangle { visible: cell.number === w.day; anchors.centerIn: parent; width: Math.min(cells.side, cells.high); height: width; radius: width / 2; color: Theme.c.accent }
                    Rectangle { visible: cell.number > 0 && cell.number !== w.day && !!dates.marks[w.first + cell.number - 1]; anchors.horizontalCenter: parent.horizontalCenter; anchors.bottom: parent.bottom; width: 3; height: 3; radius: 1.5; color: Theme.c.fg }
                    Text { anchors.centerIn: parent; text: cell.index < 7 ? "MTWTFSS".charAt(cell.index) : cell.number > 0 ? String(cell.number) : ""; color: cell.number === w.day ? Theme.onAccent : cell.index < 7 ? Theme.c.muted : dates.free[w.first + cell.number - 1] ? Theme.redText : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs }
                }
            }
        }
    }
    WidgetNext { visible: w.beside; x: Math.round(parent.width / 2) + Theme.space2; y: Theme.space3; width: parent.width - x - Theme.space3; height: parent.height - 2 * Theme.space3; list: dates.next; today: dates.today }
}
