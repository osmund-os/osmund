#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# OSmund AI in the real phone session, with the real osmund-assistant, in a compositor nobody sees. Pretend AI
# servers, a pretend desktop, and stand-ins for everything that could reach hardware, a network or another app.
#   test-phone-ai.sh <osmund-shell> <osmund-assistant> <pretend> <osmund-text> [osmund|ios|android]
# CHANGES=1 looks at the changes of a thread on a computer (HALF=1: on half a screen). PAIRED=1 looks at the threads on a computer instead, MEASURE=1 at what a long answer
# costs, PLAN=1 at Claude with a plan and at attachments (FILES_HELPER and OSMUND_FLEA: osmund-files and flea). It needs sway and grim. PICTURES=folder keeps pictures. KEEP=1 leaves the session up and says where it is.
set -euo pipefail
shell="$(realpath "${1:?osmund-shell}")" bin="$(realpath "${2:?osmund-assistant}")" pretend="$(realpath "${3:?pretend}")" text="$(realpath "${4:?osmund-text}")" style="${5:-osmund}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
d="$(mktemp -d /tmp/pai.XXXXXX)"
pids=()
finish() { rc=$?; if [[ -n "${KEEP:-}" ]]; then echo "left at $d, as process group $$"; exit $rc; fi; for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true; pkill -f "$d/" 2>/dev/null || true; rm -rf "${d:?}"; exit $rc; }
trap finish EXIT
mkdir -p "$d/home/.config/osmund" "$d/home/Pictures" "$d/run" "$d/bin" "$d/lib" "$d/servers"; chmod 700 "$d/run"
cp -r "$here/core/ui/quickshell" "$d/qs"
# Helpers that reach hardware answer nothing here, on any machine
find "$d/qs" -name '*.qml' -exec sed -i "s|/usr/lib/osmund/|/nonexistent/|g" {} +
# What the test may ask the shell, besides what the assistant may
cat > "$d/probe" <<'Q'
    IpcHandler { target: "t"
        function go(p: string): void { root.panel = p; }
        function at(): string { return JSON.stringify(Object.assign({ panel: root.panel, hud: root.hudText, sheet: root.sheetShown, waiting: root.aiWaiting ? root.aiWaiting.title : "", sheetTitle: root.sheet ? root.sheet.title : "" }, aiPanel.probe())); }
        function write(w: string): void { aiPanel.fill(w); }
        function form(w: string): void { aiPanel.fillForm(w); }
        function about(w: string): void { root.wordsAct({ id: "ask", value: w }); }
        function em(c: string): string { return JSON.stringify(["r","b","m"].map(f => Theme.words.em(f, c))); }
        function pick(p: string): void { aiPanel.pick(p); }
        function home(): string { return home.describe(); }
        function lock(on: bool): void { root.locked = on; }
        function back(): void { root.goBack(); }
        function scroll(y: int): void { aiPanel.scrollTo(y); }
    }
Q
sed -i "/^    id: root$/r $d/probe" "$d/qs/phone-session.qml"
cat > "$d/probe" <<'Q'
    function probe() { return { tall: Math.round(app.height), page: app.page, id: link.head.id, state_: link.head.state || "", remote: app.remote, pc: link.pc.state, rows: talk.count, high: Math.round(talk.total), slots: talk.slots, follows: talk.follows, picking: app.picking, box: box.text, changes: changes.thread, chg: link.changes ? { step: link.changes.step, id: link.changes.id, apply: link.changes.apply, discard: link.changes.discard, note: link.changes.note, why: link.changes.why } : null, file: changes.file, lineCount: changes.lineCount, menu: app.sheet ? app.sheet.title : "", sure: app.sure ? app.sure.words : "", form: form.ask ? form.ask.id : "", setup: setup.step, step: setup.now.step, last: talk.count > 0 ? (talk.rows[talk.count - 1].k) : "", model: app.modelName, listed: threads.rows.map(r => r.k + ":" + r.title), tray: link.tray.files.length, fresh: app.fresh, text: talk.count > 1 ? JSON.stringify(talk.rows[talk.count - 2]).slice(0, 200) : "" }; }
    function fill(w) { box.text = w; }
    function pick(p) { files.chosen([p]); }
    function fillForm(w) { form.fill(w); }
    function scrollTo(y) { talk.follows = false; talk.scrollTo(y); }
