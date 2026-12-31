import Quickshell
import QtQuick
import qs.theme

// The time, and the date where there is room.
HomeWidget {
    id: w
    SystemClock { id: now; precision: SystemClock.Minutes }
    Column {
        anchors.centerIn: parent
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: Qt.formatTime(now.date, "HH:mm"); color: Theme.c.fg; font.family: Theme.font; font.weight: Font.Bold; font.pixelSize: w.small ? Theme.textXl : w.span.h > 1 ? Theme.textDisplay * 1.5 : Theme.textDisplay }
        Text { visible: !w.small; anchors.horizontalCenter: parent.horizontalCenter; text: Qt.formatDate(now.date, "dddd d MMMM"); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    }
}
