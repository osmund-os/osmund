# The on-screen keyboard

One keyboard everywhere, all of it ours. `core/ui/quickshell/controls/TouchKeyboard.qml` draws the keys,
`KeyLink.qml` talks to `osmund-keys` (`os/mobile/crates/osmund-keys`, started by the shell as
`/usr/lib/osmund/keyboard`), and that types, guesses words and minds the clipboard.

- **What is typed into** comes from the compositor's input method protocol: text, email, web address, number, phone,
  password, terminal. It has no word for "search" or for what Enter should say, so in apps only a web address changes
  the Enter key; our own panels say it themselves.
- **Typing** is done with key presses from a virtual keyboard, not with the input method's own text. A busy program
  takes those two in apart from each other and mixes letters up; foot drops text that crosses its own messages; Firefox
  deletes from where its cursor was a moment ago. Text over 60 letters goes in whole.
- **The line between shell and typist** is `$XDG_RUNTIME_DIR/keyboard-queue.json` (numbered requests, emptied when done;
  the folder is private and in memory) and the typist's output. `keys.json` tells `osmund-mobile-keys` whether typing is
  wanted (`wanted`) and how much of the screen the keys cover (`covers`).
- **Words** are guessed on the phone from `data/` and from `~/.local/share/osmund/keyboard/learned.json` (0600). Nothing is
  guessed or learned in private boxes, addresses, numbers and terminals. Only letters typed since the cursor last moved are
  ever corrected. `osmund-keys forget` forgets it all.
- **Only boxes known to be ordinary** get suggestions, corrections and learning: one that has shown what was typed, or had text
  of its own. A program that never says what its box holds is typed into and nothing more. Firefox calls a password box that a page opens with plain text, and corrects itself only
  when the box is tapped again. One that answers with dots is private from then on. Its first letter may still be offered as a capital.
- **One-time codes**: `telephony` answers `{"cmd":"code","unlocked":true}` with the code and its age while the newest text is under
  five minutes old and has exactly one number that is plainly a code. The strip offers it in number and PIN boxes of apps. It is
  typed, never learned, kept or logged.
- **Emoji**: Unicode's list and words (`data/emoji`), searched by `osmund-keys`; recent ones are kept with the learned words, by
  the same rules. The emoji key shows once our engine can draw them (it measures one); `OSMUND_KEYBOARD_EMOJI=on` shows it anyway.
- **Swiping** (`src/swipe.rs`, off by default): the finger's way is compared with the way through each word's keys.
  `cargo run --release -p osmund-keys --example how-right` compares it with tapping, for a pretend finger.
- **Terminal keys** can be chosen and put in order in Settings (`terminal_keys` and `claude_keys`: two rows of names from
  `TermKeys.qml`, at most 11 each).
- **Vibration and sound**: `src/feel.rs`. Requests `down` (a key, as Settings says) and `buzz` (`ms`, `strength` in percent; from
  QML `Theme.keys.buzz(ms, strength)`), never more than 60 ms or 60 percent, and never two run together. `src/sys.rs` has the one
  kernel call. The click is as loud as the ringer, and Silent silences it.
- **Voice typing**: `src/talk.rs`. Requests `talk` (`on`) and `hush`; the state says `talks`, `talk` and `trouble`. The rules, and why a
  box has to show one letter first: [`SPEECH.md`](./SPEECH.md).
- **Clipboard**: `src/clip.rs`. Recent copies are in memory for an hour and never come from a private box.
- **Terminal keys** show for every terminal: a known app id, a desktop file with the TerminalEmulator category, a box that
  calls itself a terminal, or an app switched on in Settings. A window titled "Claude" gets Claude Code's keys.

Settings are in `~/.config/osmund/keyboard.json`: `size`, `hand`, `layout`, `digits`, `suggestions`, `correction`, `capitals`,
`full_stop`, `learning`, `terminals`, `vibration`, `strength`, `sound`, `swipe`, `terminal_keys`,
`claude_keys`.

    cargo build --release -p osmund-keys                       # in os/mobile
    python3 os/mobile/tests/test-keyboard.py                   # needs sway, foot, zenity, wl-clipboard; OSMUND_FIREFOX=… adds Firefox
    node os/mobile/tests/test-keyboard-letters.mjs
