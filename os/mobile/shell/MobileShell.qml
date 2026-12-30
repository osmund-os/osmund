//@ pragma AppId uk.osmund.mobile.shell
// OSmund Shell (`osmund-shell`) — Complete Apple-Grade Liquid Glass Native Wayland Mobile Shell
// Orchestrates LockScreen (PIN), QuickSettingsDrawer (hardware privacy/radios/120Hz/Glass),
// AppLauncherGrid (Linux + zero-emulation Apple IPA AOT + Android APK AOT), PaymentSandboxCard
// (Apple .pkpass + Google Wallet passes + NFC-on-unlock), and VirtualKeyboard (zero telemetry).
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
    property bool dark: true
    property bool showLockScreen: true
    property bool showQuickSettings: false
    property bool showAppLauncher: false
    property bool showKeyboard: false

    // Shared cross-OS Display Safe Area / Broken-Screen Dead-Zone Masking (`~/.config/osmund/display-safe-areas.json`)
    property var displaySafeArea: ({
        output: "DSI-1",
        enabled: true,
        mask_oled_black: true,
        auto_collapse_dead_zones: true,
        insets: { top: 0, bottom: 0, left: 0, right: 0 },
        dead_zones: []
    })

    function applySafeAreaPayload(rawText) {
        try {
            const parsed = JSON.parse(rawText);
            if (!parsed) return;
            const entry = (Array.isArray(parsed.displays) && parsed.displays.length > 0)
                ? parsed.displays[0]
                : parsed;
            if (entry && (entry.insets || entry.dead_zones || typeof entry.enabled === "boolean")) {
                root.displaySafeArea = {
                    output: entry.output || "DSI-1",
                    enabled: entry.enabled !== false,
                    mask_oled_black: entry.mask_oled_black !== false,
                    auto_collapse_dead_zones: entry.auto_collapse_dead_zones !== false,
                    insets: entry.insets || {
                        top: Number(entry.top || 0),
                        bottom: Number(entry.bottom || 0),
                        left: Number(entry.left || 0),
                        right: Number(entry.right || 0)
                    },
                    dead_zones: Array.isArray(entry.dead_zones) ? entry.dead_zones : []
                };
            }
        } catch (e) {}
    }

    readonly property var healthyViewport: GesturePhysics.computeHealthyViewport(
        viewport.width,
        viewport.height,
        root.displaySafeArea
    )

    readonly property string brandLogoPath: root.dark
        ? "/usr/share/osmund/brand/svg/osmund-logo-dark.svg"
        : "/usr/share/osmund/brand/svg/osmund-logo-light.svg"

    // Live device telemetry written atomically by `osmund-mobiled` (/run/osmund/mobile-state.json)
    property var mobileState: ({
        device_codename: "google-raven",
        device_name: "Google Pixel 6 Pro",
        host_os: "native-linux",
        track: "native-mainline",
        app_runtimes: ["native-linux-arm64", "apple-ios-aot", "android-apk-aot"],
        cpu_emulation: false,
        android_sandbox: "waydroid-lxc",
        android_sandbox_state: "frozen-0pct-cpu",
        liquid_glass: true,
        glass_radius_px: 22,
        wallet_passes_native: ["apple-pkpass", "google-wallet-pass", "uk-rail-aztec"],
        battery_pct: 92,
        refresh_hz: 10,
        idle_ram_mb: 300,
        ai_ram_mb: 0,
        screen_unlocked: false,
        nfc_armed: false,
        payment_rail: "Garmin Pay (Decoupled Watch EMV SE — 100% Native Linux Ready)",
        boot_state: "NATIVE-LINUX (Signed Linux Boot + LUKS2 FDE)",
        telemetry_disabled: true
    })

    readonly property bool effectiveGlass: !!root.mobileState.liquid_glass && root.mobileState.battery_pct > 20

    function toggleThemePalette() {
        root.dark = !root.dark;
        root.theme = root.dark ? ({
            bg: "#040b1c", surface: "#06132e", fg: "#f8fafc", muted: "#94a3b8",
            accent: "#c8102e", accent2: "#012169", border: "#1e3e82",
            red: "#c8102e", green: "#22c55e", yellow: "#d97706", cyan: "#3b82f6"
        }) : ({
            bg: "#f7f5f0", surface: "#efece4", fg: "#0d1b2a", muted: "#4b5b6b",
            accent: "#c8102e", accent2: "#012169", border: "#d8d2c5",
            red: "#c8102e", green: "#2e5e4e", yellow: "#9a6b20", cyan: "#2b5f75"
        });
    }

    FileView {
        id: themeFile
        path: Quickshell.env("HOME") + "/.config/osmund/current/shell.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.colors) {
                    root.theme = parsed.colors;
                    root.dark = parsed.appearance !== "light";
                }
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

    // Shared `~/.config/osmund/display-safe-areas.json` contract for cracked edges, dead touch
    // strips, OLED green lines, and camera cutouts (hot-reloads instantly without restart).
    FileView {
        id: userSafeAreaFile
        path: Quickshell.env("HOME") + "/.config/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.applySafeAreaPayload(text())
    }

    FileView {
        id: runSafeAreaFile
        path: "/run/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.applySafeAreaPayload(text())
    }

    // Live sub-ms local IPC listener synced with `osmund-mobile mcp` (/run/osmund/mobile-ipc-cmd.json)
    // Strictly ignored while LockScreen is active (MCP can never unlock or arm NFC payments!).
    FileView {
        id: mcpIpcFile
        path: "/run/osmund/mobile-ipc-cmd.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root.showLockScreen) return;
            try {
                const cmd = JSON.parse(text());
                if (!cmd || typeof cmd.seq !== "number") return;
                if (typeof cmd.show_quick_settings === "boolean") root.showQuickSettings = cmd.show_quick_settings;
                if (typeof cmd.show_app_launcher === "boolean") root.showAppLauncher = cmd.show_app_launcher;
                if (typeof cmd.show_keyboard === "boolean") root.showKeyboard = cmd.show_keyboard;
                if (typeof cmd.liquid_glass === "boolean") root.mobileState.liquid_glass = cmd.liquid_glass;
                if (typeof cmd.dark === "boolean" && cmd.dark !== root.dark) root.toggleThemePalette();
                if (typeof cmd.wifi_enabled === "boolean") quickSettingsDrawer.wifiEnabled = cmd.wifi_enabled;
                if (typeof cmd.cellular_5g_enabled === "boolean") quickSettingsDrawer.cellular5gEnabled = cmd.cellular_5g_enabled;
                if (typeof cmd.mic_kill_enabled === "boolean") quickSettingsDrawer.micKillEnabled = cmd.mic_kill_enabled;
                if (typeof cmd.cam_kill_enabled === "boolean") quickSettingsDrawer.camKillEnabled = cmd.cam_kill_enabled;
                if (typeof cmd.high_refresh_120hz === "boolean") quickSettingsDrawer.highRefresh120Hz = cmd.high_refresh_120hz;
                if (typeof cmd.sandbox_frozen === "boolean") quickSettingsDrawer.sandboxFrozen = cmd.sandbox_frozen;
                if (typeof cmd.brightness === "number") quickSettingsDrawer.brightness = Math.max(0.10, Math.min(1.0, cmd.brightness));
            } catch (e) {}
        }
    }

    // Touch-first viewport shell container (adapts cleanly to any phone aspect ratio)
    PanelWindow {
        id: shellWindow
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        color: "#000000"

    Item {
        id: viewport
        objectName: "mobile-shell"
        Accessible.role: Accessible.Window
        Accessible.name: "OSmund Mobile Shell"
        anchors.fill: parent

        // Pure #000000 OLED blackout canvas behind masked cracked/dead screen edges
        Rectangle {
            anchors.fill: parent
            color: root.displaySafeArea.mask_oled_black ? "#000000" : root.theme.bg
        }

        // Healthy Screen Safe Viewport: shifts the ENTIRE touch shell, dock, keyboard,
        // Quick Settings, Wallet, and LockScreen PIN pad cleanly away from broken glass!
        Rectangle {
            id: safeViewport
            objectName: "safe-viewport"
            Accessible.role: Accessible.Pane
            Accessible.name: "Healthy Display Safe Area"
            x: root.healthyViewport.x
            y: root.healthyViewport.y
            width: root.healthyViewport.width
            height: root.healthyViewport.height
            clip: true
            color: root.theme.bg

            // Subtle British Admiralty backdrop depth gradient so Liquid Glass rims shine
            Rectangle {
                anchors.fill: parent
                visible: root.effectiveGlass
                gradient: Gradient {
                    GradientStop { position: 0.0; color: Qt.rgba(0.004, 0.129, 0.412, root.dark ? 0.36 : 0.08) }
                    GradientStop { position: 0.55; color: "transparent" }
                    GradientStop { position: 1.0; color: Qt.rgba(0.784, 0.063, 0.180, root.dark ? 0.14 : 0.05) }
                }
            }

            // Top Floating Liquid Glass Status Pill (tap to open Quick Settings)
            Rectangle {
                id: statusBar
                objectName: "status-bar"
                Accessible.role: Accessible.StatusBar
                Accessible.name: "Status Pill"
                anchors.top: parent.top
                anchors.topMargin: 12
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 14
                anchors.rightMargin: 14
                height: 46
                radius: root.effectiveGlass ? 22 : 12
                color: root.effectiveGlass
                    ? Qt.rgba(0.043, 0.102, 0.220, root.dark ? 0.48 : 0.78)
                    : root.theme.surface
                border.width: root.effectiveGlass ? 0 : 1
                border.color: root.theme.border

                MobileGlassRim {
                    radius: statusBar.radius
                    dark: root.dark
                    glassActive: root.effectiveGlass
                    shadow: true
                }

                Row {
                    anchors.fill: parent
                    anchors.leftMargin: 14
                    anchors.rightMargin: 14
                    spacing: 10

                    Image {
                        source: root.brandLogoPath
                        width: 20
                        height: 20
                        fillMode: Image.PreserveAspectFit
                        anchors.verticalCenter: parent.verticalCenter
                        asynchronous: true
                    }

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: "OSmund • " + root.mobileState.device_codename
                        color: root.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                    }

                    Item { width: 10; height: 1 }

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: root.mobileState.refresh_hz + "Hz  •  AI " + root.mobileState.ai_ram_mb + "MB  •  " + root.mobileState.battery_pct + "%"
                        color: root.theme.muted
                        font.family: "JetBrains Mono"
                        font.pixelSize: 11
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: root.showQuickSettings = !root.showQuickSettings
                }
            }

            // Primary Calm Liquid Glass Home Surface
            Column {
                anchors.top: statusBar.bottom
                anchors.topMargin: 14
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 16
                anchors.rightMargin: 16
                spacing: 14

                PaymentSandboxCard {
                    width: parent.width
                    theme: root.theme
                    dark: root.dark
                    liquidGlass: root.effectiveGlass
                    paymentRailLabel: root.mobileState.payment_rail
                    attestationState: root.mobileState.boot_state
                    screenUnlocked: !root.showLockScreen
                    nfcArmed: root.mobileState.nfc_armed
                    disarmSecondsRemaining: root.mobileState.nfc_armed ? 15 : 0
                    onToggleArmRequested: {
                        root.mobileState.nfc_armed = !root.mobileState.nfc_armed;
                    }
                }

                // Zero-Emulation Dual-Ecosystem Runtime & Privacy Telemetry Strip
                Row {
                    width: parent.width
                    spacing: 10

                    Repeater {
                        model: [
                            { label: "Host OS", state: "Native Linux" },
                            { label: "Apple + Android", state: root.mobileState.cpu_emulation ? "Emulated" : "AOT Native" },
                            { label: "Local AI", state: root.mobileState.ai_ram_mb === 0 ? "0 MB" : (root.mobileState.ai_ram_mb + " MB") }
                        ]

                        delegate: Rectangle {
                            width: (parent.width - 20) / 3
                            height: 62
                            radius: root.effectiveGlass ? 18 : 12
                            color: root.effectiveGlass
                                ? Qt.rgba(0.043, 0.102, 0.220, root.dark ? 0.36 : 0.72)
                                : root.theme.surface
                            border.width: root.effectiveGlass ? 0 : 1
                            border.color: root.theme.border

                            MobileGlassRim {
                                radius: parent.radius
                                dark: root.dark
                                glassActive: root.effectiveGlass
                                shadow: false
                            }

                            Column {
                                anchors.centerIn: parent
                                spacing: 3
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

            // Quick Settings Liquid Glass Overlay (Top-Right Pull)
            QuickSettingsDrawer {
                id: quickSettingsDrawer
                visible: root.showQuickSettings && !root.showLockScreen
                anchors.top: statusBar.bottom
                anchors.topMargin: 10
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 14
                anchors.rightMargin: 14
                theme: root.theme
                dark: root.dark
                liquidGlass: root.effectiveGlass
                onCloseRequested: root.showQuickSettings = false
                onToggleThemeRequested: root.toggleThemePalette()
                onToggleLiquidGlassRequested: root.mobileState.liquid_glass = !root.mobileState.liquid_glass
            }

            // Unified App Launcher Overlay (Bottom Swipe Up)
            AppLauncherGrid {
                visible: root.showAppLauncher && !root.showLockScreen
                anchors.bottom: mobileDock.top
                anchors.bottomMargin: 12
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 14
                anchors.rightMargin: 14
                theme: root.theme
                dark: root.dark
                liquidGlass: root.effectiveGlass
                onCloseRequested: root.showAppLauncher = false
                onAppLaunched: root.showAppLauncher = false
            }

            // Native Wayland Zero-Telemetry Virtual Keyboard Overlay
            VirtualKeyboard {
                visible: root.showKeyboard && !root.showLockScreen
                anchors.bottom: gestureBar.top
                anchors.bottomMargin: 10
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 8
                anchors.rightMargin: 8
                theme: root.theme
                dark: root.dark
                liquidGlass: root.effectiveGlass
                onHideRequested: root.showKeyboard = false
            }

            // Floating Apple-Grade Liquid Glass Mobile Dock
            Rectangle {
                id: mobileDock
                objectName: "mobile-dock"
                Accessible.role: Accessible.ToolBar
                Accessible.name: "Liquid Glass Mobile Dock"
                visible: !root.showKeyboard
                anchors.bottom: gestureBar.top
                anchors.bottomMargin: 14
                anchors.horizontalCenter: parent.horizontalCenter
                width: parent.width - 36
                height: 70
                radius: root.effectiveGlass ? 26 : 16
                color: root.effectiveGlass
                    ? Qt.rgba(0.043, 0.102, 0.220, root.dark ? 0.48 : 0.78)
                    : root.theme.surface
                border.width: root.effectiveGlass ? 0 : 1
                border.color: root.theme.border

                MobileGlassRim {
                    radius: mobileDock.radius
                    dark: root.dark
                    glassActive: root.effectiveGlass
                    shadow: true
                }

                Row {
                    anchors.centerIn: parent
                    spacing: 12

                    Repeater {
                        model: [
                            { key: "apps", title: "Apps", badge: "AOT/ELF" },
                            { key: "quick", title: "Privacy", badge: "Kills" },
                            { key: "kbd", title: "Keys", badge: "Offline" },
                            { key: "lock", title: "Lock", badge: "PIN" }
                        ]

                        delegate: Rectangle {
                            required property var modelData
                            objectName: "dock-" + modelData.key
                            Accessible.role: Accessible.Button
                            Accessible.name: modelData.title
                            width: 92
                            height: 48
                            radius: 14
                            color: Qt.rgba(1, 1, 1, root.dark ? 0.08 : 0.18)

                            Column {
                                anchors.centerIn: parent
                                spacing: 1
                                Text {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: modelData.title
                                    color: root.theme.fg
                                    font.family: "Inter"
                                    font.pixelSize: 12
                                    font.weight: Font.DemiBold
                                }
                                Text {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: modelData.badge
                                    color: root.theme.muted
                                    font.family: "JetBrains Mono"
                                    font.pixelSize: 10
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                onClicked: {
                                    if (modelData.key === "apps") root.showAppLauncher = !root.showAppLauncher;
                                    else if (modelData.key === "quick") root.showQuickSettings = !root.showQuickSettings;
                                    else if (modelData.key === "kbd") root.showKeyboard = !root.showKeyboard;
                                    else if (modelData.key === "lock") {
                                        root.mobileState.nfc_armed = false;
                                        root.showLockScreen = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Bottom Edge Gesture Pill (Swipe up = Home/Apps, Hold = Overview)
            Rectangle {
                id: gestureBar
                objectName: "gesture-bar"
                Accessible.role: Accessible.Pane
                Accessible.name: "Bottom Gesture Pill"
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 10
                anchors.horizontalCenter: parent.horizontalCenter
                width: 132
                height: 5
                radius: 3
                color: root.theme.muted
                opacity: 0.72
            }

            // Full-Screen Liquid Glass Lock Screen (PIN Gate, NFC Blocked)
            LockScreen {
                anchors.fill: parent
                visible: root.showLockScreen
                theme: root.theme
                dark: root.dark
                liquidGlass: root.effectiveGlass
                brandLogoPath: root.brandLogoPath
                deviceLabel: root.mobileState.device_name + " • Native Linux"
                onUnlocked: {
                    root.showLockScreen = false;
                    root.mobileState.screen_unlocked = true;
                }
            }
        }

        // Explicit OLED Black Dead-Zone Overlays (swallow phantom ghost touches on broken digitizers)
        Repeater {
            model: root.displaySafeArea.enabled ? (root.displaySafeArea.dead_zones || []) : []
            delegate: Rectangle {
                required property var modelData
                objectName: "dead-zone-mask"
                Accessible.role: Accessible.Pane
                Accessible.name: "Masked Broken Screen Zone"
                x: Number(modelData.x || 0)
                y: Number(modelData.y || 0)
                width: Number(modelData.width !== undefined ? modelData.width : (modelData.w || 0))
                height: Number(modelData.height !== undefined ? modelData.height : (modelData.h || 0))
                color: modelData.mask_black === false ? "transparent" : "#000000"
                z: 999

                MouseArea {
                    anchors.fill: parent
                    hoverEnabled: true
                    preventStealing: true
                    onPressed: mouse => { mouse.accepted = true; }
                }
            }
        }
    }
    }
}
