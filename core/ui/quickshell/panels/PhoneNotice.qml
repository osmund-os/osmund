import QtQuick
import qs.controls
import qs.theme

// Something to know before going on. kind: "plain" | "careful" | "stop"
Rectangle {
    id: notice
    clip: true
    property string kind: "plain"
    property string title: ""
    property string text: ""
    readonly property color ink: notice.kind === "stop" ? Theme.redText : notice.kind === "careful" ? Theme.yellowText : Theme.c.fg
    width: parent ? parent.width : 0
    height: words.height + 2 * Theme.space3
    radius: Theme.radius
    color: notice.kind === "plain" ? Theme.c.surface : Theme.alpha(notice.kind === "stop" ? Theme.c.red : Theme.c.yellow, 0.12)
    border.width: notice.kind === "plain" && !Theme.phoneOsmund ? 0 : 1
    border.color: notice.kind === "plain" ? Theme.c.border : notice.ink
    Accessible.role: Accessible.StaticText
    Accessible.name: notice.title + ". " + notice.text
    Glyph { x: Theme.space3; y: Theme.space3; name: notice.kind === "stop" ? "close" : notice.kind === "careful" ? "shield" : "info"; size: Theme.iconLg; ink: notice.ink }
    Column {
        id: words
        x: 48
        y: Theme.space3
        width: parent.width - x - Theme.space3
        spacing: Theme.space1
        Text { width: parent.width; visible: notice.title !== ""; text: notice.title; textFormat: Text.PlainText; wrapMode: Text.Wrap; color: notice.ink; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        Text { width: parent.width; visible: notice.text !== ""; text: notice.text; textFormat: Text.PlainText; wrapMode: Text.Wrap; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
    }
}
