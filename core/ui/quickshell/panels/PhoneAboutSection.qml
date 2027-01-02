import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// What this phone is. Reads /usr/lib/osmund/bootloader, /proc/version, and the version from Updates (PhoneUpdates.qml).
Rectangle {
    id: about
    objectName: "phone-about"
    Accessible.role: Accessible.Pane
    Accessible.name: "About this phone"
    signal closeRequested()
    signal updatesRequested()

    property string deviceModel: "Google Pixel 6 Pro (raven)"
    property string kernelVer: "Linux 7.4-osmund (ARM64)"
    property string osVersion: "Set up by hand"
    property string verifiedBoot: "yellow (custom AVB)"
    property bool oemUnlockAllowed: true

    Component.onCompleted: {
        kernelProc.running = true;
        bootProc.running = true;
    }

    Process {
        id: kernelProc
        command: ["uname", "-sr"]
        stdout: StdioCollector { id: kOut }
        onExited: (code, status) => { if (code === 0 && kOut.text.trim() !== "") about.kernelVer = kOut.text.trim(); }
    }
    FileView {
        path: "/run/osmund/updates.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { const v = JSON.parse(text()).version; if (v.number > 0) about.osVersion = v.name; } catch (e) {} }
    }
    Process {
        id: bootProc
        command: ["/usr/lib/osmund/bootloader", "status"]
        stdout: StdioCollector { id: bOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(bOut.text);
                if (j && j.ok) {
                    about.verifiedBoot = j.verified_boot_state || about.verifiedBoot;
                    about.oemUnlockAllowed = j.oem_unlock_allowed !== false;
                }
            } catch (e) {}
        }
    }

    height: Math.min(parent ? parent.height - 32 : 700, col.height + 32)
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

            Item {
                width: parent.width
                height: 32
                OsmundWordmark { size: 24; anchors.verticalCenter: parent.verticalCenter }
                ObButton {
                    semanticId: "about-close"
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Done"
                    onClicked: about.closeRequested()
                }
            }

            Text {
                text: "About This Phone"
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textXl
                font.weight: Font.Bold
            }

            Repeater {
                model: [
                    { k: "Device", v: about.deviceModel },
                    { k: "OSmund Mobile", v: about.osVersion },
                    { k: "Kernel", v: about.kernelVer },
                    { k: "Verified Boot", v: about.verifiedBoot },
                    { k: "OEM Unlocking", v: about.oemUnlockAllowed ? "Allowed (Hardware Ownership)" : "Locked" },
                    { k: "App Sandbox", v: "Zero-Telemetry · Zero-Tracking · 0% Idle CPU" },
                    { k: "OSmund AI & MCP", v: "Core MCP (13 ui_* tools) · 0 MiB Idle RAM" },
                    { k: "Biometrics", v: "PIN (BFU) + Optical Fingerprint + Lockdown" },
                    { k: "Privacy Charter", v: "TRUST.md · Zero Telemetry · Zero Spoofing" }
                ]
                delegate: Rectangle {
                    required property var modelData
                    width: col.width
                    height: 50
                    radius: Theme.radius
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Row {
                        anchors.fill: parent
                        anchors.leftMargin: 14
                        anchors.rightMargin: 14
                        Text {
                            width: parent.width * 0.42
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.k
                            color: Theme.c.muted
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                            elide: Text.ElideRight
                        }
                        Text {
                            width: parent.width * 0.58
                            anchors.verticalCenter: parent.verticalCenter
                            horizontalAlignment: Text.AlignRight
                            text: modelData.v
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                        }
                    }
                }
            }

            ObButton {
                semanticId: "about-updates"
                width: col.width
                kind: "primary"
                text: "Updates"
                onClicked: about.updatesRequested()
            }
        }
    }
}
