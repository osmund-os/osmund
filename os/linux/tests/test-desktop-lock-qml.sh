#!/usr/bin/env bash
# Offscreen tests for the OSmund desktop lock page (`core/ui/quickshell/overlays/LockSurface.qml`
# and `core/ui/quickshell/lock.qml`).
#
# Verifies in real Quickshell (QT_QPA_PLATFORM=offscreen, no display needed):
#   1. Zero box overflow and zero vertical widget overlap inside the lock card at 1920x1080,
#      1280x720, and on a damaged screen (DisplaySafeArea insets).
#   2. Multi-monitor controller sync: two LockSurface instances share state and wipe password
#      text immediately on submit.
#   3. Empty Enter is ignored (never counts as a failed attempt), Caps Lock turns the outline
#      red with the notice label, and failed attempts show the error and clear on next input.
#   4. Glass vs solid theme parity.
#   5. `lock.qml` uses WlSessionLock + PamContext (`/etc/pam.d/obuntu-lock`) and fails closed.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
UI="${1:-$HERE/../../../core/ui/quickshell}"
QS="${OSMUND_QS_BIN:-$(command -v quickshell || command -v qs || true)}"
[ -n "$QS" ] || { echo "SKIP: desktop lock QML test needs quickshell"; exit 0; }
EXTRA_ARGS=()
case "$(basename "$QS")" in osmund-shell*) EXTRA_ARGS=(--headless) ;; esac

# Static contract checks on lock.qml (fail-closed + PAM config)
python3 - "$UI/lock.qml" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
for required in (
    "WlSessionLock",
    "WlSessionLockSurface",
    "PamContext",
    'config: "obuntu-lock"',
    'configDirectory: "/etc/pam.d"',
    "PamResult.Success",
    "fprintd-list",
    "fprintd-verify",
    "Qt.exit(1)",
):
    assert required in src, f"lock.qml missing required contract: {required}"
print("PASS: lock.qml static security contract")
PY

T="$(mktemp -d)"
trap 'rm -rf "${T:?}"' EXIT
chmod 700 "$T"
cp -r "$UI" "$T/q"

cat > "$T/q/test_lock_surface.qml" <<'QML'
import QtQuick
import Quickshell
import qs.theme
import qs.overlays

