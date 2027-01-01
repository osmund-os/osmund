import Quickshell
import QtQuick
import qs.theme

// The large clock of the OSmund home, straight on the wallpaper, as big as its tile lets it be.
HomeWidget {
    id: w
    color: "transparent"
    border.width: 0
    SystemClock { id: now; precision: SystemClock.Minutes }
    Column {
        anchors.centerIn: parent
        anchors.verticalCenterOffset: w.span.h > 2 ? -Math.round(w.height * 0.08) : 0
        spacing: -2
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: Qt.formatTime(now.date, "HH:mm"); color: Theme.c.fg; font.family: Theme.font; font.weight: Font.Light; font.pixelSize: Math.round(Math.min(w.width * 0.18, w.height * (w.span.h > 1 ? 0.26 : 0.5))) }
        Text { visible: w.span.h > 1 && w.span.w > 1; anchors.horizontalCenter: parent.horizontalCenter; text: Qt.formatDate(now.date, "dddd d MMMM"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
    }
}
