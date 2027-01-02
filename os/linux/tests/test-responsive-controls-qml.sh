#!/usr/bin/env bash
# Offscreen tests for shared responsive `Ob*` controls under both desktop (`OSMUND_FORM=""`)
# and phone (`OSMUND_FORM=phone`) modes:
#   - Desktop preserves existing compact heights.
#   - Phone guarantees >= 48 dp touch targets on every shared control (including ObRow with sublabel,
#     ObSlider, ObField, ObButton, ObToggle hit area, and clickable ObChip hit area).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
UI="${1:-$HERE/../../../core/ui/quickshell}"
QS="${OSMUND_QS_BIN:-$(command -v quickshell || command -v qs || true)}"
[ -n "$QS" ] || { echo "SKIP: responsive controls QML test needs quickshell"; exit 0; }
EXTRA_ARGS=()
case "$(basename "$QS")" in osmund-shell*) EXTRA_ARGS=(--headless) ;; esac

T="$(mktemp -d)"
trap 'rm -rf "${T:?}"' EXIT
chmod 700 "$T"
cp -r "$UI" "$T/q"

cat > "$T/q/test_responsive_controls.qml" <<'QML'
import QtQuick
import Quickshell
import qs.theme
import qs.controls

ShellRoot {
    id: root

    Item {
        width: 480
        height: 800

        ObToggle { id: tog; label: "Wi-Fi" }
        ObSlider { id: sld; label: "Volume"; value: 0.5 }
        ObRow { id: rowPlain; label: "Network" }
        ObRow { id: rowSub; label: "Network"; sublabel: "Connected" }
        ObField { id: fld; placeholder: "Search" }
        ObButton { id: btn; text: "Apply" }
        ObChip { id: chip; text: "Auto"; clickable: true }
    }

    function findMouseArea(item) {
        for (let i = 0; i < item.children.length; i++) {
            const ch = item.children[i];
            if (ch && ch.cursorShape !== undefined && ch.pressed !== undefined) return ch;
        }
        return null;
    }

    Timer {
        interval: 150
        running: true
        repeat: false
        onTriggered: {
            const phone = Theme.phone;
            let ok = true;
            function check(cond, msg) {
                if (!cond) { console.log("FAIL [" + (phone ? "phone" : "desktop") + "]: " + msg); ok = false; }
            }

            const togMa = findMouseArea(tog);
            const chipMa = findMouseArea(chip);
            check(togMa !== null, "ObToggle missing MouseArea");
            check(chipMa !== null, "ObChip missing MouseArea");

            if (phone) {
                check(sld.implicitHeight >= 48, "ObSlider height < 48 (" + sld.implicitHeight + ")");
                check(rowPlain.implicitHeight >= 48, "ObRow plain height < 48 (" + rowPlain.implicitHeight + ")");
                check(rowSub.implicitHeight >= 52, "ObRow sublabel height shrank (" + rowSub.implicitHeight + ")");
                check(fld.implicitHeight >= 48, "ObField height < 48 (" + fld.implicitHeight + ")");
                check(btn.implicitHeight >= 48, "ObButton height < 48 (" + btn.implicitHeight + ")");
                if (togMa) check(togMa.height >= 48 && togMa.width >= 48, "ObToggle touch target < 48 (" + togMa.width + "x" + togMa.height + ")");
                if (chipMa) check(chipMa.height >= 48, "ObChip touch target height < 48 (" + chipMa.height + ")");

                // Phone fleaLayout tracks phoneId (osmund -> osmund, ios -> finder, android -> files)
                Theme.phoneId = "osmund";
                check(Theme.fleaLayout === "osmund", "phone osmund fleaLayout=" + Theme.fleaLayout);
                Theme.phoneId = "ios";
                check(Theme.fleaLayout === "finder", "phone ios fleaLayout=" + Theme.fleaLayout);
                Theme.phoneId = "android";
                check(Theme.fleaLayout === "files", "phone android fleaLayout=" + Theme.fleaLayout);
            } else {
                check(tog.implicitWidth === 36 && tog.implicitHeight === 20, "desktop ObToggle size changed (" + tog.implicitWidth + "x" + tog.implicitHeight + ")");
                check(sld.implicitHeight === 22, "desktop ObSlider height changed (" + sld.implicitHeight + ")");
                check(rowPlain.implicitHeight === 36, "desktop ObRow plain height changed (" + rowPlain.implicitHeight + ")");
                check(rowSub.implicitHeight === 46, "desktop ObRow sublabel height changed (" + rowSub.implicitHeight + ")");
                check(fld.implicitHeight === 36, "desktop ObField height changed (" + fld.implicitHeight + ")");
                check(btn.implicitHeight === 32, "desktop ObButton height changed (" + btn.implicitHeight + ")");

                // Desktop fleaLayout reads layout.flea_layout and falls back cleanly from layout.id
                check(Theme.fleaLayout === "osmund", "desktop default fleaLayout=" + Theme.fleaLayout);
                Theme.layout = { id: "macos", flea_layout: "finder" };
                check(Theme.fleaLayout === "finder", "desktop macos fleaLayout=" + Theme.fleaLayout);
                Theme.layout = { id: "windows-11" };
                check(Theme.fleaLayout === "explorer", "desktop win11 fallback fleaLayout=" + Theme.fleaLayout);
                Theme.layout = { id: "omarchy", flea_layout: "commander" };
                check(Theme.fleaLayout === "commander", "desktop omarchy fleaLayout=" + Theme.fleaLayout);

                // DisplaySafeArea notch-split top bar with damaged-screen left inset
                DisplaySafeArea.monitors = {
                    "eDP-1": { left: 120, right: 0, top: 0, bottom: 0, blackout_mask: true, notch: { x: 850, width: 220, height: 34 } }
                };
                DisplaySafeArea.revision += 1;
                const sp = DisplaySafeArea.notchSplitFor("eDP-1", 1920, 1080, 28);
                check(sp.has_notch === true, "notchSplitFor should detect notch");
                check(sp.bar_height === 34, "notchSplitFor bar_height=" + sp.bar_height);
                check(sp.left.x === 120 && sp.left.width === 730, "notchSplitFor left=" + sp.left.x + "+" + sp.left.width);
                check(sp.right.x === 1070 && sp.right.width === 850, "notchSplitFor right=" + sp.right.x + "+" + sp.right.width);
            }

            console.log(ok ? ("PASS_" + (phone ? "PHONE" : "DESKTOP")) : "SOME_FAIL");
            Qt.exit(ok ? 0 : 1);
        }
    }
}
QML

for mode in desktop phone; do
    FORM=""
    [ "$mode" = "phone" ] && FORM="phone"
    env -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$T" HOME="$T" XDG_CONFIG_HOME="$T" XDG_CACHE_HOME="$T" \
        QT_QPA_PLATFORM=offscreen OSMUND_FORM="$FORM" \
        timeout 30 "$QS" "${EXTRA_ARGS[@]}" -p "$T/q/test_responsive_controls.qml" > "$T/$mode.log" 2>&1 || true
    cat "$T/$mode.log" | grep -E "PASS_|FAIL" || true
    if ! grep -q "PASS_$(echo "$mode" | tr a-z A-Z)" "$T/$mode.log"; then
        echo "FAIL: responsive controls test failed in $mode mode"
        tail -30 "$T/$mode.log"
        exit 1
    fi
done
echo "PASS: responsive shared controls suite (desktop + phone)"
