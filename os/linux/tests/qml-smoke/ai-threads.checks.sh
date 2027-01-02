# Sourced by qml-smoke.sh (QML_SMOKE_EXTRA) after the steps ran; uses its ipc/expect helpers.
CALLS="$T/home/threads-calls.log"
# What is on screen once this name is there (a busy machine gets a few seconds)
shows() { local o _; for _ in $(seq 12); do o="$(ipc ui describe)"; grep -qF "$1" <<<"$o" && break; sleep 0.5; done; printf %s "$o"; }
ipc aihub open threads >/dev/null; ipc aihub thread rel >/dev/null; sleep 1.5
ipc aithreads act rules x >/dev/null
d="$(shows "Rules for This thread, set")"
expect "the rules that apply are counted in the thread" grep -q '"name":"Rules for the AI"' <<<"$d"
expect "each scope can be picked, and says it is set" bash -c 'grep -q "Rules for Everything, set" <<<"$0" && grep -q "Rules for Group: Release 2.1, set" <<<"$0" && grep -q "Rules for This thread, set" <<<"$0"' "$d"
ipc aithreads act saverules "Say <i>moo</i>; \$(id)" >/dev/null; sleep 1.2
expect "saving sends the words on standard input" grep -qF 'Say <i>moo</i>; $(id)' "$T/home/rules-set.txt"
expect "and for this thread" grep -q '"rules", "--json", "--set=-", "rel"' "$CALLS"
ipc aithreads act attach x >/dev/null; sleep 0.8; ipc aithreads act selection x >/dev/null
d="$(shows "Remove attachment notes.md")"
expect "picked files wait above the message, each with a way to take it off" bash -c 'grep -q "Remove attachment a shot.png" <<<"$0" && grep -q "Remove attachment notes.md" <<<"$0"' "$d"
ipc aithreads act send "look at these" >/dev/null; sleep 1
expect "they go with the message" grep -qF '"--attach", "/home/demo/a shot.png", "--attach", "/home/demo/notes.md", "--selection", "def login' "$CALLS"
expect "and are gone after it" bash -c '! grep -q "Remove attachment" <<<"$0"' "$(ipc ui describe)"
ipc aihub close >/dev/null
