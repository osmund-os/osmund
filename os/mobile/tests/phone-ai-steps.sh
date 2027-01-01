# SPDX-License-Identifier: MIT
# What test-phone-ai.sh does in the session. Sourced by it.
if [[ -n "${KEEP:-}" ]]; then t go ai > /dev/null; return 0; fi
ai() { ask "{\"cmd\":\"ai\",$1}"; }
first() { ai '"do":"list"' | grep -oE '"id":"[^"]*"' | head -1 | cut -d'"' -f4; }
card() { grep -oE '"id":[0-9]+' "$d/run/assistant.json" | head -1 | cut -d: -f2; }

# ---- With CHANGES=1: what a thread on the computer changed
if [[ -n "${CHANGES:-}" ]]; then
  h="${HALF:+half-}"; say() { echo "$1" > "$d/servers/changes"; sleep 0.3; }
  t go ai; sees "the computer is there" '"pc":"on"'
  [[ -n "${HALF:-}" ]] && { a="$(t at)"; a="${a#*\"tall\":}"; a="${a%%,*}"; (( a > 300 && a <= 520 )) && ok "it is on half a screen" || no "half a screen: it is $a high"; }
  press place-computer; sleep 0.5; press ai-row-1231-shed-roof; sleep 1.2; shot "${h}50-thread"
  press ai-chip-changes; sees "its changes are shown" '"step":"ready","id":"d1","apply":false,"discard":false'; shot "${h}51-look-only"
  say "d1"; t back; sees "Back puts them away" '"changes":""'
  # The switch on the computer ends the line, and the next one knows
  kill -0 "$pretendpid"; ask '{"cmd":"locked","on":false}' > /dev/null
  t go ""; sleep 1; t go ai
  for _ in $(seq 60); do press_quiet ai-chip-changes; [[ "$(t at)" == *'"apply":true'* ]] && break; t back; sleep 1; done
  sees "and now they can be applied" '"apply":true,"discard":true'; shot "${h}52-changes"
  press ai-change-0; sees "a file opens to its lines" '"lineCount":12'; shot "${h}53-file"
  press ai-tool-after; sees "and the next one" '"file":1'; press ai-back; sees "Back goes to the files" '"file":-1'; press ai-change-2; sees "words in it stay words" '"file":2'; shot "${h}54-words"; t back
  press ai-apply; sees "applying asks first" '"sure":"Apply these 3 changed files to shed'; shot "${h}55-sure"
  say "d2"; press confirm-yes; sees "other changes are shown, and nothing is applied" '"id":"d2","apply":true,"discard":true,"note":"The changes are different now'; shot "${h}56-different"
  say "runs"; press ai-tool-look; sees "one that can run something" '"id":"runs","apply":false,"discard":true'; shot "${h}57-runs"
  say "odd"; press ai-tool-look; sees "hidden signs" '"id":"odd"'; press ai-change-0; sleep 0.6; shot "${h}58-odd"; t back
  say "desk"; press ai-tool-look; sees "for the desk only" '"id":"desk","apply":false,"discard":true'; shot "${h}59-desk"
  press ai-discard; sees "discarding asks once" '"sure":"Throw these changes away'; press confirm-yes; sees "and then they are gone" '"changes":""'; shot "${h}60-gone"
  say "d3"; press_quiet ai-chip-changes; t go ""; sleep 0.5; t go ai; sleep 1.5; t back; t back; sees "the keyboard and Back are as elsewhere" '"page":"list"'
  return 0
