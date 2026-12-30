import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Native OSmund Mobile SMS Messaging panel backed by /usr/lib/osmund/telephony (ModemManager).
Rectangle {
    id: msgs
    objectName: "phone-messages"
    Accessible.role: Accessible.Pane
    Accessible.name: "Messages"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_TELEPHONY_HELPER") || "/usr/lib/osmund/telephony"
    property var threads: []
    property string toNumber: ""
    property string draftText: ""
    property string statusLine: "Native SMS · Zero Cloud Sync"

    Component.onCompleted: listProc.running = true

    function sendNow() {
        if (msgs.toNumber.trim().length < 2 || msgs.draftText.trim() === "") {
            msgs.statusLine = "Enter a number and message";
            return;
        }
        sendProc.targetNumber = msgs.toNumber.trim();
        sendProc.targetBody = msgs.draftText.trim();
        sendProc.running = true;
    }

    Process {
        id: listProc
        command: [msgs.helper, "sms-list"]
        stdout: StdioCollector { id: lOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(lOut.text);
                if (j && j.ok) msgs.threads = j.threads || [];
            } catch (e) {}
        }
    }
    Process {
        id: sendProc
        property string targetNumber: ""
        property string targetBody: ""
        command: [msgs.helper, "sms-send", targetNumber, targetBody]
        stdout: StdioCollector { id: sOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(sOut.text);
                if (j && j.ok) {
                    msgs.draftText = "";
                    msgs.statusLine = "Sent to " + j.message.peer;
                    listProc.running = true;
                } else if (j && j.error) {
                    msgs.statusLine = j.error;
                }
            } catch (e) {}
        }
    }

    height: Math.min(parent ? parent.height - 32 : 700, col.height + 32)
    radius: Theme.panelRadius(Theme.radiusLg)
    color: Theme.panelBg
    border.width: 1
    border.color: Theme.panelBorder
    GlassRim {}

    Column {
        id: col
        x: 16
        y: 16
        width: parent.width - 32
        spacing: 12

        Item {
            width: parent.width
            height: 32
            Text { text: "Messages"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.Bold; anchors.verticalCenter: parent.verticalCenter }
            ObButton { semanticId: "messages-close"; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: "Done"; onClicked: msgs.closeRequested() }
        }

        Text { width: parent.width; text: msgs.statusLine; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textSm; elide: Text.ElideRight }

        Rectangle {
            width: parent.width
            height: 44
            radius: Theme.radius
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            TextInput {
                anchors.fill: parent
                anchors.margins: 10
                text: msgs.toNumber
                onTextChanged: msgs.toNumber = text
                color: Theme.c.fg
                font.family: Theme.mono
                font.pixelSize: Theme.text
                onActiveFocusChanged: if (activeFocus) Theme.fieldTapped()
            }
        }

        Row {
            width: parent.width
            spacing: 8
            Rectangle {
                width: parent.width - 88
                height: 44
                radius: Theme.radius
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                TextInput {
                    anchors.fill: parent
                    anchors.margins: 10
                    text: msgs.draftText
                    onTextChanged: msgs.draftText = text
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.text
                    onActiveFocusChanged: if (activeFocus) Theme.fieldTapped()
                    onAccepted: msgs.sendNow()
                }
            }
            ObButton { semanticId: "messages-send"; width: 80; height: 44; kind: "primary"; text: "Send"; onClicked: msgs.sendNow() }
        }

        Repeater {
            model: msgs.threads.slice(0, 6)
            delegate: Rectangle {
                required property var modelData
                width: col.width
                height: 58
                radius: Theme.radius
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    x: 12
                    width: parent.width - 24
                    spacing: 2
                    Text { text: modelData.peer; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Text { width: parent.width; text: modelData.last.text; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; elide: Text.ElideRight }
                }
                MouseArea { anchors.fill: parent; onClicked: msgs.toNumber = modelData.peer }
            }
        }
    }
}
