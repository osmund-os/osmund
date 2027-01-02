//@ pragma AppId uk.osmund.ai
import Quickshell
import Quickshell.Io
import Quickshell.Hyprland
import QtQuick
import qs.theme
import qs.controls
import qs.panels
import qs.overlays

ShellRoot {
    id: root

    // Live theme state synced from ~/.config/osmund/current/shell.json (with ~/.config/obuntu fallback).
    // Canonical fallback tokens match `osmund-admiralty` in `core/themes/manifest.json`.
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

    // Live CE+ / Qualys / AI Diagnostics & Instant Update telemetry
    property var diagState: ({
        ce_status: "OK",
        pending_security: 0,
        dictating: false,
        ai_agents: 0,
        qualys_ready: true
    })

    property bool _hasOsmundTheme: false
    property bool _hasOsmundDiag: false
    property bool _hasOsmundMon: false
    property bool _hasOsmundTrivy: false
    property bool _hasOsmundPilotHud: false

    FileView {
        id: legacyThemeFile
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/obuntu/current/shell.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root._hasOsmundTheme) return;
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.colors) root.theme = Theme.palette(parsed);
            } catch (e) {}
        }
    }

    FileView {
        id: themeFile
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/current/shell.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.colors) {
                    root._hasOsmundTheme = true;
                    root.theme = Theme.palette(parsed);
                }
            } catch (e) {}
        }
    }

    FileView {
        id: legacyDiagFile
        path: "/run/obuntu/diagnostics.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root._hasOsmundDiag) return;
            try {
                const parsed = JSON.parse(text());
                if (parsed) root.diagState = parsed;
            } catch (e) {}
        }
    }

    FileView {
        id: diagFile
        path: "/run/osmund/diagnostics.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed) {
                    root._hasOsmundDiag = true;
                    root.diagState = parsed;
                }
            } catch (e) {}
        }
    }

    // Live background system, memory & AI monitor telemetry (/run/osmund/monitor.json, /run/obuntu fallback)
    property var monState: ({
        status: "OK",
        memory: { used_pct: 0, used_mb: 0, total_mb: 0 },
        system: { load_1m: 0, disk_root_pct: 0 },
        ai: { agents: [], loaded_models: [], active_count: 0, dgpu_state: "none" }
    })

    FileView {
        id: legacyMonFile
        path: "/run/obuntu/monitor.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root._hasOsmundMon) return;
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.memory) root.monState = parsed;
            } catch (e) {}
        }
    }

    FileView {
        id: monFile
        path: "/run/osmund/monitor.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && parsed.memory) {
                    root._hasOsmundMon = true;
                    root.monState = parsed;
                }
            } catch (e) {}
        }
    }

    // Live Trivy CVE summary (/run/osmund/trivy.json — 0 MB idle, silent until Critical/High CVEs exist)
    property var trivyState: ({
        installed: false,
        critical: 0,
        high: 0,
        medium: 0,
        low: 0,
        total: 0
    })

    FileView {
        id: legacyTrivyFile
        path: "/run/obuntu/trivy.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root._hasOsmundTrivy) return;
            try {
                const parsed = JSON.parse(text());
                if (parsed) root.trivyState = parsed;
            } catch (e) {}
        }
    }

    FileView {
        id: trivyFile
        path: "/run/osmund/trivy.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed) {
                    root._hasOsmundTrivy = true;
                    root.trivyState = parsed;
                }
            } catch (e) {}
        }
    }

    // Shared event-driven Computer Pilot HUD state (primary /osmund/computer, fallback /obuntu/computer; 0 idle CPU)
    readonly property string pilotRuntimeDir: Quickshell.env("XDG_RUNTIME_DIR")
        ? (Quickshell.env("XDG_RUNTIME_DIR") + "/osmund/computer")
        : ((Quickshell.env("XDG_STATE_HOME") || ((Quickshell.env("HOME") || "") + "/.local/state")) + "/osmund/computer-run")
    readonly property string legacyPilotRuntimeDir: Quickshell.env("XDG_RUNTIME_DIR")
        ? (Quickshell.env("XDG_RUNTIME_DIR") + "/obuntu/computer")
        : ((Quickshell.env("XDG_STATE_HOME") || ((Quickshell.env("HOME") || "") + "/.local/state")) + "/obuntu/computer-run")
    property var pilotState: ({ active: false, status: "idle", step: 0, max_steps: 0 })
    property bool pilotWatchBroken: false

    function _applyPilotHud(raw) {
        try {
            const s = JSON.parse(raw);
            if (s) {
                root.pilotState = {
                    active: !!s.active,
                    status: s.active ? (s.status || "active") : "idle",
                    step: s.step || 0,
                    max_steps: s.max_steps || 0
                };
            }
        } catch (e) {}
    }

    FileView {
        id: legacyPilotHudFile
        path: root.legacyPilotRuntimeDir + "/hud.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root._hasOsmundPilotHud) return;
            root.pilotWatchBroken = false;
            root._applyPilotHud(text());
        }
    }

    FileView {
        id: pilotHudFile
        path: root.pilotRuntimeDir + "/hud.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            root._hasOsmundPilotHud = true;
            root.pilotWatchBroken = false;
            root._applyPilotHud(text());
        }
        onLoadFailed: {
            if (!root._hasOsmundPilotHud) root.pilotWatchBroken = true;
        }
    }

    // Only runs when hud.json did not exist at startup so watch re-attaches once created
    Timer {
        interval: 5000
        running: root.pilotWatchBroken
        repeat: true
        onTriggered: { pilotHudFile.reload(); legacyPilotHudFile.reload(); }
    }

    // Keyboard way into the always-on surfaces (they never take focus otherwise):
    //   qs -p /usr/share/obuntu/quickshell/shell.qml ipc call shell bar | dock | desktopMenu | cycle
    // Each acts on the focused monitor; Escape (or 20 s idle) hands the keyboard back.
    function onFocusedScreen(variants) {
        const mon = Hyprland.focusedMonitor;
        const list = variants.instances || [];
        for (let i = 0; i < list.length; i++)
            if (list[i] && list[i].screen && mon && list[i].screen.name === mon.name) return list[i];
        return list.length ? list[0] : null;
    }
    IpcHandler {
        target: "shell"
        function bar(): void { const b = root.onFocusedScreen(bars); if (b) b.kbFocus(); }
        function ready(): bool { return !!later.item; }
        function dock(): void { const d = root.onFocusedScreen(docks); if (d) d.kbFocus(); }
        // Super+Alt+1..9: the nth dock app (again for its next window)
        function dockSlot(n: int): void { const d = root.onFocusedScreen(docks); if (d) d.slot(n); }
        function desktopMenu(): void {
            if (!later.item) later.loading = true;
            const d = root.onFocusedScreen(later.item ? later.item.desktops : ({}));
            if (d) d.openFromKeyboard();
        }
        // One key for both: bar first, pressed again moves to the dock, then lets go
        function cycle(): void {
            const b = root.onFocusedScreen(bars), d = root.onFocusedScreen(docks);
            if (b && b.kbActive) { b.kbRelease(); if (d) d.kbFocus(); }
            else if (d && d.kbActive) d.kbRelease();
            else if (b && b.visible) b.kbFocus();
            else if (d) d.kbFocus();
        }
    }

    // Razor-thin 24px Obuntu top bar on every monitor
    Variants {
        id: bars
        model: Quickshell.screens
        TopBar {
            required property var modelData
            screen: modelData
            theme: root.theme
            diagState: root.diagState
            monState: root.monState
            trivyState: root.trivyState
            pilotState: root.pilotState
            panel: later.item ? later.item.quick : null
            barPanel: later.item ? later.item.bar : null
            notifyPanel: later.item ? later.item.notify : null
            onMenuRequested: { const p = root.phone(); if (p) p.openMenu(); }
            onPulledDown: { const p = root.phone(); if (p) p.shade = true; }
        }
    }

    // Bottom dock with pinned apps on every monitor
    Variants {
        id: docks
        model: Quickshell.screens
        Dock {
            required property var modelData
            screen: modelData
            theme: root.theme
            onMenuRequested: menuId => { const p = root.phone(); if (p) p.openMenu(menuId); }
        }
    }

    // OSmund Mobile: home, lock screen, pull-down and keyboard around this same shell. Loaded with the bar, not
    // after it, because the lock screen has to be the first thing shown. Empty on desktops.
    Variants {
        id: phones
        model: Theme.phone ? Quickshell.screens.slice(0, 1) : []
        // By file, not by name: a fault in a phone file must never keep a desktop from starting
        LazyLoader {
            id: phoneLoader
            required property var modelData
            readonly property var late: later.item
            source: Qt.resolvedUrl("panels/PhoneShell.qml")
            active: true
            onLateChanged: if (item) item.late = late
            onItemChanged: if (item) { item.screen = modelData; item.late = late; }
        }
    }
    function phone() { return phones.instances && phones.instances.length ? phones.instances[0].item : null; }
    Connections {
        target: Theme
        enabled: Theme.phone
        function onCChanged() { root.theme = Theme.c; }
    }

    // User plugins: ~/.config/quickshell/obuntu/plugins/<name>/shell.qml (from `obuntu-scaffold plugin`).
    // Scanned once per shell start (obuntu-shell-launcher reloads); `touch <plugin>/disabled` skips one.
    property var pluginPaths: []

    Process {
        running: true
        command: ["bash", "-c", "d=\"${XDG_CONFIG_HOME:-$HOME/.config}/quickshell/obuntu/plugins\"; for p in \"$d\"/*/shell.qml; do [ -f \"$p\" ] && [ ! -e \"${p%/shell.qml}/disabled\" ] && echo \"$p\"; done; true"]
        stdout: StdioCollector {
            onStreamFinished: root.pluginPaths = this.text.trim().split("\n").filter(s => s.length > 0)
        }
    }

    Variants {
        model: root.pluginPaths
        LazyLoader {
            required property var modelData
            source: "file://" + modelData
            active: true
        }
    }

    // Load panels, overlays and IPC targets right after TopBar and Dock paint their first frame.
    readonly property var barList: bars
    readonly property var dockList: docks
    readonly property int deferMs: {
        const v = parseInt(Quickshell.env("OBUNTU_SHELL_DEFER_MS"));
        return (!isNaN(v) && v >= 0) ? v : 16;
    }

    LazyLoader {
        id: later
        source: Qt.resolvedUrl("Late.qml")
        onItemChanged: if (item) item.shell = root
    }

    Timer {
        interval: root.deferMs
        running: true
        onTriggered: later.loading = true
    }
}
