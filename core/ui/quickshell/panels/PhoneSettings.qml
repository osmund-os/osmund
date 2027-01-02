import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// iOS / Android-style Settings app for OSmund Mobile (loaded only on phones, zero desktop overhead).
// Drives /usr/lib/osmund/mobile-wifi for live Wi-Fi, QR Share, QR Scan and 5 GHz Hotspot + QR,
// plus Display, Privacy kill-switches, Developer Options (USB/Wireless debugging, Sideloading),
// and About This Phone.
Rectangle {
    id: settings
    objectName: "phone-settings"
    Accessible.role: Accessible.Pane
    Accessible.name: "Phone Settings"
    signal closeRequested()
    signal openAboutRequested()

    property string page: "root" // root | wifi | join | display | privacy | fingerprint | developer
    property bool busy: false
    property string statusNote: ""

    // Fingerprint enrolment & management state (driven by osmund-fingerprint)
    property bool fpReader: false
    property int fpEnrolled: 0
    property bool fpHbm: false
    property var fpSensor: null
    property string fpStep: "overview" // overview | pin | enrolling
    property string fpAction: ""       // enroll | forget | unblock
    property string fpPin: ""
    property string fpMessage: ""
    property int fpTotalSteps: 0
    property int fpRemaining: 0
    property real fpProgress: 0
    property bool fpTouching: false
    property bool fpError: false
    property bool fpDone: false
    readonly property var fpCommand: [Quickshell.env("OSMUND_FINGER") || "/usr/local/bin/osmund-fingerprint", "finger"]

    // Live Wi-Fi state from /usr/lib/osmund/mobile-wifi
    property bool wifiAvailable: false
    property bool wifiConnected: false
    property string wifiSsid: ""
    property string wifiBand: ""
    property string wifiSecurity: ""
    property int wifiSignal: 0
    property var wifiNetworks: []
    property string qrPngPath: ""
    property string qrTitle: ""
    property bool hotspotActive: false
    property bool hasCamera: false
    Process { running: true; command: ["test", "-e", "/dev/video0"]; onExited: (code, status) => settings.hasCamera = code === 0 }

    // Display, Layout, Privacy & Developer state
    property string mobileLayout: "osmund" // osmund | ios | android
    property bool macRandomised: true
    property bool usbDebugging: true
    property bool wirelessDebugging: false
    property bool sideloadingEnabled: true
    property string devUsbIp: "172.16.42.1"
    property string devWifiIp: ""

    readonly property string wifiSubtitle: wifiConnected
        ? (wifiSsid + (wifiBand !== "" ? " · " + wifiBand : ""))
        : (wifiAvailable ? "Not connected" : "Hardware offline")

    Component.onCompleted: settings.refreshAll()
    onVisibleChanged: if (visible) settings.refreshAll()
    Timer {
        interval: 300
        running: settings.visible
        repeat: false
        onTriggered: settings.refreshAll()
    }
    function refreshAll() {
        settings.refreshWifi();
        layoutStatusProc.running = true;
        devStatusProc.running = true;
        fpListProc.running = true;
    }

    function startFpFlow(action) {
        settings.fpAction = action;
        settings.fpPin = "";
        settings.fpMessage = "";
        settings.fpError = false;
        settings.fpDone = false;
        settings.fpProgress = 0;
        settings.fpTotalSteps = 0;
        settings.fpRemaining = 0;
        settings.fpStep = "pin";
    }

    function runFpAction() {
        if (settings.busy || settings.fpPin.length < 4) return;
        settings.busy = true;
        settings.fpError = false;
        settings.fpDone = false;
        settings.fpTouching = false;
        if (settings.fpAction === "enroll") {
            settings.fpStep = "enrolling";
            settings.fpProgress = 0;
            settings.fpTotalSteps = 0;
            settings.fpMessage = "Place your finger on the sensor";
        } else {
            settings.fpMessage = settings.fpAction === "forget" ? "Removing fingerprints…" : "Unblocking sensor…";
        }
        fpActionProc.command = settings.fpCommand.concat([settings.fpAction]);
        fpActionProc.stdinText = settings.fpPin + "\n";
        settings.fpPin = "";
        fpActionProc.running = true;
    }

    function cancelFpFlow() {
        if (fpActionProc.running) fpActionProc.running = false;
        settings.busy = false;
        settings.fpPin = "";
        settings.fpTouching = false;
        settings.fpStep = "overview";
    }

    function setMobileLayout(id) {
        settings.mobileLayout = id;
        layoutSetProc.command = ["/usr/lib/osmund/mobile-layout", "set", id];
        layoutSetProc.running = true;
    }
    function setDevOption(cmd, enabled) {
        devActionProc.command = ["sudo", "-n", "/usr/lib/osmund/mobile-dev", cmd, enabled ? "on" : "off"];
        devActionProc.running = true;
    }

    function refreshWifi() {
        wifiStatusProc.running = true;
    }
    function scanNetworks(rescan) {
        settings.busy = true;
        settings.statusNote = rescan ? "Scanning nearby networks…" : "";
        wifiListProc.command = rescan
            ? ["/usr/lib/osmund/mobile-wifi", "list", "--rescan"]
            : ["/usr/lib/osmund/mobile-wifi", "list"];
        wifiListProc.running = true;
    }
    // Joining: tap a network, type its password if it needs one
    property string joinSsid: ""
    property string joinPassword: ""
    property bool joinShow: false
    function goBack() {
        settings.joinPassword = "";
        if (settings.page === "fingerprint") {
            if (settings.fpStep !== "overview") {
                settings.cancelFpFlow();
                return;
            }
            settings.page = "privacy";
        } else {
            settings.page = settings.page === "join" ? "wifi" : "root";
        }
        settings.qrPngPath = "";
        settings.statusNote = "";
    }
    function pickNetwork(n) {
        if (settings.busy || n.active) return;
        settings.joinPassword = "";
        settings.joinShow = false;
        settings.statusNote = "";
        settings.joinSsid = n.ssid;
        if (n.secure) settings.page = "join";
        else settings.joinNetwork();
    }
    function joinNetwork() {
        if (settings.busy) return;
        settings.busy = true;
        settings.statusNote = "Joining " + settings.joinSsid + "…";
        joinProc.stdinText = JSON.stringify({ ssid: settings.joinSsid, password: settings.joinPassword });
        joinProc.running = true;
    }
    Process {
        id: joinProc
        property string stdinText: ""
        command: ["/usr/lib/osmund/mobile-wifi", "connect"]
        stdout: StdioCollector { id: joinOut }
        onExited: (code, status) => {
            joinProc.stdinText = "";
            settings.busy = false;
            let j = null;
            try { j = JSON.parse(joinOut.text); } catch (e) {}
            if (j && j.ok) {
                settings.joinPassword = "";
                settings.page = "wifi";
                settings.refreshWifi();
                settings.scanNetworks(false);
            } else settings.statusNote = j && j.error ? j.error : "Couldn't join that network";
        }
    }
    function shareActiveWifiQr() {
        settings.busy = true;
        settings.statusNote = "Generating Wi-Fi QR code…";
        wifiActionProc.actionKind = "qr-share";
        wifiActionProc.command = ["/usr/lib/osmund/mobile-wifi", "qr-share"];
        wifiActionProc.running = true;
    }
    function scanWifiQr() {
        settings.busy = true;
        settings.statusNote = "Point camera at a Wi-Fi QR code…";
        wifiActionProc.actionKind = "qr-scan";
        wifiActionProc.command = ["/usr/lib/osmund/mobile-wifi", "qr-scan", "--camera", "--connect"];
        wifiActionProc.running = true;
    }
    function toggleHotspot() {
        settings.busy = true;
        if (settings.hotspotActive) {
            settings.statusNote = "Stopping hotspot…";
            wifiActionProc.actionKind = "hotspot-stop";
            wifiActionProc.command = ["/usr/lib/osmund/mobile-wifi", "hotspot-stop"];
        } else {
            settings.statusNote = "Starting 5 GHz hotspot & QR…";
            wifiActionProc.actionKind = "hotspot-start";
            wifiActionProc.command = ["/usr/lib/osmund/mobile-wifi", "hotspot-start"];
        }
        wifiActionProc.running = true;
    }

    Process {
        id: layoutStatusProc
        command: ["/usr/lib/osmund/mobile-layout", "status"]
        stdout: StdioCollector { id: lsOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(lsOut.text);
                if (j && j.ok && j.layout) settings.mobileLayout = j.layout;
            } catch (e) {}
        }
    }
    Process {
        id: layoutSetProc
        command: ["/usr/lib/osmund/mobile-layout", "status"]
    }
    Process {
        id: devStatusProc
        command: ["/usr/lib/osmund/mobile-dev", "status"]
        stdout: StdioCollector { id: dsOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(dsOut.text);
                if (j && j.ok) {
                    settings.usbDebugging = j.usb_debugging !== false;
                    settings.wirelessDebugging = j.wireless_debugging === true;
                    settings.sideloadingEnabled = j.sideloading_enabled !== false;
                    if (j.usb_ip) settings.devUsbIp = j.usb_ip;
                    settings.devWifiIp = j.wifi_ip || "";
                }
            } catch (e) {}
        }
    }
    Process {
        id: devActionProc
        command: ["/usr/lib/osmund/mobile-dev", "status"]
        onExited: (code, status) => { devStatusProc.running = true; }
    }

    Process {
        id: fpListProc
        command: settings.fpCommand.concat(["list"])
        stdout: StdioCollector { id: fpListOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(fpListOut.text);
                settings.fpReader = code === 0 && j.reader === true;
                settings.fpEnrolled = Number(j.enrolled || 0);
                settings.fpHbm = j.hbm === true;
                settings.fpSensor = j.r > 0 && j.w > 0 && j.h > 0 ? j : null;
            } catch (e) {
                settings.fpReader = false;
                settings.fpEnrolled = 0;
                settings.fpHbm = false;
                settings.fpSensor = null;
            }
        }
    }

    Process {
        id: fpActionProc
        property string stdinText: ""
        command: settings.fpCommand.concat(["list"])
        stdout: SplitParser {
            onRead: line => {
                const t = line.trim();
                if (t === "touch-down") {
                    settings.fpTouching = true;
                    settings.fpError = false;
                    Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "tick"]);
                } else if (t === "touch-up") {
                    settings.fpTouching = false;
                } else if (t.indexOf("enroll-stage-passed ") === 0) {
                    const left = parseInt(t.slice(20), 10);
                    if (!isNaN(left)) {
                        if (settings.fpTotalSteps <= 0) settings.fpTotalSteps = left + 1;
                        settings.fpRemaining = left;
                        settings.fpProgress = Math.max(0.05, Math.min(0.99, (settings.fpTotalSteps - left) / Math.max(1, settings.fpTotalSteps)));
                        settings.fpMessage = left === 1 ? "Almost there — touch once more" : "Lift and touch again (" + left + " remaining)";
                        Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "tick"]);
                    }
                } else if (t.indexOf("touch-again") === 0) {
                    settings.fpError = true;
                    fpEnrollIcon.shake();
                    settings.fpMessage = "Hold your finger steady over the sensor";
                    Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "reject"]);
                } else if (t === "enroll-completed") {
                    settings.fpProgress = 1.0;
                    settings.fpDone = true;
                    settings.fpTouching = false;
                    settings.fpError = false;
                    settings.fpMessage = "Fingerprint enrolled";
                    Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "confirm"]);
                } else if (t === "done") {
                    settings.fpDone = true;
                    settings.fpError = false;
                    settings.fpMessage = settings.fpAction === "forget" ? "All fingerprints removed" : "Fingerprint sensor unblocked";
                    Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "confirm"]);
                } else if (t.indexOf("error ") === 0) {
                    settings.fpError = true;
                    settings.fpMessage = t.slice(6);
                    Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", "reject"]);
                }
            }
        }
        onExited: (code, status) => {
            fpActionProc.stdinText = "";
            settings.busy = false;
            settings.fpTouching = false;
            fpListProc.running = true;
            if (settings.fpAction !== "enroll" || (code !== 0 && !settings.fpDone)) {
                settings.fpStep = "overview";
            }
        }
    }

    Process {
        id: wifiStatusProc
        command: ["/usr/lib/osmund/mobile-wifi", "status"]
        stdout: StdioCollector { id: wsOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(wsOut.text);
                if (j && j.ok) {
                    settings.wifiAvailable = j.available === true;
                    settings.wifiConnected = j.connected === true;
                    settings.macRandomised = j.mac_randomisation !== false;
                    if (j.network) {
                        settings.wifiSsid = j.network.ssid || "";
                        settings.wifiBand = j.network.band || "";
                        settings.wifiSecurity = j.network.security || "";
                        settings.wifiSignal = Number(j.network.signal || 0);
                    } else {
                        settings.wifiSsid = "";
                        settings.wifiBand = "";
                        settings.wifiSecurity = "";
                        settings.wifiSignal = 0;
                    }
                }
            } catch (e) {}
        }
    }

    Process {
        id: wifiListProc
        command: ["/usr/lib/osmund/mobile-wifi", "list"]
        stdout: StdioCollector { id: wlOut }
        onExited: (code, status) => {
            settings.busy = false;
            try {
                const j = JSON.parse(wlOut.text);
                if (j && j.ok) {
                    settings.wifiNetworks = j.networks || [];
                    settings.statusNote = settings.wifiNetworks.length ? "" : "No Wi-Fi networks found";
                } else if (j && j.error) {
                    settings.statusNote = j.error;
                }
            } catch (e) { settings.statusNote = ""; }
        }
    }

    Process {
        id: wifiActionProc
        property string actionKind: ""
        command: ["/usr/lib/osmund/mobile-wifi", "status"]
        stdout: StdioCollector { id: waOut }
        onExited: (code, status) => {
            settings.busy = false;
            try {
                const j = JSON.parse(waOut.text);
                if (!j || !j.ok) {
                    settings.statusNote = (j && j.error) ? j.error : "Action failed";
                    return;
                }
                if (wifiActionProc.actionKind === "qr-share") {
                    settings.qrPngPath = j.qr_png_path ? ("file://" + j.qr_png_path + "?t=" + Date.now()) : "";
                    settings.qrTitle = "Scan to join " + (j.ssid || settings.wifiSsid);
                    settings.statusNote = "";
                } else if (wifiActionProc.actionKind === "qr-scan") {
                    settings.statusNote = "Connected to " + (j.ssid || "Wi-Fi");
                    settings.refreshWifi();
                } else if (wifiActionProc.actionKind === "hotspot-start") {
                    settings.hotspotActive = true;
                    settings.qrPngPath = j.qr_png_path ? ("file://" + j.qr_png_path + "?t=" + Date.now()) : "";
                    settings.qrTitle = "Hotspot: " + (j.ssid || "OSmund-Phone");
                    settings.statusNote = "Hotspot active — scan QR from any device";
                } else if (wifiActionProc.actionKind === "hotspot-stop") {
                    settings.hotspotActive = false;
                    settings.qrPngPath = "";
                    settings.qrTitle = "";
                    settings.statusNote = "Hotspot stopped";
                }
            } catch (e) {
                settings.statusNote = "Could not parse Wi-Fi response";
            }
        }
    }

    height: Math.min(parent ? parent.height - 28 : 760, col.height + 36)
    radius: Theme.panelRadius(Theme.radiusLg)
    color: Theme.panelBg
    border.width: 1
    border.color: Theme.panelBorder
    GlassRim {}

    Flickable {
        anchors.fill: parent
        anchors.margins: 16
        contentHeight: col.height
        clip: true
        Column {
            id: col
            width: parent.width
            spacing: 12

            // Header bar with Back / Done
            Item {
                width: parent.width
                height: 52
                ObButton {
                    visible: settings.page !== "root"
                    anchors.left: parent.left
                    anchors.verticalCenter: parent.verticalCenter
                    kind: "ghost"
                    text: "Back"
                    onClicked: settings.goBack()
                }
                Text {
                    anchors.centerIn: parent
                    text: settings.page === "root" ? "Settings"
                        : settings.page === "wifi" ? "Wi-Fi & Hotspot"
                        : settings.page === "join" ? "Join network"
                        : settings.page === "display" ? "Display"
                        : settings.page === "privacy" ? "Privacy & Security"
                        : settings.page === "fingerprint" ? "Fingerprint Unlock"
                        : "Developer Options"
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.Bold
                }
                ObButton {
                    semanticId: "settings-close"
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Done"
                    onClicked: settings.closeRequested()
                }
            }

            // ---- ROOT SETTINGS PAGE ----
            Column {
                visible: settings.page === "root"
                width: parent.width
                spacing: 8

                Rectangle {
                    width: parent.width
                    height: rootGroup.height
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Column {
                        id: rootGroup
                        width: parent.width
                        Repeater {
                            model: [
                                { id: "wifi", icon: "wifi", title: "Wi-Fi & Hotspot", sub: settings.wifiSubtitle },
                                { id: "display", icon: "sun", title: "Display & Home Layout", sub: (settings.mobileLayout === "ios" ? "iOS Layout" : settings.mobileLayout === "android" ? "Android Layout" : "OSmund Layout") + " · " + (Theme.dark ? "Dark" : "Light") },
                                { id: "privacy", icon: "shield", title: "Privacy & Security", sub: settings.fpEnrolled > 0 ? (settings.fpEnrolled + " fingerprint" + (settings.fpEnrolled === 1 ? "" : "s") + " · CE+ v3.3.1") : "Fingerprint · Randomised MAC · CE+ v3.3.1" },
                                { id: "developer", icon: "terminal", title: "Developer Options", sub: "USB & Wireless Debugging · Sideload" },
                                { id: "about", icon: "info", title: "About This Phone", sub: "OSmund Mobile 26.04 LTS · OTA" }
                            ]
                            delegate: Item {
                                id: rowItem
                                required property var modelData
                                required property int index
                                objectName: "settings-row-" + modelData.id
                                Accessible.role: Accessible.Button
                                Accessible.name: modelData.title + ", " + modelData.sub
                                width: parent.width
                                height: 68
                                Rectangle {
                                    anchors.fill: parent
                                    anchors.margins: 4
                                    radius: Theme.radius
                                    color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent"
                                }
                                Rectangle { visible: rowItem.index > 0; x: 52; width: parent.width - 52; height: 1; color: Theme.c.border }
                                Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: rowItem.modelData.icon; size: 20; ink: Theme.c.accent }
                                Column {
                                    x: 52
                                    width: parent.width - 88
                                    anchors.verticalCenter: parent.verticalCenter
                                    spacing: 2
                                    Text { text: rowItem.modelData.title; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                                    Text { text: rowItem.modelData.sub; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; elide: Text.ElideRight; width: parent.width }
                                }
                                Glyph { anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: 16; ink: Theme.c.muted }
                                MouseArea {
                                    id: rowMa
                                    anchors.fill: parent
                                    onClicked: {
                                        if (rowItem.modelData.id === "about") {
                                            settings.closeRequested();
                                            settings.openAboutRequested();
                                        } else {
                                            settings.page = rowItem.modelData.id;
                                            if (rowItem.modelData.id === "wifi") {
                                                settings.refreshWifi();
                                                settings.scanNetworks(true);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // ---- WI-FI & HOTSPOT PAGE (QR SCAN + QR SHARE) ----
            Column {
                visible: settings.page === "wifi"
                width: parent.width
                spacing: 10

                Text {
                    visible: settings.statusNote !== ""
                    width: parent.width
                    text: settings.statusNote
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }

                // Quick actions: Scan Wi-Fi QR, Share QR, Hotspot + QR
                Row {
                    width: parent.width
                    spacing: 8
                    ObButton {
                        objectName: "settings-wifi-qr-scan"
                        visible: settings.hasCamera
                        kind: "secondary"
                        text: "Scan QR"
                        enabled: !settings.busy
                        onClicked: settings.scanWifiQr()
                    }
                    ObButton {
                        objectName: "settings-wifi-qr-share"
                        kind: "secondary"
                        text: "Share QR"
                        enabled: !settings.busy && settings.wifiConnected
                        onClicked: settings.shareActiveWifiQr()
                    }
                    ObButton {
                        objectName: "settings-wifi-hotspot"
                        kind: "ghost"
                        text: settings.hotspotActive ? "Stop Hotspot" : "Hotspot + QR"
                        enabled: !settings.busy
                        onClicked: settings.toggleHotspot()
                    }
                }

                // Inline scannable QR code card (for Wi-Fi Share or Hotspot)
                Rectangle {
                    visible: settings.qrPngPath !== ""
                    width: parent.width
                    height: qrCol.height + 24
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.accent
                    Column {
                        id: qrCol
                        x: 12; y: 12
                        width: parent.width - 24
                        spacing: 8
                        Text {
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            text: settings.qrTitle
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.text
                            font.weight: Font.Bold
                        }
                        Image {
                            anchors.horizontalCenter: parent.horizontalCenter
                            width: 220
                            height: 220
                            source: settings.qrPngPath
                            fillMode: Image.PreserveAspectFit
                            smooth: false
                        }
                        Text {
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            text: "Scan with any iPhone, Android or OSmund camera"
                            color: Theme.c.muted
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                        }
                    }
                }

                // Nearby networks list
                Rectangle {
                    width: parent.width
                    height: Math.max(52, netCol.height)
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Column {
                        id: netCol
                        width: parent.width
                        Repeater {
                            model: settings.wifiNetworks
                            delegate: Item {
                                required property var modelData
                                required property int index
                                width: parent.width
                                height: 60
                                objectName: "wifi-network-" + index
                                Accessible.role: Accessible.Button
                                Accessible.name: modelData.ssid
                                Accessible.onPressAction: settings.pickNetwork(modelData)
                                Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: netMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                                MouseArea { id: netMa; anchors.fill: parent; onClicked: settings.pickNetwork(modelData) }
                                Rectangle { visible: index > 0; x: 16; width: parent.width - 16; height: 1; color: Theme.c.border }
                                Text {
                                    x: 16
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: parent.width - 110
                                    text: modelData.ssid + (modelData.active ? " (Connected)" : "")
                                    color: modelData.active ? Theme.c.accent : Theme.c.fg
                                    font.family: Theme.font
                                    font.pixelSize: Theme.text
                                    elide: Text.ElideRight
                                }
                                Text {
                                    anchors.right: parent.right
                                    anchors.rightMargin: 16
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: (modelData.band || "") + " · " + modelData.signal + "%"
                                    color: Theme.c.muted
                                    font.family: Theme.mono
                                    font.pixelSize: Theme.textSm
                                }
                            }
                        }
                        Text {
                            visible: settings.wifiNetworks.length === 0
                            width: parent.width
                            height: 52
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            text: settings.wifiAvailable ? "Tap Refresh to scan networks" : "Wi-Fi radio offline"
                            color: Theme.c.muted
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                        }
                    }
                }
                ObButton {
                    anchors.horizontalCenter: parent.horizontalCenter
                    kind: "ghost"
                    text: "Refresh networks"
                    enabled: !settings.busy
                    onClicked: settings.scanNetworks(true)
                }
            }

            // ---- JOIN A NETWORK ----
            Column {
                visible: settings.page === "join"
                width: parent.width
                spacing: 14
                Text { width: parent.width; text: settings.joinSsid; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 22; font.weight: Font.Bold; elide: Text.ElideRight }
                Rectangle {
                    width: parent.width
                    height: 60
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.accent
                    Text {
                        x: 16
                        width: parent.width - 100
                        anchors.verticalCenter: parent.verticalCenter
                        text: settings.joinPassword === "" ? "Password" : settings.joinShow ? settings.joinPassword : "•".repeat(settings.joinPassword.length)
                        color: settings.joinPassword === "" ? Theme.c.muted : Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: 18
                        elide: Text.ElideLeft
                    }
                    ObButton { anchors.right: parent.right; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter; kind: "ghost"; text: settings.joinShow ? "Hide" : "Show"; onClicked: settings.joinShow = !settings.joinShow }
                }
                Text { visible: settings.statusNote !== ""; width: parent.width; text: settings.statusNote; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; wrapMode: Text.WordWrap }
                ObButton { objectName: "wifi-join"; width: parent.width; height: 54; kind: "primary"; text: settings.busy ? "Joining…" : "Join"; onClicked: settings.joinNetwork() }
            }

            // ---- DISPLAY & HOME LAYOUT PAGE ----
            Column {
                visible: settings.page === "display"
                width: parent.width
                spacing: 10
                Text {
                    width: parent.width
                    text: "Home Screen Layout (OSmund Admiralty Theme)"
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    font.weight: Font.DemiBold
                }
                Row {
                    width: parent.width
                    spacing: 8
                    ObButton {
                        objectName: "layout-osmund"
                        kind: settings.mobileLayout === "osmund" ? "primary" : "secondary"
                        text: "OSmund"
                        onClicked: settings.setMobileLayout("osmund")
                    }
                    ObButton {
                        objectName: "layout-ios"
                        kind: settings.mobileLayout === "ios" ? "primary" : "secondary"
                        text: "iOS"
                        onClicked: settings.setMobileLayout("ios")
                    }
                    ObButton {
                        objectName: "layout-android"
                        kind: settings.mobileLayout === "android" ? "primary" : "secondary"
                        text: "Android"
                        onClicked: settings.setMobileLayout("android")
                    }
                }
                ObRow {
                    label: "Admiralty Dark Theme"
                    ObToggle { checked: Theme.dark; onToggled: Theme.setDark(!Theme.dark) }
                }
            }

            // ---- PRIVACY & SECURITY PAGE ----
            Column {
                visible: settings.page === "privacy"
                width: parent.width
                spacing: 12
                Rectangle {
                    width: parent.width
                    height: fpCard.height + 24
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    GlassRim { radius: parent.radius }
                    Column {
                        id: fpCard
                        x: 14; y: 12
                        width: parent.width - 28
                        spacing: 10
                        Row {
                            width: parent.width
                            spacing: 12
                            Glyph { anchors.verticalCenter: parent.verticalCenter; name: "finger"; size: 24; ink: Theme.c.accent }
                            Column {
                                width: parent.width - 36
                                spacing: 2
                                Text { text: "Fingerprint Unlock"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                                Text {
                                    width: parent.width
                                    text: !settings.fpReader ? "Sensor service offline"
                                        : settings.fpEnrolled > 0 ? (settings.fpEnrolled + " fingerprint" + (settings.fpEnrolled === 1 ? "" : "s") + " enrolled · Under-display optical")
                                        : "No fingerprints enrolled"
                                    color: Theme.c.muted
                                    font.family: Theme.font
                                    font.pixelSize: Theme.textSm
                                    elide: Text.ElideRight
                                }
                            }
                        }
                        ObButton {
                            objectName: "settings-open-fingerprint"
                            width: parent.width
                            kind: "secondary"
                            text: settings.fpEnrolled > 0 ? "Manage Fingerprint" : "Set Up Fingerprint"
                            onClicked: {
                                settings.fpStep = "overview";
                                settings.fpMessage = "";
                                fpListProc.running = true;
                                settings.page = "fingerprint";
                            }
                        }
                    }
                }
                Text {
                    width: parent.width
                    text: "Cyber Essentials Plus v3.3.1 · Default-deny nftables · Zero telemetry · Wi-Fi uses a random hardware address. Camera, microphone and location switches are in quick settings."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
            }

            // ---- FINGERPRINT ENROLMENT & MANAGEMENT PAGE ----
            Column {
                visible: settings.page === "fingerprint"
                width: parent.width
                spacing: 14

                // Overview: reader status + add / remove / unblock actions
                Column {
                    visible: settings.fpStep === "overview"
                    width: parent.width
                    spacing: 12
                    Rectangle {
                        width: parent.width
                        height: fpInfoCol.height + 24
                        radius: Theme.radiusLg
                        color: Theme.c.surface
                        border.width: 1
                        border.color: Theme.c.border
                        GlassRim { radius: parent.radius }
                        Column {
                            id: fpInfoCol
                            x: 14; y: 12
                            width: parent.width - 28
                            spacing: 6
                            Text {
                                text: settings.fpReader ? "Optical Under-Display Sensor Ready" : "Fingerprint Reader Unavailable"
                                color: Theme.c.fg
                                font.family: Theme.font
                                font.pixelSize: Theme.text
                                font.weight: Font.DemiBold
                            }
                            Text {
                                width: parent.width
                                text: settings.fpReader
                                    ? (settings.fpEnrolled > 0
                                        ? (settings.fpEnrolled + " fingerprint" + (settings.fpEnrolled === 1 ? "" : "s") + " enrolled. First unlock after restart always requires your PIN.")
                                        : "Enrol a finger to unlock your phone from the lock screen and Always-On Display.")
                                    : "Start osmund-fingerprint after agreeing at a terminal (see FINGERPRINT-RAVEN.md)."
                                color: Theme.c.muted
                                font.family: Theme.font
                                font.pixelSize: Theme.textSm
                                wrapMode: Text.WordWrap
                            }
                        }
                    }
                    Text {
                        visible: settings.fpMessage !== ""
                        width: parent.width
                        text: settings.fpMessage
                        color: settings.fpError ? Theme.c.red : Theme.c.green
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        wrapMode: Text.WordWrap
                    }
                    ObButton {
                        objectName: "settings-fp-enroll"
                        width: parent.width
                        kind: "primary"
                        enabled: settings.fpReader && !settings.busy
                        text: "Add Fingerprint"
                        onClicked: settings.startFpFlow("enroll")
                    }
                    ObButton {
                        objectName: "settings-fp-unblock"
                        visible: settings.fpEnrolled > 0
                        width: parent.width
                        kind: "secondary"
                        enabled: settings.fpReader && !settings.busy
                        text: "Unblock Sensor"
                        onClicked: settings.startFpFlow("unblock")
                    }
                    ObButton {
                        objectName: "settings-fp-forget"
                        visible: settings.fpEnrolled > 0
                        width: parent.width
                        kind: "ghost"
                        enabled: settings.fpReader && !settings.busy
                        text: "Remove All Fingerprints"
                        onClicked: settings.startFpFlow("forget")
                    }
                }

                // PIN confirmation step before enrol / forget / unblock
                Column {
                    visible: settings.fpStep === "pin"
                    width: parent.width
                    spacing: 14
                    Text {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: settings.fpAction === "enroll" ? "Enter your PIN to add a fingerprint"
                            : settings.fpAction === "forget" ? "Enter your PIN to remove fingerprints"
                            : "Enter your PIN to unblock the sensor"
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        font.weight: Font.DemiBold
                    }
                    PinPad {
                        anchors.horizontalCenter: parent.horizontalCenter
                        entered: settings.fpPin.length
                        busy: settings.busy
                        onDigit: value => { if (settings.fpPin.length < 16) settings.fpPin += value; }
                        onBackspace: settings.fpPin = settings.fpPin.slice(0, -1)
                        onAccepted: settings.runFpAction()
                    }
                }

                // Interactive enrolment progress step
                Column {
                    visible: settings.fpStep === "enrolling"
                    width: parent.width
                    spacing: 16
                    FingerprintIcon {
                        id: fpEnrollIcon
                        objectName: "settings-fp-icon"
                        anchors.horizontalCenter: parent.horizontalCenter
                        sensorRadius: 52
                        progress: settings.fpProgress
                        hbmSpot: settings.fpHbm
                        stateMode: settings.fpDone ? "success"
                            : settings.fpError ? "error"
                            : settings.fpTouching ? "scanning"
                            : "idle"
                    }
                    Text {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: Math.round(settings.fpProgress * 100) + "%"
                        color: settings.fpDone ? Theme.c.green : Theme.c.fg
                        font.family: Theme.mono
                        font.pixelSize: Theme.textXl
                        font.weight: Font.Bold
                    }
                    Text {
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        text: settings.fpMessage
                        color: settings.fpError ? Theme.c.red : Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        wrapMode: Text.WordWrap
                    }
                    ObButton {
                        anchors.horizontalCenter: parent.horizontalCenter
                        kind: settings.fpDone ? "primary" : "ghost"
                        text: settings.fpDone ? "Done" : "Cancel"
                        onClicked: settings.cancelFpFlow()
                    }
                }
            }

            // ---- DEVELOPER OPTIONS PAGE (USB/WIRELESS DEBUGGING + SIDELOADING) ----
            Column {
                visible: settings.page === "developer"
                width: parent.width
                spacing: 8
                ObRow {
                    label: "USB Debugging (SSH " + settings.devUsbIp + ")"
                    ObToggle {
                        checked: settings.usbDebugging
                        onToggled: {
                            settings.usbDebugging = !settings.usbDebugging;
                            settings.setDevOption("usb-debug", settings.usbDebugging);
                        }
                    }
                }
                ObRow {
                    label: "Wireless Debugging" + (settings.devWifiIp !== "" ? " (" + settings.devWifiIp + ")" : "")
                    ObToggle {
                        checked: settings.wirelessDebugging
                        onToggled: {
                            settings.wirelessDebugging = !settings.wirelessDebugging;
                            settings.setDevOption("wireless-debug", settings.wirelessDebugging);
                        }
                    }
                }
                ObRow {
                    label: "Allow App Sideloading (.apk / .ipa / .deb)"
                    ObToggle {
                        checked: settings.sideloadingEnabled
                        onToggled: {
                            settings.sideloadingEnabled = !settings.sideloadingEnabled;
                            settings.setDevOption("sideload-policy", settings.sideloadingEnabled);
                        }
                    }
                }
                Text {
                    width: parent.width
                    text: "Sideloaded apps always run inside Bubblewrap + seccomp + per-app network namespace sandboxes."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
            }
        }
    }

    TouchKeyboard {
        visible: settings.page === "join"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 12
        onKeyPressed: t => settings.joinPassword = (settings.joinPassword + t).slice(0, 64)
        onBackspacePressed: settings.joinPassword = settings.joinPassword.slice(0, -1)
        onEnterPressed: settings.joinNetwork()
    }
}
