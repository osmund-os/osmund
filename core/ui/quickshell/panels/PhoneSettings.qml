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
    signal openAssistantRequested()
    signal openBluetoothRequested()
    property string bluetoothSub: "Headphones, car, keyboard and more"
    signal damageRequested()
    signal openAppsRequested()

    property var openApps: []
    readonly property alias updates: updatesPage
    readonly property alias backup: backupPage
    property var notes: null           // PhoneNotes
    readonly property var rows: rootRows.model     // for the menu's search, so there is one list
    property string page: "root" // root | wifi | join | display | sounds | battery | keyboard | termkeys | buttons | assistant | links | updates | backup | privacy | fingerprint | developer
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
    readonly property string mobileLayout: Theme.phoneId
    function setNav(how) { layoutSetProc.command = ["/usr/lib/osmund/mobile-layout", "nav", how]; layoutSetProc.running = true; }
    property bool macRandomised: true
    property string locationMode: "block"   // block | coarse | precise
    property int wifiIdleMins: 5            // 0 (off) | 5 | 15 | 30
    property int btIdleMins: 5              // 0 (off) | 5 | 15 | 30
    property var appPrivacy: ({})
    property string selectedPrivacyApp: "org.mozilla.firefox"
    readonly property var privacyAppIds: {
        const seen = {};
        const list = [];
        function add(id) {
            const s = String(id || "").trim();
            if (s !== "" && !seen[s] && /^[A-Za-z0-9._-]+$/.test(s)) {
                seen[s] = true;
                list.push(s);
            }
        }
        if (settings.openApps && settings.openApps.length) {
            for (let i = 0; i < settings.openApps.length; i++) {
                const a = settings.openApps[i];
                add(typeof a === "string" ? a : (a.id || a.app_id || a.appId || ""));
            }
        }
        if (settings.appPrivacy) {
            const ks = Object.keys(settings.appPrivacy).sort();
            for (let i = 0; i < ks.length; i++) add(ks[i]);
        }
        add("org.mozilla.firefox");
        add("org.gnome.Maps");
        return list;
    }
    function currentAppPolicy() {
        const p = settings.appPrivacy && settings.appPrivacy[settings.selectedPrivacyApp];
        return p || { app_id: settings.selectedPrivacyApp, network: false, camera: false, microphone: false, sensors: false, location: false, clipboard: false };
    }
    function setLocationPrivacyMode(mode) {
        settings.locationMode = mode;
        privacyActionProc.command = ["sudo", "-n", "/usr/lib/osmund/privacy-switches", "location-mode", mode];
        privacyActionProc.running = true;
    }
    function setIdleRadioMinutes(radio, mins) {
        if (radio === "wifi") settings.wifiIdleMins = mins;
        else settings.btIdleMins = mins;
        privacyActionProc.command = ["sudo", "-n", "/usr/lib/osmund/privacy-switches", "idle-radio", radio, String(mins)];
        privacyActionProc.running = true;
    }
    function toggleAppKillSwitch(perm) {
        const appId = settings.selectedPrivacyApp;
        if (!appId) return;
        const cur = settings.currentAppPolicy();
        const nextAllowed = !Boolean(cur[perm]);
        const updated = Object.assign({}, settings.appPrivacy);
        const nextPol = Object.assign({}, cur);
        nextPol[perm] = nextAllowed;
        updated[appId] = nextPol;
        settings.appPrivacy = updated;
        privacyActionProc.command = ["sudo", "-n", "/usr/lib/osmund/privacy-switches", "app-set", appId, perm, nextAllowed ? "on" : "off"];
        privacyActionProc.running = true;
    }
    property bool usbDebugging: true
    property bool wirelessDebugging: false
    property bool sideloadingEnabled: true
    property string devUsbIp: "172.16.42.1"
    property string devWifiIp: ""

    readonly property string wifiSubtitle: wifiConnected
        ? (wifiSsid + (wifiBand !== "" ? " · " + wifiBand : ""))
        : (wifiAvailable ? "Not connected" : "Hardware offline")

    Component.onCompleted: settings.refreshAll()
    onVisibleChanged: { if (settings.visible) settings.refreshAll(); else picker.end(); }
    Timer {
        interval: 300
        running: settings.visible
        repeat: false
        onTriggered: settings.refreshAll()
    }
    function refreshAll() {
        settings.refreshWifi();
        devStatusProc.running = true;
        fpListProc.running = true;
        privacyStatusProc.running = true;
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

    // A row of the first page, tapped here or found by the menu
    function openRow(id) {
        if (id === "about") { settings.closeRequested(); settings.openAboutRequested(); }
        else if (id === "assistant") settings.openAssistantRequested();
        else if (id === "apps") settings.openAppsRequested();
        else if (id === "bluetooth") settings.openBluetoothRequested();
        else {
            settings.page = id;
            if (id === "wifi") { settings.refreshWifi(); settings.scanNetworks(true); }
        }
    }
    function setMobileLayout(id) {
        Theme.phoneId = id;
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
    property bool joinShow: false
    // What the side buttons do, read by osmund-mobile-keys at each press
    property var buttons: ({ power_double: "none", power_long: "menu", volume_up_long: "volume", volume_down_long: "volume" })
    property string picking: ""        // the button being set
    readonly property var buttonRows: [
        { id: "power_long", name: "Hold the power button" },
        { id: "power_double", name: "Press the power button twice" },
        { id: "volume_up_long", name: "Hold volume up" },
        { id: "volume_down_long", name: "Hold volume down" }
    ]
    readonly property var buttonActions: [
        { id: "volume", name: "Keep changing the volume", icon: "sound" },
        { id: "assistant", name: "Assistant", icon: "mic" },
        { id: "search", name: "Menu and search", icon: "search" },
        { id: "menu", name: "Power menu", icon: "power" },
        { id: "torch", name: "Torch", icon: "torch" },
        { id: "camera", name: "Camera", icon: "camera" },
        { id: "silent", name: "Silent on or off", icon: "mute-bell" },
        { id: "screenshot", name: "Screenshot", icon: "image" },
        { id: "half", name: "Use the good half", icon: "half" },
        { id: "none", name: "Nothing", icon: "close" }
    ]
    function actionName(id) { const a = settings.buttonActions.find(x => x.id === id); return a ? a.name : "Nothing"; }
    function setButton(what, id) {
        const n = Object.assign({}, settings.buttons);
        n[what] = id;
        settings.buttons = n;
        buttonsFile.setText(JSON.stringify(n) + "\n");
        settings.picking = "";
    }
    FileView {
        id: buttonsFile
        path: Quickshell.env("HOME") + "/.config/osmund/buttons.json"
        printErrors: false
        onLoaded: { try { settings.buttons = Object.assign({}, settings.buttons, JSON.parse(text())); } catch (e) {} }
    }
    property int screenOffAfter: 120
    property bool silent: false
    onPageChanged: { scroller.contentY = 0; settings.choosing = ""; if (settings.page === "root" || settings.page === "sounds") volumeProc.running = true; }
    Process {
        id: volumeProc
        command: ["/usr/lib/osmund/volume", "get"]
        stdout: StdioCollector { id: volumeOut }
        onExited: (code, status) => { try { settings.silent = JSON.parse(volumeOut.text).silent === true; } catch (e) {} }
    }
    FileView {
        path: Quickshell.env("HOME") + "/.config/osmund/screen-off-after"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { const n = parseInt(text()); if (!isNaN(n)) settings.screenOffAfter = n; }
    }
    // ---- A file for Updates or Backup, chosen in the Files page
    property string choosing: ""
    property string updateWaits: ""    // the name of a version that could be installed
    function choose(what) { chooser.choosing = { title: what === "update" ? "Choose an update" : "Choose a backup", kinds: [], many: false }; settings.choosing = what; chooser.show("start", "", 0); }
    function goBack() {
        if (picker.box) { picker.end(); return; }
        if (settings.choosing !== "") { if (!chooser.goBack()) settings.choosing = ""; return; }
        if (settings.page === "backup" && backupPage.goBack()) { scroller.contentY = 0; return; }
        joinField.clear();
        if (settings.page === "fingerprint") {
            if (settings.fpStep !== "overview") {
                settings.cancelFpFlow();
                return;
            }
            settings.page = "privacy";
        } else {
            settings.page = settings.page === "join" ? "wifi" : settings.page === "termkeys" ? "keyboard" : "root";
        }
        settings.qrPngPath = "";
        settings.statusNote = "";
    }
    function pickNetwork(n) {
        if (settings.busy || n.active) return;
        joinField.clear();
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
        joinProc.stdinText = JSON.stringify({ ssid: settings.joinSsid, password: joinField.text });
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
                joinField.clear();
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
        id: privacyStatusProc
        command: ["/usr/lib/osmund/privacy-switches", "status"]
        stdout: StdioCollector { id: privOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(privOut.text);
                if (j && j.ok) {
                    if (typeof j.location_mode === "string") settings.locationMode = j.location_mode;
                    if (typeof j.wifi_idle_minutes === "number") settings.wifiIdleMins = j.wifi_idle_minutes;
                    if (typeof j.bluetooth_idle_minutes === "number") settings.btIdleMins = j.bluetooth_idle_minutes;
                    if (j.apps && typeof j.apps === "object") settings.appPrivacy = j.apps;
                }
            } catch (e) {}
        }
    }
    Process {
        id: privacyActionProc
        command: ["/usr/lib/osmund/privacy-switches", "status"]
        onExited: (code, status) => { privacyStatusProc.running = true; }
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
    border.width: Theme.phoneOsmund ? 1 : 0
    border.color: Theme.panelBorder
    GlassRim {}

    Flickable {
        id: scroller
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
                        : settings.page === "sounds" ? "Sounds"
                        : settings.page === "notifications" ? "Notifications"
                        : settings.page === "buttons" ? "Buttons"
                        : settings.page === "battery" ? "Battery"
                        : settings.page === "links" ? "Maps & Email"
                        : settings.page === "keyboard" ? "Keyboard"
                        : settings.page === "termkeys" ? "Terminal keys"
                        : settings.page === "updates" ? "Updates"
                        : settings.page === "backup" ? "Backup"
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
                            id: rootRows
                            model: [
                                { id: "wifi", icon: "wifi", title: "Wi-Fi & Hotspot", sub: settings.wifiSubtitle },
                                { id: "bluetooth", icon: "bluetooth", title: "Bluetooth", sub: settings.bluetoothSub },
                                { id: "display", icon: "sun", title: "Display & Style", sub: (settings.mobileLayout === "ios" ? "iOS" : settings.mobileLayout === "android" ? "Android" : "OSmund") + " · " + (Theme.dark ? "Dark" : "Light") },
                                { id: "sounds", icon: "sound", title: "Sounds", sub: settings.silent ? "Silent, except alarms" : "Ringer, media, call and alarm volume" },
                                { id: "notifications", icon: "bell", title: "Notifications", sub: settings.notes && settings.notes.quiet.on ? "Do not disturb is on" : "Lock screen, quiet hours, and each app" },
                                { id: "battery", icon: "battery", title: "Battery", sub: "What used it, and what may go on out of sight" },
                                { id: "keyboard", icon: "keyboard", title: "Keyboard", sub: "Height, numbers, suggestions and layout" },
                                { id: "buttons", icon: "power", title: "Buttons", sub: "What holding and double presses do" },
                                { id: "assistant", icon: "mic", title: "Assistant", sub: "Voice, AI, and what leaves the phone" },
                                { id: "links", icon: "pin", title: "Maps & Email", sub: "Where addresses and email open" },
                                { id: "apps", icon: "apps", title: "Apps", sub: "Storage, permissions and uninstalling" },
                                { id: "updates", icon: "download", title: "Updates", sub: settings.updateWaits !== "" ? "Version " + settings.updateWaits + " is there" : "What's new, and when it is installed" },
                                { id: "backup", icon: "drive", title: "Backup", sub: "Copies of your own things, and putting them back" },
                                { id: "privacy", icon: "shield", title: "Privacy & Security", sub: settings.fpEnrolled > 0 ? (settings.fpEnrolled + " fingerprint" + (settings.fpEnrolled === 1 ? "" : "s") + " · CE+ v3.3.1") : "Fingerprint · Randomised MAC · CE+ v3.3.1" },
                                { id: "developer", icon: "terminal", title: "Developer Options", sub: "USB & Wireless Debugging · Sideload" },
                                { id: "about", icon: "info", title: "About This Phone", sub: "OSmund Mobile 26.04 LTS" }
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
                                Rectangle { visible: !Theme.phoneOsmund; x: 26 - width / 2; anchors.verticalCenter: parent.verticalCenter; width: Theme.phoneIos ? 32 : 38; height: width; radius: Theme.phoneIos ? 9 : 19; color: Theme.phoneIos ? Theme.phoneTint(rowItem.modelData.id) : Theme.c.accent2 }
                                Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: rowItem.modelData.icon; size: 20; ink: Theme.phoneOsmund ? Theme.c.accent : Theme.phoneIos ? "white" : Theme.onColor(Theme.c.accent2) }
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
                                    onClicked: settings.openRow(rowItem.modelData.id)
                                }
                            }
                        }
                    }
                }
            }

            // ---- MAPS & EMAIL ----
            PhoneLinks { visible: settings.page === "links"; width: parent.width }

            PhoneUpdates { id: updatesPage; visible: settings.visible && settings.page === "updates"; width: parent.width; onFileRequested: settings.choose("update") }
            PhoneBackup { id: backupPage; visible: settings.visible && settings.page === "backup"; width: parent.width; marks: picker; onFileRequested: settings.choose("backup") }
            // Room to scroll the last box above the keyboard
            Item { visible: backupPage.typing; width: parent.width; height: typist.height }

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
                    EditLine {
                        id: joinField
                        shown: settings.visible && settings.page === "join"
                        objectName: "wifi-password"
                        x: 16
                        width: parent.width - 100
                        height: parent.height
                        placeholder: "Password"
                        hidden: !settings.joinShow
                        guarded: true
                        marks: picker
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
                Text { text: "Brightness"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSlider { width: parent.width }
                Text { text: "Turn the screen off after"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                Row {
                    width: parent.width
                    spacing: 8
                    Repeater {
                        model: [ { s: 30, t: "30 s" }, { s: 60, t: "1 min" }, { s: 120, t: "2 min" }, { s: 300, t: "5 min" }, { s: 0, t: "Never" } ]
                        delegate: ObButton {
                            required property var modelData
                            semanticId: "screen-off-" + modelData.s
                            width: Math.floor((parent.width - 32) / 5)
                            kind: settings.screenOffAfter === modelData.s ? "primary" : "secondary"
                            text: modelData.t
                            onClicked: { settings.screenOffAfter = modelData.s; Quickshell.execDetached(["sh", "-c", "mkdir -p \"$HOME/.config/osmund\" && echo " + modelData.s + " > \"$HOME/.config/osmund/screen-off-after\""]); }
                        }
                    }
                }
                Text {
                    width: parent.width
                    text: "Phone style"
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
                Text {
                    width: parent.width
                    text: Theme.phoneIos ? "Dock and App Library, a control page from the top, and swipes to move around."
                        : Theme.phoneAndroid ? "Search and favourites at the bottom, wide switches from the top, and swipes to move around."
                        : "OSmund's own look, the same as on your computer."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
                Text { width: parent.width; text: "Moving around"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                Row {
                    width: parent.width
                    spacing: 8
                    ObButton { semanticId: "nav-gestures"; kind: Theme.phoneGestures ? "primary" : "secondary"; text: "Swipes"; onClicked: settings.setNav("gestures") }
                    ObButton { semanticId: "nav-buttons"; kind: Theme.phoneGestures ? "secondary" : "primary"; text: "Three buttons"; onClicked: settings.setNav("buttons") }
                }
                PhoneSwitch {
                    label: "Dark look"
                    checked: Theme.dark
                    onToggled: Theme.saveLook(!Theme.dark)
                }
                Text { width: parent.width; text: "Damaged screen"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSwitch { label: "Use only the good part"; checked: DisplaySafeArea.on; onToggled: DisplaySafeArea.flip() }
                ObButton { semanticId: "damage-mark"; width: parent.width; height: Theme.controlH; text: DisplaySafeArea.marked ? "Change the damaged part" : "Mark the damaged part"; onClicked: settings.damageRequested() }
                PhoneSwitch { label: "Swipe on the black part"; checked: DisplaySafeArea.saved.touch_works; onToggled: DisplaySafeArea.keep(Object.assign({}, DisplaySafeArea.saved, { touch_works: !DisplaySafeArea.saved.touch_works })) }
                Text {
                    width: parent.width
                    text: "The black part takes no taps. If touch still works there, swipes can: up for home, sideways for back. The pull-down and Settings, Buttons can turn the good part on in one press."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
            }

            // ---- SOUNDS PAGE ----
            Column {
                visible: settings.page === "sounds"
                width: parent.width
                spacing: 10
                PhoneSwitch {
                    label: "Silent"
                    checked: settings.silent
                    onToggled: { settings.silent = !settings.silent; Quickshell.execDetached(["/usr/lib/osmund/volume", "silent", settings.silent ? "on" : "off"]); }
                }
                Text { text: "Ringer and texts"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSlider { name: "Ringer volume"; icon: "bell"; read: ["/usr/lib/osmund/volume", "get"]; field: "ringer"; write: ["/usr/lib/osmund/volume", "set", "ringer"]; least: 0; width: parent.width }
                Text { text: "Music, videos and apps"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSlider { name: "Media volume"; icon: "sound"; read: ["/usr/lib/osmund/volume", "get"]; field: "media"; write: ["/usr/lib/osmund/volume", "set", "media"]; least: 0; width: parent.width }
                Text { text: "Calls"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSlider { name: "Call volume"; icon: "phone"; read: ["/usr/lib/osmund/volume", "get"]; field: "call"; write: ["/usr/lib/osmund/volume", "set", "call"]; least: 0; width: parent.width }
                Text { text: "Alarms and timers"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneSlider { name: "Alarm volume"; icon: "clock"; read: ["/usr/lib/osmund/volume", "get"]; field: "alarm"; write: ["/usr/lib/osmund/volume", "set", "alarm"]; least: 0.3; width: parent.width }
                Text {
                    width: parent.width
                    text: "The side buttons change the call in a call, media while something plays, and the ringer the rest of the time. Either one hushes a ringing phone. Alarms sound in Silent too."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
            }

            PhoneNoteSettings { visible: settings.page === "notifications"; width: parent.width; notes: settings.notes }
            PhoneKeyboardSettings { visible: settings.page === "keyboard"; width: parent.width; apps: settings.openApps; onTermKeysRequested: settings.page = "termkeys" }
            // Made when it is opened: it has some eighty keys, and every item there is makes every key press dearer
            Loader { active: settings.page === "termkeys"; visible: active; width: parent.width; height: item ? item.height : 0; sourceComponent: Component { PhoneTermKeysSettings { width: parent.width } } }

            PhoneBatterySettings { visible: settings.visible && settings.page === "battery"; width: parent.width }

            // ---- BUTTONS PAGE ----
            Column {
                visible: settings.page === "buttons"
                width: parent.width
                spacing: 4
                Repeater {
                    model: settings.buttonRows
                    delegate: Item {
                        id: buttonRow
                        required property var modelData
                        objectName: "button-" + modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.name + ", " + settings.actionName(settings.buttons[modelData.id])
                        width: parent.width
                        height: 64
                        Rectangle { anchors.fill: parent; radius: Theme.radius; color: buttonMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                        Text { x: 4; y: 10; text: buttonRow.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Text { x: 4; y: 34; text: settings.actionName(settings.buttons[buttonRow.modelData.id]); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                        Glyph { anchors.right: parent.right; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: 16; ink: Theme.c.muted }
                        MouseArea { id: buttonMa; anchors.fill: parent; onClicked: settings.picking = buttonRow.modelData.id }
                    }
                }
                Text {
                    width: parent.width
                    text: "A short press of the power button always turns the screen on or off. Power and volume together take a screenshot. Holding power for ten seconds restarts the phone."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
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

                // OS-level Location Privacy (Block / Coarse / Precise)
                Rectangle {
                    width: parent.width
                    height: locPrivacyCol.height + 24
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    GlassRim { radius: parent.radius }
                    Column {
                        id: locPrivacyCol
                        x: 14; y: 12
                        width: parent.width - 28
                        spacing: 8
                        Text { text: "Location Privacy"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Row {
                            width: parent.width
                            spacing: 8
                            Repeater {
                                model: [ { id: "block", label: "Block" }, { id: "coarse", label: "Coarse" }, { id: "precise", label: "Precise" } ]
                                delegate: ObButton {
                                    required property var modelData
                                    objectName: "privacy-location-" + modelData.id
                                    width: Math.floor((parent.width - 16) / 3)
                                    kind: settings.locationMode === modelData.id ? "primary" : "secondary"
                                    text: modelData.label
                                    onClicked: settings.setLocationPrivacyMode(modelData.id)
                                }
                            }
                        }
                    }
                }

                // Auto-disable idle Wi-Fi & Bluetooth timeouts
                Rectangle {
                    width: parent.width
                    height: idleRadioCol.height + 24
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    GlassRim { radius: parent.radius }
                    Column {
                        id: idleRadioCol
                        x: 14; y: 12
                        width: parent.width - 28
                        spacing: 8
                        Text { text: "Auto-Disable Idle Wi-Fi"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Row {
                            width: parent.width
                            spacing: 8
                            Repeater {
                                model: [ { m: 0, t: "Off" }, { m: 5, t: "5 min" }, { m: 15, t: "15 min" }, { m: 30, t: "30 min" } ]
                                delegate: ObButton {
                                    required property var modelData
                                    objectName: "privacy-wifi-idle-" + modelData.m
                                    width: Math.floor((parent.width - 24) / 4)
                                    kind: settings.wifiIdleMins === modelData.m ? "primary" : "secondary"
                                    text: modelData.t
                                    onClicked: settings.setIdleRadioMinutes("wifi", modelData.m)
                                }
                            }
                        }
                        Text { text: "Auto-Disable Idle Bluetooth"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Row {
                            width: parent.width
                            spacing: 8
                            Repeater {
                                model: [ { m: 0, t: "Off" }, { m: 5, t: "5 min" }, { m: 15, t: "15 min" }, { m: 30, t: "30 min" } ]
                                delegate: ObButton {
                                    required property var modelData
                                    objectName: "privacy-bt-idle-" + modelData.m
                                    width: Math.floor((parent.width - 24) / 4)
                                    kind: settings.btIdleMins === modelData.m ? "primary" : "secondary"
                                    text: modelData.t
                                    onClicked: settings.setIdleRadioMinutes("bluetooth", modelData.m)
                                }
                            }
                        }
                    }
                }

                // Per-App Privacy Kill-Switches (Network, Camera, Microphone, Sensors)
                Rectangle {
                    width: parent.width
                    height: appKillCol.height + 24
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    GlassRim { radius: parent.radius }
                    Column {
                        id: appKillCol
                        x: 14; y: 12
                        width: parent.width - 28
                        spacing: 8
                        Text { text: "Per-App Kill-Switches"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Flow {
                            width: parent.width
                            spacing: 6
                            Repeater {
                                model: settings.privacyAppIds
                                delegate: ObButton {
                                    required property string modelData
                                    kind: settings.selectedPrivacyApp === modelData ? "primary" : "secondary"
                                    text: modelData
                                    onClicked: settings.selectedPrivacyApp = modelData
                                }
                            }
                        }
                        PhoneSwitch {
                            objectName: "privacy-app-network"
                            label: "Allow Network"
                            checked: Boolean(settings.currentAppPolicy().network)
                            onToggled: settings.toggleAppKillSwitch("network")
                        }
                        PhoneSwitch {
                            objectName: "privacy-app-camera"
                            label: "Allow Camera"
                            checked: Boolean(settings.currentAppPolicy().camera)
                            onToggled: settings.toggleAppKillSwitch("camera")
                        }
                        PhoneSwitch {
                            objectName: "privacy-app-microphone"
                            label: "Allow Microphone"
                            checked: Boolean(settings.currentAppPolicy().microphone)
                            onToggled: settings.toggleAppKillSwitch("microphone")
                        }
                        PhoneSwitch {
                            objectName: "privacy-app-sensors"
                            label: "Allow Sensors"
                            checked: Boolean(settings.currentAppPolicy().sensors)
                            onToggled: settings.toggleAppKillSwitch("sensors")
                        }
                    }
                }
                Text {
                    width: parent.width
                    text: "Cyber Essentials Plus v3.3.1 · Default-deny nftables · Zero telemetry · Wi-Fi uses a random hardware address. Per-app kill-switches fail closed until explicitly allowed."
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
                PhoneSwitch {
                    label: "USB Debugging (SSH " + settings.devUsbIp + ")"
                    checked: settings.usbDebugging
                    onToggled: {
                        settings.usbDebugging = !settings.usbDebugging;
                        settings.setDevOption("usb-debug", settings.usbDebugging);
                    }
                }
                PhoneSwitch {
                    label: "Wireless Debugging" + (settings.devWifiIp !== "" ? " (" + settings.devWifiIp + ")" : "")
                    checked: settings.wirelessDebugging
                    onToggled: {
                        settings.wirelessDebugging = !settings.wirelessDebugging;
                        settings.setDevOption("wireless-debug", settings.wirelessDebugging);
                    }
                }
                PhoneSwitch {
                    label: "Allow App Sideloading (.apk / .ipa / .deb)"
                    checked: settings.sideloadingEnabled
                    onToggled: {
                        settings.sideloadingEnabled = !settings.sideloadingEnabled;
                        settings.setDevOption("sideload-policy", settings.sideloadingEnabled);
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
        id: typist
        visible: settings.page === "join" || backupPage.typing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 12
        readonly property var box: backupPage.typing ? backupPage.box : joinField
        into: typist.box
        kind: "password"
        enter: "go"
        onKeyPressed: t => typist.box.insert(t)
        onBackspacePressed: typist.box.erase()
        onEnterPressed: { if (backupPage.typing) backupPage.enter(); else settings.joinNetwork(); }
    }
    PhoneSelect { id: picker; keysH: typist.visible ? typist.height + 12 : 0 }
    PhoneSheet {
        visible: settings.picking !== ""
        anchors.fill: parent
        title: { const r = settings.buttonRows.find(x => x.id === settings.picking); return r ? r.name : ""; }
        items: settings.buttonActions.filter(a => a.id !== "volume" || settings.picking.startsWith("volume"))
        onChosen: id => settings.setButton(settings.picking, id)
        onCloseRequested: settings.picking = ""
    }
    PhoneFiles {
        id: chooser
        visible: settings.choosing !== "" && settings.visible
        anchors.fill: parent
        service: "setchooser"
        onChosen: paths => {
            const what = settings.choosing;
            settings.choosing = "";
            if (paths.length === 0) return;
            if (what === "update") updatesPage.take(paths[0]); else backupPage.take(paths[0]);
        }
        onCloseRequested: settings.choosing = ""
    }
}
