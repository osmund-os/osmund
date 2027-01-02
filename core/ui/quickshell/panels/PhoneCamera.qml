import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Camera: full-bleed viewfinder combining iOS and Pixel ergonomics.
// osmund-camera owns the sensor while this is open (os/mobile/camera/INTERFACE.md).
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // night | portrait | photo | video | panorama | pro
    readonly property var modeOrder: [
        { id: "night",    label: "Night" },
        { id: "portrait", label: "Portrait" },
        { id: "photo",    label: "Photo" },
        { id: "video",    label: "Video" },
        { id: "panorama", label: "Pano" },
        { id: "pro",      label: "Pro" }
    ]
    property string lens: ""                // 0.7x | 1x | 2x | 4x | front
    property var lenses: []                 // the ones Linux can use now
    property bool looked: false
    property bool cameraAllowed: true
    property string trouble: ""             // why there is no picture, in plain words
    // One file the live picture is written into, shown with frame://, instead of a new PNG each time
    property bool oneFile: Quickshell.env("OSMUND_CAMERA_LIVE") !== "png"
    readonly property string liveFile: Quickshell.env("XDG_RUNTIME_DIR") + "/osmund-camera.frame"
    property int liveShare: 2
    readonly property string liveSize: cam.sizeFor(picture.pixelWidth || 0, picture.pixelHeight || 0)
    property string startSize: ""
    property string askedSize: ""
    onLiveSizeChanged: asking.restart()
    property string live: ""                // the live picture: that file, or the newest PNG
    property bool settling: false           // just started or restarting: a gap is normal
    readonly property bool stopped: cam.oneFile && cam.live !== "" && picture.stale === true && !cam.settling && !cam.busy
    property bool busy: false               // shutter pressed, waiting for sensor capture
    property bool shutterFlash: false       // brief visual blink when a frame is caught
    property bool recording: false          // only when osmund-camera says so
    property bool paused: false             // video recording paused
    property bool quickTake: false          // hold-shutter QuickTake video from Photo mode
    property int seconds: 0
    property int timerSeconds: 0            // 0 | 3 | 10
    property int countdown: 0
    property string note: ""
    property bool toastShown: false
    readonly property bool ready: cam.live !== "" && !cam.stopped

    // Camera controls backed by osmund-camera
    property real zoom: 1.0                 // 1.0 .. 4.3
    property bool zoomDialOpen: false       // iOS-style radial arc zoom dial
    property string ratio: "4:3"            // 4:3 | 16:9 | 1:1
    property string flash: "off"            // off | auto | on | torch
    property bool hasTorch: false           // true when the phone has a torch helper
    property bool torchOn: false            // continuous light
    property bool isDark: false             // set by osmund-camera "light" event for auto flash
    property string filmQuality: "1080p30"  // 1080p60 | 1080p30 | 1080p24 | 720p60 | 720p30 | 720p24
    property real ev: 0.0                   // -3.0 .. 3.0
    property real shadow: 0.0               // -1.0 .. 1.0
    property real warmth: 0.0               // -1.0 .. 1.0
    property bool slidersOpen: false        // Pixel-style EV / Shadow / Warmth vertical sliders
    property bool aeLocked: false
    property bool showGrid: true
    property bool showLevel: true
    property real levelAngle: 0.0
    property bool drawerOpen: false         // Top expandable settings drawer

    // Computational photo toggles
    property bool hdrOn: true
    property bool rawDng: false
    property bool motionPhoto: false
    property bool eisOn: true
    property real aperture: 2.0             // Portrait f-stop 1.4 .. 16.0

    // Pro / Manual controls
    property string proIso: "auto"          // auto | 100 | 200 | 400 | 800 | 1600 | 3200
    property string proShutter: "auto"      // auto | 1/1000 | 1/500 | 1/250 | 1/125 | 1/60 | 1/30 | 1/15 | 1/4
    property string proWb: "auto"           // auto | 3200K | 4000K | 5500K | 6500K | 7500K
    property string proFocus: "auto"        // auto | near | mid | far
    property string proMetering: "matrix"   // matrix | centre | spot
    property string activeProDial: "iso"    // iso | shutter | wb | focus | metering

    // Night progress & Panorama sweep state
    property int nightStep: 0
    property int nightTotal: 0
    property bool panoActive: false
    property int panoFrames: 0
    property real panoProgress: 0.0
    property real panoDriftY: 0.0

    // Live QR / Document scan pill
    property string scanKind: "none"        // none | qr | document
    property string scanText: ""
    property string scanLabel: ""
    property var scanBounds: []

    // Focus reticle & gallery preview
    property bool meterShown: false
    property real meterX: 0.5
    property real meterY: 0.5
    property string lastPhoto: ""
    property string lastThumb: ""
    property string lastDng: ""
    property string lastMotion: ""
    property bool previewOpen: false

    onVisibleChanged: { if (cam.visible) cam.look(); else cam.leave(); }
    Component.onCompleted: if (cam.visible) cam.look()

    function look() {
        cam.note = ""; cam.trouble = ""; cam.looked = false;
        cam.previewOpen = false; cam.drawerOpen = false; cam.scanKind = "none";
        listProc.running = true;
    }
    function leave() {
        cam.countdown = 0;
        cam.live = "";
        cam.previewOpen = false;
        cam.drawerOpen = false;
        cam.slidersOpen = false;
        cam.zoomDialOpen = false;
        cam.panoActive = false;
        cam.paused = false;
        cam.quickTake = false;
        if (engine.running) cam.tell(["quit"]);
    }
    function tell(words) { Quickshell.execDetached([cam.helper, "tell"].concat(words)); }
    function initialSettings() {
        return JSON.stringify({
            mode: cam.mode,
            ratio: cam.ratio,
            flash: cam.flash,
            torch: cam.torchOn,
            film: cam.filmQuality,
            ev: cam.ev,
            shadow: cam.shadow,
            warmth: cam.warmth,
            aperture: cam.aperture,
            hdr: cam.hdrOn,
            raw: cam.rawDng,
            motion: cam.motionPhoto,
            eis: cam.eisOn,
            zoom: cam.zoom,
            lock: cam.aeLocked,
            level: cam.showLevel,
            scan: true
        });
    }
    function found(text) {
        let answer = {};
        try { answer = JSON.parse(text); } catch (e) { answer = { error: "The camera program didn't answer" }; }
        cam.cameraAllowed = answer.camera_allowed !== false;
        const all = answer.lenses || [];
        const usable = [];
        for (let i = 0; i < all.length; i++) if (all[i].ready) usable.push(all[i].lens);
        cam.lenses = usable;
        cam.trouble = answer.error || "";
        cam.looked = true;
        if (!cam.visible || !cam.cameraAllowed || usable.length === 0) return;
        if (usable.indexOf(cam.lens) < 0) cam.lens = usable[0];
        cam.startSize = cam.liveSize;
        cam.askedSize = cam.liveSize;
        engine.running = true;
    }
    function hear(line) {
        let e = {};
        try { e = JSON.parse(line); } catch (err) { return; }
        if (e.event === "lenses") {
            cam.hasTorch = e.torch === true;
            if (e.last && e.last.path && e.last.small) {
                cam.lastPhoto = e.last.path;
                cam.lastThumb = "file://" + e.last.small;
            }
        }
        else if (e.event === "frame") { if (cam.visible) cam.live = "file://" + e.path; }
        else if (e.event === "live") { if (cam.visible) { cam.settle(); cam.live = "frame://" + e.path; asking.restart(); } }
        else if (e.event === "ready") { cam.settle(); cam.lens = e.lens; }
        else if (e.event === "shutter") { cam.busy = false; cam.nightStep = 0; cam.nightTotal = 0; cam.shutterFlash = true; flashBlink.restart(); }
        else if (e.event === "caught") { if (e.small) cam.lastThumb = "file://" + e.small; }
        else if (e.event === "photo") {
            cam.settle();
            cam.busy = false;
            cam.nightStep = 0;
            cam.nightTotal = 0;
            if (e.path) cam.lastPhoto = e.path;
            if (e.small) cam.lastThumb = "file://" + e.small;
            cam.lastDng = e.dng || "";
            cam.lastMotion = e.motion || "";
            cam.note = e.mode === "panorama" ? "Panorama saved"
                : e.mode === "night" ? "Night photo saved"
                : e.mode === "portrait" ? "Portrait saved"
                : e.dng ? "RAW + JPEG saved"
                : "Photo saved";
            cam.toastShown = true;
            noteHide.restart();
        }
        else if (e.event === "progress") {
            cam.nightStep = e.step || 0;
            cam.nightTotal = e.total || 0;
        }
        else if (e.event === "pano") {
            cam.panoActive = e.active === true;
            cam.panoFrames = e.frames || 0;
            cam.panoProgress = e.progress || 0.0;
            cam.panoDriftY = e.drift_y || 0.0;
        }
        else if (e.event === "recording") { cam.seconds = 0; cam.recording = true; cam.paused = false; cam.note = ""; }
        else if (e.event === "paused") { cam.paused = e.paused === true; }
        else if (e.event === "video") {
            cam.recording = false; cam.paused = false; cam.quickTake = false;
            cam.note = "Video saved";
            cam.toastShown = true;
            noteHide.restart();
        }
        else if (e.event === "light") { cam.isDark = e.dark === true; }
        else if (e.event === "level") { cam.levelAngle = e.angle || 0.0; }
        else if (e.event === "scan") {
            cam.scanKind = e.kind || "none";
            cam.scanText = e.text || "";
            cam.scanLabel = e.label || "";
            cam.scanBounds = e.bounds || [];
        }
        else if (e.event === "error") {
            cam.busy = false;
            cam.nightStep = 0;
            cam.nightTotal = 0;
            if (e.stopped) cam.trouble = e.message;
            else { cam.note = e.message; cam.toastShown = true; noteHide.restart(); }
        }
    }
    function sizeFor(w, h) {
        w = Math.round(w / cam.liveShare);
        h = Math.round(h / cam.liveShare);
        if (w < 16 || h < 16 || w > 1920 || h > 1920 || w * h > 1440 * 1920) return "";
        return w + "x" + h;
    }
    function askSize() {
        if (!cam.oneFile || cam.live === "" || cam.liveSize === "" || cam.liveSize === cam.askedSize) return;
        cam.askedSize = cam.liveSize;
        cam.tell(["size", cam.liveSize]);
    }
    function settle() { cam.settling = true; settled.restart(); }
    function shoot() {
        if (cam.recording) { cam.tell(["stop"]); return; }
        if (cam.panoActive) { cam.tell(["pano", "stop"]); return; }
        if (!cam.ready || cam.busy) return;
        if (cam.countdown > 0) { cam.countdown = 0; return; }
        if (cam.timerSeconds > 0 && cam.mode !== "panorama") { cam.countdown = cam.timerSeconds; return; }
        cam.take();
    }
    function take() {
        cam.note = "";
        cam.drawerOpen = false;
        if (cam.mode === "video") { cam.tell(["record"]); return; }
        if (cam.mode === "panorama") { cam.tell(["pano", "start"]); return; }
        cam.busy = true;
        cam.tell(["photo"]);
    }
    function startQuickTake() {
        if (!cam.ready || cam.recording || cam.busy || cam.mode !== "photo") return;
        cam.quickTake = true;
        cam.note = "";
        cam.tell(["record"]);
    }
    function stopQuickTake() {
        if (cam.quickTake && cam.recording) {
            cam.tell(["stop"]);
        }
        cam.quickTake = false;
    }
    function togglePause() {
        if (!cam.recording) return;
        cam.tell([cam.paused ? "resume" : "pause"]);
    }
    function snapWhileRecording() {
        if (cam.recording) cam.tell(["photo"]);
    }
    function choose(name) { if (cam.ready && !cam.recording && !cam.busy && name !== cam.lens) cam.tell(["lens", name]); }
    function flipCamera() {
        if (!cam.ready || cam.recording || cam.busy) return;
        if (cam.lenses.indexOf("front") >= 0) {
            const rear = cam.lenses.filter(l => l !== "front");
            cam.choose(cam.lens === "front" ? (rear[0] || cam.lens) : "front");
        } else if (cam.lenses.length > 1) {
            const idx = cam.lenses.indexOf(cam.lens);
            cam.choose(cam.lenses[(idx + 1) % cam.lenses.length]);
        }
    }
    function setMode(m) {
        if (cam.recording || cam.panoActive || cam.countdown > 0 || m === cam.mode) return;
        cam.mode = m;
        cam.drawerOpen = false;
        if (cam.ready) cam.tell(["mode", m]);
    }
    function stepMode(delta) {
        let idx = 0;
        for (let i = 0; i < cam.modeOrder.length; i++) {
            if (cam.modeOrder[i].id === cam.mode) { idx = i; break; }
        }
        const next = Math.max(0, Math.min(cam.modeOrder.length - 1, idx + delta));
        cam.setMode(cam.modeOrder[next].id);
    }
    function setZoom(z) {
        const clamped = Math.max(1.0, Math.min(4.3, Math.round(z * 100) / 100));
        if (Math.abs(clamped - cam.zoom) < 0.01) return;
        cam.zoom = clamped;
        if (cam.ready) cam.tell(["zoom", clamped.toFixed(2)]);
    }
    function pickZoomPreset(z) {
        if (z < 1.0) {
            const ultra = cam.lenses.find(l => l === "0.5x" || l === "0.7x");
            if (ultra && ultra !== cam.lens) cam.choose(ultra);
            cam.setZoom(1.0);
        } else {
            cam.setZoom(z);
        }
    }
    function cycleRatio() {
        const next = cam.ratio === "4:3" ? "16:9" : cam.ratio === "16:9" ? "1:1" : "4:3";
        cam.ratio = next;
        if (cam.ready) cam.tell(["ratio", next]);
    }
    function cycleFilm() {
        const order = ["1080p60", "1080p30", "1080p24", "720p60", "720p30", "720p24"];
        const next = order[(order.indexOf(cam.filmQuality) + 1) % order.length];
        cam.filmQuality = next;
        if (cam.ready) cam.tell(["film", next]);
    }
    function cycleFlash() {
        const order = ["off", "auto", "on", "torch"];
        const next = order[(order.indexOf(cam.flash) + 1) % order.length];
        cam.flash = next;
        cam.torchOn = next === "torch";
        if (cam.ready) cam.tell(["flash", next]);
    }
    function toggleHdr() { cam.hdrOn = !cam.hdrOn; if (cam.ready) cam.tell(["hdr", cam.hdrOn ? "on" : "off"]); }
    function toggleRaw() { cam.rawDng = !cam.rawDng; if (cam.ready) cam.tell(["raw", cam.rawDng ? "on" : "off"]); }
    function toggleMotion() { cam.motionPhoto = !cam.motionPhoto; if (cam.ready) cam.tell(["motion", cam.motionPhoto ? "on" : "off"]); }
    function toggleEis() { cam.eisOn = !cam.eisOn; if (cam.ready) cam.tell(["eis", cam.eisOn ? "on" : "off"]); }
    function toggleLevel() { cam.showLevel = !cam.showLevel; if (cam.ready) cam.tell(["level", cam.showLevel ? "on" : "off"]); }
    function setEv(v) {
        const clamped = Math.max(-3.0, Math.min(3.0, Math.round(v * 2) / 2));
        cam.ev = clamped;
        if (cam.ready) cam.tell(["ev", clamped.toFixed(1)]);
    }
    function setShadow(v) {
        const clamped = Math.max(-1.0, Math.min(1.0, Math.round(v * 20) / 20));
        cam.shadow = clamped;
        if (cam.ready) cam.tell(["shadow", clamped.toFixed(2)]);
    }
    function setWarmth(v) {
        const clamped = Math.max(-1.0, Math.min(1.0, Math.round(v * 20) / 20));
        cam.warmth = clamped;
        if (cam.ready) cam.tell(["warmth", clamped.toFixed(2)]);
    }
    function setAperture(v) {
        const clamped = Math.max(1.4, Math.min(16.0, Math.round(v * 10) / 10));
        cam.aperture = clamped;
        if (cam.ready) cam.tell(["aperture", clamped.toFixed(1)]);
    }
    function setProIso(v) { cam.proIso = v; if (cam.ready) cam.tell(["iso", v]); }
    function setProShutter(v) { cam.proShutter = v; if (cam.ready) cam.tell(["shutter", v]); }
    function setProWb(v) { cam.proWb = v; if (cam.ready) cam.tell(["wb", v.toLowerCase()]); }
    function setProFocus(v) { cam.proFocus = v; if (cam.ready) cam.tell(["focus", v]); }
    function setProMetering(v) { cam.proMetering = v; if (cam.ready) cam.tell(["metering", v]); }
    function setLock(on) {
        cam.aeLocked = on;
        if (cam.ready) cam.tell(["lock", on ? "on" : "off"]);
        if (!on) meterHide.restart();
    }
    function meterAt(nx, ny, lockNow) {
        cam.meterX = Math.max(0.05, Math.min(0.95, nx));
        cam.meterY = Math.max(0.05, Math.min(0.95, ny));
        cam.meterShown = true;
        cam.slidersOpen = true;
        if (cam.ready) cam.tell(["meter", cam.meterX.toFixed(3), cam.meterY.toFixed(3)]);
        if (lockNow) {
            cam.setLock(true);
        } else {
            cam.aeLocked = false;
            meterHide.restart();
        }
    }
    function clearMeter() {
        cam.meterShown = false;
        cam.aeLocked = false;
        cam.slidersOpen = false;
        cam.setEv(0.0);
        cam.setShadow(0.0);
        cam.setWarmth(0.0);
        if (cam.ready) cam.tell(["meter", "auto"]);
    }
    function activateScan() {
        if (cam.scanKind === "document") {
            cam.take();
            cam.note = "Document captured";
            noteHide.restart();
        } else if (cam.scanKind === "qr" && cam.scanText !== "") {
            Quickshell.execDetached(["sh", "-c", "printf '%s' \"$1\" | wl-copy 2>/dev/null || true", "sh", cam.scanText]);
            cam.note = "Copied: " + cam.scanText.slice(0, 32);
            noteHide.restart();
        }
    }

    Process {
        id: listProc
        command: [cam.helper, "list"]
        stdout: StdioCollector { id: listOut }
        onExited: (code, status) => cam.found(listOut.text)
    }
    Process {
        id: engine
        command: [cam.helper, "serve", "--control", "--lens", cam.lens, "--with", cam.initialSettings()]
            .concat(cam.oneFile ? ["--live-file", cam.liveFile] : [])
            .concat(cam.oneFile && cam.startSize !== "" ? ["--live-size", cam.startSize] : [])
        stdout: SplitParser { onRead: line => cam.hear(line) }
        onExited: (code, status) => {
            cam.live = "";
            cam.busy = false;
            cam.recording = false;
            cam.paused = false;
            cam.panoActive = false;
            cam.countdown = 0;
            if (cam.visible && cam.trouble === "") cam.trouble = "The camera stopped. Close this and open it again.";
        }
    }
    Timer {
        interval: 1000
        repeat: true
        running: cam.countdown > 0 || (cam.recording && !cam.paused)
        onTriggered: {
            if (cam.recording && !cam.paused) cam.seconds += 1;
            if (cam.countdown > 0) { cam.countdown -= 1; if (cam.countdown === 0) cam.take(); }
        }
    }

    Timer { id: asking; interval: 150; onTriggered: cam.askSize() }
    Timer { id: settled; interval: 2500; onTriggered: cam.settling = false }
    Timer { id: flashBlink; interval: Theme.fast; onTriggered: cam.shutterFlash = false }
    Timer { id: meterHide; interval: 4500; onTriggered: if (!cam.aeLocked) { cam.meterShown = false; cam.slidersOpen = false; } }
    Timer { id: noteHide; interval: 2400; onTriggered: cam.toastShown = false }
    Timer { id: dialHide; interval: 1600; onTriggered: cam.zoomDialOpen = false }

    // Camera viewfinder palette (black & translucent scrims in every theme)
    readonly property color white: "#ffffff"      // lint-ok: over a photo, in every theme
    readonly property color dim: "#a8ffffff"      // lint-ok: over a photo
    readonly property color veil: "#28ffffff"     // lint-ok: over a photo
    readonly property color glass: "#99000000"    // lint-ok: translucent camera bar
    readonly property color shade: "#bf000000"    // lint-ok: translucent drawer surface
    readonly property color scrim: "#66000000"    // lint-ok: edge-to-edge gradient scrim
    readonly property color chosen: "#ffd60a"     // lint-ok: classic camera selection yellow
    readonly property color film: "#ff3b30"       // lint-ok: recording indicator red
    readonly property color levelOk: "#34c759"    // lint-ok: level horizon indicator green
    readonly property color empty: "#0b0b0e"      // lint-ok: viewfinder backing
    color: "#000000"                              // lint-ok: a camera is black in every theme

    // 1. FULL-BLEED EDGE-TO-EDGE LIVE VIEWFINDER
    Item {
        id: view
        anchors.fill: parent
        clip: true
        Image {
            id: picture
            objectName: "cam-live"
            visible: cam.live !== ""
            anchors.fill: parent
            source: cam.live
            fillMode: DisplaySafeArea.low ? Image.PreserveAspectFit : Image.PreserveAspectCrop
            cache: false
        }

        // Aspect ratio framing guides when 1:1 is selected on full-bleed viewfinder
        Rectangle {
            visible: cam.ready && cam.ratio === "1:1" && cam.mode !== "video"
            anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right
            height: Math.max(0, (parent.height - parent.width) / 2)
            color: cam.scrim
        }
        Rectangle {
            visible: cam.ready && cam.ratio === "1:1" && cam.mode !== "video"
            anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right
            height: Math.max(0, (parent.height - parent.width) / 2)
            color: cam.scrim
        }

        // Pinch to zoom, tap to focus/meter, press-and-hold to lock AE/AF, horizontal swipe to switch mode
        PinchArea {
            anchors.fill: parent
            enabled: cam.ready
            property real startZoom: 1.0
            onPinchStarted: { startZoom = cam.zoom; cam.zoomDialOpen = true; dialHide.stop(); }
            onPinchUpdated: pinch => cam.setZoom(startZoom * pinch.scale)
            onPinchFinished: dialHide.restart()
            MouseArea {
                anchors.fill: parent
                enabled: cam.ready
                property real pressX: 0
                property real pressY: 0
                property bool swiped: false
                onPressed: mouse => { pressX = mouse.x; pressY = mouse.y; swiped = false; }
                onPositionChanged: mouse => {
                    if (!swiped && Math.abs(mouse.x - pressX) > 72 && Math.abs(mouse.x - pressX) > Math.abs(mouse.y - pressY) * 1.5) {
                        swiped = true;
                        cam.stepMode(mouse.x < pressX ? 1 : -1);
                    }
                }
                onClicked: mouse => {
                    if (!swiped) {
                        cam.drawerOpen = false;
                        cam.meterAt(mouse.x / view.width, mouse.y / view.height, false);
                    }
                }
                onPressAndHold: mouse => {
                    if (!swiped) cam.meterAt(mouse.x / view.width, mouse.y / view.height, true);
                }
            }
        }

        // Rule-of-thirds grid
        Repeater {
            model: cam.ready && cam.showGrid ? 2 : 0
            delegate: Rectangle { required property int index; x: Math.round(view.width * (index + 1) / 3); width: 1; height: view.height; color: cam.veil }
        }
        Repeater {
            model: cam.ready && cam.showGrid ? 2 : 0
            delegate: Rectangle { required property int index; y: Math.round(view.height * (index + 1) / 3); width: view.width; height: 1; color: cam.veil }
        }

        // Live Horizon Level indicator
        Item {
            id: levelHud
            objectName: "cam-level"
            visible: cam.ready && cam.showLevel && !cam.panoActive
            anchors.centerIn: parent
            width: 140; height: 24
            readonly property bool isLevel: Math.abs(cam.levelAngle) <= 1.5
            // Fixed centre reference ticks
            Rectangle { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; width: 18; height: 2; radius: 1; color: levelHud.isLevel ? cam.levelOk : cam.dim }
            Rectangle { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; width: 18; height: 2; radius: 1; color: levelHud.isLevel ? cam.levelOk : cam.dim }
            // Rotating horizon bar
            Rectangle {
                anchors.centerIn: parent
                width: 84; height: 2; radius: 1
                color: levelHud.isLevel ? cam.chosen : cam.white
                rotation: -cam.levelAngle
                Behavior on rotation { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
            }
        }

        // Live QR / Document bounding frame highlight
        Rectangle {
            visible: cam.ready && cam.scanKind !== "none" && cam.scanBounds.length === 4
            x: cam.scanBounds.length === 4 ? cam.scanBounds[0] * view.width : 0
            y: cam.scanBounds.length === 4 ? cam.scanBounds[1] * view.height : 0
            width: cam.scanBounds.length === 4 ? cam.scanBounds[2] * view.width : 0
            height: cam.scanBounds.length === 4 ? cam.scanBounds[3] * view.height : 0
            radius: Theme.radiusMd
            color: "transparent"
            border.width: 2
            border.color: cam.chosen
        }

        // Shutter blink
        Rectangle { visible: cam.shutterFlash; anchors.fill: parent; color: cam.veil }

        // Tap-to-focus reticle
        Rectangle {
            objectName: "cam-reticle"
            visible: cam.ready && cam.meterShown
            x: Math.round(cam.meterX * view.width - width / 2)
            y: Math.round(cam.meterY * view.height - height / 2)
            width: 68; height: 68; radius: 34
            color: "transparent"
            border.width: 2
            border.color: cam.aeLocked ? cam.chosen : cam.white
            Rectangle {
                anchors.centerIn: parent
                width: 6; height: 6; radius: 3
                color: cam.aeLocked ? cam.chosen : cam.white
            }
        }

        // Pixel-style vertical EV / Shadow / Warmth triple sliders beside the viewfinder
        Rectangle {
            id: pixelSliders
            objectName: "cam-sliders"
            visible: cam.ready && cam.slidersOpen && !cam.recording && !cam.panoActive
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            width: 118; height: 224; radius: 22
            color: cam.glass
            Column {
                anchors.fill: parent
                anchors.margins: 10
                spacing: 8
                Row {
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 12
                    // EV slider
                    Column {
                        spacing: 4
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: "EV"; color: cam.ev !== 0 ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                        Item {
                            width: 24; height: 146
                            Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 4; height: parent.height; radius: 2; color: cam.veil }
                            Rectangle {
                                anchors.horizontalCenter: parent.horizontalCenter
                                y: Math.round((1.0 - (cam.ev + 3.0) / 6.0) * (parent.height - 16))
                                width: 16; height: 16; radius: Theme.radiusMd; color: cam.chosen
                            }
                            MouseArea {
                                anchors.fill: parent
                                onPressed: m => { meterHide.restart(); cam.setEv((1.0 - m.y / height) * 6.0 - 3.0); }
                                onPositionChanged: m => { if (pressed) { meterHide.restart(); cam.setEv((1.0 - Math.max(0, Math.min(height, m.y)) / height) * 6.0 - 3.0); } }
                            }
                        }
                    }
                    // Shadow slider
                    Column {
                        spacing: 4
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: "SH"; color: cam.shadow !== 0 ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                        Item {
                            width: 24; height: 146
                            Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 4; height: parent.height; radius: 2; color: cam.veil }
                            Rectangle {
                                anchors.horizontalCenter: parent.horizontalCenter
                                y: Math.round((1.0 - (cam.shadow + 1.0) / 2.0) * (parent.height - 16))
                                width: 16; height: 16; radius: Theme.radiusMd; color: cam.white
                            }
                            MouseArea {
                                anchors.fill: parent
                                onPressed: m => { meterHide.restart(); cam.setShadow((1.0 - m.y / height) * 2.0 - 1.0); }
                                onPositionChanged: m => { if (pressed) { meterHide.restart(); cam.setShadow((1.0 - Math.max(0, Math.min(height, m.y)) / height) * 2.0 - 1.0); } }
                            }
                        }
                    }
                    // Warmth / WB slider
                    Column {
                        spacing: 4
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: "WB"; color: cam.warmth !== 0 ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                        Item {
                            width: 24; height: 146
                            Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 4; height: parent.height; radius: 2; color: cam.veil }
                            Rectangle {
                                anchors.horizontalCenter: parent.horizontalCenter
                                y: Math.round((1.0 - (cam.warmth + 1.0) / 2.0) * (parent.height - 16))
                                width: 16; height: 16; radius: Theme.radiusMd; color: cam.white
                            }
                            MouseArea {
                                anchors.fill: parent
                                onPressed: m => { meterHide.restart(); cam.setWarmth((1.0 - m.y / height) * 2.0 - 1.0); }
                                onPositionChanged: m => { if (pressed) { meterHide.restart(); cam.setWarmth((1.0 - Math.max(0, Math.min(height, m.y)) / height) * 2.0 - 1.0); } }
                            }
                        }
                    }
                }
                Rectangle {
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 82; height: 26; radius: 13; color: cam.veil
                    Text { anchors.centerIn: parent; text: "Reset"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Medium }
                    MouseArea { anchors.fill: parent; onClicked: cam.clearMeter() }
                }
            }
        }

        // Panorama live sweep guide bar
        Rectangle {
            objectName: "cam-pano-guide"
            visible: cam.ready && cam.mode === "panorama"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - 48; height: 64; radius: Theme.radiusLg
            color: cam.glass
            border.width: 1; border.color: cam.panoActive ? cam.chosen : cam.veil
            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left; anchors.right: parent.right; anchors.margins: 14
                height: 2; color: cam.veil
            }
            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left; anchors.leftMargin: 14
                width: Math.max(8, Math.round((parent.width - 28) * cam.panoProgress))
                height: 4; radius: 2; color: cam.chosen
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom; anchors.bottomMargin: 6
                text: cam.panoActive
                    ? ("Sweep slowly · " + cam.panoFrames + " frames" + (Math.abs(cam.panoDriftY) > 0.35 ? (cam.panoDriftY > 0 ? " · Tilt up" : " · Tilt down") : ""))
                    : "Tap shutter and pan smoothly"
                color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Medium
            }
        }

        // Night mode capture progress pill
        Rectangle {
            visible: cam.nightTotal > 0
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            width: 176; height: 42; radius: 21; color: cam.shade
            border.width: 1; border.color: cam.chosen
            Text {
                anchors.centerIn: parent
                text: "Hold still… " + cam.nightStep + "/" + cam.nightTotal
                color: cam.chosen; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold
            }
        }

        // Stale / No camera state
        Rectangle { visible: cam.stopped; anchors.fill: parent; color: cam.empty }
        Column {
            visible: cam.stopped || cam.looked && !cam.ready && !engine.running
            anchors.centerIn: parent
            width: parent.width - 72
            spacing: 14
            Glyph { visible: !DisplaySafeArea.low; anchors.horizontalCenter: parent.horizontalCenter; name: "camera"; size: 56; ink: cam.dim }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: !cam.cameraAllowed ? "Camera is switched off" : cam.stopped ? "The picture has stopped" : cam.trouble !== "" ? "No picture" : "No camera"
                color: cam.white; font.family: Theme.font; font.pixelSize: 22; font.weight: Font.DemiBold
            }
            Text {
                objectName: "cam-why"
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                text: !cam.cameraAllowed ? "Turn it on in quick settings to take photos."
                    : cam.stopped ? "The camera hasn't sent anything for a moment. If it doesn't come back, close this and open it again."
                    : cam.trouble !== "" ? cam.trouble
                    : "Linux isn't running any of this phone's cameras yet, so there is nothing to photograph with."
                color: cam.dim; font.family: Theme.font; font.pixelSize: 16
            }
        }

        // Self-timer big countdown
        Text {
            visible: cam.countdown > 0
            anchors.centerIn: parent
            text: cam.countdown
            color: cam.white; font.family: Theme.font; font.pixelSize: 96; font.weight: Font.Light
        }
    }

    // 2. TOP QUICK BAR + EXPANDABLE SETTINGS DRAWER
    Rectangle {
        id: topBar
        anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right
        height: 58
        color: cam.scrim

        // Recording elapsed pill
        Rectangle {
            visible: cam.recording
            anchors.left: parent.left; anchors.leftMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            width: recRow.implicitWidth + 22; height: 32; radius: 16
            color: cam.paused ? cam.shade : cam.film
            Row {
                id: recRow
                anchors.centerIn: parent
                spacing: 6
                Rectangle { width: 8; height: 8; radius: Theme.radiusXs; anchors.verticalCenter: parent.verticalCenter; color: cam.paused ? cam.chosen : cam.white }
                Text {
                    text: (cam.paused ? "PAUSED " : "") + Math.floor(cam.seconds / 60) + ":" + (cam.seconds % 60 < 10 ? "0" : "") + (cam.seconds % 60)
                    color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold
                }
            }
        }

        // Quick action pills when not recording
        Row {
            visible: cam.ready && !cam.recording
            anchors.centerIn: parent
            spacing: 8
            Rectangle {
                objectName: "cam-flash"
                width: 66; height: 34; radius: 17; color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.flash === "off" ? "Flash" : cam.flash === "auto" ? "Auto" : cam.flash === "on" ? "On" : "Torch"
                    color: cam.flash !== "off" ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleFlash() }
            }
            Rectangle {
                objectName: "cam-timer"
                width: 52; height: 34; radius: 17; color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.timerSeconds === 0 ? "Off" : cam.timerSeconds + "s"
                    color: cam.timerSeconds > 0 ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.timerSeconds = cam.timerSeconds === 0 ? 3 : cam.timerSeconds === 3 ? 10 : 0 }
            }
            Rectangle {
                objectName: "cam-ratio"
                visible: cam.mode !== "video"
                width: 54; height: 34; radius: 17; color: cam.veil
                Text {
                    anchors.centerIn: parent; text: cam.ratio
                    color: cam.ratio !== "4:3" ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleRatio() }
            }
            Rectangle {
                objectName: "cam-film"
                visible: cam.mode === "video"
                width: 78; height: 34; radius: 17; color: cam.veil
                Text {
                    anchors.centerIn: parent; text: cam.filmQuality
                    color: cam.filmQuality !== "1080p30" ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleFilm() }
            }
            Rectangle {
                objectName: "cam-tune"
                width: 56; height: 34; radius: 17; color: cam.slidersOpen ? cam.shade : cam.veil
                border.width: cam.slidersOpen ? 1 : 0; border.color: cam.chosen
                Text {
                    anchors.centerIn: parent; text: "Tune"
                    color: cam.slidersOpen || cam.ev !== 0 || cam.shadow !== 0 || cam.warmth !== 0 ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: { cam.slidersOpen = !cam.slidersOpen; if (cam.slidersOpen) meterHide.restart(); } }
            }
            Rectangle {
                objectName: "cam-drawer-toggle"
                width: 38; height: 34; radius: 17; color: cam.drawerOpen ? cam.shade : cam.veil
                border.width: cam.drawerOpen ? 1 : 0; border.color: cam.chosen
                Text {
                    anchors.centerIn: parent; text: cam.drawerOpen ? "▴" : "▾"
                    color: cam.drawerOpen ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textLg
                }
                MouseArea { anchors.fill: parent; onClicked: cam.drawerOpen = !cam.drawerOpen }
            }
        }
    }

    // Expandable Top Quick Settings Drawer
    Rectangle {
        id: drawer
        objectName: "cam-drawer"
        visible: cam.ready && cam.drawerOpen && !cam.recording
        anchors.top: topBar.bottom; anchors.topMargin: 8
        anchors.horizontalCenter: parent.horizontalCenter
        width: Math.min(parent.width - 24, 420)
        height: drawerCol.implicitHeight + 24
        radius: Theme.radiusLg
        color: cam.shade
        border.width: 1; border.color: cam.veil
        z: 5
        Column {
            id: drawerCol
            anchors.centerIn: parent
            width: parent.width - 24
            spacing: 10
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 8
                Rectangle {
                    width: 82; height: 36; radius: 18; color: cam.hdrOn ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.hdrOn ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "HDR+"; color: cam.hdrOn ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.toggleHdr() }
                }
                Rectangle {
                    width: 86; height: 36; radius: 18; color: cam.rawDng ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.rawDng ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "RAW+DNG"; color: cam.rawDng ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.toggleRaw() }
                }
                Rectangle {
                    width: 82; height: 36; radius: 18; color: cam.motionPhoto ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.motionPhoto ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "Motion"; color: cam.motionPhoto ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.toggleMotion() }
                }
                Rectangle {
                    width: 68; height: 36; radius: 18; color: cam.eisOn ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.eisOn ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "EIS"; color: cam.eisOn ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.toggleEis() }
                }
            }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 8
                Rectangle {
                    width: 78; height: 36; radius: 18; color: cam.showGrid ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.showGrid ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "Grid"; color: cam.showGrid ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium }
                    MouseArea { anchors.fill: parent; onClicked: cam.showGrid = !cam.showGrid }
                }
                Rectangle {
                    width: 78; height: 36; radius: 18; color: cam.showLevel ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.showLevel ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: "Level"; color: cam.showLevel ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium }
                    MouseArea { anchors.fill: parent; onClicked: cam.toggleLevel() }
                }
                Rectangle {
                    width: 92; height: 36; radius: 18; color: cam.veil
                    Text { anchors.centerIn: parent; text: cam.filmQuality; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium }
                    MouseArea { anchors.fill: parent; onClicked: cam.cycleFilm() }
                }
                Rectangle {
                    width: 74; height: 36; radius: 18; color: cam.aeLocked ? cam.veil : "transparent"
                    border.width: 1; border.color: cam.aeLocked ? cam.chosen : cam.veil
                    Text { anchors.centerIn: parent; text: cam.aeLocked ? "AE Lock" : "AE Auto"; color: cam.aeLocked ? cam.chosen : cam.dim; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium }
                    MouseArea { anchors.fill: parent; onClicked: cam.setLock(!cam.aeLocked) }
                }
            }
        }
    }

    // Status toast / AE lock badge
    Rectangle {
        visible: cam.ready && ((cam.note !== "" && cam.toastShown) || cam.aeLocked) && !cam.drawerOpen
        anchors.top: topBar.bottom; anchors.topMargin: 10
        anchors.horizontalCenter: parent.horizontalCenter
        width: toastText.implicitWidth + 28; height: 30; radius: 15
        color: cam.glass
        Text {
            id: toastText
            objectName: "cam-note"
            anchors.centerIn: parent
            text: cam.note !== "" ? cam.note : "AE/AF Locked · tap to reset"
            color: cam.note !== "" ? cam.white : cam.chosen
            font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
        }
        MouseArea { anchors.fill: parent; enabled: cam.aeLocked; onClicked: cam.clearMeter() }
    }

    // 3. FLOATING OVERLAYS ABOVE BOTTOM DECK (QR Scan Pill, Portrait f-stop, Pro Strip, Zoom Pills + Radial Dial)
    Column {
        id: overlayDeck
        anchors.bottom: bottomDeck.top
        anchors.bottomMargin: 8
        anchors.horizontalCenter: parent.horizontalCenter
        width: parent.width
        spacing: 8

        // Live QR / Document Scan Pill
        Rectangle {
            objectName: "cam-scan-pill"
            visible: cam.ready && cam.scanKind !== "none" && !cam.recording
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(parent.width - 48, scanRow.implicitWidth + 28)
            height: 38; radius: 19
            color: cam.chosen
            Row {
                id: scanRow
                anchors.centerIn: parent
                spacing: 8
                Text {
                    text: cam.scanKind === "qr" ? ("QR · " + cam.scanLabel.slice(0, 28)) : "Scan document"
                    color: cam.color
                    font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold
                }
            }
            MouseArea { anchors.fill: parent; onClicked: cam.activateScan() }
        }

        // Portrait Aperture Pill (f/1.4 .. f/16)
        Rectangle {
            objectName: "cam-aperture"
            visible: cam.ready && cam.mode === "portrait" && !cam.recording
            anchors.horizontalCenter: parent.horizontalCenter
            width: apRow.implicitWidth + 24; height: 36; radius: 18
            color: cam.glass
            Row {
                id: apRow
                anchors.centerIn: parent
                spacing: 8
                Repeater {
                    model: [1.4, 2.0, 2.8, 4.0, 5.6, 8.0]
                    delegate: Rectangle {
                        required property real modelData
                        width: 42; height: 28; radius: Theme.radiusLg
                        color: Math.abs(cam.aperture - modelData) < 0.2 ? cam.veil : "transparent"
                        Text {
                            anchors.centerIn: parent
                            text: "f/" + modelData.toFixed(1)
                            color: Math.abs(cam.aperture - modelData) < 0.2 ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.setAperture(modelData) }
                    }
                }
            }
        }

        // Pro / Manual Control Strip (ISO, Shutter, WB Kelvin, Focus, Metering)
        Column {
            objectName: "cam-pro-strip"
            visible: cam.ready && cam.mode === "pro" && !cam.recording
            anchors.horizontalCenter: parent.horizontalCenter
            width: parent.width - 24
            spacing: 6
            // Active Pro parameter values
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: Math.min(parent.width, proVals.implicitWidth + 20); height: 34; radius: 17
                color: cam.glass
                Row {
                    id: proVals
                    anchors.centerIn: parent
                    spacing: 6
                    Repeater {
                        model: cam.activeProDial === "iso" ? ["auto", "100", "200", "400", "800", "1600", "3200"]
                            : cam.activeProDial === "shutter" ? ["auto", "1/1000", "1/250", "1/60", "1/30", "1/15", "1/4"]
                            : cam.activeProDial === "wb" ? ["auto", "3200K", "4000K", "5500K", "6500K", "7500K"]
                            : cam.activeProDial === "focus" ? ["auto", "near", "mid", "far"]
                            : ["matrix", "centre", "spot"]
                        delegate: Rectangle {
                            required property string modelData
                            readonly property bool sel: (cam.activeProDial === "iso" && cam.proIso === modelData)
                                || (cam.activeProDial === "shutter" && cam.proShutter === modelData)
                                || (cam.activeProDial === "wb" && cam.proWb === modelData)
                                || (cam.activeProDial === "focus" && cam.proFocus === modelData)
                                || (cam.activeProDial === "metering" && cam.proMetering === modelData)
                            width: Math.max(44, valLbl.implicitWidth + 14); height: 26; radius: 13
                            color: sel ? cam.veil : "transparent"
                            Text { id: valLbl; anchors.centerIn: parent; text: modelData === "auto" ? "Auto" : modelData; color: sel ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: {
                                    if (cam.activeProDial === "iso") cam.setProIso(modelData);
                                    else if (cam.activeProDial === "shutter") cam.setProShutter(modelData);
                                    else if (cam.activeProDial === "wb") cam.setProWb(modelData);
                                    else if (cam.activeProDial === "focus") cam.setProFocus(modelData);
                                    else cam.setProMetering(modelData);
                                }
                            }
                        }
                    }
                }
            }
            // Pro parameter selector tabs
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 6
                Repeater {
                    model: [
                        { id: "iso", label: "ISO", val: cam.proIso },
                        { id: "shutter", label: "S", val: cam.proShutter },
                        { id: "wb", label: "WB", val: cam.proWb },
                        { id: "focus", label: "MF", val: cam.proFocus },
                        { id: "metering", label: "AE", val: cam.proMetering }
                    ]
                    delegate: Rectangle {
                        required property var modelData
                        width: 66; height: 34; radius: 17
                        color: cam.activeProDial === modelData.id ? cam.shade : cam.glass
                        border.width: cam.activeProDial === modelData.id ? 1 : 0
                        border.color: cam.chosen
                        Text {
                            anchors.centerIn: parent
                            text: modelData.label + " " + (modelData.val === "auto" ? "A" : modelData.val)
                            color: cam.activeProDial === modelData.id || modelData.val !== "auto" && modelData.val !== "matrix" ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.activeProDial = modelData.id }
                    }
                }
            }
        }

        // iOS-style Radial / Arc Zoom Dial (appears smoothly on drag or pinch)
        Item {
            id: zoomDial
            objectName: "cam-zoom-dial"
            visible: cam.ready && cam.zoomDialOpen && cam.lens !== "front"
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(parent.width - 32, 320)
            height: 64
            Canvas {
                id: dialCanvas
                anchors.fill: parent
                onPaint: {
                    const ctx = getContext("2d");
                    ctx.clearRect(0, 0, width, height);
                    const cx = width / 2, cy = height + 90, r = 132;
                    // Draw curved arc ticks
                    for (let i = -20; i <= 20; i++) {
                        const a = -Math.PI / 2 + i * 0.036;
                        const major = i % 5 === 0;
                        const r0 = r - (major ? 14 : 8);
                        ctx.beginPath();
                        ctx.moveTo(cx + Math.cos(a) * r0, cy + Math.sin(a) * r0);
                        ctx.lineTo(cx + Math.cos(a) * r, cy + Math.sin(a) * r);
                        ctx.strokeStyle = i === 0 ? cam.chosen.toString() : (major ? cam.white.toString() : cam.dim.toString());
                        ctx.lineWidth = i === 0 ? 2.5 : (major ? 1.5 : 1);
                        ctx.stroke();
                    }
                }
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.top: parent.top; anchors.topMargin: 2
                text: cam.zoom.toFixed(1) + "×"
                color: cam.chosen; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.Bold
            }
            MouseArea {
                anchors.fill: parent
                property real startX: 0
                property real startZ: 1.0
                onPressed: m => { startX = m.x; startZ = cam.zoom; dialHide.stop(); }
                onPositionChanged: m => {
                    const dz = (startX - m.x) / 90.0;
                    cam.setZoom(startZ + dz);
                }
                onReleased: dialHide.restart()
            }
        }

        // Multi-lens Zoom Pills (0.5x / 1x / 2x / 4x) — drag horizontally to open radial arc dial
        Rectangle {
            id: zoomPillBar
            objectName: "cam-zoom-pills"
            visible: cam.ready && cam.lens !== "front" && !cam.panoActive
            anchors.horizontalCenter: parent.horizontalCenter
            width: zoomPillsRow.implicitWidth + 16; height: 42; radius: 21
            color: cam.glass
            Row {
                id: zoomPillsRow
                anchors.centerIn: parent
                spacing: 6
                Repeater {
                    model: [
                        { label: "0.5×", z: 0.7 },
                        { label: "1×",   z: 1.0 },
                        { label: "2×",   z: 2.0 },
                        { label: "4×",   z: 4.0 }
                    ]
                    delegate: Rectangle {
                        required property var modelData
                        readonly property bool active: (modelData.z < 1.0 && cam.zoom < 1.05 && (cam.lens === "0.7x" || cam.lens === "0.5x"))
                            || (modelData.z >= 1.0 && Math.abs(cam.zoom - modelData.z) < 0.35 && !(modelData.z === 1.0 && cam.zoom < 1.05 && (cam.lens === "0.7x" || cam.lens === "0.5x")))
                        width: active ? 46 : 36; height: 34; radius: 17
                        color: active ? cam.veil : "transparent"
                        Text {
                            anchors.centerIn: parent
                            text: active && cam.zoom >= 1.05 ? cam.zoom.toFixed(1) + "×" : modelData.label
                            color: active ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold
                        }
                        MouseArea {
                            anchors.fill: parent
                            property real startX: 0
                            property real startZ: 1.0
                            property bool dragged: false
                            onPressed: m => { startX = m.x; startZ = cam.zoom; dragged = false; }
                            onPositionChanged: m => {
                                if (Math.abs(m.x - startX) > 10) {
                                    dragged = true;
                                    cam.zoomDialOpen = true;
                                    dialHide.stop();
                                    cam.setZoom(startZ + (m.x - startX) / 70.0);
                                }
                            }
                            onReleased: {
                                if (dragged) dialHide.restart();
                                else cam.pickZoomPreset(modelData.z);
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. BOTTOM DECK: SWIPEABLE MODE CAROUSEL + SHUTTER / GALLERY / FLIP BAR
    Rectangle {
        id: bottomDeck
        anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right
        height: 162
        color: cam.scrim

        // Swipeable bottom mode carousel
        Item {
            id: modeCarousel
            objectName: "cam-modes"
            anchors.top: parent.top; anchors.topMargin: 8
            width: parent.width; height: 40
            opacity: cam.ready ? 1.0 : 0.45
            Row {
                anchors.centerIn: parent
                spacing: 4
                Repeater {
                    model: cam.modeOrder
                    delegate: Rectangle {
                        required property var modelData
                        readonly property bool active: cam.mode === modelData.id
                        width: Math.max(58, modeLbl.implicitWidth + 18)
                        height: 32; radius: 16
                        color: active ? cam.veil : "transparent"
                        Text {
                            id: modeLbl
                            anchors.centerIn: parent
                            text: modelData.label
                            color: active ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textSm
                            font.weight: active ? Font.Bold : Font.Medium
                        }
                        MouseArea {
                            anchors.fill: parent
                            enabled: !cam.recording && !cam.panoActive && cam.countdown === 0
                            onClicked: cam.setMode(modelData.id)
                        }
                    }
                }
            }
        }

        // Bottom Action Bar: Gallery/Pause (left), Shutter/QuickTake (centre), Flip/Snap (right)
        Item {
            anchors.top: modeCarousel.bottom; anchors.topMargin: 8
            width: parent.width; height: 96
            opacity: cam.ready ? 1.0 : 0.45

            // Left: Last-photo gallery thumbnail (or Pause/Resume while recording)
            Rectangle {
                objectName: "cam-last"
                visible: cam.lastThumb !== "" && !cam.recording
                anchors.left: parent.left; anchors.leftMargin: 32
                anchors.verticalCenter: parent.verticalCenter
                width: 56; height: 56; radius: Theme.radiusLg
                color: cam.empty
                border.width: 2; border.color: cam.veil
                clip: true
                Image { anchors.fill: parent; source: cam.lastThumb; fillMode: Image.PreserveAspectCrop; cache: false }
                MouseArea { anchors.fill: parent; onClicked: cam.previewOpen = true }
            }
            Rectangle {
                objectName: "cam-pause"
                visible: cam.recording
                anchors.left: parent.left; anchors.leftMargin: 32
                anchors.verticalCenter: parent.verticalCenter
                width: 56; height: 56; radius: 28
                color: cam.paused ? cam.chosen : cam.veil
                border.width: 2; border.color: cam.white
                Text {
                    anchors.centerIn: parent
                    text: cam.paused ? "▶" : "❚❚"
                    color: cam.paused ? cam.color : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold
                }
                MouseArea { anchors.fill: parent; onClicked: cam.togglePause() }
            }

            // Centre: Animated Shutter Button (tap = photo/video/pano, press-and-hold in Photo = QuickTake video)
            Rectangle {
                objectName: "cam-shutter"
                Accessible.role: Accessible.Button
                Accessible.name: cam.recording ? "Stop recording" : cam.panoActive ? "Finish panorama" : cam.mode === "video" ? "Record a video" : "Take photo"
                anchors.centerIn: parent
                width: 82; height: 82; radius: 41
                color: "transparent"
                border.width: 4
                border.color: cam.quickTake ? cam.film : cam.busy ? cam.dim : cam.white
                Rectangle {
                    anchors.centerIn: parent
                    width: (cam.recording || cam.panoActive) ? 34 : (shutterMa.pressed || cam.busy) ? 58 : 66
                    height: width
                    radius: (cam.recording || cam.panoActive) ? Theme.radiusMd : width / 2
                    color: (cam.mode === "video" || cam.quickTake || cam.recording) ? cam.film
                        : cam.mode === "night" ? cam.chosen
                        : cam.busy ? cam.dim : cam.white
                    Behavior on width { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                    Behavior on radius { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                }
                MouseArea {
                    id: shutterMa
                    anchors.fill: parent
                    pressAndHoldInterval: 350
                    onClicked: {
                        if (!cam.quickTake) cam.shoot();
                    }
                    onPressAndHold: {
                        if (cam.mode === "photo" && !cam.recording) cam.startQuickTake();
                    }
                    onReleased: {
                        if (cam.quickTake) cam.stopQuickTake();
                    }
                }
            }

            // Right: Snap Still during recording, or Camera Flip / Lens Switch
            Rectangle {
                objectName: "cam-snap"
                visible: cam.recording
                anchors.right: parent.right; anchors.rightMargin: 32
                anchors.verticalCenter: parent.verticalCenter
                width: 56; height: 56; radius: 28
                color: snapMa.pressed ? cam.dim : cam.veil
                border.width: 2; border.color: cam.white
                Rectangle { anchors.centerIn: parent; width: 34; height: 34; radius: 17; color: cam.white }
                MouseArea { id: snapMa; anchors.fill: parent; onClicked: cam.snapWhileRecording() }
            }
            Rectangle {
                objectName: "cam-flip"
                visible: !cam.recording && (cam.lenses.indexOf("front") >= 0 || cam.lenses.length > 1)
                anchors.right: parent.right; anchors.rightMargin: 32
                anchors.verticalCenter: parent.verticalCenter
                width: 56; height: 56; radius: 28
                color: flipMa.pressed ? cam.dim : cam.veil
                Glyph { anchors.centerIn: parent; name: "flip"; size: 28; ink: cam.white }
                MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.flipCamera() }
            }
        }
    }

    // 5. FULL-SCREEN QUICK GALLERY PREVIEW
    Rectangle {
        visible: cam.previewOpen && cam.lastThumb !== ""
        anchors.fill: parent
        color: cam.color
        z: 10
        Image {
            anchors.fill: parent
            anchors.topMargin: 64
            anchors.bottomMargin: 48
            source: cam.lastPhoto !== "" ? "file://" + cam.lastPhoto : cam.lastThumb
            fillMode: Image.PreserveAspectFit
            cache: false
        }
        Row {
            anchors.left: parent.left; anchors.leftMargin: 16
            y: 16
            spacing: 8
            Rectangle {
                visible: cam.lastDng !== ""
                width: 56; height: 32; radius: 16; color: cam.veil
                Text { anchors.centerIn: parent; text: "DNG"; color: cam.chosen; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
            }
            Rectangle {
                visible: cam.lastMotion !== ""
                width: 70; height: 32; radius: 16; color: cam.veil
                Text { anchors.centerIn: parent; text: "MOTION"; color: cam.chosen; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
            }
        }
        Rectangle {
            anchors.right: parent.right; anchors.rightMargin: 16
            y: 12
            width: 76; height: 40; radius: 20
            color: cam.veil
            Text { anchors.centerIn: parent; text: "Close"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: cam.previewOpen = false }
        }
    }
}
