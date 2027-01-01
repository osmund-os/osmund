import QtQuick
import qs.controls
import qs.panels
import qs.theme
import "AndroidWords.js" as Words

// An Android app was opened and has no window yet. The first one starts Android itself, which takes a while: it
// is the app's own start screen, and says so.
Rectangle {
    id: start
    objectName: "phone-app-start"
    Accessible.role: Accessible.Pane
    Accessible.name: "Opening " + start.name
    color: Theme.c.bg
    property var droid: null
    readonly property var app: start.droid ? start.droid.opening : null
    readonly property string wrong: start.droid ? start.droid.openingWrong : ""
    readonly property string name: start.app ? start.app.name : ""
    property int waited: 0
    signal closeRequested()
    Timer { interval: 1000; repeat: true; running: start.visible && start.app !== null; onTriggered: start.waited = Math.round((Date.now() - start.app.at) / 1000) }
    onAppChanged: start.waited = 0

    Column {
        anchors.centerIn: parent
        width: parent.width - 2 * Theme.space5
        spacing: Theme.space4
        PhoneAndroidIcon { anchors.horizontalCenter: parent.horizontalCenter; size: 112; name: start.name; icon: start.app ? start.app.icon : "" }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight; text: start.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
        Row {
            id: dots
            visible: start.wrong === ""
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: Theme.space2
            Repeater { model: 3; delegate: Rectangle { required property int index; width: 10; height: 10; radius: width / 2; color: start.waited % 3 === index ? Theme.c.accent : Theme.c.border } }
        }
        Text {
            objectName: "start-words"
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: start.wrong !== "" ? start.wrong : start.droid && start.droid.system === "on" ? (start.waited > 20 ? "It is taking longer than usual." : "Opening")
                : start.waited > 90 ? "Android is taking longer than usual. You can wait, or come back later." : "Getting Android ready. The first app after a restart can take up to a minute."
            textFormat: Text.PlainText
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
        ObButton { visible: start.wrong !== ""; semanticId: "start-again"; anchors.horizontalCenter: parent.horizontalCenter; width: 200; height: Theme.controlH; kind: "primary"; text: "Try again"; onClicked: start.droid.open(start.app) }
        ObButton { visible: start.wrong !== "" || start.waited > 20; semanticId: "start-close"; anchors.horizontalCenter: parent.horizontalCenter; width: 200; height: Theme.controlH; kind: "ghost"; text: "Close"; onClicked: start.closeRequested() }
    }
}
