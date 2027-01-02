import QtQuick
import qs.theme

// How far something is, with words over it. Less than nothing: nobody knows, and the bar is full and faint.
Column {
    id: bar
    property string words: ""
    property real part: -1
    width: parent ? parent.width : 0
    spacing: Theme.space2
    Accessible.role: Accessible.ProgressBar
    Accessible.name: bar.words + (bar.part > 0 ? ", " + Math.round(bar.part * 100) + " per cent" : "")
    Text {
        width: parent.width
        wrapMode: Text.WordWrap
        text: bar.words + (bar.part > 0 ? "  " + Math.round(bar.part * 100) + "%" : "")
        textFormat: Text.PlainText
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    Rectangle {
        width: parent.width
        height: 6
        radius: 3
        color: Theme.alpha(Theme.c.accent, Theme.pressAlpha)
        Rectangle { width: Math.round(parent.width * Math.max(0, Math.min(1, bar.part))); height: 6; radius: 3; color: Theme.c.accent }
    }
}
