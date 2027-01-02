# Sourced by qml-smoke.sh (QML_SMOKE_EXTRA) after the steps ran; uses its ipc/expect helpers.
# AI Hub on your phone: off by default, and off for each phone; every change goes through osmund-hub-link
HUB="$T/home/hub-link-calls.log"
hstate() { ipc phonehub act state x | tr -d '\\'; }
rm -f "$T/home/hub-link-state.json"; ipc phonehub act refresh x >/dev/null; sleep 1.5
: > "$HUB"; d="$(ipc ui describe)"
expect "AI Hub on your phone is there and off" grep -q '"name":"AI Hub on your phone",[^}]*"checked":false' <<<"$d"
expect "no phone settings while it is off" bash -c '! grep -q "AI Hub for Zyxq" <<<"$0"' "$d"
ipc phonehub act toggle x >/dev/null; sleep 1.5; d="$(ipc ui describe)"
expect "turning it on asks osmund-hub-link on" grep -q '^\["on"\]' "$HUB"
expect "each phone has its own switch, off, with its name as plain text" grep -q '"name":"AI Hub for Zyxqa <b>phone</b>",[^}]*"checked":false' <<<"$d"
ipc phonehub act open 00000000000000aa >/dev/null; sleep 0.6; d="$(ipc ui describe)"
expect "read only is chosen at first" grep -q '"name":"Read only, chosen"' <<<"$d"
expect "nothing else is allowed at first" bash -c 'for n in "Threads without a project" "Answer .\"needs you.\""; do grep -q "\"name\":\"$n\",[^}]*\"checked\":false" <<<"$0" || exit 1; done' "$d"
ipc phonehub act phone "00000000000000aa add /" >/dev/null; sleep 1.2
expect "a folder that is too much is refused with the reason" grep -q 'too much to hand over' <<<"$(hstate)"
expect "no phone is ever given the folder itself" bash -c '! grep -q "Your folder\b" <<<"$0"' "$(ipc ui describe)"
python3 - "$T/home/phone-state.json" <<'PY'
import json, sys
s = json.load(open(sys.argv[1]))
s["pq"] = True
json.dump(s, open(sys.argv[1], "w"))
PY
ipc phone act refresh x >/dev/null; sleep 1.5
expect "quantum-safe only: it says why an OSmund phone can't pair" grep -q "OSmund can't be paired now" <<<"$(ipc ui describe)"
ipc panel close >/dev/null
