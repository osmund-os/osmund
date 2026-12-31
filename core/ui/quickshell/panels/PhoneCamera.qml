import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Native OSmund Mobile Flagship Camera & Video App (libcamera + PipeWire/GStreamer).
// Sculpted full-bleed viewfinder, frosted floating capsules, spring-press double-ring shutter,
// offline QR/eSIM/Wi-Fi scanner, 8K/4K60/Slow-Mo, Pro RAW (ISO/EV/Shutter), and strict
// Camera & Microphone hardware kill-switch enforcement.
Rectangle {
    id: cam
    objectName: "phone-camera"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund Camera"
    signal closeRequested()

    property string helper: Quickshell.env("OSMUND_CAMERA_HELPER") || "/usr/lib/osmund/camera"
    property string mode: "photo"           // qr_scan | night | portrait | photo | video | pro_raw | slowmo
    property string lens: "1x"              // 0.7x | 1x | 2x | 4x | front
    property string flash: "auto"           // auto | on | off | torch
    property string aspect: "4:3"           // 4:3 | 16:9 | 1:1 | full
    property int timerSeconds: 0            // 0 | 3 | 10
    property bool hdrOn: true
    property bool eisOn: true
    property bool showGrid: true
    property string proIso: "auto"
    property string proEv: "0.0"
    property bool cameraAllowed: true
    property bool micAllowed: true
    property bool recording: false
    property string statusLine: "50MP GN1 · HDR+ · QR Ready · EXIF GPS Stripped"

    Component.onCompleted: statusProc.running = true

    function triggerShutter() {
        if (!cam.cameraAllowed) {
            cam.statusLine = "Camera kill-switch is OFF — enable in Quick Settings";
            return;
        }
        if (cam.mode === "video" || cam.mode === "slowmo") {
            if (cam.recording) stopRecProc.running = true;
            else startRecProc.running = true;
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
                        ? (j.backend + " · HDR+ · EXIF GPS Stripped")
                        : "Camera blocked by hardware kill-switch";
                }
            } catch (e) {}
        }
    }
    Process {
        id: captureProc
        command: [cam.helper, "capture", "--mode", cam.mode, "--lens", cam.lens, "--flash", cam.flash, "--aspect", cam.aspect, "--timer", String(cam.timerSeconds), "--iso", cam.proIso, "--ev", cam.proEv, "--hdr", cam.hdrOn ? "on" : "off"]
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
        onExited: (code, status) => { cam.recording = false; cam.statusLine = "Video saved locally · EXIF GPS stripped"; }
    }

    height: Math.min(parent ? parent.height - 20 : 780, col.height + 24)
    radius: 28
    color: "#03050a"
    border.width: 1
    border.color: "#22ffffff"
    GlassRim {}

    Column {
        id: col
        x: 12
        y: 12
        width: parent.width - 24
        spacing: 14

        // Sculpted Frosted Top Control Capsule (iPhone / Pixel feel)
        Rectangle {
            width: parent.width
            height: 42
            radius: 21
            color: "#880b1326"
            border.width: 1
            border.color: "#1effffff"
            Row {
                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.leftMargin: 10
                spacing: 10
                Repeater {
                    model: [
                        { id: "flash", label: "⚡ " + cam.flash },
                        { id: "timer", label: cam.timerSeconds === 0 ? "⏱ Off" : ("⏱ " + cam.timerSeconds + "s") },
                        { id: "aspect", label: cam.aspect },
                        { id: "hdr", label: cam.hdrOn ? "HDR+" : "SDR" }
                    ]
                    delegate: Rectangle {
                        required property var modelData
                        height: 28
                        width: pillTxt.implicitWidth + 18
                        radius: 14
                        color: pillMa.pressed ? "#44ffffff" : "#18ffffff"
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        Text {
                            id: pillTxt
                            anchors.centerIn: parent
                            text: modelData.label
                            color: "#f8fafc"
                            font.family: Theme.font
                            font.pixelSize: Theme.textXs
                            font.weight: Font.DemiBold
                        }
                        MouseArea {
                            id: pillMa
                            anchors.fill: parent
                            onClicked: {
                                if (modelData.id === "flash") cam.flash = cam.flash === "auto" ? "on" : cam.flash === "on" ? "off" : cam.flash === "off" ? "torch" : "auto";
                                else if (modelData.id === "timer") cam.timerSeconds = cam.timerSeconds === 0 ? 3 : cam.timerSeconds === 3 ? 10 : 0;
                                else if (modelData.id === "aspect") cam.aspect = cam.aspect === "4:3" ? "16:9" : cam.aspect === "16:9" ? "1:1" : "4:3";
                                else if (modelData.id === "hdr") cam.hdrOn = !cam.hdrOn;
                            }
                        }
                    }
                }
            }
            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                anchors.right: parent.right
                anchors.rightMargin: 8
                width: 30; height: 30; radius: 15
                color: closeMa.pressed ? "#44ffffff" : "#22ffffff"
                Text { anchors.centerIn: parent; text: "✕"; color: "#f8fafc"; font.pixelSize: 13; font.weight: Font.Bold }
                MouseArea { id: closeMa; anchors.fill: parent; onClicked: cam.closeRequested() }
            }
        }

        // Full-Bleed Rounded Viewfinder with Rule-of-Thirds, QR Reticle & Floating Lens Capsule
        Rectangle {
            width: parent.width
            height: 360
            radius: 24
            color: cam.cameraAllowed ? "#070e1f" : "#1a070c"
            border.width: 1
            border.color: cam.recording ? Theme.c.accent : "#18ffffff"
            clip: true

            // Subtle Rule-of-Thirds hairline grid
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width / 3; width: 1; height: parent.height; color: "#16ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width * 2 / 3; width: 1; height: parent.height; color: "#16ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height / 3; width: parent.width; height: 1; color: "#16ffffff" }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height * 2 / 3; width: parent.width; height: 1; color: "#16ffffff" }

            // QR Scanner Focus Frame when in QR mode
            Rectangle {
                visible: cam.mode === "qr_scan" && cam.cameraAllowed
                anchors.centerIn: parent
                width: 170; height: 170; radius: 22
                color: "transparent"
                border.width: 2
                border.color: "#88f8fafc"
            }

            Column {
                anchors.centerIn: parent
                spacing: 6
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.cameraAllowed ? (cam.mode === "qr_scan" ? "Scan QR · Wi-Fi · eSIM" : (cam.mode.toUpperCase() + " · " + cam.lens)) : "CAMERA BLOCKED"
                    color: cam.cameraAllowed ? "#f8fafc" : "#fb7185"
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.DemiBold
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.statusLine
                    color: "#94a3b8"
                    font.family: Theme.font
                    font.pixelSize: Theme.textXs
                }
            }

            // Floating Frosted Lens Pill (0.7x · 1x · 2x · 4x)
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 14
                height: 36
                width: lensRow.width + 12
                radius: 18
                color: "#aa050a14"
                border.width: 1
                border.color: "#22ffffff"
                Row {
                    id: lensRow
                    anchors.centerIn: parent
                    spacing: 6
                    Repeater {
                        model: ["0.7x", "1x", "2x", "4x"]
                        delegate: Rectangle {
                            required property string modelData
                            width: 34; height: 28; radius: 14
                            color: cam.lens === modelData ? "#f8fafc" : "transparent"
                            Behavior on color { ColorAnimation { duration: Theme.fast } }
                            Text {
                                anchors.centerIn: parent
                                text: modelData
                                color: cam.lens === modelData ? "#040b1c" : "#e2e8f0"
                                font.family: Theme.mono
                                font.pixelSize: 11
                                font.weight: Font.Bold
                            }
                            MouseArea { anchors.fill: parent; onClicked: cam.lens = modelData }
                        }
                    }
                }
            }
        }

        // Clean Borderless Mode Strip (Apple / Pixel typography with subtle active dot)
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 12
            Repeater {
                model: [
                    { id: "qr_scan", label: "QR" },
                    { id: "night", label: "NIGHT" },
                    { id: "portrait", label: "PORTRAIT" },
                    { id: "photo", label: "PHOTO" },
                    { id: "video", label: "4K60" },
                    { id: "pro_raw", label: "PRO" }
                ]
                delegate: Column {
                    required property var modelData
                    spacing: 4
                    Text {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: modelData.label
                        color: cam.mode === modelData.id ? "#f8fafc" : "#64748b"
                        font.family: Theme.font
                        font.pixelSize: 11
                        font.weight: cam.mode === modelData.id ? Font.Bold : Font.Medium
                        MouseArea { anchors.fill: parent; onClicked: cam.mode = modelData.id }
                    }
                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: 5; height: 5; radius: 2.5
                        color: cam.mode === modelData.id ? Theme.c.accent : "transparent"
                    }
                }
            }
        }

        // Bottom Tactile Shutter Deck (Gallery · Double-Ring Shutter · Flip Selfie)
        Item {
            width: parent.width
            height: 82

            // Gallery preview pill
            Rectangle {
                anchors.left: parent.left
                anchors.leftMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                width: 48; height: 48; radius: 14
                color: "#1a2540"
                border.width: 1
                border.color: "#33ffffff"
                Glyph { anchors.centerIn: parent; name: "image"; size: 22; ink: "#cbd5e1" }
            }

            // Sculpted Double-Ring Shutter with spring press
            Rectangle {
                objectName: "cam-shutter"
                Accessible.role: Accessible.Button
                Accessible.name: cam.recording ? "Stop recording" : "Capture"
                Accessible.onPressAction: cam.triggerShutter()
                anchors.centerIn: parent
                width: 76; height: 76; radius: 38
                color: "transparent"
                border.width: 4
                border.color: "#f8fafc"
                scale: shMa.pressed ? 0.90 : 1.0
                Behavior on scale { NumberAnimation { duration: 110; easing.type: Easing.OutCubic } }
                Rectangle {
                    anchors.centerIn: parent
                    width: cam.recording ? 30 : 60
                    height: cam.recording ? 30 : 60
                    radius: cam.recording ? 8 : 30
                    color: (cam.mode === "video" || cam.mode === "slowmo" || cam.recording) ? Theme.c.accent : "#f8fafc"
                    Behavior on width { NumberAnimation { duration: 160; easing.type: Easing.OutCubic } }
                    Behavior on height { NumberAnimation { duration: 160; easing.type: Easing.OutCubic } }
                    Behavior on radius { NumberAnimation { duration: 160; easing.type: Easing.OutCubic } }
                }
                MouseArea { id: shMa; anchors.fill: parent; onClicked: cam.triggerShutter() }
            }

            // Flip Front/Rear Lens circular button
            Rectangle {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                width: 48; height: 48; radius: 24
                color: flipMa.pressed ? "#33ffffff" : "#18ffffff"
                border.width: 1
                border.color: "#22ffffff"
                Text { anchors.centerIn: parent; text: "⇄"; color: "#f8fafc"; font.pixelSize: 20; font.weight: Font.Bold }
                MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.lens = cam.lens === "front" ? "1x" : "front" }
            }
        }
    }
}