Q
sed -i "/^    id: app$/r $d/probe" "$d/qs/panels/PhoneAi.qml"
sed -i "s|^    id: form$|&\n    function fill(w) { if (form.many) box.text = w; else { one.clear(); one.insert(w); } }|" "$d/qs/panels/PhoneAiForm.qml"
sed -i "s|^    id: list$|&\n    function scrollTo(y) { flick.contentY = y; }|" "$d/qs/panels/PhoneAiRows.qml"
printf '{"layout":"%s"}' "$style" > "$d/home/.config/osmund/mobile-layout.json"
[[ $style == ios ]] && echo light > "$d/home/.config/osmund/look" || echo dark > "$d/home/.config/osmund/look"
for n in swaymsg systemctl sudo pkill udisksctl xdg-open firefox nmcli foot; do printf '#!/bin/sh\necho "%s $*" >> %s/calls\nexit 1\n' "$n" "$d" > "$d/bin/$n"; done
cat > "$d/bin/tailscale" <<H
#!/bin/sh
echo '{"BackendState":"Running","Self":{"UserID":1},"Peer":{"a":{"UserID":1,"HostName":"desk","Online":true,"OS":"linux","TailscaleIPs":["127.0.0.1"]},"b":{"UserID":1,"HostName":"old-laptop","Online":false,"OS":"linux","TailscaleIPs":["127.0.0.2"]}}}'
H
cat > "$d/lib/telephony" <<H
#!/bin/sh
read -r q
case "\$q" in *contacts*) echo '{"ok":true,"contacts":[{"name":"Mum","numbers":[{"label":"Mobile","number":"+447700900123","show":"07700 900123"}]}]}' ;; *) echo "\$q" >> "$d/asked"; echo '{"ok":true,"message":{"state":"sent"}}' ;; esac
H
printf '#!/bin/sh\nread -r q\necho "$q" >> %s/asked\necho "{\\"ok\\":true}"\n' "$d" > "$d/lib/clock"
chmod +x "$d/bin/"* "$d/lib/"*
if [[ -n "${PLAN:-}" ]]; then
  mkdir -p "$d/home/.local/bin"; cp "$here/core/brand/wallpapers/phone-ios-light.png" "$d/home/Pictures/cat.png"
  echo '{"schema":"osmund.home-grid/v1","phone":{"screens":{"'"$style"'":{"items":[{"kind":"app","id":"dialer","page":0,"x":0,"y":0,"w":1,"h":1,"key":"a1"}]}}}}' > "$d/home/.config/osmund/home-grid.json"
  cat > "$d/home/.local/bin/claude" <<H
#!/bin/sh
if [ "\$1" = auth ]; then [ -e "$d/in" ] && echo '{"loggedIn": true}' || echo '{"loggedIn": false}'; exit; fi
cat > "$d/stdin"
echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello from your plan."}}}'
echo '{"type":"result","is_error":false,"result":"Hello from your plan."}'
H
  chmod +x "$d/home/.local/bin/claude"
fi
if [[ -n "${CHANGES:-}" ]]; then
  echo "d1 look" > "$d/servers/changes"; PAIRED=1
  [[ -n "${HALF:-}" ]] && printf '{"version":2,"displays":[{"output":"HEADLESS-1","enabled":true,"insets":{},"dead_zones":[{"x":0,"y":520,"width":480,"height":520}]}]}' > "$d/home/.config/osmund/display-safe-areas.json"
