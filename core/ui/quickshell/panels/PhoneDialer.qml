import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Native OSmund Mobile Phone Dialler backed by /usr/lib/osmund/telephony (ModemManager).
Rectangle {
    id: dialer
    objectName: "phone-dialer"
    Accessible.role: Accessible.Pane
    Accessible.name: "Phone dialler"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_TELEPHONY_HELPER") || "/usr/lib/osmund/telephony"
    property string number: ""
    property string statusLine: "Ready · ModemManager"
    property var activeCall: null
    property var history: []

    Component.onCompleted: { statusProc.running = true; callsProc.running = true; }

    function dialNow() {
        if (dialer.number.trim().length < 2) { dialer.statusLine = "Enter a number"; return; }
        dialProc.targetNumber = dialer.number.trim();
        dialProc.running = true;
    }
    function hangupNow() {
        hangupProc.running = true;
    }

    Process {
        id: statusProc
        command: [dialer.helper, "status"]
        stdout: StdioCollector { id: stOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(stOut.text);
                if (j && j.ok) {
                    dialer.statusLine = j.modem_present
                        ? (j.operator + " · " + j.network_tech + " · " + j.signal_percent + "%")
                        : (j.operator || "No SIM / modem inactive");
                }
            } catch (e) {}
        }
    }
    Process {
        id: callsProc
        command: [dialer.helper, "calls"]
        stdout: StdioCollector { id: cOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(cOut.text);
                if (j && j.ok) {
                    dialer.activeCall = j.active || null;
                    dialer.history = j.history || [];
                }
            } catch (e) {}
        }
    }
    Process {
        id: dialProc
        property string targetNumber: ""
        command: [dialer.helper, "dial", targetNumber]
        stdout: StdioCollector { id: dOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(dOut.text);
                if (j && j.ok) {
                    dialer.activeCall = j.call;
                    dialer.statusLine = "Calling " + j.call.number + "…";
                    callsProc.running = true;
                } else if (j && j.error) {
                    dialer.statusLine = j.error;
                }
            } catch (e) {}
        }
    }
    Process {
        id: hangupProc
        command: [dialer.helper, "hangup"]
        onExited: (code, status) => {
            dialer.activeCall = null;
            dialer.statusLine = "Call ended";
            callsProc.running = true;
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
        spacing: 14

        Item {
            width: parent.width
            height: 32
            Text { text: "Phone"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.Bold; anchors.verticalCenter: parent.verticalCenter }
            ObButton { semanticId: "dialer-close"; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: "Done"; onClicked: dialer.closeRequested() }
        }

        Text {
            width: parent.width
            text: dialer.statusLine
            color: Theme.c.muted
            font.family: Theme.mono
            font.pixelSize: Theme.textSm
            elide: Text.ElideRight
        }

        Rectangle {
            width: parent.width
            height: 54
            radius: Theme.radius
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            Text {
                anchors.centerIn: parent
                text: dialer.number !== "" ? dialer.number : "Enter number"
                color: dialer.number !== "" ? Theme.c.fg : Theme.c.muted
                font.family: Theme.mono
                font.pixelSize: Theme.textXl
                font.weight: Font.DemiBold
            }
        }

        Grid {
            anchors.horizontalCenter: parent.horizontalCenter
            columns: 3
            rowSpacing: 10
            columnSpacing: 14
            Repeater {
                model: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]
                delegate: Rectangle {
                    required property string modelData
                    width: Math.floor((col.width - 28) / 3)
                    height: 54
                    radius: Theme.radiusLg
                    color: kMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Text {
                        anchors.centerIn: parent
                        text: modelData
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textXl
                        font.weight: Font.DemiBold
                    }
                    MouseArea {
                        id: kMa
                        anchors.fill: parent
                        onClicked: if (dialer.number.length < 20) dialer.number += modelData
                    }
                }
            }
        }

        Row {
            width: parent.width
            spacing: 10
            ObButton {
                semanticId: "dialer-call"
                width: dialer.activeCall ? (parent.width - 10) / 2 : parent.width - 96
                height: 50
                kind: "primary"
                text: dialer.activeCall ? "Hang up" : "Call"
                onClicked: dialer.activeCall ? dialer.hangupNow() : dialer.dialNow()
            }
            ObButton {
                visible: !dialer.activeCall
                semanticId: "dialer-backspace"
                width: 86
                height: 50
                text: "⌫"
                onClicked: dialer.number = dialer.number.slice(0, -1)
            }
        }
    }
}
