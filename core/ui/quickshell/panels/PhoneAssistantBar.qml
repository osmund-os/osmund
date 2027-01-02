import QtQuick
import qs.controls
import qs.theme

// In place of the status bar while the assistant uses an app: what it is doing, and the two ways to end that.
// It lies over the bar and not over the app, so it hides nothing that the person or the assistant looks at.
Rectangle {
    id: bar
    property var assist: null          // PhoneAssist
    readonly property bool yours: !!bar.assist && bar.assist.yours !== ""
    // The finger that lands on "Take over" is noticed before this hears of its press, and the button says "Carry on" by
    // then. So it only means that once it has been there for a moment to read
    property bool settled: false
    onYoursChanged: { bar.settled = false; if (bar.yours) settle.restart(); else settle.stop(); }
    Timer { id: settle; interval: 700; onTriggered: bar.settled = true }
    color: Theme.c.surface
    // The assistant can't see this, or it could press its own Stop
    Accessible.ignored: true
    readonly property var presses: [take, stop]
    Rectangle { x: 14; anchors.verticalCenter: parent.verticalCenter; width: 10; height: 10; radius: 5; color: bar.yours ? Theme.c.green : Theme.c.cyan }
    readonly property int takeW: bar.width < 420 ? 96 : 118
    readonly property int stopW: bar.width < 420 ? 68 : 90
    // Left of the camera hole, which only a whole screen has
    Text {
        x: 32
        width: DisplaySafeArea.top === 0 && bar.width > 420 ? Math.round(bar.width / 2) - 54 : take.x - 40
        anchors.verticalCenter: parent.verticalCenter
        text: !bar.assist ? "" : bar.yours ? bar.assist.yours : bar.assist.sign
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        maximumLineCount: 2
        elide: Text.ElideRight
        lineHeight: 0.95
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textSm
        font.weight: Font.DemiBold
    }
    // As tall as the bar, so a hurried thumb hits them. "Take over" and "Stop" act on press; "Carry on" acts on
    // release, or lifting the finger off it is seen as a touch and hands the phone straight back
    component Press: Item {
        id: press
        property string key: ""
        property string text: ""
        property color fill: Theme.c.border
        property bool release: false
        signal pressed()
        height: bar.height
        objectName: press.key
        Accessible.role: Accessible.Button
        Accessible.name: press.text
        Accessible.onPressAction: press.pressed()
        Rectangle { anchors.fill: parent; anchors.margins: 4; radius: height / 2; color: ma.pressed ? Qt.darker(press.fill, 1.2) : press.fill }
        Text { anchors.centerIn: parent; text: press.text; color: Theme.onColor(press.fill); font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.Bold }
        MouseArea {
            id: ma
            anchors.fill: parent
            onPressed: if (!press.release) press.pressed()
            onClicked: if (press.release) press.pressed()
        }
    }
    Press { id: take; key: "assistant-take"; x: stop.x - width - 4; width: bar.takeW; text: bar.yours ? "Carry on" : "Take over"; fill: bar.yours ? Theme.c.green : Theme.c.cyan; release: bar.yours; onPressed: if (bar.yours && bar.settled) bar.assist.carryOn(); else bar.assist.takeOver() }
    Press { id: stop; key: "assistant-bar-stop"; x: bar.width - width - 6; width: bar.stopW; text: "Stop"; fill: Theme.c.red; onPressed: bar.assist.stop() }
}
