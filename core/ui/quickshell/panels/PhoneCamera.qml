import Quickshell
import Quickshell.Io
import QtQuick
import QtQuick.Shapes
import qs.controls
import qs.theme

// Camera: clean full-bleed viewfinder with OSmund Liquid Glass floating controls.
// osmund-camera owns the sensor while this is open (os/mobile/camera/INTERFACE.md).
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // photo | portrait | video | night | panorama | pro
    property string subMode: ""             // "" | expert_raw | pro_video | food | slow_motion | hyperlapse | portrait_video | qr_scan
    readonly property var mainModes: [
        { id: "portrait", label: "PORTRAIT" },
        { id: "photo",    label: "PHOTO" },
        { id: "video",    label: "VIDEO" },
        { id: "more",     label: "MORE" }
    ]
    readonly property var swipeOrder: ["portrait", "photo", "video", "more"]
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
    property bool zoomDialOpen: false       // radial arc zoom dial (drag on zoom pill or pinch)
    property string ratio: "4:3"            // 4:3 | 16:9 | 1:1
    property string flash: "off"            // off | auto | on | torch
    property bool hasTorch: false           // true when the phone has a torch helper
    property bool torchOn: false            // continuous light
    property bool isDark: false             // set by osmund-camera "light" event for auto flash
    property string filmQuality: "1080p30"  // 1080p60 | 1080p30 | 1080p24 | 720p60 | 720p30 | 720p24
    property real ev: 0.0                   // -3.0 .. 3.0
    property real shadow: 0.0               // -1.0 .. 1.0
    property real warmth: 0.0               // -1.0 .. 1.0
    property bool slidersOpen: false        // Pixel-style EV / Shadow / Warmth vertical sliders (tap viewfinder)
    property bool aeLocked: false
    property bool showGrid: false           // Clean viewfinder by default; opt-in via quick controls / MORE
    property bool showLevel: false          // Clean viewfinder by default; opt-in via quick controls / MORE
    property real levelAngle: 0.0
    property bool quickBarOpen: false       // Floating frosted quick-controls pill above shutter (toggled by ::)
    property bool moreOpen: false           // 4x3 frosted-glass MORE mode grid overlay
    property bool settingsOpen: false       // Compact camera settings sheet

    // Computational photo toggles
    property bool hdrOn: true
    property bool rawDng: false
    property bool motionPhoto: false
    property bool eisOn: true
    property bool scanEnabled: true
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

    // Active MORE mode label for subtle top-left badge
    readonly property string activeBadge: cam.lens === "front" ? "SELFIE"
        : cam.subMode === "expert_raw" ? "EXPERT RAW"
        : cam.subMode === "pro_video" ? "PRO VIDEO"
        : cam.subMode === "food" ? "FOOD"
        : cam.subMode === "slow_motion" ? "SLOW MOTION"
        : cam.subMode === "hyperlapse" ? "HYPERLAPSE"
        : cam.subMode === "portrait_video" ? "PORTRAIT VIDEO"
        : cam.subMode === "qr_scan" ? "QR / DOC SCAN"
        : cam.mode === "night" ? "NIGHT"
        : cam.mode === "panorama" ? "PANORAMA"
        : cam.mode === "pro" ? "PRO"
        : ""

    onVisibleChanged: { if (cam.visible) cam.look(); else cam.leave(); }
    Component.onCompleted: if (cam.visible) cam.look()

    function look() {
        cam.note = ""; cam.trouble = ""; cam.looked = false;
        cam.previewOpen = false; cam.quickBarOpen = false; cam.moreOpen = false;
        cam.settingsOpen = false; cam.scanKind = "none";
        listProc.running = true;
    }
    function leave() {
        cam.countdown = 0;
        cam.live = "";
        cam.previewOpen = false;
        cam.quickBarOpen = false;
        cam.moreOpen = false;
        cam.settingsOpen = false;
        cam.slidersOpen = false;
        cam.zoomDialOpen = false;
        cam.panoActive = false;
        cam.paused = false;
        cam.quickTake = false;
        if (engine.running) cam.tell(["quit"]);
    }
    function tell(words) { Quickshell.execDetached([cam.helper, "tell"].concat(words)); }
    function showToast(msg) {
        cam.note = msg;
        cam.toastShown = true;
        noteHide.restart();
    }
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
            scan: cam.scanEnabled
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
            cam.showToast(e.mode === "panorama" ? "Panorama saved"
                : e.mode === "night" ? "Night photo saved"
                : e.mode === "portrait" ? "Portrait saved"
                : e.dng ? "RAW + JPEG saved"
                : "Photo saved");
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
            cam.showToast("Video saved");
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
            else cam.showToast(e.message);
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
        cam.quickBarOpen = false;
        cam.moreOpen = false;
        cam.settingsOpen = false;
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
        if (cam.quickTake && cam.recording) cam.tell(["stop"]);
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
        } else {
            cam.showToast("Only one camera sensor is active");
        }
    }
    function setMode(m) {
        if (cam.recording || cam.panoActive || cam.countdown > 0) return;
        if (m === "more") {
            cam.quickBarOpen = false;
            cam.settingsOpen = false;
            cam.moreOpen = !cam.moreOpen;
            return;
        }
        cam.moreOpen = false;
        cam.settingsOpen = false;
        cam.subMode = "";
        if (m !== cam.mode) {
            cam.mode = m;
            if (cam.ready) cam.tell(["mode", m]);
        }
    }
    function pickMoreTile(id) {
        if (cam.recording || cam.panoActive || cam.countdown > 0) return;
        if (id === "grid_level") {
            const next = !(cam.showGrid || cam.showLevel);
            cam.showGrid = next;
            cam.showLevel = next;
            if (cam.ready) cam.tell(["level", next ? "on" : "off"]);
            cam.showToast(next ? "Grid & level on" : "Grid & level off");
            return;
        }
        if (id === "settings") {
            cam.moreOpen = false;
            cam.settingsOpen = true;
            return;
        }
        cam.moreOpen = false;
        cam.quickBarOpen = false;
        if (id === "expert_raw") {
            cam.mode = "pro";
            cam.subMode = "expert_raw";
            cam.rawDng = true;
            if (cam.ready) { cam.tell(["mode", "pro"]); cam.tell(["raw", "on"]); }
            cam.showToast("Expert RAW · 16-bit DNG on");
        } else if (id === "pro") {
            cam.mode = "pro";
            cam.subMode = "";
            if (cam.ready) cam.tell(["mode", "pro"]);
        } else if (id === "pro_video") {
            cam.mode = "video";
            cam.subMode = "pro_video";
            cam.eisOn = true;
            cam.filmQuality = "1080p60";
            cam.slidersOpen = true;
            if (cam.ready) { cam.tell(["mode", "video"]); cam.tell(["eis", "on"]); cam.tell(["film", "1080p60"]); }
            cam.showToast("Pro Video · 1080p60 EIS");
        } else if (id === "night") {
            cam.mode = "night";
            cam.subMode = "";
            if (cam.ready) cam.tell(["mode", "night"]);
        } else if (id === "food") {
            cam.mode = "photo";
            cam.subMode = "food";
            cam.hdrOn = true;
            cam.setEv(0.5);
            cam.setWarmth(0.25);
            cam.setShadow(0.15);
            if (cam.ready) { cam.tell(["mode", "photo"]); cam.tell(["hdr", "on"]); }
            cam.showToast("Food · warm HDR+");
        } else if (id === "panorama") {
            cam.mode = "panorama";
            cam.subMode = "";
            if (cam.ready) cam.tell(["mode", "panorama"]);
        } else if (id === "slow_motion") {
            cam.mode = "video";
            cam.subMode = "slow_motion";
            cam.filmQuality = "720p60";
            if (cam.ready) { cam.tell(["mode", "video"]); cam.tell(["film", "720p60"]); }
            cam.showToast("Slow Motion · 720p60");
        } else if (id === "hyperlapse") {
            cam.mode = "video";
            cam.subMode = "hyperlapse";
            cam.filmQuality = "1080p24";
            cam.eisOn = true;
            if (cam.ready) { cam.tell(["mode", "video"]); cam.tell(["film", "1080p24"]); cam.tell(["eis", "on"]); }
            cam.showToast("Hyperlapse · 1080p24 EIS");
        } else if (id === "portrait_video") {
            cam.mode = "video";
            cam.subMode = "portrait_video";
            cam.filmQuality = "1080p30";
            cam.setAperture(2.0);
            if (cam.ready) { cam.tell(["mode", "video"]); cam.tell(["film", "1080p30"]); }
            cam.showToast("Portrait Video · f/2.0");
        } else if (id === "qr_scan") {
            cam.mode = "photo";
            cam.subMode = "qr_scan";
            cam.scanEnabled = true;
            if (cam.ready) { cam.tell(["mode", "photo"]); cam.tell(["scan", "on"]); }
            cam.showToast("Point at a QR code or document");
        }
    }
    function stepMode(delta) {
        const cur = cam.moreOpen ? "more"
            : (cam.mode === "portrait" || cam.mode === "photo" || cam.mode === "video") ? cam.mode : "more";
        let idx = cam.swipeOrder.indexOf(cur);
        if (idx < 0) idx = 1;
        const next = Math.max(0, Math.min(cam.swipeOrder.length - 1, idx + delta));
        cam.setMode(cam.swipeOrder[next]);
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
    function toggleScan() { cam.scanEnabled = !cam.scanEnabled; if (cam.ready) cam.tell(["scan", cam.scanEnabled ? "on" : "off"]); }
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
            cam.showToast("Document captured");
        } else if (cam.scanKind === "qr" && cam.scanText !== "") {
            Quickshell.execDetached(["sh", "-c", "printf '%s' \"$1\" | wl-copy 2>/dev/null || true", "sh", cam.scanText]);
            cam.showToast("Copied: " + cam.scanText.slice(0, 32));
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

    // Camera viewfinder palette (dark frosted glass over live imagery in every theme)
    readonly property color white: "#ffffff"         // lint-ok: over a photo, in every theme
    readonly property color dim: "#b3ffffff"         // lint-ok: secondary glyph over a photo
    readonly property color faint: "#66ffffff"       // lint-ok: inactive ring over a photo
    readonly property color rim: "#33ffffff"         // lint-ok: frosted glass specular border
    readonly property color veil: "#29ffffff"        // lint-ok: subtle hover/press over a photo
    readonly property color frost: "#8c18181c"       // lint-ok: floating frosted-glass pill fill
    readonly property color frostDeep: "#b8141418"   // lint-ok: active circle / MORE card fill
    readonly property color frostVeil: "#99101116"   // lint-ok: blurred MORE backdrop veil
    readonly property color chosen: "#ffd60a"        // lint-ok: active camera indicator yellow
    readonly property color film: "#ff3b30"          // lint-ok: recording indicator red
    readonly property color levelOk: "#34c759"       // lint-ok: level horizon indicator green
    readonly property color empty: "#0b0b0e"         // lint-ok: viewfinder backing
    color: "#000000"                                 // lint-ok: a camera is black in every theme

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

        // Subtle top & bottom gradient scrims so icons/text stay readable without heavy black bars
        Rectangle {
            anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right
            height: 92
            gradient: Gradient {
                GradientStop { position: 0.0; color: "#55000000" }  // lint-ok: subtle top edge scrim
                GradientStop { position: 1.0; color: "transparent" }
            }
        }
        Rectangle {
            anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right
            height: 210
            gradient: Gradient {
                GradientStop { position: 0.0; color: "transparent" }
                GradientStop { position: 0.55; color: "#44000000" }  // lint-ok: subtle bottom edge scrim
                GradientStop { position: 1.0; color: "#88000000" }   // lint-ok: subtle bottom edge scrim
            }
        }

        // Aspect ratio framing mask when 1:1 is selected
        Rectangle {
            visible: cam.ready && cam.ratio === "1:1" && cam.mode !== "video" && !cam.moreOpen
            anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right
            height: Math.max(0, (parent.height - parent.width) / 2)
            color: cam.frost
        }
        Rectangle {
            visible: cam.ready && cam.ratio === "1:1" && cam.mode !== "video" && !cam.moreOpen
            anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right
            height: Math.max(0, (parent.height - parent.width) / 2)
            color: cam.frost
        }

        // Pinch to zoom, tap to focus/meter, hold to lock AE/AF, horizontal swipe to switch mode
        PinchArea {
            anchors.fill: parent
            enabled: cam.ready && !cam.moreOpen && !cam.settingsOpen && !cam.previewOpen
            property real startZoom: 1.0
            onPinchStarted: { startZoom = cam.zoom; cam.zoomDialOpen = true; dialHide.stop(); }
            onPinchUpdated: pinch => cam.setZoom(startZoom * pinch.scale)
            onPinchFinished: dialHide.restart()
            MouseArea {
                anchors.fill: parent
                enabled: cam.ready && !cam.moreOpen && !cam.settingsOpen && !cam.previewOpen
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
                        cam.quickBarOpen = false;
                        cam.meterAt(mouse.x / view.width, mouse.y / view.height, false);
                    }
                }
                onPressAndHold: mouse => {
                    if (!swiped) cam.meterAt(mouse.x / view.width, mouse.y / view.height, true);
                }
            }
        }

        // Opt-in rule-of-thirds grid (OFF by default)
        Repeater {
            model: cam.ready && cam.showGrid && !cam.moreOpen ? 2 : 0
            delegate: Rectangle { required property int index; x: Math.round(view.width * (index + 1) / 3); width: 1; height: view.height; color: cam.veil }
        }
        Repeater {
            model: cam.ready && cam.showGrid && !cam.moreOpen ? 2 : 0
            delegate: Rectangle { required property int index; y: Math.round(view.height * (index + 1) / 3); width: view.width; height: 1; color: cam.veil }
        }

        // Opt-in Horizon Level indicator (OFF by default)
        Item {
            id: levelHud
            objectName: "cam-level"
            visible: cam.ready && cam.showLevel && !cam.panoActive && !cam.moreOpen
            anchors.centerIn: parent
            width: 140; height: 24
            readonly property bool isLevel: Math.abs(cam.levelAngle) <= 1.5
            Rectangle { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; width: 18; height: 2; radius: 1; color: levelHud.isLevel ? cam.levelOk : cam.dim }
            Rectangle { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; width: 18; height: 2; radius: 1; color: levelHud.isLevel ? cam.levelOk : cam.dim }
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
            visible: cam.ready && cam.scanKind !== "none" && cam.scanBounds.length === 4 && !cam.moreOpen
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

        // Tap-to-focus reticle (appears ONLY when tapping viewfinder)
        Rectangle {
            objectName: "cam-reticle"
            visible: cam.ready && cam.meterShown && !cam.moreOpen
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

        // Pixel-style vertical EV / Shadow / Warmth sliders (appear ONLY on tap-to-focus or Pro Video)
        Rectangle {
            id: pixelSliders
            objectName: "cam-sliders"
            visible: cam.ready && cam.slidersOpen && !cam.recording && !cam.panoActive && !cam.moreOpen && !cam.settingsOpen
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            width: 118; height: 224; radius: 22
            color: cam.frost
            border.width: 1; border.color: cam.rim
            GlassRim { radius: 22 }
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
            visible: cam.ready && cam.mode === "panorama" && !cam.moreOpen
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - 48; height: 64; radius: Theme.radiusLg
            color: cam.frost
            border.width: 1; border.color: cam.panoActive ? cam.chosen : cam.rim
            GlassRim { radius: Theme.radiusLg }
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
            width: 176; height: 42; radius: 21; color: cam.frostDeep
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

    // 2. MINIMAL TOP STATUS OVERLAY (subtle top-left context badge + subtle top-right status glyphs ONLY)
    Item {
        id: topOverlay
        visible: !cam.moreOpen
        anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right
        height: 54
        z: 3

        // Recording elapsed pill (top-left)
        Rectangle {
            visible: cam.recording
            anchors.left: parent.left; anchors.leftMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            width: recRow.implicitWidth + 22; height: 32; radius: 16
            color: cam.paused ? cam.frostDeep : cam.film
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

        // Subtle top-left lens/mode label (e.g. SELFIE, NIGHT, PRO, EXPERT RAW) — zero chunky chrome
        Row {
            visible: !cam.recording && cam.activeBadge !== ""
            anchors.left: parent.left; anchors.leftMargin: 18
            anchors.verticalCenter: parent.verticalCenter
            spacing: 6
            Glyph {
                visible: cam.lens === "front"
                anchors.verticalCenter: parent.verticalCenter
                name: "user"; size: 16; ink: cam.white
            }
            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: cam.activeBadge
                color: cam.white
                font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold
                font.letterSpacing: 0.8
            }
            MouseArea {
                anchors.fill: parent
                enabled: cam.lens !== "front"
                onClicked: cam.setMode("photo")
            }
        }

        // Subtle top-right translucent status glyphs only (Flash, Motion, Filter/HDR/Pro)
        Row {
            visible: !cam.recording
            anchors.right: parent.right; anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            spacing: 14

            // Flash status glyph
            Item {
                objectName: "cam-status-flash"
                width: 28; height: 28
                Shape {
                    anchors.centerIn: parent; width: 20; height: 20
                    preferredRendererType: Shape.CurveRenderer
                    transform: Scale { xScale: 20 / 24; yScale: 20 / 24 }
                    ShapePath {
                        strokeColor: cam.flash !== "off" ? cam.chosen : cam.dim
                        strokeWidth: 1.8; fillColor: "transparent"
                        capStyle: ShapePath.RoundCap; joinStyle: ShapePath.RoundJoin
                        PathSvg { path: cam.flash === "off" ? "M13 3L6 13h5l-1 8 8-11h-5z M4 4l16 16" : "M13 3L6 13h5l-1 8 8-11h-5z" }
                    }
                }
                Text {
                    visible: cam.flash === "auto"
                    anchors.right: parent.right; anchors.bottom: parent.bottom
                    text: "A"; color: cam.chosen; font.family: Theme.font; font.pixelSize: 9; font.weight: Font.Bold
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleFlash() }
            }

            // Motion Photo status glyph
            Item {
                objectName: "cam-status-motion"
                width: 28; height: 28
                Shape {
                    anchors.centerIn: parent; width: 20; height: 20
                    preferredRendererType: Shape.CurveRenderer
                    transform: Scale { xScale: 20 / 24; yScale: 20 / 24 }
                    ShapePath {
                        strokeColor: cam.motionPhoto ? cam.chosen : cam.dim
                        strokeWidth: 1.75; fillColor: "transparent"
                        capStyle: ShapePath.RoundCap; joinStyle: ShapePath.RoundJoin
                        PathSvg { path: cam.motionPhoto ? "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M10 9l5 3-5 3z" : "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M10 9l5 3-5 3z M4 4l16 16" }
                    }
                }
                MouseArea { anchors.fill: parent; onClicked: cam.toggleMotion() }
            }

            // Filter / HDR+ / Pro indicator glyph (three overlapping circles like flagship camera UI)
            Item {
                objectName: "cam-status-filter"
                width: 28; height: 28
                Shape {
                    anchors.centerIn: parent; width: 20; height: 20
                    preferredRendererType: Shape.CurveRenderer
                    transform: Scale { xScale: 20 / 24; yScale: 20 / 24 }
                    ShapePath {
                        strokeColor: (cam.rawDng || cam.slidersOpen || cam.ev !== 0 || cam.warmth !== 0) ? cam.chosen : cam.dim
                        strokeWidth: 1.75; fillColor: "transparent"
                        capStyle: ShapePath.RoundCap; joinStyle: ShapePath.RoundJoin
                        PathSvg { path: "M12 5a4.2 4.2 0 1 0 0 8.4a4.2 4.2 0 1 0 0-8.4z M8.5 11.2a4.2 4.2 0 1 0 0 8.4a4.2 4.2 0 1 0 0-8.4z M15.5 11.2a4.2 4.2 0 1 0 0 8.4a4.2 4.2 0 1 0 0-8.4z" }
                    }
                }
                MouseArea { anchors.fill: parent; onClicked: { cam.slidersOpen = !cam.slidersOpen; if (cam.slidersOpen) meterHide.restart(); } }
            }
        }
    }

    // Status toast / AE lock badge
    Rectangle {
        visible: cam.ready && ((cam.note !== "" && cam.toastShown) || cam.aeLocked) && !cam.moreOpen && !cam.settingsOpen
        anchors.top: topOverlay.bottom; anchors.topMargin: 8
        anchors.horizontalCenter: parent.horizontalCenter
        width: toastText.implicitWidth + 28; height: 30; radius: 15
        color: cam.frost
        border.width: 1; border.color: cam.rim
        z: 4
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

    // 3. FLOATING OVERLAYS DIRECTLY ABOVE THE SHUTTER ROW
    Column {
        id: floatingControls
        visible: !cam.moreOpen && !cam.settingsOpen
        anchors.bottom: shutterRow.top
        anchors.bottomMargin: 18
        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 10
        z: 3

        // Live QR / Document Scan Pill
        Rectangle {
            objectName: "cam-scan-pill"
            visible: cam.ready && cam.scanKind !== "none" && !cam.recording
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(parent.width - 48, scanLbl.implicitWidth + 28)
            height: 36; radius: 18
            color: cam.chosen
            Text {
                id: scanLbl
                anchors.centerIn: parent
                text: cam.scanKind === "qr" ? ("QR · " + cam.scanLabel.slice(0, 28)) : "Scan document"
                color: cam.color
                font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold
            }
            MouseArea { anchors.fill: parent; onClicked: cam.activateScan() }
        }

        // Portrait Aperture Pill (f/1.4 .. f/8.0)
        Rectangle {
            objectName: "cam-aperture"
            visible: cam.ready && cam.mode === "portrait" && !cam.recording && !cam.quickBarOpen
            anchors.horizontalCenter: parent.horizontalCenter
            width: apRow.implicitWidth + 20; height: 36; radius: 18
            color: cam.frost
            border.width: 1; border.color: cam.rim
            GlassRim { radius: 18 }
            Row {
                id: apRow
                anchors.centerIn: parent
                spacing: 4
                Repeater {
                    model: [1.4, 2.0, 2.8, 4.0, 5.6, 8.0]
                    delegate: Rectangle {
                        required property real modelData
                        readonly property bool sel: Math.abs(cam.aperture - modelData) < 0.2
                        width: 40; height: 28; radius: Theme.radiusLg
                        color: sel ? cam.frostDeep : "transparent"
                        Text {
                            anchors.centerIn: parent
                            text: "f/" + modelData.toFixed(1)
                            color: sel ? cam.chosen : cam.white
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
            visible: cam.ready && cam.mode === "pro" && !cam.recording && !cam.quickBarOpen
            anchors.horizontalCenter: parent.horizontalCenter
            width: parent.width - 24
            spacing: 6
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: Math.min(parent.width, proVals.implicitWidth + 16); height: 34; radius: 17
                color: cam.frost
                border.width: 1; border.color: cam.rim
                Row {
                    id: proVals
                    anchors.centerIn: parent
                    spacing: 4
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
                            width: Math.max(42, valLbl.implicitWidth + 12); height: 26; radius: 13
                            color: sel ? cam.frostDeep : "transparent"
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
                        width: 64; height: 32; radius: 16
                        color: cam.activeProDial === modelData.id ? cam.frostDeep : cam.frost
                        border.width: 1
                        border.color: cam.activeProDial === modelData.id ? cam.chosen : cam.rim
                        Text {
                            anchors.centerIn: parent
                            text: modelData.label + " " + (modelData.val === "auto" ? "A" : modelData.val)
                            color: cam.activeProDial === modelData.id || (modelData.val !== "auto" && modelData.val !== "matrix") ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.activeProDial = modelData.id }
                    }
                }
            }
        }

        // Smooth Radial Arc Zoom Dial (appears on horizontal drag of zoom pill or pinch)
        Item {
            id: zoomDial
            objectName: "cam-zoom-dial"
            visible: cam.ready && cam.zoomDialOpen && cam.lens !== "front" && !cam.quickBarOpen
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(parent.width - 32, 320)
            height: 60
            Canvas {
                anchors.fill: parent
                onPaint: {
                    const ctx = getContext("2d");
                    ctx.clearRect(0, 0, width, height);
                    const cx = width / 2, cy = height + 90, r = 132;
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
                onPositionChanged: m => { cam.setZoom(startZ + (startX - m.x) / 90.0); }
                onReleased: dialHide.restart()
            }
        }

        // FLOATING PILL ROW: Default (.5 | 1x | 2 | 4 zoom pill + :: button) OR Expanded Quick-Controls Bar
        Item {
            id: pillSlot
            width: parent.width
            height: 52

            // DEFAULT STATE: Centred frosted-glass zoom pill + circular 4-dot (::) button on the right
            Item {
                visible: !cam.quickBarOpen && !cam.panoActive
                anchors.fill: parent

                // Centred floating frosted-glass zoom pill (.5 | 1× | 2 | 4)
                Rectangle {
                    id: zoomPillBar
                    objectName: "cam-zoom-pills"
                    visible: cam.lens !== "front"
                    anchors.centerIn: parent
                    width: zoomPillsRow.implicitWidth + 12
                    height: 40; radius: 20
                    color: cam.frost
                    border.width: 1; border.color: cam.rim
                    GlassRim { radius: 20 }
                    Row {
                        id: zoomPillsRow
                        anchors.centerIn: parent
                        spacing: 4
                        Repeater {
                            model: [
                                { label: ".5", activeLabel: ".5×", z: 0.7 },
                                { label: "1",  activeLabel: "1×",  z: 1.0 },
                                { label: "2",  activeLabel: "2×",  z: 2.0 },
                                { label: "4",  activeLabel: "4×",  z: 4.0 }
                            ]
                            delegate: Rectangle {
                                required property var modelData
                                readonly property bool active: (modelData.z < 1.0 && cam.zoom < 1.05 && (cam.lens === "0.7x" || cam.lens === "0.5x"))
                                    || (modelData.z >= 1.0 && Math.abs(cam.zoom - modelData.z) < 0.35 && !(modelData.z === 1.0 && cam.zoom < 1.05 && (cam.lens === "0.7x" || cam.lens === "0.5x")))
                                width: active ? 34 : 30
                                height: 32; radius: 16
                                color: active ? cam.frostDeep : "transparent"
                                Text {
                                    anchors.centerIn: parent
                                    text: active ? (cam.zoom >= 1.05 ? cam.zoom.toFixed(1) + "×" : modelData.activeLabel) : modelData.label
                                    color: cam.white
                                    font.family: Theme.font
                                    font.pixelSize: active ? Theme.textSm : Theme.textXs
                                    font.weight: active ? Font.Bold : Font.Medium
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

                // Circular 4-dot (::) quick-controls toggle on the right
                Rectangle {
                    id: quickToggleBtn
                    objectName: "cam-quick-toggle"
                    visible: !cam.recording
                    anchors.right: parent.right; anchors.rightMargin: 24
                    anchors.verticalCenter: parent.verticalCenter
                    width: 40; height: 40; radius: 20
                    color: quickToggleMa.pressed ? cam.frostDeep : cam.frost
                    border.width: 1; border.color: cam.rim
                    GlassRim { radius: 20 }
                    Grid {
                        anchors.centerIn: parent
                        columns: 2; spacing: 5
                        Repeater {
                            model: 4
                            Rectangle { width: 4; height: 4; radius: 2; color: cam.white }
                        }
                    }
                    MouseArea {
                        id: quickToggleMa
                        anchors.fill: parent
                        onClicked: { cam.zoomDialOpen = false; cam.quickBarOpen = true; }
                    }
                }
            }

            // EXPANDED STATE: Sleek full-width floating frosted-glass quick-controls bar right above the shutter
            Rectangle {
                id: quickBar
                objectName: "cam-quick-bar"
                visible: cam.quickBarOpen && !cam.recording
                anchors.left: parent.left; anchors.leftMargin: 14
                anchors.right: parent.right; anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
                height: 52; radius: 26
                color: cam.frost
                border.width: 1; border.color: cam.rim
                GlassRim { radius: 26 }

                Row {
                    anchors.fill: parent
                    anchors.leftMargin: 8; anchors.rightMargin: 8

                    // 1. Settings gear
                    Item {
                        objectName: "cam-qb-settings"
                        width: (parent.width - 38) / 6; height: parent.height
                        Glyph { anchors.centerIn: parent; name: "settings"; size: 22; ink: cam.white }
                        MouseArea { anchors.fill: parent; onClicked: { cam.quickBarOpen = false; cam.settingsOpen = true; } }
                    }

                    // 2. Flash (Off / Auto / On / Torch)
                    Item {
                        objectName: "cam-flash"
                        width: (parent.width - 38) / 6; height: parent.height
                        Shape {
                            anchors.centerIn: parent; width: 22; height: 22
                            preferredRendererType: Shape.CurveRenderer
                            transform: Scale { xScale: 22 / 24; yScale: 22 / 24 }
                            ShapePath {
                                strokeColor: cam.flash !== "off" ? cam.chosen : cam.white
                                strokeWidth: 1.8; fillColor: "transparent"
                                capStyle: ShapePath.RoundCap; joinStyle: ShapePath.RoundJoin
                                PathSvg { path: cam.flash === "off" ? "M13 3L6 13h5l-1 8 8-11h-5z M4 4l16 16" : "M13 3L6 13h5l-1 8 8-11h-5z" }
                            }
                        }
                        Text {
                            visible: cam.flash === "auto" || cam.flash === "torch"
                            anchors.right: parent.right; anchors.rightMargin: 6
                            anchors.bottom: parent.bottom; anchors.bottomMargin: 8
                            text: cam.flash === "auto" ? "A" : "T"
                            color: cam.chosen; font.family: Theme.font; font.pixelSize: 9; font.weight: Font.Bold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.cycleFlash() }
                    }

                    // 3. Timer (Off / 3s / 10s)
                    Item {
                        objectName: "cam-timer"
                        width: (parent.width - 38) / 6; height: parent.height
                        Glyph {
                            visible: cam.timerSeconds === 0
                            anchors.centerIn: parent
                            name: "stopwatch"; size: 22; ink: cam.white
                        }
                        Text {
                            visible: cam.timerSeconds > 0
                            anchors.centerIn: parent
                            text: cam.timerSeconds + "s"
                            color: cam.chosen; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.Bold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.timerSeconds = cam.timerSeconds === 0 ? 3 : cam.timerSeconds === 3 ? 10 : 0 }
                    }

                    // 4. Aspect Ratio (4:3 / Full / 1:1) or Video Quality in Video mode
                    Item {
                        objectName: "cam-ratio"
                        width: (parent.width - 38) / 6; height: parent.height
                        Text {
                            anchors.centerIn: parent
                            text: cam.mode === "video" ? cam.filmQuality.replace("1080p", "FHD ").replace("720p", "HD ")
                                : cam.ratio === "16:9" ? "Full" : cam.ratio
                            color: (cam.mode === "video" ? cam.filmQuality !== "1080p30" : cam.ratio !== "4:3") ? cam.chosen : cam.white
                            font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: { if (cam.mode === "video") cam.cycleFilm(); else cam.cycleRatio(); } }
                    }

                    // 5. Motion Photo
                    Item {
                        objectName: "cam-qb-motion"
                        width: (parent.width - 38) / 6; height: parent.height
                        Shape {
                            anchors.centerIn: parent; width: 22; height: 22
                            preferredRendererType: Shape.CurveRenderer
                            transform: Scale { xScale: 22 / 24; yScale: 22 / 24 }
                            ShapePath {
                                strokeColor: cam.motionPhoto ? cam.chosen : cam.white
                                strokeWidth: 1.75; fillColor: "transparent"
                                capStyle: ShapePath.RoundCap; joinStyle: ShapePath.RoundJoin
                                PathSvg { path: cam.motionPhoto ? "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M10 9l5 3-5 3z" : "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M10 9l5 3-5 3z M4 4l16 16" }
                            }
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.toggleMotion() }
                    }

                    // 6. Night / HDR+ toggle
                    Item {
                        objectName: "cam-qb-night"
                        width: (parent.width - 38) / 6; height: parent.height
                        Glyph {
                            anchors.centerIn: parent
                            name: "dark"; size: 22
                            ink: (cam.mode === "night" || cam.hdrOn) ? cam.chosen : cam.white
                        }
                        MouseArea { anchors.fill: parent; onClicked: { cam.toggleHdr(); cam.showToast(cam.hdrOn ? "HDR+ Night Enhance on" : "HDR+ off"); } }
                    }

                    // 7. Close (×) circular button on the right
                    Item {
                        width: 38; height: parent.height
                        Rectangle {
                            anchors.centerIn: parent
                            width: 34; height: 34; radius: 17
                            color: cam.frostDeep
                            Glyph { anchors.centerIn: parent; name: "close"; size: 16; ink: cam.white }
                            MouseArea { anchors.fill: parent; onClicked: cam.quickBarOpen = false }
                        }
                    }
                }
            }
        }
    }

    // 4. BOTTOM SHUTTER ROW (ALWAYS PRESENT AND CRISP)
    Item {
        id: shutterRow
        visible: !cam.moreOpen && !cam.settingsOpen
        anchors.bottom: modeStrip.top
        anchors.bottomMargin: 12
        anchors.left: parent.left; anchors.right: parent.right
        height: 82
        z: 3

        // Left: 52dp circular live gallery thumbnail (or Pause/Resume while recording)
        Rectangle {
            objectName: "cam-last"
            visible: !cam.recording
            anchors.left: parent.left; anchors.leftMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 52; height: 52; radius: 26
            color: cam.frost
            border.width: 1.5; border.color: cam.rim
            clip: true
            Image {
                visible: cam.lastThumb !== ""
                anchors.fill: parent
                source: cam.lastThumb
                fillMode: Image.PreserveAspectCrop
                cache: false
            }
            Glyph {
                visible: cam.lastThumb === ""
                anchors.centerIn: parent
                name: "photos"; size: 22; ink: cam.dim
            }
            MouseArea {
                anchors.fill: parent
                onClicked: {
                    if (cam.lastThumb !== "") cam.previewOpen = true;
                    else cam.showToast("No photos captured yet");
                }
            }
        }
        Rectangle {
            objectName: "cam-pause"
            visible: cam.recording
            anchors.left: parent.left; anchors.leftMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 52; height: 52; radius: 26
            color: cam.paused ? cam.chosen : cam.frost
            border.width: 1.5; border.color: cam.white
            Glyph {
                anchors.centerIn: parent
                name: cam.paused ? "play" : "pause"
                size: 22; ink: cam.paused ? cam.color : cam.white
            }
            MouseArea { anchors.fill: parent; onClicked: cam.togglePause() }
        }

        // Centre: Crisp solid white 74dp shutter circle (tap = photo, press-and-hold = QuickTake video, morphs to red stop square)
        Item {
            objectName: "cam-shutter"
            Accessible.role: Accessible.Button
            Accessible.name: cam.recording ? "Stop recording" : cam.panoActive ? "Finish panorama" : cam.mode === "video" ? "Record a video" : "Take photo"
            anchors.centerIn: parent
            width: 78; height: 78

            // Outer ring visible during Video / Recording / QuickTake / Panorama
            Rectangle {
                anchors.centerIn: parent
                width: 76; height: 76; radius: 38
                color: "transparent"
                border.width: (cam.recording || cam.panoActive || cam.mode === "video" || cam.quickTake) ? 3 : 0
                border.color: cam.quickTake ? cam.film : cam.white
            }

            // Main solid white 74dp shutter disc (morphs to red stop square when recording)
            Rectangle {
                anchors.centerIn: parent
                width: (cam.recording || cam.panoActive) ? 30
                    : (cam.mode === "video" && !cam.recording) ? (shutterMa.pressed ? 54 : 60)
                    : (shutterMa.pressed || cam.busy) ? 66 : 74
                height: width
                radius: (cam.recording || cam.panoActive) ? Theme.radiusMd : width / 2
                color: (cam.mode === "video" || cam.quickTake || cam.recording) ? cam.film
                    : cam.busy ? cam.dim : cam.white
                Behavior on width { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                Behavior on radius { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
            }

            MouseArea {
                id: shutterMa
                anchors.fill: parent
                pressAndHoldInterval: 350
                onClicked: { if (!cam.quickTake) cam.shoot(); }
                onPressAndHold: { if (cam.mode === "photo" && !cam.recording) cam.startQuickTake(); }
                onReleased: { if (cam.quickTake) cam.stopQuickTake(); }
            }
        }

        // Right: Snap Still during recording, OR 52dp circular frosted front/rear camera flip button
        Rectangle {
            objectName: "cam-snap"
            visible: cam.recording
            anchors.right: parent.right; anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 52; height: 52; radius: 26
            color: snapMa.pressed ? cam.frostDeep : cam.frost
            border.width: 1.5; border.color: cam.white
            Rectangle { anchors.centerIn: parent; width: 28; height: 28; radius: Theme.radiusLg; color: cam.white }
            MouseArea { id: snapMa; anchors.fill: parent; onClicked: cam.snapWhileRecording() }
        }
        Rectangle {
            objectName: "cam-flip"
            visible: !cam.recording
            anchors.right: parent.right; anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 52; height: 52; radius: 26
            color: flipMa.pressed ? cam.frostDeep : cam.frost
            border.width: 1; border.color: cam.rim
            GlassRim { radius: 26 }
            Glyph { anchors.centerIn: parent; name: "flip"; size: 24; ink: cam.white }
            MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.flipCamera() }
        }
    }

    // 5. CLEAN 4-ITEM BOTTOM MODE BAR: PORTRAIT | PHOTO | VIDEO | MORE
    Item {
        id: modeStrip
        objectName: "cam-modes"
        visible: !cam.settingsOpen && !cam.previewOpen
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 18
        anchors.left: parent.left; anchors.right: parent.right
        height: 40
        z: 6

        Row {
            anchors.centerIn: parent
            spacing: 24
            Repeater {
                model: cam.mainModes
                delegate: Item {
                    required property var modelData
                    readonly property bool active: (modelData.id === "more" && (cam.moreOpen || (cam.mode !== "portrait" && cam.mode !== "photo" && cam.mode !== "video")))
                        || (!cam.moreOpen && cam.mode === modelData.id)
                    width: modeLbl.implicitWidth + 8
                    height: 36
                    Text {
                        id: modeLbl
                        anchors.centerIn: parent
                        text: modelData.label
                        color: active ? cam.white : cam.dim
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                        font.weight: active ? Font.Bold : Font.Medium
                        font.letterSpacing: 0.7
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

    // 6. FROSTED-GLASS `MORE` MODE GRID OVERLAY (4x3 over dimmed/blurred viewfinder + Edit button)
    Rectangle {
        id: moreOverlay
        objectName: "cam-more-overlay"
        visible: cam.moreOpen
        anchors.fill: parent
        color: cam.frostVeil
        z: 5

        // Tap outside the card to close MORE
        MouseArea { anchors.fill: parent; onClicked: cam.moreOpen = false }

        // Action row directly above the 4x3 card: Eye/Scan button left + Edit button right
        Item {
            anchors.bottom: moreCard.top
            anchors.bottomMargin: 14
            anchors.left: moreCard.left
            anchors.right: moreCard.right
            height: 40

            Rectangle {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                width: 40; height: 40; radius: 20
                color: cam.frostDeep
                border.width: 1; border.color: cam.scanEnabled ? cam.chosen : cam.rim
                GlassRim { radius: 20 }
                Glyph { anchors.centerIn: parent; name: "eye"; size: 20; ink: cam.scanEnabled ? cam.chosen : cam.white }
                MouseArea { anchors.fill: parent; onClicked: { cam.toggleScan(); cam.showToast(cam.scanEnabled ? "Live QR & Doc scan on" : "Live scan off"); } }
            }

            Rectangle {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                width: 72; height: 36; radius: 18
                color: cam.frostDeep
                border.width: 1; border.color: cam.rim
                GlassRim { radius: 18 }
                Text {
                    anchors.centerIn: parent
                    text: "Edit"
                    color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold
                }
                MouseArea { anchors.fill: parent; onClicked: { cam.moreOpen = false; cam.settingsOpen = true; } }
            }
        }

        // 4x3 Rounded Frosted-Glass Mode Grid Card
        Rectangle {
            id: moreCard
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 74
            anchors.left: parent.left; anchors.leftMargin: 14
            anchors.right: parent.right; anchors.rightMargin: 14
            height: moreGrid.implicitHeight + 36
            radius: 28
            color: cam.frostDeep
            border.width: 1; border.color: cam.rim
            GlassRim { radius: 28; shadow: true }

            // Block taps on card from dismissing overlay
            MouseArea { anchors.fill: parent }

            Grid {
                id: moreGrid
                anchors.centerIn: parent
                width: parent.width - 24
                columns: 4
                rowSpacing: 18
                columnSpacing: 0

                Repeater {
                    model: [
                        { id: "expert_raw",     label: "EXPERT\nRAW",       glyph: "raw",       active: cam.subMode === "expert_raw" || cam.rawDng },
                        { id: "pro",            label: "PRO",               glyph: "settings",  active: cam.mode === "pro" && cam.subMode === "" },
                        { id: "pro_video",      label: "PRO VIDEO",         glyph: "film",      active: cam.subMode === "pro_video" },
                        { id: "night",          label: "NIGHT",             glyph: "dark",      active: cam.mode === "night" },
                        { id: "food",           label: "FOOD",              glyph: "sun",       active: cam.subMode === "food" },
                        { id: "panorama",       label: "PANORAMA",          glyph: "crop",      active: cam.mode === "panorama" },
                        { id: "slow_motion",    label: "SLOW\nMOTION",      glyph: "stopwatch", active: cam.subMode === "slow_motion" },
                        { id: "hyperlapse",     label: "HYPER-\nLAPSE",     glyph: "timer",     active: cam.subMode === "hyperlapse" },
                        { id: "portrait_video", label: "PORTRAIT\nVIDEO",   glyph: "user",      active: cam.subMode === "portrait_video" },
                        { id: "qr_scan",        label: "QR / DOC\nSCAN",    glyph: "search",    active: cam.subMode === "qr_scan" },
                        { id: "grid_level",     label: "GRID &\nLEVEL",     glyph: "apps",      active: cam.showGrid || cam.showLevel },
                        { id: "settings",       label: "SETTINGS",          glyph: "settings",  active: false }
                    ]
                    delegate: Item {
                        required property var modelData
                        width: moreGrid.width / 4
                        height: 88

                        Column {
                            anchors.horizontalCenter: parent.horizontalCenter
                            anchors.top: parent.top
                            spacing: 7

                            Rectangle {
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: 44; height: 44; radius: 22
                                color: modelData.active ? cam.veil : "transparent"
                                border.width: 1.5
                                border.color: modelData.active ? cam.chosen : cam.faint

                                Text {
                                    visible: modelData.glyph === "raw"
                                    anchors.centerIn: parent
                                    text: "RAW"
                                    color: modelData.active ? cam.chosen : cam.white
                                    font.family: Theme.font; font.pixelSize: 10; font.weight: Font.Bold  // lint-ok: inside 44dp circular badge
                                }
                                Glyph {
                                    visible: modelData.glyph !== "raw"
                                    anchors.centerIn: parent
                                    name: modelData.glyph
                                    size: 20
                                    ink: modelData.active ? cam.chosen : cam.white
                                }
                            }

                            Text {
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: moreGrid.width / 4 - 6
                                horizontalAlignment: Text.AlignHCenter
                                text: modelData.label
                                color: modelData.active ? cam.chosen : cam.white
                                font.family: Theme.font
                                font.pixelSize: Theme.textXs
                                font.weight: modelData.active ? Font.Bold : Font.Medium
                                lineHeight: 1.1
                            }
                        }

                        MouseArea {
                            anchors.fill: parent
                            onClicked: cam.pickMoreTile(modelData.id)
                        }
                    }
                }
            }
        }
    }

    // 7. COMPACT FROSTED CAMERA SETTINGS SHEET
    Rectangle {
        id: settingsSheet
        objectName: "cam-settings"
        visible: cam.settingsOpen
        anchors.fill: parent
        color: cam.frostVeil
        z: 7

        MouseArea { anchors.fill: parent; onClicked: cam.settingsOpen = false }

        Rectangle {
            anchors.centerIn: parent
            width: Math.min(parent.width - 28, 420)
            height: settingsCol.implicitHeight + 36
            radius: 24
            color: cam.frostDeep
            border.width: 1; border.color: cam.rim
            GlassRim { radius: 24; shadow: true }
            MouseArea { anchors.fill: parent }

            Column {
                id: settingsCol
                anchors.centerIn: parent
                width: parent.width - 32
                spacing: 12

                Item {
                    width: parent.width; height: 32
                    Text {
                        anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter
                        text: "Camera Settings"
                        color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold
                    }
                    Rectangle {
                        anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                        width: 32; height: 32; radius: 16; color: cam.veil
                        Glyph { anchors.centerIn: parent; name: "close"; size: 16; ink: cam.white }
                        MouseArea { anchors.fill: parent; onClicked: cam.settingsOpen = false }
                    }
                }

                // Toggle grid (2 columns)
                Grid {
                    width: parent.width
                    columns: 2
                    spacing: 8
                    Repeater {
                        model: [
                            { id: "hdr",    label: "HDR+ Enhance",   on: cam.hdrOn },
                            { id: "raw",    label: "RAW + DNG",      on: cam.rawDng },
                            { id: "motion", label: "Motion Photo",   on: cam.motionPhoto },
                            { id: "eis",    label: "Video EIS",      on: cam.eisOn },
                            { id: "grid",   label: "Rule of Thirds", on: cam.showGrid },
                            { id: "level",  label: "Horizon Level",  on: cam.showLevel },
                            { id: "scan",   label: "QR & Doc Scan",  on: cam.scanEnabled },
                            { id: "lock",   label: "AE / AF Lock",   on: cam.aeLocked }
                        ]
                        delegate: Rectangle {
                            required property var modelData
                            width: (settingsCol.width - 8) / 2
                            height: 44; radius: Theme.radiusLg
                            color: modelData.on ? cam.veil : "transparent"
                            border.width: 1; border.color: modelData.on ? cam.chosen : cam.rim
                            Text {
                                anchors.centerIn: parent
                                text: modelData.label
                                color: modelData.on ? cam.chosen : cam.white
                                font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                            }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: {
                                    if (modelData.id === "hdr") cam.toggleHdr();
                                    else if (modelData.id === "raw") cam.toggleRaw();
                                    else if (modelData.id === "motion") cam.toggleMotion();
                                    else if (modelData.id === "eis") cam.toggleEis();
                                    else if (modelData.id === "grid") cam.showGrid = !cam.showGrid;
                                    else if (modelData.id === "level") cam.toggleLevel();
                                    else if (modelData.id === "scan") cam.toggleScan();
                                    else if (modelData.id === "lock") cam.setLock(!cam.aeLocked);
                                }
                            }
                        }
                    }
                }

                // Video quality & Aspect ratio row
                Row {
                    width: parent.width
                    spacing: 8
                    Rectangle {
                        width: (parent.width - 8) / 2; height: 42; radius: Theme.radiusLg
                        color: cam.veil; border.width: 1; border.color: cam.rim
                        Text {
                            anchors.centerIn: parent
                            text: "Video: " + cam.filmQuality
                            color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.cycleFilm() }
                    }
                    Rectangle {
                        width: (parent.width - 8) / 2; height: 42; radius: Theme.radiusLg
                        color: cam.veil; border.width: 1; border.color: cam.rim
                        Text {
                            anchors.centerIn: parent
                            text: "Aspect: " + (cam.ratio === "16:9" ? "Full (16:9)" : cam.ratio)
                            color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.cycleRatio() }
                    }
                }
            }
        }
    }

    // 8. FULL-SCREEN QUICK GALLERY PREVIEW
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
            color: cam.frost
            border.width: 1; border.color: cam.rim
            Text { anchors.centerIn: parent; text: "Close"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: cam.previewOpen = false }
        }
    }
}
