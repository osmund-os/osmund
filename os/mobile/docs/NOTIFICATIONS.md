# Notifications

Apps and the phone's own parts tell you things in three places: a card that drops in at the top, a list in the pull-down, and a list on the lock screen.

## For the person with the phone

- **A card** stays for 6 seconds, or 12 if it matters. Tap it to open the app. Swipe it **up** and it waits in the list; swipe it **sideways** and it is gone. Its buttons are the app's.
- **The list** is in the pull-down, by app, newest first. "Clear all" empties it. In the iOS style, pull from the left or the middle for notifications and from the right for the switches. On half a screen they are two pages, with a button between them.
- **Lock screen**: Settings, Notifications. "App name" is the default: "2 messages", never who or what. "Everything" shows the words, but never a code to log in with. A tap asks for the PIN first.
- **Do not disturb**: in the pull-down and in Settings, with hours if you like. No cards, sound or vibration; everything waits in the list. Calls, alarms and timers come through. Flip it during the hours and your choice holds until they next begin or end.
- **Each app**: on, quiet (only in the list) or off. A dot on its icon at home says there is something to see.
- Silent is about sound only, and still silences the ringer, as before.

The list keeps at most 80, 20 for one app, for 7 days.

## How it works

- `crates/osmund-notify` is one program, started by the shell as `/usr/lib/osmund/notify watch`. It is `org.freedesktop.Notifications` on the session's bus, and writes `notifications.json` in the session's runtime folder for the shell. osmund-shell has a `NotificationServer` type, but nothing ever arrives in it. `panels/PhoneNotes.qml` reads the file; requests go in on stdin (`notify ask`), so no text is in the process list.
- **Capabilities**: `body`, `actions`, `persistence`, `icon-static`. Signals go only to the program that sent the notification. When an app's own time limit is over it is told so, and the words stay in the list without buttons. One marked `transient` goes.
- **Who sent it** (`src/who.rs`): the name an app gives counts only if the process that sent it, or one that started that, is the program its desktop file starts. Otherwise it is "An app called …", with settings of its own. None can pass for Messages, Phone, Clock, Files, Battery or OSmund AI, also not with letters that look alike. An app with no desktop file goes by the name it gives.
- **For a bridge** such as the Android sandbox: send over the standard interface with `desktop-entry` set, and let the `Exec` line of that desktop file name the program that sends.
- **The words** (`src/words.rs`) become plain text: known tags are taken out, entities are decoded once, and hidden letters, direction marks and piles of accents go. A title has at most 120 letters, a text 600. Pictures are decoded in memory-safe code with limits, made small and written again; a web address is never fetched.
- **The phone's own** are told by the session: unread texts, missed calls and alarms, files that arrive, a low battery, and an answer of OSmund AI. Each source says what it has now, and the service works out what is new. They used the line at the top before; that is now only used while the service is not there.
- **No card** over a call, an alarm, a question, the assistant or anything on the lock screen. It waits up to 30 seconds and is then only in the list. While the assistant works, the list is hidden from what it reads.
- **Sound**: two soft notes at the ringer's volume, never in a call. A text keeps the tone telephony plays; `texts-quiet` in the runtime folder tells telephony to leave it out. Vibration is one pulse from the keyboard's vibrator.
- **Nothing polls.** The service sleeps until an app, the shell or a due time wakes it, and ends with the shell.
- **Kept** in `~/.local/state/osmund/notifications` (folder 0700, files 0600), so a restart of the shell loses nothing. Only the log line "ready" and plain faults are logged, never a word of a notification. Settings are in `~/.config/osmund/notifications.json`.

`notify-send` on the phone is ours too (`notify send`). foot uses it, and `foot.ini` turns a terminal's bell into a notification while the terminal is out of sight. That is how Claude Code can say it is waiting.

## Limits

- **An app that is out of sight is frozen, so it can't send anything**, unless it plays sound, downloads, or is a terminal with a program in it. A chat app needs a way to keep running; `phone-apps` has none yet.
- A button pressed for a frozen app also brings that app to the front, or it would never hear it.
- The screen does not light up for a notification.
- Shared with the desktop's `NotifyCenter.qml`: the design tokens and controls. That one reads mako's history through `obuntu-notify-ctl`, which the phone doesn't have.

## Installing and testing

Put these on the phone together:

1. `osmund-notify` and `osmund-telephony` in `/usr/local/bin`
2. `rootfs-overlay/usr/local/bin/notify-send` in `/usr/local/bin`, and `rootfs-overlay/usr/lib/osmund/notify` in `/usr/lib/osmund`, both 0755
3. `rootfs-overlay/etc/osmund/mobile/foot.ini` in `/etc/osmund/mobile`
4. `core/ui/quickshell/` in `/usr/share/osmund/mobile/quickshell/`

        cargo test --manifest-path os/mobile/Cargo.toml -p osmund-notify      # uses a private dbus-daemon
        node os/mobile/tests/test-phone-notify.mjs <osmund-shell> <osmund-notify>     # SWAY=, PICTURES=, ONLY=

The tests run apart from the desktop they are started on: a home and a runtime folder of their own, no screen, and a bus that can start nothing (`apart` and `privateBus` in `tests/lib/phone-rig.mjs`). They refuse to run on the real runtime folder. Keep it so: an app on an ordinary bus starts portals, and those work on whatever folder and screen the bus was started with.
