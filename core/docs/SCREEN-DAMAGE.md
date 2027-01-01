# A screen that is broken in part

The user marks what is broken. Everything else then lives in the largest rectangle with nothing broken in it, and the rest is black. Same file and same rules on the phone, Linux and Windows.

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
      "line_choice": "clear",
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
- `enabled: false` keeps the marks and uses the whole screen.
- A file with only `monitors` still works. Fields a program doesn't know must be kept when it writes.
- Write to a temporary file and rename it.

## The rules

- Broken pieces that touch count as one.
- A spot (up to 48 by 48) or a thin line (up to 40, across at least 90% of the screen) stays inside the good part and is listed as `kept`, for the layout to avoid. It is cut off instead when that costs less than a tenth of the good part.
- `line_choice: "beside"` gives up the smaller side of a line.
- If less than 320 by 240 (320 by 400 on a phone) would be left, the whole screen is used.

## Using it

Rust: `osmund_core::ScreenDamageFile` reads and writes the file, and `good_part` gives the rectangle.

Any other implementation has to pass `core/crates/osmund-core/tests/screen-damage-cases.json`. A case without `screen` is a phone of 480 by 1040.

**Count the margins once.** Either the compositor takes them off the area it gives to bars and windows, or the bar adds them itself. Not both.
