import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Native OSmund Mobile Camera & Video App (libcamera + PipeWire/GStreamer).
// Combines Pixel Night/HDR, iPhone clean shutter & lens pills, and Samsung Pro RAW controls
// while strictly enforcing OSmund's Camera/Mic/Location hardware kill-switches and EXIF GPS stripping.
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // photo | video | portrait | night | pro_raw | slowmo
    property string lens: "1x"              // 0.7x | 1x | 4x | front
    property string flash: "auto"           // auto | on | off
    property bool showGrid: true
    property bool stripGps: true
    property bool cameraAllowed: true
    property bool micAllowed: true
    property bool recording: false
    property string statusLine: "libcamera · 50MP GN1 · EXIF GPS Stripped"

    Component.onCompleted: statusProc.running = true

    function triggerShutter() {
        if (!cam.cameraAllowed) {
            cam.statusLine = "Camera kill-switch is OFF — enable in Quick Settings";
            return;
        }
        if (cam.mode === "video" || cam.mode === "slowmo") {
            if (cam.recording) { stopRecProc.running = true; }
            else { startRecProc.running = true; }
        } else {
            captureProc.running = true;
        }
    }

    Process {
        id: statusProc
        command: [cam.helper, "status"]
        stdout: StdioCollector { id: stOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(stOut.text);
                if (j && j.ok) {
                    cam.cameraAllowed = j.camera_allowed !== false;
                    cam.micAllowed = j.microphone_allowed !== false;
                    cam.statusLine = cam.cameraAllowed
                        ? (j.backend + " · EXIF GPS Stripped · Local LUKS2")
                        : "Camera blocked by hardware kill-switch";
                }
            } catch (e) {}
        }
    }
    Process {
        id: captureProc
        command: [cam.helper, "capture", "--mode", cam.mode, "--lens", cam.lens, "--flash", cam.flash]
        stdout: StdioCollector { id: capOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(capOut.text);
                cam.statusLine = (j && j.ok) ? ("Saved " + j.path.split("/").pop()) : ((j && j.error) || "Capture failed");
            } catch (e) {}
        }
    }
    Process {
        id: startRecProc
        command: [cam.helper, "record-start", "--lens", cam.lens, "--res", cam.mode === "slowmo" ? "slowmo_240" : "4k60"]
        stdout: StdioCollector { id: recOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(recOut.text);
                if (j && j.ok) {
                    cam.recording = true;
                    cam.statusLine = "REC " + j.profile + (j.audio_recorded ? " · Audio ON" : " · Muted (Mic Kill-Switch)");
                } else if (j && j.error) {
                    cam.statusLine = j.error;
                }
            } catch (e) {}
        }
    }
    Process {
        id: stopRecProc
        command: [cam.helper, "record-stop"]
        onExited: (code, status) => { cam.recording = false; cam.statusLine = "Video saved locally (EXIF GPS stripped)"; }
    }

    height: Math.min(parent ? parent.height - 24 : 760, col.height + 28)
    radius: Theme.panelRadius(Theme.radiusLg)
    color: "#05070d"
    border.width: 1
    border.color: Theme.panelBorder
    GlassRim {}

    Column {
        id: col
        x: 14
        y: 14
        width: parent.width - 28
        spacing: 12

        // Top controls (Flash, Grid, EXIF Privacy, Done)
        Row {
            width: parent.width
            spacing: 8
            ObButton {
                semanticId: "cam-flash"
                text: "Flash: " + cam.flash
                onClicked: cam.flash = cam.flash === "auto" ? "on" : cam.flash === "on" ? "off" : "auto"
            }
            ObButton {
                semanticId: "cam-grid"
                text: cam.showGrid ? "Grid: On" : "Grid: Off"
                onClicked: cam.showGrid = !cam.showGrid
            }
            Item { width: Math.max(4, parent.width - 260); height: 1 }
            ObButton { semanticId: "cam-close"; text: "Done"; onClicked: cam.closeRequested() }
        }

        // Live ISP Viewfinder frame with 3x3 Rule-of-Thirds grid
        Rectangle {
            width: parent.width
            height: 320
            radius: Theme.radiusLg
            color: cam.cameraAllowed ? "#0b1326" : "#1a080d"
            border.width: 1
            border.color: cam.recording ? Theme.c.accent : Theme.c.border
            clip: true

            // Rule of thirds lines
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width / 3; width: 1; height: parent.height; color: "#22ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width * 2 / 3; width: 1; height: parent.height; color: "#22ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height / 3; width: parent.width; height: 1; color: "#22ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height * 2 / 3; width: parent.width; height: 1; color: "#22ffffff" }

            Column {
                anchors.centerIn: parent
                spacing: 6
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.cameraAllowed ? (cam.mode.toUpperCase() + " · " + cam.lens) : "CAMERA DISABLED"
                    color: cam.cameraAllowed ? "#f8fafc" : "#fb7185"
                    font.family: Theme.mono
                    font.pixelSize: Theme.textLg
                    font.weight: Font.Bold
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.statusLine
                    color: "#94a3b8"
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                }
            }

            // Lens Selector Pill (0.7x Ultrawide · 1x 50MP · 4x Telephoto · Front)
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 12
                spacing: 8
                Repeater {
                    model: ["0.7x", "1x", "4x", "front"]
                    delegate: Rectangle {
                        required property string modelData
                        width: 48
                        height: 30
                        radius: 15
                        color: cam.lens === modelData ? Theme.c.accent : "#aa0f172a"
                        border.width: 1
                        border.color: cam.lens === modelData ? "#f8fafc" : "#33ffffff"
                        Text {
                            anchors.centerIn: parent
                            text: modelData === "front" ? "Selfie" : modelData
                            color: "#f8fafc"
                            font.family: Theme.mono
                            font.pixelSize: Theme.textXs
                            font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: cam.lens = modelData }
                    }
                }
            }
        }

        // Mode Carousel (Night · Portrait · Photo · Video · Pro RAW · Slow-Mo)
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 6
            Repeater {
                model: [
                    { id: "night", label: "Night" },
                    { id: "portrait", label: "Portrait" },
                    { id: "photo", label: "Photo" },
                    { id: "video", label: "4K60" },
                    { id: "pro_raw", label: "Pro RAW" },
                    { id: "slowmo", label: "Slow-Mo" }
                ]
                delegate: Rectangle {
                    required property var modelData
                    width: 58
                    height: 32
                    radius: 16
                    color: cam.mode === modelData.id ? Theme.c.accent : Theme.c.surface
                    Text {
                        anchors.centerIn: parent
                        text: modelData.label
                        color: cam.mode === modelData.id ? "#ffffff" : Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textXs
                        font.weight: Font.DemiBold
                    }
                    MouseArea { anchors.fill: parent; onClicked: cam.mode = modelData.id }
                }
            }
        }

        // Shutter / Record Trigger
        Rectangle {
            objectName: "cam-shutter"
            Accessible.role: Accessible.Button
            Accessible.name: cam.recording ? "Stop recording" : "Capture"
            Accessible.onPressAction: cam.triggerShutter()
            anchors.horizontalCenter: parent.horizontalCenter
            width: 72
            height: 72
            radius: 36
            color: "transparent"
            border.width: 4
            border.color: "#f8fafc"
            Rectangle {
                anchors.centerIn: parent
                width: cam.recording ? 28 : 56
                height: cam.recording ? 28 : 56
                radius: cam.recording ? 6 : 28
                color: (cam.mode === "video" || cam.mode === "slowmo" || cam.recording) ? Theme.c.accent : "#f8fafc"
            }
            MouseArea { anchors.fill: parent; onClicked: cam.triggerShutter() }
        }
    }
}
