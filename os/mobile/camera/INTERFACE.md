# How the camera app and osmund-camera talk

`/usr/lib/osmund/camera` starts `osmund-camera` (`build-osmund-mobile-os.sh --camera-bin`). `PhoneCamera.qml` uses it so:

| Run | For |
|---|---|
| `camera list` | Which lenses work now, whether the Camera switch is on, and why not: `{"lenses":[{"lens":"0.7x","ready":true}],"camera_allowed":true,"error":null}` |
| `camera serve --control --lens 0.7x [--with SETTINGS] [--timing]` | Owns the camera while the app is open. One event a line. `--with` sets any `tell` settings at start; `--timing` logs frame pacing every two seconds |
| the same with `--live-file $XDG_RUNTIME_DIR/osmund-camera.frame` | The live picture goes into that one file: see below |
| `camera tell photo` | A full-size JPEG, developed in the background so the live picture never waits. During video, snaps a still without stopping the recording |
| `camera tell record`, `tell stop` | Video: 1080p or 720p at 30 or 24 fps, AVI with JPEG frames packed on worker threads, no sound yet |
| `camera tell lens 1x`, `tell ev 0.7`, `tell zoom 2.0` | Another lens; brighter or darker (-3 to 3); digital zoom (1 to 4.3) |
| `camera tell ratio 4:3 \| 16:9 \| 1:1`, `tell mode photo \| video`, `tell film 1080p30 \| 1080p24 \| 720p30 \| 720p24` | Photo aspect ratio, camera mode, and video size/frame rate |
| `camera tell flash off \| on \| auto`, `tell torch on \| off`, `tell lock on \| off`, `tell meter X Y \| auto` | Flash, video light, AE/AWB lock, and tap-to-meter (0 to 1 across and down) |
| `camera tell size 1440x1920` | The live picture in exactly this size, from the next one on. Only with `--live-file` |
| `camera tell quit` | Ends it. A running video is saved first, and pending photos finish developing |

`tell` reaches the running camera through a socket in the user's own runtime folder: the phone's shell can't write to a
program it has started. Without `--control`, `serve` takes the same commands as JSON lines on its input
(`{"do":"lens","lens":"1x"}`) and ends when the input closes.

| Event | Meaning |
|---|---|
| `{"event":"lenses","lenses":[...],"torch":true,"last":{...}}` | Sent first at startup: available lenses, torch availability, and last saved photo thumbnail |
| `{"event":"ready","lens":"0.7x"}` | Pictures follow |
| `{"event":"frame","path":...}` | A new live picture (PNG, in memory, a new name each time; the last six are kept). Not with `--live-file` |
| `{"event":"live","path":...,"after_ms":...}` | With `--live-file`, instead of all the `frame` events: the first picture is in the file. Again after each photo or change of lens |
| `{"event":"shutter","photo":1,...}` | Sensor caught the photo; live view resumes immediately while it develops in the background |
| `{"event":"caught","photo":1,"small":...}` | Quick small PNG preview ready for the corner thumbnail |
| `{"event":"photo","photo":1,"path":...,"small":...}` | Full-size JPEG saved |
| `{"event":"recording","path":...,"width":...,"height":...}` | The video really started |
| `{"event":"video","path":...,"seconds":...,"frames":...,"missed":...}` | Saved |
| `{"event":"light","dark":true}` | Scene crossed the auto-flash threshold |
| `{"event":"pace",...}` | Frame pacing summary every two seconds when `--timing` is set |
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

The picture is upright and comes at up to 30 a second. For a front camera it is mirrored; saved photos and videos never
are.

**Size.** As it is made, it is 754x1008 for the ultrawide. `--live-size WxH`, or `tell size WxH` while it runs, gives exactly
that size instead: cropped around the middle to that shape, never stretched, then scaled smoothly. From 16x16 to
1440x1920 pixels in all, no side over 1920. A refused size gives an `error` event, and it goes on as before. The app asks
for `Image.pixelWidth` x `pixelHeight` as soon as the shell offers them, and again 0.15 s after they last changed;
`liveShare: 2` in `PhoneCamera.qml` asks for exactly half. A larger size adds no detail: the live picture has 754x1008
real dots. It only saves the shell the scaling. At 1440x1920 the file takes 44 MB of memory; smaller places it had
before are given back after a few pictures. Videos keep their own size.

**Cores.** `osmund-camera` keeps itself off the slowest kind of core (`src/cores.rs`, from `cpu_capacity`, or the highest clock
where that is equal), and never uses cores it wasn't given. Work is handed out in small pieces to whichever thread is
free. A live picture uses two threads; after three pictures that took over 24 ms, four until the next photo or lens.

Cost of one picture from raw bytes to the finished file:

| Size | Laptop, 2 threads: start to end | processor | Laptop, 4 threads: start to end | processor |
|---|---|---|---|---|
| 754x1008 | 9.7 ms | 14.1 ms | 8.1 ms | 16.0 ms |
| 720x960 | 12.3 ms | 19.2 ms | 9.1 ms | 19.9 ms |
| 1440x1920 | 16.9 ms | 26.3 ms | 16.0 ms | 37.3 ms |

The laptop (i7-13850HX, clock held at 2.1 GHz) was busy with other work, so take these as a comparison between sizes.
On the phone, before two threads and sizes were there: 13.9 ms and 19.6 ms of processor for 754x1008 with four
threads on the large cores, against 32.7 ms and 54 ms over all eight. `osmund-camera-speed` measures all sizes with one to
four threads.

## Not there

Night mode, portrait and sound are not in the app, because nothing behind them exists. The old helper's `qr-scan`
command is gone with it; nothing used it (`mobile-wifi` has its own).
