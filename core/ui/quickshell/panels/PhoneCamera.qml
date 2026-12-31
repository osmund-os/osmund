import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Native OSmund Mobile Flagship Camera & Video App (libcamera + PipeWire/GStreamer).
// Uses 100% canonical OSmund Theme design tokens so every frosted capsule, viewfinder,
// lens selector, and shutter adapts seamlessly across all 33 OSmund themes.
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
    radius: Theme.panelRadius(Theme.radiusLg)
    color: Theme.panelBg
    border.width: 1
    border.color: Theme.panelBorder
    GlassRim {}

    Column {
        id: col
        x: Theme.space3
        y: Theme.space3
        width: parent.width - Theme.space3 * 2
        spacing: Theme.space3

        // Sculpted Frosted Top Control Capsule (iPhone / Pixel feel)
        Rectangle {
            width: parent.width
            height: 42
            radius: height / 2
            color: Theme.alpha(Theme.c.surface, 0.88)
            border.width: 1
            border.color: Theme.c.border
            Row {
                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.leftMargin: Theme.space2
                spacing: Theme.space2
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
                        width: pillTxt.implicitWidth + Theme.space4
                        radius: height / 2
                        color: pillMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.alpha(Theme.c.fg, 0.10)
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        Text {
                            id: pillTxt
                            anchors.centerIn: parent
                            text: modelData.label
                            color: Theme.c.fg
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
                anchors.rightMargin: Theme.space2
                width: 30; height: 30; radius: height / 2
                color: closeMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.alpha(Theme.c.fg, 0.12)
                Text { anchors.centerIn: parent; text: "✕"; color: Theme.c.fg; font.pixelSize: Theme.textMd; font.weight: Font.Bold }
                MouseArea { id: closeMa; anchors.fill: parent; onClicked: cam.closeRequested() }
            }
        }

        // Full-Bleed Rounded Viewfinder with Rule-of-Thirds, QR Reticle & Floating Lens Capsule
        Rectangle {
            width: parent.width
            height: 360
            radius: Theme.panelRadius(Theme.radiusLg)
            color: cam.cameraAllowed ? Theme.c.bg : Theme.alpha(Theme.c.red, 0.18)
            border.width: 1
            border.color: cam.recording ? Theme.c.accent : Theme.c.border
            clip: true

            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width / 3; width: 1; height: parent.height; color: Theme.alpha(Theme.c.fg, 0.10) }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; x: parent.width * 2 / 3; width: 1; height: parent.height; color: Theme.alpha(Theme.c.fg, 0.10) }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height / 3; width: parent.width; height: 1; color: Theme.alpha(Theme.c.fg, 0.10) }
            Rectangle { visible: cam.showGrid && cam.cameraAllowed; y: parent.height * 2 / 3; width: parent.width; height: 1; color: Theme.alpha(Theme.c.fg, 0.10) }

            Rectangle {
                visible: cam.mode === "qr_scan" && cam.cameraAllowed
                anchors.centerIn: parent
                width: 170; height: 170; radius: Theme.radiusLg
                color: "transparent"
                border.width: 2
                border.color: Theme.alpha(Theme.c.fg, 0.55)
            }

            Column {
                anchors.centerIn: parent
                spacing: Theme.space2
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.cameraAllowed ? (cam.mode === "qr_scan" ? "Scan QR · Wi-Fi · eSIM" : (cam.mode.toUpperCase() + " · " + cam.lens)) : "CAMERA BLOCKED"
                    color: cam.cameraAllowed ? Theme.c.fg : Theme.c.red
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.DemiBold
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: cam.statusLine
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textXs
                }
            }

            // Floating Frosted Lens Pill (0.7x · 1x · 2x · 4x)
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.space3
                height: 36
                width: lensRow.width + Theme.space3
                radius: height / 2
                color: Theme.alpha(Theme.c.surface, 0.88)
                border.width: 1
                border.color: Theme.c.border
                Row {
                    id: lensRow
                    anchors.centerIn: parent
                    spacing: Theme.space1
                    Repeater {
                        model: ["0.7x", "1x", "2x", "4x"]
                        delegate: Rectangle {
                            required property string modelData
                            width: 34; height: 28; radius: height / 2
                            color: cam.lens === modelData ? Theme.c.accent : "transparent"
                            Behavior on color { ColorAnimation { duration: Theme.fast } }
                            Text {
                                anchors.centerIn: parent
                                text: modelData
                                color: cam.lens === modelData ? Theme.onAccent : Theme.c.fg
                                font.family: Theme.mono
                                font.pixelSize: Theme.textSm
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
            spacing: Theme.space3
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
                    spacing: Theme.space1
                    Text {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: modelData.label
                        color: cam.mode === modelData.id ? Theme.c.fg : Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                        font.weight: cam.mode === modelData.id ? Font.Bold : Font.Medium
                        MouseArea { anchors.fill: parent; onClicked: cam.mode = modelData.id }
                    }
                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: 5; height: 5; radius: height / 2
                        color: cam.mode === modelData.id ? Theme.c.accent : "transparent"
                    }
                }
            }
        }

        // Bottom Tactile Shutter Deck (Gallery · Double-Ring Shutter · Flip Selfie)
        Item {
            width: parent.width
            height: 82

            Rectangle {
                anchors.left: parent.left
                anchors.leftMargin: Theme.space5
                anchors.verticalCenter: parent.verticalCenter
                width: 48; height: 48; radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Glyph { anchors.centerIn: parent; name: "image"; size: Theme.iconLg; ink: Theme.c.muted }
            }

            Rectangle {
                objectName: "cam-shutter"
                Accessible.role: Accessible.Button
                Accessible.name: cam.recording ? "Stop recording" : "Capture"
                Accessible.onPressAction: cam.triggerShutter()
                anchors.centerIn: parent
                width: 76; height: 76; radius: height / 2
                color: "transparent"
                border.width: 4
                border.color: Theme.c.fg
                scale: shMa.pressed ? 0.90 : 1.0
                Behavior on scale { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                Rectangle {
                    anchors.centerIn: parent
                    width: cam.recording ? 30 : 60
                    height: cam.recording ? 30 : 60
                    radius: cam.recording ? Theme.radiusMd : height / 2
                    color: (cam.mode === "video" || cam.mode === "slowmo" || cam.recording) ? Theme.c.accent : Theme.c.fg
                    Behavior on width { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
                    Behavior on height { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
                    Behavior on radius { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
                }
                MouseArea { id: shMa; anchors.fill: parent; onClicked: cam.triggerShutter() }
            }

            Rectangle {
                anchors.right: parent.right
                anchors.rightMargin: Theme.space5
                anchors.verticalCenter: parent.verticalCenter
                width: 48; height: 48; radius: height / 2
                color: flipMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Text { anchors.centerIn: parent; text: "⇄"; color: Theme.c.fg; font.pixelSize: Theme.textXl; font.weight: Font.Bold }
                MouseArea { id: flipMa; anchors.fill: parent; onClicked: cam.lens = cam.lens === "front" ? "1x" : "front" }
            }
        }
    }
}
