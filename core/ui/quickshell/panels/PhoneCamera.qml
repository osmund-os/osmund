import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Camera: the picture fills the screen, controls sit where a thumb is. osmund-camera owns the sensor while this is
// open (os/mobile/camera/INTERFACE.md). Only what works is shown: no lens without a driver, no flash, no night mode.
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
    // One file the live picture is written into, shown with frame://, instead of a new PNG each time. Off until the
    // phone's osmund-shell can show it; then this becomes true and the PNG way goes.
    property bool oneFile: Quickshell.env("OSMUND_CAMERA_LIVE") === "frame"
    readonly property string liveFile: Quickshell.env("XDG_RUNTIME_DIR") + "/osmund-camera.frame"
    // The size the picture covers on the screen, asked of osmund-camera so that the shell needn't scale it.
    // 2 asks for exactly half, 1 for all of it
    property int liveShare: 1
    readonly property string liveSize: cam.sizeFor(picture.pixelWidth || 0, picture.pixelHeight || 0)
    property string startSize: ""
    property string askedSize: ""
    onLiveSizeChanged: asking.restart()
    property string live: ""                // the live picture: that file, or the newest PNG
    property bool settling: false           // it has just started or is starting again: a gap is normal
    readonly property bool stopped: cam.oneFile && cam.live !== "" && picture.stale === true && !cam.settling && !cam.busy
    property bool busy: false               // a photo is on its way
    property bool recording: false          // only when osmund-camera says so
    property int seconds: 0
    property int timerSeconds: 0            // 0 | 3 | 10
    property int countdown: 0
    property string note: ""
    readonly property bool ready: cam.live !== "" && !cam.stopped

    onVisibleChanged: { if (cam.visible) cam.look(); else cam.leave(); }
    Component.onCompleted: if (cam.visible) cam.look()

    function look() { cam.note = ""; cam.trouble = ""; cam.looked = false; listProc.running = true; }
    function leave() {
        cam.countdown = 0;
        cam.live = "";
        // It saves a running video, then ends by itself
        if (engine.running) cam.tell(["quit"]);
    }
    function tell(words) { Quickshell.execDetached([cam.helper, "tell"].concat(words)); }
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
        if (e.event === "frame") { if (cam.visible) cam.live = "file://" + e.path; }
        else if (e.event === "live") { if (cam.visible) { cam.settle(); cam.live = "frame://" + e.path; asking.restart(); } }
        else if (e.event === "ready") { cam.settle(); cam.lens = e.lens; }
        else if (e.event === "photo") { cam.settle(); cam.busy = false; cam.note = "Photo saved"; }
        else if (e.event === "recording") { cam.seconds = 0; cam.recording = true; cam.note = ""; }
        else if (e.event === "video") { cam.recording = false; cam.note = "Video saved"; }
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
    function choose(name) { if (cam.ready && !cam.recording && !cam.busy && name !== cam.lens) cam.tell(["lens", name]); }

    Process {
        id: listProc
        command: [cam.helper, "list"]
        stdout: StdioCollector { id: listOut }
        onExited: (code, status) => cam.found(listOut.text)
    }
    Process {
        id: engine
        command: [cam.helper, "serve", "--control", "--lens", cam.lens].concat(cam.oneFile ? ["--live-file", cam.liveFile] : [])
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

    // The camera is black in every theme, like the ones people know
    readonly property color white: "#ffffff"     // lint-ok: over a photo, in every theme
    readonly property color dim: "#99ffffff"     // lint-ok: over a photo
    readonly property color veil: "#26ffffff"    // lint-ok: over a photo
    readonly property color shade: "#8c000000"   // lint-ok: over a photo
    readonly property color chosen: "#ffd60a"    // lint-ok: the yellow cameras mark a choice with
    readonly property color film: "#ff3b30"      // lint-ok: the red of recording
    readonly property color empty: "#0d0d0f"     // lint-ok: where the picture goes
    color: "#000000"                             // lint-ok: a camera is black in every theme

    // Top: recording time and timer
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
        Rectangle {
            visible: cam.ready && !cam.recording
            anchors.right: parent.right
            anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            width: 96; height: 44; radius: 22
            color: cam.veil
            Text { anchors.centerIn: parent; text: cam.timerSeconds === 0 ? "Timer off" : "Timer " + cam.timerSeconds + "s"; color: cam.timerSeconds > 0 ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: cam.timerSeconds = cam.timerSeconds === 0 ? 3 : cam.timerSeconds === 3 ? 10 : 0 }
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
        Repeater {
            model: cam.ready ? 2 : 0
            delegate: Rectangle { required property int index; x: Math.round(view.width * (index + 1) / 3); width: 1; height: view.height; color: cam.veil }
        }
        Repeater {
            model: cam.ready ? 2 : 0
            delegate: Rectangle { required property int index; y: Math.round(view.height * (index + 1) / 3); width: view.width; height: 1; color: cam.veil }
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
        // Lenses: only those that work
        Row {
            visible: cam.ready && cam.lenses.length > 1 && cam.lens !== "front"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 16
            spacing: 8
            Repeater {
                model: cam.lenses.filter(l => l !== "front")
                delegate: Rectangle {
                    required property string modelData
                    width: 44; height: 44; radius: 22
                    color: cam.shade
                    Text { anchors.centerIn: parent; text: modelData; color: cam.lens === modelData ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: 14; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.choose(modelData) }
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
                MouseArea { anchors.fill: parent; enabled: !cam.recording && cam.countdown === 0; onClicked: cam.mode = modelData.id }
            }
        }
    }

    // Shutter, with the front camera on the right
    Item {
        anchors.top: modes.bottom
        anchors.topMargin: 6
        width: parent.width
        height: 96
        opacity: cam.ready ? 1 : 0.45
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
            visible: cam.lenses.indexOf("front") >= 0
            anchors.right: parent.right
            anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 28
            color: flipMa.pressed ? cam.dim : cam.veil
            Glyph { anchors.centerIn: parent; name: "flip"; size: 28; ink: cam.white }
            MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.choose(cam.lens === "front" ? cam.lenses.filter(l => l !== "front")[0] : "front") }
        }
    }
}
