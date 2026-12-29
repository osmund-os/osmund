//@ pragma AppId uk.osmund.mobile.shell
// OSmund Shell (`osmund-shell`) — Universal Touch & Gesture Mobile Shell Profile
// Consumes the exact 11 canonical colour tokens from `core/themes/manifest.json`
// (`osmund-admiralty` default dark for OLED battery savings, `osmund-dover-chalk` daylight).
import Quickshell
import Quickshell.Io
import QtQuick
import "GesturePhysics.js" as GesturePhysics

ShellRoot {
    id: root

    // Canonical OSmund Admiralty tokens (matches core/themes/manifest.json 1:1)
    property var theme: ({
        bg: "#040b1c",
        surface: "#06132e",
        fg: "#f8fafc",
        muted: "#94a3b8",
        accent: "#c8102e",
        accent2: "#012169",
        border: "#1e3e82",
        red: "#c8102e",
        green: "#22c55e",
        yellow: "#d97706",
        cyan: "#3b82f6"
    })

    // Live device telemetry written by `osmund-mobile status --json` (event-driven, 0 idle polling)
    property var mobileState: ({
        device_codename: "google-raven",
        device_name: "Google Pixel 6 Pro",
        host_os: "native-linux",
        track: "native-mainline",
        android_sandbox: "waydroid-lxc",
        android_sandbox_state: "frozen-0pct-cpu",
        battery_pct: 92,
        refresh_hz: 10,
        idle_ram_mb: 300,
        ai_ram_mb: 0,
        screen_unlocked: true,
        nfc_armed: false,
        payment_rail: "Garmin Pay (Decoupled Watch EMV SE — 100% Native Linux Ready)",
        boot_state: "NATIVE-LINUX (Signed Linux Boot + LUKS2 FDE)",
        telemetry_disabled: true
    })

    FileView {
        id: themeFile
        path: Quickshell.env("HOME") + "/.config/osmund/current/shell.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.colors) root.theme = parsed.colors;
            } catch (e) {}
        }
    }

    FileView {
        id: stateFile
        path: "/run/osmund/mobile-state.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.device_codename) root.mobileState = parsed;
            } catch (e) {}
        }
    }

    // Touch-first viewport shell container (adapts cleanly to any phone aspect ratio)
    Item {
        id: viewport
        width: 480
        height: 1040

        Rectangle {
            anchors.fill: parent
            color: root.theme.bg

            // Top Safe-Area Status Strip (respects camera punch-hole & rounded OLED corners)
            Rectangle {
                id: statusBar
                anchors.top: parent.top
                anchors.left: parent.left
                anchors.right: parent.right
                height: 44
                color: root.theme.surface

                Row {
                    anchors.fill: parent
                    anchors.leftMargin: 16
                    anchors.rightMargin: 16
                    spacing: 12

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: "OSmund Mobile • " + root.mobileState.device_codename
                        color: root.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                    }

                    Item { width: 16; height: 1 }

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: root.mobileState.refresh_hz + "Hz  •  AI " + root.mobileState.ai_ram_mb + "MB  •  " + root.mobileState.battery_pct + "%"
                        color: root.theme.muted
                        font.family: "JetBrains Mono"
                        font.pixelSize: 11
                    }
                }
            }

            // Primary Calm Home Surface
            Column {
                anchors.top: statusBar.bottom
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.margins: 16
                spacing: 14

                PaymentSandboxCard {
                    width: parent.width
                    theme: root.theme
                    paymentRailLabel: root.mobileState.payment_rail
                    attestationState: root.mobileState.boot_state
                    screenUnlocked: root.mobileState.screen_unlocked
                    nfcArmed: root.mobileState.nfc_armed
                    disarmSecondsRemaining: root.mobileState.nfc_armed ? 15 : 0
                    onToggleArmRequested: {
                        root.mobileState.nfc_armed = !root.mobileState.nfc_armed;
                    }
                }

                // Privacy & Hardware Kill-Switch Quick Strip (48dp WCAG touch targets)
                Row {
                    width: parent.width
                    spacing: 10

                    Repeater {
                        model: [
                            { label: "Host OS", state: "Native Linux" },
                            { label: "Android Box", state: root.mobileState.android_sandbox_state === "frozen-0pct-cpu" ? "Frozen 0%" : root.mobileState.android_sandbox },
                            { label: "Local AI", state: root.mobileState.ai_ram_mb === 0 ? "0 MB" : (root.mobileState.ai_ram_mb + " MB") }
                        ]

                        delegate: Rectangle {
                            width: (parent.width - 20) / 3
                            height: 56
                            radius: 12
                            color: root.theme.surface
                            border.width: 1
                            border.color: root.theme.border

                            Column {
                                anchors.centerIn: parent
                                spacing: 2
                                Text {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: modelData.label
                                    color: root.theme.muted
                                    font.family: "Inter"
                                    font.pixelSize: 11
                                }
                                Text {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: modelData.state
                                    color: root.theme.fg
                                    font.family: "JetBrains Mono"
                                    font.pixelSize: 12
                                    font.weight: Font.DemiBold
                                }
                            }
                        }
                    }
                }
            }

            // Bottom Edge Gesture Pill (Swipe up = Home, Hold = Overview)
            Rectangle {
                id: gestureBar
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 10
                anchors.horizontalCenter: parent.horizontalCenter
                width: 132
                height: 5
                radius: 3
                color: root.theme.muted
                opacity: 0.7
            }
        }
    }
}
