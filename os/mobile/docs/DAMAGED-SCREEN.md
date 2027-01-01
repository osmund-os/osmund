# A screen that is broken in part

Settings, Display, "Damaged screen". You mark what is broken, and the phone lives in the rest: status bar, home, panels, calls, lock screen and PIN, keyboard, volume, alarms, the assistant, and apps.

## For the person with the phone

- **Mark the damaged part** opens a page in one colour. Six test colours help to see the fault, and "Find" moves a white band slowly over black, down and then across. Paint the fault with a finger, in four sizes from fine to wide, or choose a half, a side, or "One-handed: lower half".
- **One dead pixel** has its own tool: touch near it, then move the point onto it with Left, Up, Down and Right, one step at a time. Size goes down to 2 points.
- **A thin line**, across or up and down, works the same way: touch where it is, then move it until it is covered.
- **What to lose:** "Just what is marked" keeps the rest of the screen. "All beside the good part" uses only the largest clean part; the page suggests it when a quarter or more is marked.
- **Try it** shows the result for 15 seconds. Without "Keep it", everything goes back.
- On the page, volume up is Try it, volume down moves the controls to the other end, and the power button cancels. In the 15 seconds, either volume button keeps it and the power button takes it back.
- **On and off** in one press: "Damaged screen" in the pull-down, or a side button set to "Use the good half" in Settings, Buttons. Holding both volume buttons for a second does the same, without having to see anything. All of these work on the lock screen. With nothing marked yet it uses the top half.
- The black part takes no taps. "Swipe on the black part" lets swipes there work: up for home, sideways for back. Never while the phone is locked.

## How it works

- The file is `~/.config/osmund/display-safe-areas.json`, in its `displays` form. What is marked is `dead_zones`; `enabled` is the switch; `choice` is `clear` or `beside`; `touch_works` is the swipes. A file that can't be read, or that leaves less than 320 by 400 points, means the whole screen.
- The rules are the same on every device: [SCREEN-DAMAGE.md](../../../core/docs/SCREEN-DAMAGE.md). A patch is black where it was painted and takes no tap; lists and apps have the whole screen. `reaches` in `phone-session.qml` says which pages need every button, and how far up from the bottom those are. Home keeps to the good part until its tiles can go round a patch.
- `theme/DisplaySafeArea.qml` holds the result. Every window in `phone-session.qml` has its margins (`top`, `bottom`, `left`, `right`). `low` says the part is too low for a usual layout, and `beside(y, height, least, most)` moves a block off a line. A new window needs the margins; `test-phone-session.py` checks that.
- Apps are kept in by the bars. Sway adds a bar's margin to the room it keeps, and two windows behind everything keep the sides free.
- Home has an arrangement of its own while only a part is used, so the usual one is never changed.
- The shell writes `ask.json` in its runtime folder while it asks something. `osmund-mobile-keys` then sends the side buttons to it. It only counts for a few seconds, so the power button always gets its job back.

## Limits

- An app can't be told about a mark: with "Just what is marked" it crosses the app. Choose "All beside the good part" for that.
- A line in the middle third doesn't move whole pages, only the clock, calls, alarms, the PIN pad and small windows. Lists can be scrolled past it.
- First-time setup and the camera program's own picture don't use any of this.

## Needs

osmund-shell with singletons (osmund-shell pull request 45) or newer. With an older one home and the call screen are drawn wrongly, so the shell program goes on the phone first.

Tests: `node os/mobile/tests/test-damaged-screen.mjs <osmund-shell>`, with `SWAY=` and `PICTURES=` if needed.
