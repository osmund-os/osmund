//@ pragma AppId uk.osmund.lock
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Services.Pam
import QtQuick
import qs.theme
import qs.overlays

// OSmund standalone desktop lock screen:
//   qs -p /usr/share/osmund/quickshell/lock.qml
//
// Uses Wayland ext_session_lock_v1 (WlSessionLock) with one WlSessionLockSurface per monitor,
// and authenticates through PAM (/etc/pam.d/obuntu-lock, which enforces the Cyber Essentials
// faillock policy: instant retry feedback, 10 mistakes in 5 minutes -> 5-minute lockout).
//
// Security invariants:
//   - This file NEVER unlocks on its own; `sessionLock.locked` clears only on `PamResult.Success`.
//   - If `WlSessionLock` refuses to lock (e.g. compositor lacks ext_session_lock_v1), the process
//     exits non-zero instead of pretending the screen is locked.
//   - The typed password stays only in memory for the PAM response and is cleared immediately on
//     submit; it is never logged, written to disk, or returned over IPC.
ShellRoot {
    id: root

    readonly property string configBase: Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")
    readonly property string currentUser: Quickshell.env("USER") || ""

    // Shared lock state across every monitor's WlSessionLockSurface
    QtObject {
        id: ctrl

        property string password: ""
        property bool checking: false
        property bool capsLock: false
        property int failedAttempts: 0
        property string statusMessage: ""
        property bool statusIsError: false
        property bool responseVisible: false
        property string promptText: "Unlock OSmund…"
        property string timeText: Qt.formatTime(new Date(), "HH:mm")
        property string dateText: "OSmund • " + Qt.formatDate(new Date(), "ddd, dd MMM yyyy")
        property string wallpaperSource: ""
        property bool unlockedByAuth: false
        property bool biometricEnrolled: false
        property int biometricFails: 0
        property string biometricSeen: ""
        property string biometricState: "disabled"
        readonly property bool biometricOptical: Quickshell.env("OSMUND_BIOMETRIC_OPTICAL") === "1"
        readonly property bool biometricReady: biometricEnrolled && biometricFails < 5

        signal focusRequested()

        function retryBiometric() {
            if (!biometricReady || fingerVerify.running || unlockedByAuth) return;
            biometricState = "scanning";
            fingerVerify.running = true;
        }

        function fingerAnswered(code) {
            const matched = code === 0 && biometricSeen === "verify-match";
            const seen = biometricSeen;
            biometricSeen = "";
            if (unlockedByAuth || !sessionLock.locked) return;
            if (matched) {
                biometricState = "matched";
                unlockedByAuth = true;
                failedAttempts = 0;
                biometricFails = 0;
                statusMessage = "";
                statusIsError = false;
                sessionLock.locked = false;
                Qt.quit();
                return;
            }
            if (seen === "verify-no-match") {
                biometricFails += 1;
                statusIsError = true;
                if (biometricFails >= 5) {
                    biometricState = "disabled";
                    statusMessage = "Too many fingerprint attempts — enter your password";
                } else {
                    biometricState = "error";
                    statusMessage = "Finger not recognised";
                    fingerRetry.restart();
                }
            } else {
                biometricEnrolled = false;
                biometricState = "disabled";
            }
        }

        function setPassword(text) {
            password = text;
            if (text.length > 0 && statusIsError && !checking) {
                statusMessage = "";
                statusIsError = false;
            }
        }

        function clearPassword() {
            password = "";
            if (!checking) {
                statusMessage = "";
                statusIsError = false;
            }
        }

        function submit() {
            // Pressing Enter on an empty field is never a failed attempt (matches ignore_empty_input = true)
            if (checking || password.length === 0) return;
            const secret = password;
            password = "";
            checking = true;
            statusMessage = "";
            statusIsError = false;
            if (!pam.active) {
                pendingSecret = secret;
                pam.start();
            } else if (pam.responseRequired) {
                pam.respond(secret);
            } else {
                pendingSecret = secret;
            }
        }

        property string pendingSecret: ""
    }

    // Live clock & date (ticks once per second)
    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: {
            ctrl.timeText = Qt.formatTime(new Date(), "HH:mm");
            ctrl.dateText = "OSmund • " + Qt.formatDate(new Date(), "ddd, dd MMM yyyy");
        }
    }

    // Watch Caps Lock LEDs via obuntu-capslock --watch (works even while the session is locked)
    Process {
        id: capsWatch
        command: ["obuntu-capslock", "--watch"]
        running: true
        stdout: SplitParser {
            onRead: line => {
                const v = String(line).trim();
                if (v === "on" || v === "off") ctrl.capsLock = (v === "on");
            }
        }
        onExited: capsRestart.restart()
    }
    Timer { id: capsRestart; interval: 3000; onTriggered: capsWatch.running = true }

    // Probe blurred lock wallpaper (~/.config/osmund/current/lock.jpg, falling back to obuntu)
    Process {
        id: wallpaperProbe
        command: [
            "sh", "-c",
            "for p in \"$1/osmund/current/lock.jpg\" \"$1/obuntu/current/lock.jpg\"; do " +
            "if [ -f \"$p\" ]; then printf 'file://%s\\n' \"$p\"; exit 0; fi; done",
            "sh", root.configBase
        ]
        running: true
        stdout: SplitParser {
            onRead: line => {
                const u = String(line).trim();
                if (u.indexOf("file://") === 0) ctrl.wallpaperSource = u;
            }
        }
    }

    // PAM authentication context (uses /etc/pam.d/obuntu-lock)
    PamContext {
        id: pam
        configDirectory: "/etc/pam.d"
        config: "obuntu-lock"
        user: root.currentUser

        onResponseVisibleChanged: ctrl.responseVisible = pam.responseVisible

        onResponseRequiredChanged: {
            if (pam.responseRequired && ctrl.pendingSecret.length > 0) {
                const s = ctrl.pendingSecret;
                ctrl.pendingSecret = "";
                pam.respond(s);
            }
        }

        onPamMessage: {
            if (pam.messageIsError && pam.message !== "") {
                ctrl.statusMessage = pam.message;
                ctrl.statusIsError = true;
            }
        }

        onCompleted: result => {
            ctrl.pendingSecret = "";
            ctrl.checking = false;
            if (result === PamResult.Success) {
                fingerVerify.running = false;
                ctrl.unlockedByAuth = true;
                ctrl.failedAttempts = 0;
                ctrl.biometricFails = 0;
                ctrl.statusMessage = "";
                ctrl.statusIsError = false;
                sessionLock.locked = false;
                Qt.quit();
            } else {
                ctrl.failedAttempts += 1;
                ctrl.statusIsError = true;
                if (pam.message !== "") {
                    ctrl.statusMessage = pam.message;
                } else {
                    ctrl.statusMessage = "Authentication failed (" + ctrl.failedAttempts + ")";
                }
                ctrl.focusRequested();
                // Re-arm PAM for the next attempt
                pamRestart.restart();
            }
        }

        onError: err => {
            ctrl.pendingSecret = "";
            ctrl.checking = false;
            ctrl.statusIsError = true;
            ctrl.statusMessage = pam.message !== "" ? pam.message : "Authentication error";
            ctrl.focusRequested();
            pamRestart.restart();
        }
    }
    Timer {
        id: pamRestart
        interval: 150
        onTriggered: if (sessionLock.locked && !pam.active) pam.start()
    }

    // Wayland ext_session_lock_v1 lock covering every connected monitor
    WlSessionLock {
        id: sessionLock
        locked: true

        onLockedChanged: {
            if (!locked && !ctrl.unlockedByAuth) {
                console.error("osmund-lock: session lock refused or lost before authentication");
                Qt.exit(1);
            }
        }

        WlSessionLockSurface {
            id: lockSurfaceWin
            LockSurface {
                anchors.fill: parent
                screenName: lockSurfaceWin.screen ? lockSurfaceWin.screen.name : ""
                controller: ctrl
                primaryFocus: true
            }
        }
    }

    // Biometric unlock via fprintd (matches osmund-core BiometricGate: 5-fail lockout -> password required)
    Process {
        id: fingerList
        command: ["fprintd-list", root.currentUser]
        stdout: StdioCollector { id: fingerListOut }
        onExited: (code, status) => {
            ctrl.biometricEnrolled = code === 0 && fingerListOut.text.indexOf("#0:") >= 0;
            if (ctrl.biometricReady) {
                ctrl.biometricState = "scanning";
                fingerVerify.running = true;
            } else {
                ctrl.biometricState = "disabled";
            }
        }
    }
    Process {
        id: fingerVerify
        command: ["fprintd-verify", root.currentUser]
        stdout: SplitParser {
            onRead: line => {
                const m = String(line).match(/verify-[a-z-]+/);
                if (m) ctrl.biometricSeen = m[0];
            }
        }
        onExited: (code, status) => ctrl.fingerAnswered(code)
    }
    Timer {
        id: fingerRetry
        interval: 600
        onTriggered: ctrl.retryBiometric()
    }

    Component.onCompleted: {
        if (sessionLock.locked) {
            pam.start();
            if (root.currentUser !== "") fingerList.running = true;
        }
    }
}
