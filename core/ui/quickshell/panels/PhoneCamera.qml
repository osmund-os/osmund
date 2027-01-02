import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Camera: the picture fills the screen, controls sit where a thumb is. osmund-camera owns the sensor while this is
// open (os/mobile/camera/INTERFACE.md). Only what works is shown: no lens without a driver, no night mode, no sound.
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // photo | video
    property string lens: ""                // 0.7x | 1x | 4x | front
    property var lenses: []                 // the ones Linux can use now
    property bool looked: false
    property bool cameraAllowed: true
    property string trouble: ""             // why there is no picture, in plain words
    // One file the live picture is written into, shown with frame://, instead of a new PNG each time: many times
    // faster. A shell that can't show it gets the PNGs with OSMUND_CAMERA_LIVE=png.
    property bool oneFile: Quickshell.env("OSMUND_CAMERA_LIVE") !== "png"
    readonly property string liveFile: Quickshell.env("XDG_RUNTIME_DIR") + "/osmund-camera.frame"
    // The size the picture covers on the screen, asked of osmund-camera so that the shell needn't scale it.
    // 2 asks for exactly half, 1 for all of it
    property int liveShare: 2
    readonly property string liveSize: cam.sizeFor(picture.pixelWidth || 0, picture.pixelHeight || 0)
    property string startSize: ""
    property string askedSize: ""
    onLiveSizeChanged: asking.restart()
    property string live: ""                // the live picture: that file, or the newest PNG
    property bool settling: false           // it has just started or is starting again: a gap is normal
    readonly property bool stopped: cam.oneFile && cam.live !== "" && picture.stale === true && !cam.settling && !cam.busy
    property bool busy: false               // shutter pressed, waiting for the sensor to catch the frame
    property bool shutterFlash: false       // brief visual blink when a frame is caught
    property bool recording: false          // only when osmund-camera says so
    property int seconds: 0
    property int timerSeconds: 0            // 0 | 3 | 10
    property int countdown: 0
    property string note: ""
    readonly property bool ready: cam.live !== "" && !cam.stopped

    // Camera controls backed by osmund-camera
    property real zoom: 1.0                 // 1.0 .. 4.3
    property string ratio: "4:3"            // 4:3 | 16:9 | 1:1
    property string flash: "off"            // off | auto | on
    property bool hasTorch: false           // true when the phone has a torch helper
    property bool torchOn: false            // continuous light in video mode
    property bool isDark: false             // set by osmund-camera "light" event for auto flash
    property string filmQuality: "1080p30"  // 1080p30 | 1080p24 | 720p30 | 720p24
    property real ev: 0.0                   // -3.0 .. 3.0
    property bool aeLocked: false
    property bool showGrid: true
    property bool proOpen: false
    property bool meterShown: false
    property real meterX: 0.5
    property real meterY: 0.5
    property string lastPhoto: ""
    property string lastThumb: ""
    property bool previewOpen: false

    onVisibleChanged: { if (cam.visible) cam.look(); else cam.leave(); }
    Component.onCompleted: if (cam.visible) cam.look()

    function look() { cam.note = ""; cam.trouble = ""; cam.looked = false; cam.previewOpen = false; listProc.running = true; }
    function leave() {
        cam.countdown = 0;
        cam.live = "";
        cam.previewOpen = false;
        cam.proOpen = false;
        // It saves a running video, then ends by itself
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
            zoom: cam.zoom,
            lock: cam.aeLocked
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
        else if (e.event === "shutter") { cam.busy = false; cam.shutterFlash = true; flashBlink.restart(); }
        else if (e.event === "caught") { if (e.small) cam.lastThumb = "file://" + e.small; }
        else if (e.event === "photo") {
            cam.settle();
            cam.busy = false;
            if (e.path) cam.lastPhoto = e.path;
            if (e.small) cam.lastThumb = "file://" + e.small;
            cam.note = "Photo saved";
        }
        else if (e.event === "recording") { cam.seconds = 0; cam.recording = true; cam.note = ""; }
        else if (e.event === "video") { cam.recording = false; cam.note = "Video saved"; }
        else if (e.event === "light") { cam.isDark = e.dark === true; }
        else if (e.event === "error") {
            cam.busy = false;
            if (e.stopped) cam.trouble = e.message; else cam.note = e.message;
        }
    }
    function sizeFor(w, h) {
        w = Math.round(w / cam.liveShare);
        h = Math.round(h / cam.liveShare);
        // What osmund-camera can make; anything else comes as it is and the shell scales it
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
        if (!cam.ready || cam.busy) return;
        if (cam.countdown > 0) { cam.countdown = 0; return; }
        if (cam.timerSeconds > 0) { cam.countdown = cam.timerSeconds; return; }
        cam.take();
    }
    function take() {
        cam.note = "";
        if (cam.mode === "video") { cam.tell(["record"]); return; }
        cam.busy = true;
        cam.tell(["photo"]);
    }
    function snapWhileRecording() {
        if (cam.recording) cam.tell(["photo"]);
    }
    function choose(name) { if (cam.ready && !cam.recording && !cam.busy && name !== cam.lens) cam.tell(["lens", name]); }
    function setMode(m) {
        if (cam.recording || cam.countdown > 0 || m === cam.mode) return;
        cam.mode = m;
        if (cam.ready) cam.tell(["mode", m]);
    }
    function setZoom(z) {
        const clamped = Math.max(1.0, Math.min(4.3, Math.round(z * 100) / 100));
        if (Math.abs(clamped - cam.zoom) < 0.01) return;
        cam.zoom = clamped;
        if (cam.ready) cam.tell(["zoom", clamped.toFixed(2)]);
    }
    function cycleRatio() {
        const next = cam.ratio === "4:3" ? "16:9" : cam.ratio === "16:9" ? "1:1" : "4:3";
        cam.ratio = next;
        if (cam.ready) cam.tell(["ratio", next]);
    }
    function cycleFilm() {
        const order = ["1080p30", "1080p24", "720p30", "720p24"];
        const next = order[(order.indexOf(cam.filmQuality) + 1) % order.length];
        cam.filmQuality = next;
        if (cam.ready) cam.tell(["film", next]);
    }
    function cycleFlash() {
        const next = cam.flash === "off" ? "auto" : cam.flash === "auto" ? "on" : "off";
        cam.flash = next;
        if (cam.ready) cam.tell(["flash", next]);
    }
    function toggleTorch() {
        cam.torchOn = !cam.torchOn;
        if (cam.ready) cam.tell(["torch", cam.torchOn ? "on" : "off"]);
    }
    function setEv(v) {
        const clamped = Math.max(-3.0, Math.min(3.0, Math.round(v * 2) / 2));
        cam.ev = clamped;
        if (cam.ready) cam.tell(["ev", clamped.toFixed(1)]);
    }
    function setLock(on) {
        cam.aeLocked = on;
        if (cam.ready) cam.tell(["lock", on ? "on" : "off"]);
        if (!on) meterHide.restart();
    }
    function meterAt(nx, ny, lockNow) {
        cam.meterX = Math.max(0.05, Math.min(0.95, nx));
        cam.meterY = Math.max(0.05, Math.min(0.95, ny));
        cam.meterShown = true;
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
        if (cam.ready) cam.tell(["meter", "auto"]);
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
            cam.countdown = 0;
            if (cam.visible && cam.trouble === "") cam.trouble = "The camera stopped. Close this and open it again.";
        }
    }
    Timer {
        interval: 1000
        repeat: true
        running: cam.countdown > 0 || cam.recording
        onTriggered: {
            if (cam.recording) cam.seconds += 1;
            if (cam.countdown > 0) { cam.countdown -= 1; if (cam.countdown === 0) cam.take(); }
        }
    }

    // Not for every step of a movement
    Timer { id: asking; interval: 150; onTriggered: cam.askSize() }
    Timer { id: settled; interval: 2500; onTriggered: cam.settling = false }
    Timer { id: flashBlink; interval: 90; onTriggered: cam.shutterFlash = false }
    Timer { id: meterHide; interval: 3000; onTriggered: if (!cam.aeLocked) cam.meterShown = false }

    // The camera is black in every theme, like the ones people know
    readonly property color white: "#ffffff"     // lint-ok: over a photo, in every theme
    readonly property color dim: "#99ffffff"     // lint-ok: over a photo
    readonly property color veil: "#26ffffff"    // lint-ok: over a photo
    readonly property color shade: "#8c000000"   // lint-ok: over a photo
    readonly property color chosen: "#ffd60a"    // lint-ok: the yellow cameras mark a choice with
    readonly property color film: "#ff3b30"      // lint-ok: the red of recording
    readonly property color empty: "#0d0d0f"     // lint-ok: where the picture goes
    color: "#000000"                             // lint-ok: a camera is black in every theme

    // Top: recording time, flash/torch, ratio/film, timer and Pro controls
    Item {
        id: top
        width: parent.width
        height: 56
        Text {
            visible: cam.recording
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            text: Math.floor(cam.seconds / 60) + ":" + (cam.seconds % 60 < 10 ? "0" : "") + (cam.seconds % 60)
            color: cam.film
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: Font.DemiBold
        }
        Row {
            visible: cam.ready && !cam.recording
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8
            Rectangle {
                objectName: "cam-flash"
                visible: cam.hasTorch && cam.mode === "photo"
                width: 72; height: 40; radius: 20
                color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.flash === "off" ? "Flash" : cam.flash === "auto" ? "Auto" : "On"
                    color: cam.flash === "on" || (cam.flash === "auto" && cam.isDark) ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleFlash() }
            }
            Rectangle {
                objectName: "cam-torch"
                visible: cam.hasTorch && cam.mode === "video"
                width: 72; height: 40; radius: 20
                color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.torchOn ? "Light" : "Dark"
                    color: cam.torchOn ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.toggleTorch() }
            }
            Rectangle {
                objectName: "cam-ratio"
                visible: cam.mode === "photo"
                width: 58; height: 40; radius: 20
                color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.ratio
                    color: cam.ratio !== "4:3" ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleRatio() }
            }
            Rectangle {
                objectName: "cam-film"
                visible: cam.mode === "video"
                width: 82; height: 40; radius: 20
                color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.filmQuality
                    color: cam.filmQuality !== "1080p30" ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.cycleFilm() }
            }
            Rectangle {
                objectName: "cam-timer"
                width: 64; height: 40; radius: 20
                color: cam.veil
                Text {
                    anchors.centerIn: parent
                    text: cam.timerSeconds === 0 ? "0s" : cam.timerSeconds + "s"
                    color: cam.timerSeconds > 0 ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.timerSeconds = cam.timerSeconds === 0 ? 3 : cam.timerSeconds === 3 ? 10 : 0 }
            }
            Rectangle {
                objectName: "cam-pro"
                width: 56; height: 40; radius: 20
                color: cam.proOpen || cam.ev !== 0 || cam.aeLocked ? cam.shade : cam.veil
                border.width: cam.proOpen ? 1 : 0
                border.color: cam.chosen
                Text {
                    anchors.centerIn: parent
                    text: "Pro"
                    color: cam.proOpen || cam.ev !== 0 || cam.aeLocked ? cam.chosen : cam.white
                    font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                }
                MouseArea { anchors.fill: parent; onClicked: cam.proOpen = !cam.proOpen }
            }
        }
    }

    // The picture, 3:4
    Rectangle {
        id: view
        anchors.top: top.bottom
        width: parent.width
        // Lower in the good part of a broken screen: the shutter is always in reach
        height: Math.min(Math.round(width * 4 / 3), cam.height - top.height - 168)
        color: cam.empty
        clip: true
        Image {
            id: picture
            objectName: "cam-live"
            // Not hidden when it stops: it has to notice when it goes on
            visible: cam.live !== ""
            anchors.fill: parent
            source: cam.live
            fillMode: DisplaySafeArea.low ? Image.PreserveAspectFit : Image.PreserveAspectCrop
            cache: false
        }
        // Pinch to zoom and tap to meter (press and hold locks light and colour)
        PinchArea {
            anchors.fill: parent
            enabled: cam.ready
            property real startZoom: 1.0
            onPinchStarted: startZoom = cam.zoom
            onPinchUpdated: pinch => cam.setZoom(startZoom * pinch.scale)
            MouseArea {
                anchors.fill: parent
                enabled: cam.ready
                onClicked: mouse => cam.meterAt(mouse.x / view.width, mouse.y / view.height, false)
                onPressAndHold: mouse => cam.meterAt(mouse.x / view.width, mouse.y / view.height, true)
            }
        }
        Repeater {
            model: cam.ready && cam.showGrid ? 2 : 0
            delegate: Rectangle { required property int index; x: Math.round(view.width * (index + 1) / 3); width: 1; height: view.height; color: cam.veil }
        }
        Repeater {
            model: cam.ready && cam.showGrid ? 2 : 0
            delegate: Rectangle { required property int index; y: Math.round(view.height * (index + 1) / 3); width: view.width; height: 1; color: cam.veil }
        }
        // Shutter blink
        Rectangle { visible: cam.shutterFlash; anchors.fill: parent; color: cam.veil }
        // Tap-to-meter reticle
        Rectangle {
            visible: cam.ready && cam.meterShown
            x: Math.round(cam.meterX * view.width - width / 2)
            y: Math.round(cam.meterY * view.height - height / 2)
            width: 64; height: 64; radius: Theme.radiusMd
            color: "transparent"
            border.width: 2
            border.color: cam.chosen
        }
        // AE/AWB lock badge (tap to return to auto)
        Rectangle {
            visible: cam.ready && (cam.aeLocked || cam.meterShown)
            anchors.horizontalCenter: parent.horizontalCenter
            y: 44
            width: lockText.implicitWidth + 24; height: 30; radius: 15
            color: cam.shade
            Text {
                id: lockText
                anchors.centerIn: parent
                text: cam.aeLocked ? "AE/AWB locked · tap to reset" : "Spot metering · tap to reset"
                color: cam.chosen
                font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.Medium
            }
            MouseArea { anchors.fill: parent; onClicked: cam.clearMeter() }
        }
        // A picture that stands still is not passed off as live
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
                color: cam.white
                font.family: Theme.font
                font.pixelSize: 22
                font.weight: Font.DemiBold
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
                color: cam.dim
                font.family: Theme.font
                font.pixelSize: 16
            }
        }
        Text {
            visible: cam.countdown > 0
            anchors.centerIn: parent
            text: cam.countdown
            color: cam.white
            font.family: Theme.font
            font.pixelSize: 96
            font.weight: Font.Light
        }
        // Pro strip: EV compensation, AE/AWB lock, and grid toggle
        Rectangle {
            objectName: "cam-pro-strip"
            visible: cam.ready && cam.proOpen
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: zoomRow.top
            anchors.bottomMargin: 10
            width: proRow.implicitWidth + 24; height: 48; radius: 24
            color: cam.shade
            Row {
                id: proRow
                anchors.centerIn: parent
                spacing: 10
                Rectangle {
                    width: 36; height: 36; radius: 18; color: cam.veil
                    Text { anchors.centerIn: parent; text: "-"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.setEv(cam.ev - 0.5) }
                }
                Rectangle {
                    width: 72; height: 36; radius: 18; color: "transparent"
                    Text {
                        anchors.centerIn: parent
                        text: "EV " + (cam.ev > 0 ? "+" : "") + cam.ev.toFixed(1)
                        color: cam.ev !== 0 ? cam.chosen : cam.white
                        font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold
                    }
                    MouseArea { anchors.fill: parent; onClicked: cam.setEv(0.0) }
                }
                Rectangle {
                    width: 36; height: 36; radius: 18; color: cam.veil
                    Text { anchors.centerIn: parent; text: "+"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.setEv(cam.ev + 0.5) }
                }
                Rectangle {
                    width: 64; height: 36; radius: 18; color: cam.veil
                    Text {
                        anchors.centerIn: parent
                        text: cam.aeLocked ? "Locked" : "Lock"
                        color: cam.aeLocked ? cam.chosen : cam.white
                        font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                    }
                    MouseArea { anchors.fill: parent; onClicked: cam.setLock(!cam.aeLocked) }
                }
                Rectangle {
                    width: 56; height: 36; radius: 18; color: cam.veil
                    Text {
                        anchors.centerIn: parent
                        text: "Grid"
                        color: cam.showGrid ? cam.chosen : cam.dim
                        font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium
                    }
                    MouseArea { anchors.fill: parent; onClicked: cam.showGrid = !cam.showGrid }
                }
            }
        }
        // Lenses and digital zoom presets
        Row {
            id: zoomRow
            visible: cam.ready && cam.lens !== "front"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 16
            spacing: 8
            Repeater {
                model: cam.lenses.filter(l => l !== "front").length > 1 ? cam.lenses.filter(l => l !== "front") : []
                delegate: Rectangle {
                    required property string modelData
                    width: 44; height: 44; radius: 22
                    color: cam.shade
                    Text { anchors.centerIn: parent; text: modelData; color: cam.lens === modelData && cam.zoom < 1.05 ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: 14; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: { cam.setZoom(1.0); cam.choose(modelData); } }
                }
            }
            Repeater {
                model: [1.0, 2.0, 4.0]
                delegate: Rectangle {
                    required property real modelData
                    width: 44; height: 44; radius: 22
                    color: cam.shade
                    readonly property bool active: Math.abs(cam.zoom - modelData) < 0.25
                    Text {
                        anchors.centerIn: parent
                        text: active && Math.abs(cam.zoom - modelData) >= 0.05 ? cam.zoom.toFixed(1) + "x" : modelData + "x"
                        color: active ? cam.chosen : cam.white
                        font.family: Theme.font; font.pixelSize: 14; font.weight: Font.DemiBold
                    }
                    MouseArea { anchors.fill: parent; onClicked: cam.setZoom(modelData) }
                }
            }
        }
        Text {
            objectName: "cam-note"
            visible: cam.note !== "" && cam.ready
            anchors.horizontalCenter: parent.horizontalCenter
            y: 14
            text: cam.note
            color: cam.white
            font.family: Theme.font
            font.pixelSize: Theme.textLg
        }
    }

    // Modes: swipe-free, one tap each
    Row {
        id: modes
        anchors.top: view.bottom
        anchors.topMargin: 14
        anchors.horizontalCenter: parent.horizontalCenter
        opacity: cam.ready ? 1 : 0.45
        Repeater {
            model: [ { id: "photo", label: "Photo" }, { id: "video", label: "Video" } ]
            delegate: Item {
                required property var modelData
                width: 96
                height: 44
                Text { anchors.centerIn: parent; text: modelData.label; color: cam.mode === modelData.id ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: 16; font.weight: cam.mode === modelData.id ? Font.DemiBold : Font.Normal }
                MouseArea { anchors.fill: parent; enabled: !cam.recording && cam.countdown === 0; onClicked: cam.setMode(modelData.id) }
            }
        }
    }

    // Shutter, with the last photo on the left and front camera / photo-in-video on the right
    Item {
        anchors.top: modes.bottom
        anchors.topMargin: 6
        width: parent.width
        height: 96
        opacity: cam.ready ? 1 : 0.45
        Rectangle {
            objectName: "cam-last"
            visible: cam.lastThumb !== "" && !cam.recording
            anchors.left: parent.left
            anchors.leftMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 12
            color: cam.empty
            border.width: 2
            border.color: cam.veil
            clip: true
            Image {
                anchors.fill: parent
                source: cam.lastThumb
                fillMode: Image.PreserveAspectCrop
                cache: false
            }
            MouseArea { anchors.fill: parent; onClicked: cam.previewOpen = true }
        }
        Rectangle {
            objectName: "cam-shutter"
            Accessible.role: Accessible.Button
            Accessible.name: cam.recording ? "Stop recording" : cam.mode === "video" ? "Record a video" : "Take photo"
            anchors.centerIn: parent
            width: 84; height: 84; radius: 42
            color: "transparent"
            border.width: 4
            border.color: cam.busy ? cam.dim : cam.white
            Rectangle {
                anchors.centerIn: parent
                width: cam.recording ? 34 : shutterMa.pressed || cam.busy ? 60 : 68
                height: width
                radius: cam.recording ? 8 : width / 2
                color: cam.mode === "video" ? cam.film : cam.busy ? cam.dim : cam.white
            }
            MouseArea { id: shutterMa; anchors.fill: parent; onClicked: cam.shoot() }
        }
        Rectangle {
            objectName: "cam-snap"
            visible: cam.recording
            anchors.right: parent.right
            anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 28
            color: snapMa.pressed ? cam.dim : cam.veil
            border.width: 2
            border.color: cam.white
            Rectangle { anchors.centerIn: parent; width: 36; height: 36; radius: 18; color: cam.white }
            MouseArea { id: snapMa; anchors.fill: parent; onClicked: cam.snapWhileRecording() }
        }
        Rectangle {
            visible: !cam.recording && cam.lenses.indexOf("front") >= 0
            anchors.right: parent.right
            anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 28
            color: flipMa.pressed ? cam.dim : cam.veil
            Glyph { anchors.centerIn: parent; name: "flip"; size: 28; ink: cam.white }
            MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.choose(cam.lens === "front" ? cam.lenses.filter(l => l !== "front")[0] : "front") }
        }
    }

    // Quick preview of the last photo
    Rectangle {
        visible: cam.previewOpen && cam.lastThumb !== ""
        anchors.fill: parent
        color: cam.color
        z: 10
        Image {
            anchors.fill: parent
            anchors.topMargin: 64
            anchors.bottomMargin: 32
            source: cam.lastPhoto !== "" ? "file://" + cam.lastPhoto : cam.lastThumb
            fillMode: Image.PreserveAspectFit
            cache: false
        }
        Rectangle {
            anchors.right: parent.right
            anchors.rightMargin: 16
            y: 12
            width: 76; height: 40; radius: 20
            color: cam.veil
            Text { anchors.centerIn: parent; text: "Close"; color: cam.white; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: cam.previewOpen = false }
        }
    }
}
