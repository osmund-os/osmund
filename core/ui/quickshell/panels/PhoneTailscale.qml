import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Tailscale: on or off, this phone's address, other devices on your private network,
// and sandboxed `osmund-headless dev` projects shared with this phone.
Rectangle {
    id: ts
    objectName: "phone-tailscale"
    Accessible.role: Accessible.Pane
    Accessible.name: "Tailscale"
    signal closeRequested()
    signal openLink(string url)
    signal sendFile()
    signal openProject(string computer, string project)

    readonly property var validName: /^[A-Za-z0-9_][A-Za-z0-9._-]{0,99}$/
    function isValidName(name) {
        return typeof name === "string" && ts.validName.test(name);
    }

    // A device that was tapped, and the projects it lets this phone open (`osmund-headless dev`)
    property string chosen: ""
    property var projects: []
    property string projectNote: ""
    property bool loadingProjects: false
    readonly property string helper: Quickshell.env("OSMUND_DEV_HELPER") || "/usr/local/bin/osmund-headless"

    function clearSelection() {
        askProc.running = false;
        askProc.about = "";
        ts.chosen = "";
        ts.projects = [];
        ts.projectNote = "";
        ts.loadingProjects = false;
    }

    function queryProjects(dns) {
        if (!ts.on || !ts.isValidName(dns)) {
            ts.clearSelection();
            return;
        }
        ts.chosen = dns;
        ts.projects = [];
        ts.projectNote = "Looking for shared projects…";
        ts.loadingProjects = true;
        askProc.running = false;
        askProc.about = dns;
        askProc.command = ["sh", "-c", "exec \"$0\" dev projects \"$1\" 2>&1", ts.helper, dns];
        askProc.running = true;
    }

    function choose(peer) {
        if (!ts.on || !peer || !peer.online || !ts.isValidName(peer.dns)) return;
        if (ts.chosen === peer.dns) { ts.clearSelection(); return; }
        ts.queryProjects(peer.dns);
    }

    function refreshProjects() {
        if (!ts.on || !ts.isValidName(ts.chosen)) { ts.clearSelection(); return; }
        ts.queryProjects(ts.chosen);
    }

    function launchProject(computer, project) {
        if (!ts.on || !ts.isValidName(computer) || !ts.isValidName(project)) return;
        ts.openProject(computer, project);
    }

    Process {
        id: askProc
        property string about: ""
        stdout: StdioCollector { id: askOut }
        onExited: (code, status) => {
            if (askProc.about !== ts.chosen || !ts.on) return;
            ts.loadingProjects = false;
            const why = askOut.text;
            const seen = ({});
            const found = [];
            if (code === 0) {
                const lines = why.split("\n");
                for (let i = 0; i < lines.length; i++) {
                    const name = lines[i].trim();
                    if (ts.isValidName(name) && !seen[name]) {
                        seen[name] = true;
                        found.push(name);
                    }
                }
            }
            ts.projects = found;
            ts.projectNote = found.length > 0 ? ""
                : (code === 0 || why.indexOf("nothing is shared") >= 0)
                    ? "No projects are shared with this phone. On that computer, run:\nosmund-headless dev share <folder> --with " + ts.ownName
                : why.indexOf("doesn't answer") >= 0
                    ? "It doesn't share projects, or it is asleep."
                : "Couldn't ask it for projects.";
        }
    }
    property string ownName: "osmund-phone"

    property string state: ""          // Running | Stopped | NeedsLogin | ""
    property string address: ""
    property string account: ""
    property string loginUrl: ""
    property string note: ""
    property var peers: []
    readonly property bool on: ts.state === "Running"

    function refreshStatus() {
        if (!readProc.running) readProc.running = true;
    }

    onVisibleChanged: if (visible) { ts.note = ""; ts.clearSelection(); ts.refreshStatus(); }
    Timer { interval: 4000; repeat: true; running: ts.visible && Theme.awake; onTriggered: ts.refreshStatus() }

    Process {
        id: readProc
        command: ["tailscale", "status", "--json"]
        stdout: StdioCollector { id: readOut }
        onExited: (code, status) => {
            try {
                if (code !== 0) throw new Error("tailscale status failed");
                const j = JSON.parse(readOut.text);
                ts.state = j.BackendState || "";
                ts.loginUrl = j.AuthURL || "";
                ts.ownName = j.Self && j.Self.DNSName ? String(j.Self.DNSName).split(".")[0] : "osmund-phone";
                ts.account = j.CurrentTailnet ? String(j.CurrentTailnet.Name || "") : "";
                if (ts.state !== "Running") {
                    ts.address = "";
                    ts.peers = [];
                    ts.clearSelection();
                    return;
                }
                ts.address = j.Self && j.Self.TailscaleIPs && j.Self.TailscaleIPs.length > 0 ? String(j.Self.TailscaleIPs[0]) : "";
                const p = j.Peer || {};
                const nextPeers = Object.keys(p).map(k => {
                    const dns = String(p[k].DNSName || "").split(".")[0];
                    return {
                        name: String(p[k].HostName || dns || k),
                        dns: dns,
                        validDns: ts.isValidName(dns),
                        os: String(p[k].OS || ""),
                        ip: (p[k].TailscaleIPs || [""])[0],
                        online: p[k].Online === true
                    };
                }).sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name));
                ts.peers = nextPeers;
                if (ts.chosen !== "" && !nextPeers.some(x => x.online && x.validDns && x.dns === ts.chosen)) {
                    ts.clearSelection();
                }
            } catch (e) {
                ts.state = "";
                ts.address = "";
                ts.account = "";
                ts.loginUrl = "";
                ts.peers = [];
                ts.clearSelection();
            }
        }
    }
    Process {
        id: setProc
        property bool up: true
        command: ["tailscale", setProc.up ? "up" : "down", setProc.up ? "--timeout=8s" : "--accept-risk=lose-ssh"]
        onExited: (code, status) => { if (code !== 0 && !setProc.up) ts.note = "Couldn't switch Tailscale off"; ts.refreshStatus(); }
    }

    color: Theme.c.bg
    Flickable {
        anchors.fill: parent
        contentHeight: col.height + 24
        clip: true
        Column {
            id: col
            x: Theme.space4
            width: parent.width - Theme.space4 * 2
            spacing: Theme.space4 - 2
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
                radius: Theme.panelRadius(Theme.radiusLg)
                color: ts.on ? Theme.alpha(Theme.c.green, 0.16) : Theme.panelBg
                border.width: 1
                border.color: ts.on ? Theme.c.green : Theme.panelBorder
                GlassRim { radius: parent.radius }
                Column {
                    x: 20
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Theme.space1
                    Text { text: setProc.running ? "One moment…" : ts.on ? "Connected" : ts.state === "NeedsLogin" ? "Sign in needed" : ts.state === "" ? "Not running" : "Off"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
                    Text { text: ts.on ? ts.address : "Tap to connect"; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textLg }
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
            Text { visible: ts.note !== ""; width: parent.width; text: ts.note; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; wrapMode: Text.WordWrap }
            Text { visible: ts.on && ts.account !== ""; width: parent.width; text: "Network: " + ts.account; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd; elide: Text.ElideRight }
            Rectangle {
                visible: !ts.on
                objectName: "tailscale-disconnected-note"
                width: parent.width
                height: disCol.implicitHeight + Theme.space4 * 2
                radius: Theme.panelRadius(Theme.radiusLg)
                color: Theme.panelBg
                border.width: 1
                border.color: Theme.panelBorder
                GlassRim { radius: parent.radius }
                Column {
                    id: disCol
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - Theme.space4 * 2
                    spacing: Theme.space2
                    Text {
                        width: parent.width
                        text: "Shared dev projects unavailable"
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textLg
                        font.weight: Font.DemiBold
                        wrapMode: Text.Wrap
                    }
                    Text {
                        width: parent.width
                        text: "Connect to Tailscale to discover your devices and open sandboxed osmund-headless dev projects."
                        textFormat: Text.PlainText
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        wrapMode: Text.Wrap
                    }
                }
            }
            Rectangle {
                visible: ts.on && ts.peers.length === 0
                objectName: "tailscale-empty-peers"
                width: parent.width
                height: emptyCol.implicitHeight + Theme.space4 * 2
                radius: Theme.panelRadius(Theme.radiusLg)
                color: Theme.panelBg
                border.width: 1
                border.color: Theme.panelBorder
                GlassRim { radius: parent.radius }
                Column {
                    id: emptyCol
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - Theme.space4 * 2
                    spacing: Theme.space2
                    Text {
                        width: parent.width
                        text: "No other devices on this network"
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textLg
                        font.weight: Font.DemiBold
                        wrapMode: Text.Wrap
                    }
                    Text {
                        width: parent.width
                        text: "Sign in to Tailscale on another computer, then run:\nosmund-headless dev share <folder> --with " + ts.ownName
                        textFormat: Text.PlainText
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        wrapMode: Text.Wrap
                    }
                }
            }
            Text { visible: ts.on && ts.peers.length > 0; text: "Your devices"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 18; font.weight: Font.DemiBold }
            Rectangle {
                visible: ts.on && ts.peers.length > 0
                width: parent.width
                height: list.height
                radius: Theme.panelRadius(Theme.radiusLg)
                color: Theme.panelBg
                border.width: 1
                border.color: Theme.panelBorder
                GlassRim { radius: parent.radius }
                Column {
                    id: list
                    width: parent.width
                    Repeater {
                        model: ts.peers
                        delegate: Item {
                            id: peer
                            required property var modelData
                            required property int index
                            readonly property bool interactive: ts.on && modelData.online && modelData.validDns
                            readonly property bool open: peer.interactive && ts.chosen === modelData.dns
                            objectName: "peer-" + modelData.dns
                            Accessible.role: Accessible.Button
                            Accessible.name: modelData.name + (modelData.online ? ", online" : ", offline")
                            Accessible.onPressAction: if (peer.interactive) ts.choose(peer.modelData)
                            width: list.width
                            height: 64 + (peer.open ? more.height + Theme.space3 : 0)
                            MouseArea { width: parent.width; height: 64; enabled: peer.interactive; onClicked: ts.choose(peer.modelData) }
                            Column {
                                id: more
                                visible: peer.open
                                x: 44
                                y: 64
                                width: parent.width - 60
                                spacing: Theme.space2
                                Text {
                                    width: parent.width
                                    text: "Shared projects (osmund-headless dev)"
                                    color: Theme.c.muted
                                    font.family: Theme.font
                                    font.pixelSize: Theme.textMd
                                    font.weight: Font.DemiBold
                                    elide: Text.ElideRight
                                }
                                Repeater {
                                    model: peer.open ? ts.projects : []
                                    delegate: ObButton {
                                        required property string modelData
                                        semanticId: "project-" + modelData
                                        width: more.width
                                        height: 48
                                        kind: "primary"
                                        text: "Open " + modelData
                                        onClicked: ts.launchProject(ts.chosen, modelData)
                                    }
                                }
                                Text { visible: ts.projectNote !== ""; width: parent.width; text: ts.projectNote; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text; wrapMode: Text.Wrap }
                                Row {
                                    width: more.width
                                    spacing: Theme.space2
                                    ObButton {
                                        semanticId: "refresh-projects"
                                        width: Math.floor((more.width - Theme.space2) / 2)
                                        height: 48
                                        text: ts.loadingProjects ? "Checking…" : "Refresh"
                                        enabled_: !ts.loadingProjects
                                        onClicked: ts.refreshProjects()
                                    }
                                    ObButton {
                                        semanticId: "send-file"
                                        width: more.width - Math.floor((more.width - Theme.space2) / 2) - Theme.space2
                                        height: 48
                                        text: "Send a file"
                                        onClicked: ts.sendFile()
                                    }
                                }
                            }
                            Rectangle { visible: index > 0; x: 44; width: parent.width - 44; height: 1; color: Theme.c.border }
                            Rectangle { x: 20; y: 27; width: 10; height: 10; radius: 5; color: modelData.online ? Theme.c.green : Theme.c.border }
                            Text { x: 44; y: 12; width: parent.width - 84; text: modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 16; font.weight: Font.Medium; elide: Text.ElideRight }
                            Text { x: 44; y: 35; width: parent.width - 84; text: modelData.ip + (modelData.os !== "" ? " · " + modelData.os : ""); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.text; elide: Text.ElideRight }
                            Text {
                                visible: peer.interactive
                                anchors.right: parent.right
                                anchors.rightMargin: Theme.space4
                                y: 20
                                text: peer.open ? "▴" : "▾"
                                color: Theme.c.muted
                                font.family: Theme.font
                                font.pixelSize: Theme.textLg
                            }
                        }
                    }
                }
            }
        }
    }
}
