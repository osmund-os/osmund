# The everyday apps

Calculator, Notes, Calendar, Photos and Weather. Their pages are in `core/ui/quickshell/panels`; the work is done by small Rust programs of ours.

| App | Page | Program | What it keeps |
| --- | --- | --- | --- |
| Calculator | `PhoneCalculator.qml` | `osmund-everyday` | The last 200 sums, in `~/.local/share/osmund/calculator.json` |
| Notes | `PhoneNotebook.qml` | `osmund-everyday` | One file for each note in `~/Documents/Notes`. Only which are pinned is elsewhere (`notes.json`) |
| Calendar | `PhoneCalendar.qml`, `PhoneCalendarEdit.qml` | `osmund-everyday`, and `osmund-clock` for reminders | One `.ics` file for each event in `~/Documents/Calendar` |
| Photos | `PhonePhotos.qml`, `PhonePhotoEdit.qml`, `PhoneFileView.qml` | `osmund-files`, with Flea's engine for the Trash | Nothing. Small pictures are in the cache |
| Weather | `PhoneWeather.qml` | `osmund-everyday` | The places, in `weather.json`. See [WEATHER.md](./WEATHER.md) |

`/usr/lib/osmund/everyday ask` takes one request as JSON on its input and gives one answer, so nothing is ever in the process list. `everyday --help` lists the requests.

## One page at a time

`osmund-shell` stops making items at 16,384, without an error: what comes after is just not there. The session alone was at about 14,700. So:

- The everyday pages are made when they are opened, and one goes before the next one comes (`everyday` in `phone-session.qml`). A new app of ours belongs in `everydayApps` and the list of `Component`s beside it, not among the pages that are always there.
- A page can go before its answer comes. What must not be lost is asked for through `home/Everyday.qml`, which stays.
- A keyboard makes its keys only while it shows. That gave back about 1,700 items.

## Files of the person

- Written beside the old one, made safe on the disk, and then moved over it. A full disk or a flat battery leaves the old one. For their owner only (0600, folders 0700).
- A new file never replaces another: it gets a number.
- A note that something else wrote to in the meantime isn't overwritten: both are kept, and the page says so.
- Deleting puts things in the Trash, with Undo. In the calendar Undo also brings back one day of a repeated event.

## Calculator

Every number is a fraction of two whole numbers, so `0.1 + 0.2` is 0.3 and `1 ÷ 3 × 3` is 1. Only roots, logarithms and angles are rounded, and an exact root stays exact. `200 + 10%` is 220; `200 × 10%` is 20. Swipe over the keys for the scientific ones; when the page is wider than tall both are there.

## Notes

The first line is the title, and the file is named after it until someone names the file themselves. `- [ ]` and `- [x]` at the start of a line are boxes to tick, `- ` is a bullet. Anything else is text, as it stands. A note is at most 1 MB. The widget on home shows the note it was given, or else the one at the top of the list.

A word can be picked within one line, not across lines. "Copy all of it" takes the whole note.

## Calendar

- Times are kept as the clocks of a place show them, with the rules of that place in the file. So 09:00 every Thursday stays 09:00 when the clocks change, and a night shift ends at 07:00 on that night too.
- Repeats: `RRULE` with days, weeks, months and years, `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY`, `BYMONTHDAY`, `BYMONTH`, `BYSETPOS` and `WKST`, and `EXDATE`, `RDATE` and `RECURRENCE-ID`. With anything else only the first one shows, and the event says so.
- Bank holidays are worked out for England and Wales, Scotland, and Northern Ireland, with substitute days. Extra ones are made by proclamation and can't be worked out: those since 2011 are in `days.rs`, and a new one has to be added there.
- Reminders go to `osmund-clock` as a list (`clock ask`, `{"cmd": "reminders"}`), 60 days ahead, after each change, at the start, every six hours and when the time zone changes. They ring like an alarm.
- A file from somebody else is looked at first and added only when the person says so. Attachments, addresses of people and sounds are left out; nothing in it is ever fetched. At most 5 MB and 5,000 events.
- It does not do: inviting people, calendars on the web, changing "this and all later ones" (only deleting them), or more than one calendar with colours.

## Opening one at something

`openEveryday(page, what)` in `phone-session.qml` opens an everyday app at something in it. A page has `asked(what)` for that; `""` is just the page.

| Page | `what` |
| --- | --- |
| `photos` | The path of a picture. It opens large, with the others a swipe away. So a camera's small picture is `openEveryday("photos", path)` |
| `calendar` | The path of an `.ics` file. It is shown, and added only when the person says so |
| `notes` | The name of a note's file, or `new` |

## Photos

- It looks in Pictures, Videos, DCIM and Downloads. The date is the one in the file's name, or what the picture says, or the file's own.
- The page has the months and how many each has. Names come for what is near the screen, and small pictures only for what rests on it.
- Turning and cropping make a copy beside the picture, without what the camera wrote in it (so without a place).
- Videos open where Files opens them. The phone's own camera makes AVI files, whose first picture shows; **nothing on the phone can play those yet**.
- HEIC, AVIF and RAW pictures can't be shown yet.
- Two fingers make a picture bigger in Quickshell. `osmund-shell` passes on one finger only: there, tap twice and slide up or down without letting go.

## Build and test

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-everyday -p osmund-files -p osmund-clock --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-everyday
node os/mobile/tests/test-phone-everyday.mjs <osmund-shell> <osmund-everyday> [osmund-files] [flea]
```

They go to `/usr/local/bin` (`build-osmund-mobile-os.sh --everyday-bin`, `--files-bin`, `--clock-bin`).