fi
# ---- With PAIRED=1: the threads on a computer, and nothing else
if [[ -n "${PAIRED:-}" ]]; then
  t go ai; sees "a paired phone needs no setting up" '"page":"list"'
  press place-computer; sees "its threads are there" 'thread:Fix the failing test'; press ai-fold-1231-shed-roof; sees "as a tree" 'thread:Check the other rounding'; shot 30-computer
  press ai-row-1231-shed-roof; sees "one opens" '"rows":5'; press ai-chip-model; sleep 1; shot 31-accounts; t back
  t write "Thank you. Now the floor."; press ai-send; sees "a message goes there and comes back" 'The computer did: Thank you'; shot 32-answer
  kill "$pretendpid"; sees "it is told when the computer is gone" '"pc":"away"'
  t write "And the walls, when you are back"; press ai-send; sees "a message waits" '"last":"you"'; shot 33-waits 0.6
  press ai-unsend; sees "and can be taken back" '"box":"And the walls'
  t write ""; t back; sees "the copy is still readable" 'thread:Fix the failing test'; shot 34-away
  return 0
fi
# ---- With MEASURE=1: what a long answer costs. Words come every 12 ms, about as fast as they really do
if [[ -n "${MEASURE:-}" ]]; then
  ask '{"cmd":"key","value":"sk-ant-good-1234567890"}' > /dev/null; ask '{"cmd":"set","name":"ai","value":"claude-api"}' > /dev/null
  t go ai; sleep 1; service="$(pgrep -P "$shellpid" -f "assistant.* serve" | head -1)"
  used() { awk '{print int($1/1000000)}' "/proc/$1/schedstat"; }
  all() { local n=0 f; for f in /proc/"$1"/task/*/schedstat; do n=$((n + $(awk '{print int($1/1000000)}' "$f"))); done; echo "$n"; }
  press ai-new; t write "LONG 120 12"; press ai-send; sleep 1
  for n in 1 2 3; do a="$(all "$shellpid")"; b="$(all "$service")"; sleep 10; echo "     $style: seconds $((n * 10 - 10)) to $((n * 10)): shell $(($(all "$shellpid") - a)) ms, service $(($(all "$service") - b)) ms of 10000; rows $(t at | grep -oE '"rows":[0-9]+')"; done
  return 0
fi

# ---- With PLAN=1: Claude with the login on this phone, attachments through Files, and a home someone arranged
if [[ -n "${PLAN:-}" ]]; then
  sleep 1.5; [[ "$(t home)" == *"app:Phone@0,0,0"*"app:OSmund AI"* && "$(t home)" != *Terminal* && -s "$d/home/.config/osmund/home-came.json" ]] && ok "the icon is added to a home that was arranged" || no "no icon: $(t home)"
  t go ai; press ai-setup-plan; sees "the page for a plan" '"setup":"plan"'; sleep 1.5; shot 40-plan
  press ai-sign-in; sleep 0.5; grep -q "foot -c /etc/osmund/mobile/foot.ini -T Claude .*/.local/bin/claude auth login" "$d/calls" && ok "a terminal opens with Anthropic's own sign-in" || no "no sign-in: $(cat "$d/calls")"
  touch "$d/in"; t go ai; sleep 2; press ai-try; sees "signed in, it answers" '"step":"works"'; shot 41-plan-works
  press ai-setup-done; sees "a new thread" '"fresh":true'; press ai-attach; sleep 2; shot 42-chooser
  t pick "$d/home/Pictures/cat.png"; sees "a picture is attached" '"tray":1'; shot 43-attached 0.6
  t write "What is this?"; press ai-send; sees "and is asked about" '"state_":"done"'; shot 44-picture 0.8
  grep -q '"type":"image"' "$d/stdin" && ok "the picture went along" || no "no picture"
  return 0
fi
# ---- The first time
[[ "$(t home)" == *"app:OSmund AI"* ]] && ok "it has an icon on home" || no "no icon on home"
shot 01-home 1
t go ai; sees "the app opens with setting up" '"page":"setup"'; shot 02-setup
press ai-setup-key; press ai-key; sees "a key is typed in a box of its own" '"form":"key"'
t form sk-ant-wrong; press ai-form-yes; sees "a wrong key is found out" '"step":"failed"'; shot 03-wrong-key
press ai-key; t form sk-ant-good-1234567890; press ai-form-yes; sees "a good one gives a first answer" '"step":"works"'; shot 04-works
press ai-setup-done; sees "and then there is a new thread" '"fresh":true'
t back; shot 05-new

# ---- Talking
t write "SHOW me how a sourdough starter works"; press ai-send
sees "an answer comes in" '"state_":"running"'; shot 06-writing 0.9
sees "and ends" '"state_":"done"'; shot 07-answer 0.8
one="$(first)"
press ai-copy-code; sees "code is copied" '"hud":"Copied"'
press ai-chip-model; sleep 1; shot 08-models; press ai-model-claude-sonnet-5-6; t back; sees "another model midway" '"model":"Sonnet 5.6"'
press ai-tool-menu; sees "a menu for the thread" '"menu":"SHOW me'; shot 09-menu 0.3
press sheet-sub; t write "LONG 2 12"; press ai-send; sees "a sub-thread starts" '"hud":"Sub-thread started"'
for _ in $(seq 60); do [[ "$(ai "\"do\":\"show\",\"id\":\"$one\"" )" == *sub_thread_report* || "$(t at)" == *'"state_":"done"'* ]] && break; sleep 0.1; done
sleep 1; sees "and reports back" '"state_":"done"'; shot 10-report

# ---- Doing things on the phone
t write 'ACT {"action": "send_text", "target": "Mum", "text": "Running ten minutes late", "done": true}'; press ai-send
sees "a text waits for the card" '"sheet":true'; shot 11-card
ipc ai enable > /dev/null; [[ "$(ipc ai click assistant-yes)" == *target_not_found* ]] && ok "no program can press the card" || no "the card was pressed"; ipc ai disable > /dev/null
[[ ! -e "$d/asked" ]] && ok "nothing was sent yet" || no "sent before the yes"
ask "{\"cmd\":\"confirm\",\"id\":$(card),\"yes\":true}" > /dev/null; sees "after the yes the card is gone" '"sheet":false'
sleep 0.5; grep -q "ten minutes late" "$d/asked" && ok "and the text went" || no "the text did not go"; shot 12-done

# ---- Words picked elsewhere
t about "The boiler needs 1.4 bar. Ring 07700 900999 if it drops."; sees "picked words are ready to ask about" '"tray":1'; shot 13-about 0.5
t write "What does this mean?"; press ai-send; sees "and are asked about" '"state_":"done"'

# ---- A very long answer, and only what is in sight exists
t back; sees "back to the list" '"page":"list"'; press ai-new; t write "LONG 150 0"; press ai-send; sees "a very long answer" '"last":"foot"'
a="$(t at)"; [[ "$(grep -oE '"rows":[0-9]+' <<< "$a" | cut -d: -f2)" -gt 150 && "$a" == *'"slots":40'* ]] && ok "150 paragraphs, 40 slots" || no "$a"
t scroll 4000; shot 14-long 0.6
t write "CUT"; press ai-send; sees "a cut connection says so" '"last":"wrong"'; shot 15-cut

# ---- The list, rules, settings
press ai-chip-rules; shot 16-rules 0.4; t back; t go ""; t go ai
t back; sees "back once more" '"page":"list"'
sees "its sub-thread is under it" 'thread:LONG 2 12'; shot 17-list; press "ai-fold-$one"; sleep 0.5; [[ "$(t at)" != *'thread:LONG 2 12'* ]] && ok "and folds away" || no "it does not fold"
press ai-tool-settings; sees "settings" '"page":"settings"'; shot 18-settings; t back

# ---- An answer nobody is looking at, and a locked phone
ai "\"do\":\"open\",\"id\":\"$one\"" > /dev/null; t go ""; ai "\"do\":\"send\",\"id\":\"$one\",\"text\":\"LONG 1 5\"" > /dev/null
sees "an answer that is ready is told" '"hud":"OSmund AI:'; shot 19-ready 0.2
t lock true; sees "and is counted on the lock screen" '"waiting":"SHOW me'; shot 20-locked; t lock false
ai "\"do\":\"delete\",\"id\":\"$one\"" > /dev/null; grep -rqs "sourdough" "$d/home" "$d/run" && no "deleted words are still there" || ok "deleting leaves nothing"
