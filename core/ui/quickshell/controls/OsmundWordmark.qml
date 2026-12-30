import QtQuick
import qs.theme

// Mark and name together, set as in core/brand/svg/osmund-wordmark-*.svg ("OS" in scarlet).
Row {
    id: word
    property real size: 28
    spacing: Math.round(size * 0.14)
    Accessible.role: Accessible.Graphic
    Accessible.name: "OSmund"
    OsmundMark { size: word.size; anchors.verticalCenter: parent.verticalCenter }
    Row {
        anchors.verticalCenter: parent.verticalCenter
        Repeater {
            model: ["OS", "mund"]
            delegate: Text {
                required property string modelData
                required property int index
                text: modelData
                color: index === 0 ? Theme.c.accent : Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Math.round(word.size * 0.65)
                font.weight: Font.ExtraBold
                font.letterSpacing: -word.size * 0.026
                Accessible.ignored: true
            }
        }
    }
}
