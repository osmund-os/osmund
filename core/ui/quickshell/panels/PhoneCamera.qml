import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Camera: the picture fills the screen, controls sit where a thumb is. When the phone has no camera
// Linux can use, it says so plainly instead of pretending.
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // night | portrait | photo | video
    property string lens: "1x"              // 0.7x | 1x | 4x | front
    property string flash: "auto"           // auto | on | off
    property int timerSeconds: 0            // 0 | 3 | 10
    property bool found: false              // a camera is there
    property bool looked: false
    property bool cameraAllowed: true
    property bool recording: false
    property string note: ""
    readonly property bool ready: cam.found && cam.cameraAllowed

    onVisibleChanged: if (visible) { cam.note = ""; findProc.running = true; statusProc.running = true; }
    function shoot() {
        if (!cam.ready) return;
        if (cam.mode === "video") { if (cam.recording) stopProc.running = true; else startProc.running = true; }
        else shotProc.running = true;
    }
    function answer(text, good) {
        try { const j = JSON.parse(text); cam.note = j && j.ok ? good(j) : (j && j.error) || "That didn't work"; return !!(j && j.ok); }
        catch (e) { cam.note = "That didn't work"; return false; }
    }

    Process { id: findProc; command: ["test", "-e", "/dev/video0"]; onExited: (code, status) => { cam.found = code === 0; cam.looked = true; } }
    Process {
        id: statusProc
        command: [cam.helper, "status"]
        stdout: StdioCollector { id: stOut }
        onExited: (code, status) => { try { cam.cameraAllowed = JSON.parse(stOut.text).camera_allowed !== false; } catch (e) {} }
    }
    Process {
        id: shotProc
        command: [cam.helper, "capture", "--mode", cam.mode, "--lens", cam.lens, "--flash", cam.flash, "--aspect", "4:3", "--timer", String(cam.timerSeconds), "--iso", "auto", "--ev", "0.0", "--hdr", "on"]
        stdout: StdioCollector { id: shotOut }
        onExited: (code, status) => cam.answer(shotOut.text, j => "Saved " + j.path.split("/").pop())
    }
    Process {
        id: startProc
        command: [cam.helper, "record-start", "--lens", cam.lens, "--res", "4k60"]
        stdout: StdioCollector { id: startOut }
        onExited: (code, status) => cam.recording = cam.answer(startOut.text, j => "")
    }
    Process { id: stopProc; command: [cam.helper, "record-stop"]; onExited: (code, status) => { cam.recording = false; cam.note = "Video saved"; } }

    // The camera is black in every theme, like the ones people know
    readonly property color white: "#ffffff"     // lint-ok: over a photo, in every theme
    readonly property color dim: "#99ffffff"     // lint-ok: over a photo
    readonly property color veil: "#26ffffff"    // lint-ok: over a photo
    readonly property color shade: "#8c000000"   // lint-ok: over a photo
    readonly property color chosen: "#ffd60a"    // lint-ok: the yellow cameras mark a choice with
    readonly property color film: "#ff3b30"      // lint-ok: the red of recording
    readonly property color empty: "#0d0d0f"     // lint-ok: where the picture goes
    color: "#000000"                             // lint-ok: a camera is black in every theme

    // Top: flash and timer
    Item {
        id: top
        width: parent.width
        height: 56
        Rectangle {
            x: 16
            anchors.verticalCenter: parent.verticalCenter
            width: 84; height: 36; radius: 18
            color: cam.veil
            Text { anchors.centerIn: parent; text: "Flash " + cam.flash; color: cam.flash === "on" ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: cam.flash = cam.flash === "auto" ? "on" : cam.flash === "on" ? "off" : "auto" }
        }
        Rectangle {
            anchors.right: parent.right
            anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            width: 84; height: 36; radius: 18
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
        height: Math.round(width * 4 / 3)
        color: cam.empty
        clip: true
        Repeater {
            model: cam.ready ? 2 : 0
            delegate: Rectangle { required property int index; x: Math.round(view.width * (index + 1) / 3); width: 1; height: view.height; color: cam.veil }
        }
        Repeater {
            model: cam.ready ? 2 : 0
            delegate: Rectangle { required property int index; y: Math.round(view.height * (index + 1) / 3); width: view.width; height: 1; color: cam.veil }
        }
        Column {
            visible: cam.looked && !cam.ready
            anchors.centerIn: parent
            width: parent.width - 72
            spacing: 14
            Glyph { anchors.horizontalCenter: parent.horizontalCenter; name: "camera"; size: 56; ink: cam.dim }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: cam.cameraAllowed ? "No camera yet" : "Camera is switched off"
                color: cam.white
                font.family: Theme.font
                font.pixelSize: 22
                font.weight: Font.DemiBold
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                text: cam.cameraAllowed ? "Linux has no driver for this phone's cameras. Photos will work here once it does." : "Turn it on in quick settings to take photos."
                color: cam.dim
                font.family: Theme.font
                font.pixelSize: 16
            }
        }
        // Lenses
        Row {
            visible: cam.ready && cam.lens !== "front"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 16
            spacing: 8
            Repeater {
                model: ["0.7x", "1x", "4x"]
                delegate: Rectangle {
                    required property string modelData
                    width: 44; height: 44; radius: 22
                    color: cam.shade
                    Text { anchors.centerIn: parent; text: modelData; color: cam.lens === modelData ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: 14; font.weight: Font.DemiBold }
                    MouseArea { anchors.fill: parent; onClicked: cam.lens = modelData }
                }
            }
        }
        Text {
            visible: cam.note !== ""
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
        Repeater {
            model: [ { id: "night", label: "Night" }, { id: "portrait", label: "Portrait" }, { id: "photo", label: "Photo" }, { id: "video", label: "Video" } ]
            delegate: Item {
                required property var modelData
                width: 96
                height: 44
                Text { anchors.centerIn: parent; text: modelData.label; color: cam.mode === modelData.id ? cam.chosen : cam.white; font.family: Theme.font; font.pixelSize: 16; font.weight: cam.mode === modelData.id ? Font.DemiBold : Font.Normal }
                MouseArea { anchors.fill: parent; enabled: !cam.recording; onClicked: cam.mode = modelData.id }
            }
        }
    }

    // Shutter, with the last photos on the left and the front camera on the right
    Item {
        anchors.top: modes.bottom
        anchors.topMargin: 6
        width: parent.width
        height: 96
        opacity: cam.ready ? 1 : 0.45
        Rectangle {
            x: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 12
            color: cam.veil
            Glyph { anchors.centerIn: parent; name: "image"; size: 26; ink: cam.white }
        }
        Rectangle {
            objectName: "cam-shutter"
            Accessible.role: Accessible.Button
            Accessible.name: cam.recording ? "Stop recording" : "Take photo"
            anchors.centerIn: parent
            width: 84; height: 84; radius: 42
            color: "transparent"
            border.width: 4
            border.color: cam.white
            Rectangle {
                anchors.centerIn: parent
                width: cam.recording ? 34 : shutterMa.pressed ? 60 : 68
                height: width
                radius: cam.recording ? 8 : width / 2
                color: cam.mode === "video" ? cam.film : cam.white
            }
            MouseArea { id: shutterMa; anchors.fill: parent; onClicked: cam.shoot() }
        }
        Rectangle {
            anchors.right: parent.right
            anchors.rightMargin: 36
            anchors.verticalCenter: parent.verticalCenter
            width: 56; height: 56; radius: 28
            color: flipMa.pressed ? cam.dim : cam.veil
            Glyph { anchors.centerIn: parent; name: "flip"; size: 28; ink: cam.white }
            MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.lens = cam.lens === "front" ? "1x" : "front" }
        }
    }
}
