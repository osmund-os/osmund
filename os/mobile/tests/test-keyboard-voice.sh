#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# The keyboard's microphone key in the real phone session, on a compositor nobody sees, with a stand-in for the
# speech engine: no microphone is opened and no sound is made.
#   test-keyboard-voice.sh <osmund-shell binary> <osmund-keys binary> [style]
# Needs sway and zenity. PICTURES=folder keeps pictures (needs grim).
set -euo pipefail
shell="$(realpath "${1:?osmund-shell binary}")" keys="$(realpath "${2:?osmund-keys binary}")" style="${3:-ios}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
d="$(mktemp -d /tmp/okv.XXXXXX)"
pids=()
finish() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true; rm -rf "${d:?}"; }
trap finish EXIT
mkdir -p "$d/home/.config/osmund" "$d/run" "$d/lib/speech" "$d/bin"; chmod 700 "$d/run"
cp -r "$here/core/ui/quickshell" "$d/qs"
# Helpers that reach hardware answer nothing here, on any machine
find "$d/qs" -name '*.qml' -exec sed -i "s|/usr/lib/osmund/|/nonexistent/|g" {} +
cat > "$d/ipc" <<'Q'
    IpcHandler {
        target: "t"
        function open(): void { root.locked = false; root.openApps = [{ app: "zenity", title: "x", front: true }]; }
        function at(): string { return JSON.stringify({ shown: root.keysShown, talks: typist.talks, talk: typist.talk, trouble: typist.trouble, locked: root.locked }); }
        function call(phase: string): void { root.callPhase = phase; }
        function lock(on: bool): void { root.locked = on; }
        function away(on: bool): void { root.keysPutAway = on; }
    }
Q
sed -i "/^    id: root$/r $d/ipc" "$d/qs/phone-session.qml"
printf '{"layout":"%s"}' "$style" > "$d/home/.config/osmund/mobile-layout.json"
[[ $style == ios ]] && echo light > "$d/home/.config/osmund/look" || echo dark > "$d/home/.config/osmund/look"
echo '{"speech":"ours"}' > "$d/home/.config/osmund/assistant.json"
: > "$d/lib/speech/ours.live"
cat > "$d/lib/speech/ours" <<H
#!/bin/sh
echo started >> "$d/engine"
echo '{"level":0.1}'; echo '{"so_far":"See you at six outside the"}'
read -r w; echo '{"put":"See you at six."}'; echo '{"over":true}'
H
for n in swaymsg systemctl sudo pkill udisksctl xdg-open firefox nmcli foot pw-record; do printf '#!/bin/sh\nexit 1\n' > "$d/bin/$n"; done
chmod +x "$d/bin/"* "$d/lib/speech/ours"
envs=(env -i PATH="$d/bin:/usr/bin:/bin" HOME="$d/home" USER=nobody XDG_RUNTIME_DIR="$d/run" LANG=en_GB.UTF-8 OSMUND_FORM=phone OSMUND_PHONE_VIEW=home OSMUND_SHELL_DISPLAY=direct
  OSMUND_BRAND_DIR="$here/core/brand" OSMUND_HELPERS="$d/lib" OSMUND_KEYBOARD_HELPER="$keys" OSMUND_ASSISTANT_HELPER=/bin/false OSMUND_TEXT_HELPER=/bin/false OSMUND_TELEPHONY_HELPER=/bin/false
  OSMUND_CLOCK_HELPER=/bin/false OSMUND_CAMERA_HELPER=/bin/false OSMUND_FILES_HELPER=/bin/false OSMUND_INBOX_HELPER=/bin/false GTK_A11Y=none GSK_RENDERER=cairo GSETTINGS_BACKEND=memory DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent)
printf 'output HEADLESS-1 mode 1440x3120 scale 3\ndefault_border none\nxwayland disable\n' > "$d/sway.conf"
"${envs[@]}" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman "$(command -v "${SWAY:-sway}")" -c "$d/sway.conf" > "$d/sway.log" 2>&1 & pids+=($!)
w=; for _ in $(seq 400); do w="$(find "$d/run" -name 'wayland-*' ! -name '*.lock' -printf '%f')"; [[ -n "$w" ]] && break; sleep 0.05; done
envs+=(WAYLAND_DISPLAY="$w")
"${envs[@]}" "$shell" --enable-processes -p "$d/qs/phone-session.qml" > "$d/log" 2>&1 & pids+=($!)
ipc() { for _ in 1 2 3 4 5; do "${envs[@]}" "$shell" -p "$d/qs/phone-session.qml" "$@" 2>/dev/null && return; sleep 0.05; done; }
t() { ipc ipc call t "$@"; }
bad=0
ok() { echo "ok   $style: $1"; }
no() { echo "FAIL $style: $1"; bad=1; }
sees() { a=; for _ in $(seq 100); do a="$(t at)"; [[ "$a" == *"$2"* ]] && { ok "$1"; return; }; sleep 0.1; done; no "$1: wanted $2, got $a"; }
press() { ipc ai enable > /dev/null; r="$(ipc ai click "$1")"; ipc ai disable > /dev/null; [[ "$r" == *'"ok":true'* ]] || no "press $1: $r"; }
shot() { [[ -z "${PICTURES:-}" ]] && return; mkdir -p "$PICTURES"; sleep 0.6; "${envs[@]}" grim -s 1 "$PICTURES/$style-$1.png" || true; }
running() { pgrep -f "$d/lib/speech/ours" > /dev/null; }
sees "the session runs" '"locked"'
t open > /dev/null
"${envs[@]}" GDK_BACKEND=wayland zenity --entry --text x > "$d/typed" 2> /dev/null & box=$!; pids+=("$box")
sees "the key is offered in an ordinary box" '"shown":true,"talks":true'
shot key
press keyboard-talk
sees "it listens, and shows what it hears" 'See you at six outside'
shot listening
[[ "$(ipc ipc call assistant whereabouts)" == *'"listens":true'* ]] && ok "the assistant is told, so it says nothing now" || no "the assistant isn't told"
for end in "a call:call active:call" "the lock:lock true:lock false" "the keyboard going:away true:away false"; do
  IFS=: read -r name do undo <<< "$end"
  # shellcheck disable=SC2086
  t $do > /dev/null
  sees "$name ends it" '"talk":null'
  sleep 0.3; running && no "the engine still runs after $name"
  # shellcheck disable=SC2086
  if [[ $name == "a call" ]]; then t call "" > /dev/null; else t $undo > /dev/null; fi
  sees "and the keyboard is back" '"shown":true,"talks":true'
  press keyboard-talk; sees "and it can listen again" '"so_far":"See'
done
press keyboard-talk-stop; sees "Stop stops it" '"talk":null'
n="$(wc -l < "$d/engine")"; t call active > /dev/null; sleep 0.3
ipc ai enable > /dev/null; ipc ai click keyboard-talk > /dev/null || true; ipc ai disable > /dev/null; sleep 0.5
[[ "$(wc -l < "$d/engine")" == "$n" ]] && ok "it can't be started in a call" || no "it started in a call"
t call "" > /dev/null; sees "the call is over" '"talks":true'
press keyboard-talk; sees "it listens" '"so_far":"See'
press keyboard-talk-done; sees "Done ends it" '"talk":null'
sleep 0.5; press enter; for _ in $(seq 50); do [[ -s "$d/typed" ]] && break; sleep 0.1; done
[[ "$(cat "$d/typed")" == "See you at six." ]] && ok "and what was said is in the box" || no "the box has: $(cat "$d/typed")"
[[ $bad == 0 ]] && echo "OK: voice typing, $style" || tail -5 "$d/log"
exit $bad
