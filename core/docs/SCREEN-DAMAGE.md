# A screen that is broken in part

The user marks what is broken, and only that is lost: the marked shape is black, takes no input, and everything is laid out clear of it. Same file and same rules on the phone, Linux and Windows.

## The file

`~/.config/osmund/display-safe-areas.json`

```json
{
  "version": 2,
  "displays": [
    {
      "output": "eDP-1",
      "enabled": true,
      "mask_oled_black": true,
      "choice": "clear",
      "touch_works": false,
      "marked_on": { "width": 1536, "height": 960 },
      "insets": { "top": 0, "bottom": 0, "left": 0, "right": 0 },
      "dead_zones": [{ "x": 0, "y": 0, "width": 150, "height": 960 }]
    }
  ],
  "monitors": {
    "eDP-1": { "top": 0, "bottom": 0, "left": 150, "right": 0, "blackout_mask": true }
  }
}
```

- `displays` is what the user marked, one entry for each screen, in logical pixels from the top left of that screen.
- `monitors` is worked out from it: the margins of the good part. It is there for programs that only know margins. Never edit it on its own when `displays` has the same screen: `displays` wins.
- `marked_on` is the screen size at the time. Marks are scaled from it when the scale or resolution changes. If the screen has been turned, the whole screen is used until it is marked again.
- `trying` inside an entry is a trial: the same fields, plus `until` in unix seconds. It counts until then and not longer, even if it is still in the file, and it never changes `monitors`. An entry with `"only_trying": true` has nothing kept yet: ignore the rest of it.
- `enabled: false` keeps the marks and uses the whole screen.
- A file with only `monitors` still works. Fields a program doesn't know must be kept when it writes.
- Write to a temporary file and rename it.

## The rules

- Marks that touch are one piece: a `spot` (up to 48 by 48), a `line` or `upright` (up to 40 thick, across at least 90% of the screen), or a `patch`.
- `choice: "clear"`, the default: the screen keeps its size. A piece is cut off only when that gives up less than a tenth of the screen that still works. So a dead strip along an edge or a dead half goes, and a blot in the middle stays. All pieces that go share that tenth.
- `choice: "beside"`: only the largest rectangle with nothing broken in it is used. Spots still stay inside, unless they are cheap to cut. For a large area, and for apps, which can't be laid out round a hole. Offer it from about a quarter of the screen.
- What stays inside is in `kept`: one entry for each rectangle, with its `kind`, the number of its `piece`, and the box `round` the whole piece. Draw the rectangles black, above everything, and let no input through. Lay things out clear of them.
- Draw every kept piece black, but block input and the pointer only on a `patch`. A `spot` or a line lets a tap through, or one dead pixel would swallow it. Only a press that starts on a patch is dropped: a drag goes on across it and may end on it. The pointer jumps across in the direction it moves. Screenshots and recordings leave the pieces out.
- Something that must be reachable, such as Answer, Call 999, a PIN key or Stop, never lies under a piece, not even a spot of 10 or more. If it would, that page uses a part without it, and where there is none the piece lets taps through while that page is up. A piece that is nowhere near the buttons is no reason to give anything up. On the phone: `reaches` in `phone-session.qml`.
- If no part of at least 320 by 240 is left, the whole screen is used. On a screen taller than wide, a phone or a turned monitor, it is 320 by 400. With `clear`, patches may lie in that part as long as no more than a quarter of it is broken and none of them runs right across it; the smallest are left out of the count first.
- More than 256 marks are merged outwards, so that every one stays covered by at most 256 rectangles. Which ones is free: an implementation is checked for covering, not for the same rectangles.
- `line_choice` is the old name of `choice` and is still read.

## Using it

Rust: `osmund_core::ScreenDamageFile` reads and writes the file, and `good_part` gives the rectangle.

Any other implementation has to pass `core/crates/osmund-core/tests/screen-damage-cases.json`. A case without `screen` is a phone of 480 by 1040.

## Marking it

The same page everywhere (`panels/DamagePage.qml`): paint what is broken, try it, and say whether to keep it. Without an answer it goes back by itself after 15 seconds.

- Phone: "Damaged screen" in the quick settings; the side buttons answer when the screen can't be touched.
- Linux: "Damaged screen" in the quick panel, under the display. The shell draws the page (`overlays/ScreenDamage.qml`), and `osmund-screen-damage try | keep | back` does the rest, so the way back works without the shell. Enter tries and keeps, Escape closes and takes back, the arrow keys nudge the last mark.
- Windows: still the older page for the edges only, until it has `osmund-screen-damage`.

## Count the margins once

| Compositor | Bars and docks | Windows over the whole screen (`ExclusionMode.Ignore`) |
|---|---|---|
| Hyprland | the compositor moves them | add the margins themselves |
| `osmund-wm` today | the compositor moves them | add the margins themselves |
| `osmund-wm` with `goodPart` in `j/monitors` | nobody: the screen is the good part | nobody |
| `"applied_by": "system"` in the screen's `displays` entry | nobody: the screen is the good part | nobody |
| Sway (the phone), Windows | add the margins themselves | add the margins themselves |

`applied_by` is for a system that can shrink the picture itself. Whoever does that writes the field once the smaller picture is really there, and removes it before going back; without it the shell adds the margins.

In QML that is `DisplaySafeArea.barInsetsFor` for a bar and `insetsFor` for the rest. Measured on Hyprland 0.53.3: with 150 reserved on the left, a bar without a margin is at 150, and one with a margin of 150 is at 300.

A compositor that cuts the screen itself rounds the good part inwards to whole physical pixels, gives `kept` from the top left of the good part, and keeps the last good state when the file can't be read.

`touch_works` lets two swipes on the black part through: up for home and sideways for back. Never taps, and never while locked.