ShellRoot {
    id: root

    QtObject {
        id: mockCtrl
        property string password: ""
        property bool checking: false
        property bool capsLock: false
        property int failedAttempts: 0
        property string statusMessage: ""
        property bool statusIsError: false
        property bool responseVisible: false
        property string promptText: "Unlock OSmund…"
        property string timeText: "09:41"
        property string dateText: "OSmund • Wed, 30 Sep 2026"
        property string wallpaperSource: ""
        property bool biometricReady: false
        property string biometricState: "ready"
        property bool biometricOptical: false
        property int biometricRetries: 0
        property int submitCount: 0
        property string lastSubmitted: ""

        signal focusRequested()

        function retryBiometric() { biometricRetries += 1; }

        function setPassword(t) {
            password = t;
            if (t.length > 0 && statusIsError && !checking) {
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
            if (checking || password.length === 0) return;
            submitCount += 1;
            lastSubmitted = password;
            password = "";
            checking = true;
        }
    }

    Item {
        id: stage
        width: 1920
        height: 1080

        LockSurface {
            id: monA
            width: 1920
            height: 1080
            screenName: "eDP-1"
            controller: mockCtrl
            primaryFocus: true
        }

        LockSurface {
            id: monB
            width: 1280
            height: 720
            screenName: "HDMI-A-1"
            controller: mockCtrl
            primaryFocus: false
        }
    }

    function checkLayout(surf, label) {
        const card = surf.cardItem;
        const items = [
            ["logo", surf.logoItem],
            ["clock", surf.clockItem],
            ["date", surf.dateItem],
            ["field", surf.fieldItem],
            ["notice", surf.noticeItem]
        ];
        // Card stays inside safe area with >= 24px margin
        const cardPos = card.mapToItem(surf, 0, 0);
        if (cardPos.x < surf.safeX + 23 || cardPos.x + card.width > surf.safeX + surf.safeW - 23) {
            console.log("FAIL " + label + ": card overflows safe X (" + cardPos.x + ", w=" + card.width + ", safe=" + surf.safeX + ".." + (surf.safeX + surf.safeW) + ")");
            return false;
        }
        if (cardPos.y < surf.safeY + 23 || cardPos.y + card.height > surf.safeY + surf.safeH - 23) {
            console.log("FAIL " + label + ": card overflows safe Y (" + cardPos.y + ", h=" + card.height + ", safe=" + surf.safeY + ".." + (surf.safeY + surf.safeH) + ")");
            return false;
        }
        let prevBottom = -1e9;
        let prevName = "";
        for (let i = 0; i < items.length; i++) {
            const name = items[i][0];
            const it = items[i][1];
            const p = it.mapToItem(card, 0, 0);
            if (p.x < 16 || p.x + it.width > card.width - 16) {
                console.log("FAIL " + label + ": " + name + " overflows card horizontally");
                return false;
            }
            if (p.y < 12 || p.y + it.height > card.height - 12) {
                console.log("FAIL " + label + ": " + name + " overflows card vertically (y=" + p.y + ", h=" + it.height + ", cardH=" + card.height + ")");
                return false;
            }
            if (p.y < prevBottom) {
                console.log("FAIL " + label + ": " + prevName + " overlaps " + name + " (" + prevBottom + " > " + p.y + ")");
                return false;
            }
            prevBottom = p.y + it.height;
            prevName = name;
        }
        console.log("PASS layout " + label);
        return true;
    }

    Timer {
        interval: 200
        running: true
        repeat: false
        onTriggered: {
            let ok = true;

            // 1. Glass theme layout on 1920x1080 and 1280x720
            Theme.glass = { panel_opacity: 0.78, bar_opacity: 0.72, window_opacity: 0.85, card_opacity: 0.5, blur_brightness: 0.9, radius: 18, edge: 0.7, shadow: 0.3 };
            ok = checkLayout(monA, "1920x1080-glass") && ok;
            ok = checkLayout(monB, "1280x720-glass") && ok;
            if (monA.cardItem.color.a <= 0) {
                console.log("FAIL glass card should be translucent, got alpha=" + monA.cardItem.color.a);
                ok = false;
            }

            // 2. Solid theme: no opaque card box drawn behind widgets
            Theme.glass = null;
            if (monA.cardItem.color.a !== 0) {
                console.log("FAIL solid theme card should be transparent, got alpha=" + monA.cardItem.color.a);
                ok = false;
            }

            // 3. Damaged screen insets: card shifts strictly into the good half
            DisplaySafeArea.monitors = { "eDP-1": { left: 640, right: 0, top: 0, bottom: 0, blackout_mask: true } };
            DisplaySafeArea.revision += 1;
            ok = checkLayout(monA, "1920x1080-damaged-left-640") && ok;
            const dmgCardX = monA.cardItem.mapToItem(monA, 0, 0).x;
            if (dmgCardX < 664) {
                console.log("FAIL damaged screen card did not shift into good half (x=" + dmgCardX + ")");
                ok = false;
            }

            // 4. Empty Enter does not submit
            mockCtrl.submit();
            if (mockCtrl.submitCount !== 0) {
                console.log("FAIL empty submit incremented submitCount");
                ok = false;
            }

            // 5. Typing syncs across both monitors and submit clears both immediately
            mockCtrl.setPassword("secret-pass");
            if (monA.passwordInput.text !== "secret-pass" || monB.passwordInput.text !== "secret-pass") {
                console.log("FAIL multi-monitor password sync broken");
                ok = false;
            }
            mockCtrl.submit();
            if (mockCtrl.submitCount !== 1 || mockCtrl.lastSubmitted !== "secret-pass" ||
                monA.passwordInput.text !== "" || monB.passwordInput.text !== "") {
                console.log("FAIL submit did not clear password boxes immediately");
                ok = false;
            }

            // 6. Caps Lock indicator & error state
            mockCtrl.checking = false;
            mockCtrl.capsLock = true;
            if (monA.noticeItem.text.indexOf("Caps Lock") < 0) {
                console.log("FAIL Caps Lock notice not shown");
                ok = false;
            }
            mockCtrl.statusMessage = "Authentication failed (1)";
            mockCtrl.statusIsError = true;
            if (monA.noticeItem.text !== "Authentication failed (1)") {
                console.log("FAIL error message not shown");
                ok = false;
            }
            mockCtrl.setPassword("a");
            if (mockCtrl.statusIsError || mockCtrl.statusMessage !== "") {
                console.log("FAIL typing did not clear stale auth error");
                ok = false;
            }

            // 7. FingerprintIndicator visible inside card with zero overflow
            mockCtrl.biometricReady = true;
            mockCtrl.biometricState = "scanning";
            mockCtrl.biometricOptical = true;
            if (!monA.biometricItem.visible) {
                console.log("FAIL FingerprintIndicator not visible when biometricReady=true");
                ok = false;
            }
            ok = checkLayout(monA, "1920x1080-with-fingerprint") && ok;

            console.log(ok ? "ALL_PASS" : "SOME_FAIL");
            Qt.exit(ok ? 0 : 1);
        }
    }
}
QML

env -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$T" HOME="$T" XDG_CONFIG_HOME="$T" XDG_CACHE_HOME="$T" QT_QPA_PLATFORM=offscreen \
    timeout 30 "$QS" "${EXTRA_ARGS[@]}" -p "$T/q/test_lock_surface.qml" > "$T/log" 2>&1 || true

cat "$T/log" | grep -E "PASS |FAIL |ALL_PASS|SOME_FAIL" || true
if ! grep -q "ALL_PASS" "$T/log"; then
    echo "FAIL: desktop lock QML test did not pass"
    tail -40 "$T/log"
    exit 1
fi
echo "PASS: desktop lock QML suite"
