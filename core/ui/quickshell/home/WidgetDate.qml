import Quickshell
import QtQuick
import qs.theme

// The date in one plain line, straight on the wallpaper.
HomeWidget {
    color: "transparent"
    border.width: 0
    SystemClock { id: now; precision: SystemClock.Minutes }
    Text { x: Theme.space3; anchors.verticalCenter: parent.verticalCenter; text: Qt.formatDate(now.date, "ddd, d MMM"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl }
}
