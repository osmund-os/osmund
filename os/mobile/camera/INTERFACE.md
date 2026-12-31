# How the camera app and osmund-camera talk

`/usr/lib/osmund/camera` starts `osmund-camera` (`build-osmund-mobile-os.sh --camera-bin`). `PhoneCamera.qml` uses it so:

| Run | For |
|---|---|
| `camera list` | Which lenses work now, whether the Camera switch is on, and why not: `{"lenses":[{"lens":"0.7x","ready":true}],"camera_allowed":true,"error":null}` |
| `camera serve --control --lens 0.7x` | Owns the camera while the app is open. One event a line |
| the same with `--live-file $XDG_RUNTIME_DIR/osmund-camera.frame` | The live picture goes into that one file: see below |
| `camera tell photo` | A full-size JPEG. The live picture pauses for a second or two |
| `camera tell record`, `tell stop` | Video: 1008x754, AVI with JPEG frames, no sound yet |
| `camera tell lens 1x`, `tell ev 0.7` | Another lens; brighter or darker, -3 to 3 |
| `camera tell quit` | Ends it. A running video is saved first |

`tell` reaches the running camera through a socket in the user's own runtime folder: the phone's shell can't write to a
program it has started. Without `--control`, `serve` takes the same commands as JSON lines on its input
(`{"do":"lens","lens":"1x"}`) and ends when the input closes.

| Event | Meaning |
|---|---|
| `{"event":"ready","lens":"0.7x"}` | Pictures follow |
| `{"event":"frame","path":...}` | A new live picture (PNG, in memory, a new name each time; the last six are kept). Not with `--live-file` |
| `{"event":"live","path":...}` | With `--live-file`, instead of all the `frame` events: the first picture is in the file. Again after each photo or change of lens |
| `{"event":"photo","path":...}` | Saved |
| `{"event":"recording","path":...}` | The video really started |
| `{"event":"video","path":...,"seconds":...,"frames":...}` | Saved |
| `{"event":"error","message":...}` | Plain words to show. With `"stopped":true` it has ended |

The Camera switch is checked at the start, about every eight frames and before each photo. A video cut off by a flat
battery still opens: only its length is wrong.

## The live picture in one file

Agreed with `osmund-shell`. `PhoneCamera.qml` uses it when `OSMUND_CAMERA_LIVE=frame` is set. **Once the phone's shell can
show it, set `oneFile` there to true** and take the PNG way out.

    Image { source: "frame://" + Quickshell.env("XDG_RUNTIME_DIR") + "/osmund-camera.frame"; fillMode: Image.PreserveAspectCrop }

`Image.stale` is true when no new picture came for two seconds, or none yet. The app then covers the old picture and says
that it has stopped, but not during a photo or a change of lens, where a gap is normal.

A plain file in memory, mode 0600, never a link. The first 64 bytes, little-endian:

| At | What |
|---|---|
| 0 | `OSFRAME1` |
| 8, 12, 16 | u32 width, height, bytes in a row |
| 20 | u32 format: 0 is B, G, R and a spare byte; 1 is R, G, B. `osmund-camera` writes 0 |
| 24 | u64 number: one more for each finished picture; 0 means none yet |
| 32 | u32 where this picture's pixels begin, 64 or more |
| 36 | zeros |

**Reading:** header, pixels, header again. Throw the picture away if the number has moved by two or more. On ARM put an
acquire fence between the pixels and the second header, or the processor may read them the other way round.

**Writing** (`src/frame.rs`): pixels into the next of four places, then the whole header in one `pwrite`. Three were
agreed as the least; four, because a header read while it is written can be half old. With three, a new number with the
old place would slip through the reader's rule. The number does not begin at 1: each run starts at the time in
milliseconds, so no reader can mistake one run for another. A new picture size goes through "none yet" for an instant.

When the camera closes, the number becomes 0 and the pixels are wiped, which also gives their memory back (12 MB). The
file stays, with its size. A camera that was killed leaves its last picture until the next one starts.

The picture is upright, 754x1008 for the ultrawide, at up to 30 a second. For a front camera it is mirrored; saved
photos and videos never are.

Cost on the laptop (Core i7-13850HX), from raw bytes to the finished file: about 12 ms on one core. With the usual four threads
it is ready sooner, about 10 ms, for about 18 ms of processor time. `cargo run --release --example speed` measures it; the phone hasn't.

## Not there

Flash, night, portrait and sound are not in the app, because nothing behind them exists. The old helper's `qr-scan`
command is gone with it; nothing used it (`mobile-wifi` has its own).