fi
"$pretend" "$d/servers" & pids+=($!); pretendpid=$!
for _ in $(seq 1200); do [[ -s "$d/servers/port" ]] && break; sleep 0.05; done
[[ -n "${PAIRED:-}" ]] && cp "$d/servers/config/osmund/hub-link.json" "$d/home/.config/osmund/"
port="$(cat "$d/servers/port")"
envs=(env -i PATH="$d/bin:/usr/bin:/bin" HOME="$d/home" USER=nobody XDG_RUNTIME_DIR="$d/run" LANG=en_GB.UTF-8 OSMUND_FORM=phone OSMUND_PHONE_VIEW=home OSMUND_SHELL_DISPLAY=direct
  OSMUND_BRAND_DIR="$here/core/brand" OSMUND_ASSISTANT_HELPER="$bin" OSMUND_HELPERS="$d/lib" OSMUND_TEXT_HELPER="$text" OSMUND_AI_PORTS="$port" OSMUND_AI_LINK_PORT="$(cat "$d/servers/link-port")"
  OSMUND_ASSISTANT_API="http://127.0.0.1:$port/v1/messages" OSMUND_TELEPHONY_HELPER=/bin/false OSMUND_CLOCK_HELPER=/bin/false OSMUND_CAMERA_HELPER=/bin/false OSMUND_FILES_HELPER="${FILES_HELPER:-/bin/false}" OSMUND_INBOX_HELPER=/bin/false OSMUND_FLEA="${OSMUND_FLEA:-/bin/false}" OSMUND_FILES_ROOT="$d/servers")
printf 'output HEADLESS-1 mode 1440x3120 scale 3\nxwayland disable\n' > "$d/sway.conf"
"${envs[@]}" LD_LIBRARY_PATH="${SWAY_LIBS:-}" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman "$(command -v "${SWAY:-sway}")" -c "$d/sway.conf" > "$d/sway.log" 2>&1 & pids+=($!)
for _ in $(seq 1200); do w="$(find "$d/run" -name 'wayland-*' ! -name '*.lock' -printf '%f')"; [[ -n "$w" ]] && break; sleep 0.05; done
envs+=(WAYLAND_DISPLAY="$w")
"${envs[@]}" "$shell" --enable-processes -p "$d/qs/phone-session.qml" > "$d/log" 2>&1 & pids+=($!); shellpid=$!
printf '%q ' "${envs[@]}" > "$d/env"
ipc() { for _ in 1 2 3 4 5; do "${envs[@]}" "$shell" -p "$d/qs/phone-session.qml" "$@" 2>/dev/null && return; sleep 0.05; done; }
t() { ipc ipc call t "$@"; }
ask() { echo "$1" | "${envs[@]}" "$bin" ask; }
bad=0
ok() { echo "ok   $style: $1"; }
no() { echo "FAIL $style: $1"; bad=1; }
# Waits until what the page says has these words
sees() { for _ in $(seq 80); do a="$(t at)"; [[ "$a" == *"$2"* ]] && { ok "$1"; return; }; sleep 0.1; done; no "$1: wanted $2, got $a"; }
# A press on something by its name, as a screen reader does it
press() { ipc ai enable > /dev/null; r="$(ipc ai click "$1")"; ipc ai disable > /dev/null; [[ "$r" == *'"ok":true'* ]] || no "press $1: $r"; }
press_quiet() { ipc ai enable > /dev/null; ipc ai click "$1" > /dev/null; ipc ai disable > /dev/null; }
shot() { [[ -z "${PICTURES:-}" ]] && return; mkdir -p "$PICTURES"; sleep "${2:-0.5}"; for _ in 1 2 3 4 5 6; do "${envs[@]}" grim -s "${SCALE:-1}" "$PICTURES/$style-$1.png" 2>/dev/null && return; sleep 0.1; done; }
for _ in $(seq 600); do [[ "$(t at)" == *'"panel":""'* ]] && break; sleep 0.1; done
# The shell may be up before the assistant listens
for _ in $(seq 300); do ask '{"cmd":"locked","on":false}' > /dev/null 2>&1 && break; sleep 0.1; done
source "$here/os/mobile/tests/phone-ai-steps.sh"
[[ $bad == 0 ]] && echo "OK: OSmund AI, $style"
exit $bad
