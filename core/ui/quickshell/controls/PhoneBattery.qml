import QtQuick
import qs.theme

// The battery in the pull-down: how full it is and for how long, and how worn. What the phone's gauge
// doesn't say isn't shown.
Rectangle {
    id: card
    property var info: ({ present: false })
    readonly property bool known: card.info.present === true
    readonly property int percent: card.known && card.info.percent !== null ? card.info.percent : 0
    readonly property bool low: card.percent <= 15 && card.info.charging !== true
    function span(m) { return m >= 60 ? Math.floor(m / 60) + " h " + (m % 60) + " min" : m + " min"; }
    readonly property string line: !card.known ? "" : card.info.full ? "Full" : card.info.charging ? (card.info.minutes !== null ? "Full in " + card.span(card.info.minutes) : "Charging") : card.info.minutes !== null ? "About " + card.span(card.info.minutes) + " left" : "On battery"
    readonly property string worn: !card.known ? "" : [card.info.health !== null ? "Health " + card.info.health + "%" : "", card.info.cycles !== null ? card.info.cycles + " charges" : "", card.info.temp !== null ? card.info.temp + "°C" : ""].filter(t => t !== "").join(" · ")
    objectName: "shade-battery"
    Accessible.role: Accessible.StaticText
    Accessible.name: "Battery " + card.percent + "%, " + card.line + ", " + card.worn
    height: 64
    radius: Theme.phoneOsmund ? Theme.radiusLg : 24
    color: Theme.c.surface
    border.width: Theme.phoneOsmund ? 1 : 0
    border.color: Theme.c.border
    Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: "battery"; size: Theme.iconLg; ink: card.low ? Theme.redText : Theme.c.fg }
    Column {
        x: 56
        width: parent.width - 72
        anchors.verticalCenter: parent.verticalCenter
        spacing: 2
        Text { width: parent.width; elide: Text.ElideRight; text: card.known ? card.percent + "% · " + card.line : "Battery"; color: card.low ? Theme.redText : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
        Text { width: parent.width; elide: Text.ElideRight; text: card.worn; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    }
}
