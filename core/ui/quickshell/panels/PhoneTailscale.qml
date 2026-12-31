import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Tailscale: on or off, this phone's address, and the other devices on your private network.
Rectangle {
    id: ts
    objectName: "phone-tailscale"
    Accessible.role: Accessible.Pane
    Accessible.name: "Tailscale"
    signal closeRequested()
    signal openLink(string url)

    property string state: ""          // Running | Stopped | NeedsLogin | ""
    property string address: ""
    property string account: ""
    property string loginUrl: ""
    property string note: ""
    property var peers: []
    readonly property bool on: ts.state === "Running"

    onVisibleChanged: if (visible) { ts.note = ""; readProc.running = true; }
    Timer { interval: 4000; repeat: true; running: ts.visible; onTriggered: readProc.running = true }

    Process {
        id: readProc
        command: ["tailscale", "status", "--json"]
        stdout: StdioCollector { id: readOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(readOut.text);
                ts.state = j.BackendState || "";
                ts.loginUrl = j.AuthURL || "";
                ts.address = j.Self && j.Self.TailscaleIPs ? j.Self.TailscaleIPs[0] : "";
                ts.account = j.CurrentTailnet ? j.CurrentTailnet.Name : "";
                const p = j.Peer || {};
                ts.peers = Object.keys(p).map(k => ({ name: String(p[k].HostName), os: String(p[k].OS || ""), ip: (p[k].TailscaleIPs || [""])[0], online: p[k].Online === true }))
                    .sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name));
            } catch (e) { ts.state = ""; }
        }
    }
    Process {
        id: setProc
        property bool up: true
        command: ["tailscale", setProc.up ? "up" : "down", setProc.up ? "--timeout=8s" : "--accept-risk=lose-ssh"]
        onExited: (code, status) => { if (code !== 0 && !setProc.up) ts.note = "Couldn't switch Tailscale off"; readProc.running = true; }
    }

    color: Theme.c.bg
    Flickable {
        anchors.fill: parent
        contentHeight: col.height + 24
        clip: true
        Column {
            id: col
            x: 16
            width: parent.width - 32
            spacing: 14
            Item {
                width: parent.width
                height: 64
                Text { anchors.verticalCenter: parent.verticalCenter; text: "Tailscale"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 28; font.weight: Font.Bold }
            }
            Rectangle {
                objectName: "tailscale-switch"
                Accessible.role: Accessible.Button
                Accessible.name: ts.on ? "Turn Tailscale off" : "Turn Tailscale on"
                width: parent.width
                height: 92
                radius: 22
                color: ts.on ? Theme.alpha(Theme.c.green, 0.16) : Theme.c.surface
                border.width: 1
                border.color: ts.on ? Theme.c.green : Theme.c.border
                Column {
                    x: 20
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 4
                    Text { text: setProc.running ? "One moment…" : ts.on ? "Connected" : ts.state === "NeedsLogin" ? "Sign in needed" : ts.state === "" ? "Not running" : "Off"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
                    Text { text: ts.on ? ts.address : "Tap to connect"; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textLg }
                }
                Rectangle {
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    anchors.verticalCenter: parent.verticalCenter
                    width: 60; height: 34; radius: 17
                    color: ts.on ? Theme.c.green : Theme.c.border
                    Rectangle { x: ts.on ? 29 : 3; y: 3; width: 28; height: 28; radius: height / 2; color: Theme.onAccent }
                }
                MouseArea { anchors.fill: parent; onClicked: if (!setProc.running) { setProc.up = !ts.on; setProc.running = true; } }
            }
            ObButton { visible: ts.loginUrl !== ""; width: parent.width; height: 54; kind: "primary"; text: "Sign in"; onClicked: ts.openLink(ts.loginUrl) }
            Text { visible: ts.note !== ""; width: parent.width; text: ts.note; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; wrapMode: Text.WordWrap }
            Text { visible: ts.account !== ""; width: parent.width; text: "Network: " + ts.account; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: 14; elide: Text.ElideRight }
            Text { visible: ts.peers.length > 0; text: "Your devices"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 18; font.weight: Font.DemiBold }
            Rectangle {
                visible: ts.peers.length > 0
                width: parent.width
                height: list.height
                radius: 20
                color: Theme.c.surface
                Column {
                    id: list
                    width: parent.width
                    Repeater {
                        model: ts.peers
                        delegate: Item {
                            required property var modelData
                            required property int index
                            width: list.width
                            height: 64
                            Rectangle { visible: index > 0; x: 44; width: parent.width - 44; height: 1; color: Theme.c.border }
                            Rectangle { x: 20; anchors.verticalCenter: parent.verticalCenter; width: 10; height: 10; radius: 5; color: modelData.online ? Theme.c.green : Theme.c.border }
                            Text { x: 44; y: 12; width: parent.width - 60; text: modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 16; font.weight: Font.Medium; elide: Text.ElideRight }
                            Text { x: 44; y: 35; width: parent.width - 60; text: modelData.ip + (modelData.os !== "" ? " · " + modelData.os : ""); color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.text; elide: Text.ElideRight }
                        }
                    }
                }
            }
        }
    }
}
