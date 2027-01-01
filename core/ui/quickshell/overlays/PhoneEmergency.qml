import QtQuick
import qs.controls
import qs.theme

// Calls for help from a locked phone, by anyone who holds it. Only these numbers, and nothing of the owner's shows.
// Opening it and pressing a number are two separate presses, so a pocket doesn't call.
Rectangle {
    id: help
    objectName: "phone-emergency"
    Accessible.role: Accessible.Pane
    Accessible.name: "Emergency call"
    property string problem: ""        // why usual calls don't work now, or nothing
    signal called(string number)
    signal closeRequested()
    color: Theme.c.bg
    MouseArea { anchors.fill: parent }     // nothing behind it can be pressed

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        width: parent.width - 48
        y: DisplaySafeArea.beside(Math.max(24, Math.round((parent.height - height) / 2)), height, 8, parent.height)
        spacing: DisplaySafeArea.low ? 10 : 16
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: "Emergency call"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 28; font.weight: Font.Bold }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: "Police, ambulance, fire or coastguard"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textLg }
        Repeater {
            model: [ { number: "999", say: "Call 999", kind: "danger", tall: 84 }, { number: "112", say: "Call 112", kind: "", tall: 60 } ]
            delegate: ObButton {
                required property var modelData
                semanticId: "emergency-" + modelData.number
                width: parent.width
                height: modelData.tall
                kind: modelData.kind
                text: modelData.say
                onClicked: help.called(modelData.number)
            }
        }
        Text { visible: help.problem !== ""; width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: help.problem + ". Another network may still carry an emergency call, so try."; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 12
            ObButton { semanticId: "emergency-111"; width: 132; height: 52; text: "NHS 111"; onClicked: help.called("111") }
            ObButton { semanticId: "emergency-101"; width: 132; height: 52; text: "Police 101"; onClicked: help.called("101") }
        }
        ObButton { semanticId: "emergency-back"; anchors.horizontalCenter: parent.horizontalCenter; width: 132; height: 52; kind: "ghost"; text: "Back"; onClicked: help.closeRequested() }
    }
}
