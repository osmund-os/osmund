# How the camera app and osmund-camera talk

`/usr/lib/osmund/camera` starts `osmund-camera` (`build-osmund-mobile-os.sh --camera-bin`). `PhoneCamera.qml` uses it so:

| Run | For |
|---|---|
| `camera list` | Which lenses work now, whether the Camera switch is on, and why not: `{"lenses":[{"lens":"0.7x","ready":true}],"camera_allowed":true,"error":null}` |
| `camera serve --control --lens 0.7x` | Owns the camera while the app is open. One event a line |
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
| `{"event":"frame","path":...}` | A new live picture (PNG, in memory, a new name each time; the last six are kept) |
| `{"event":"photo","path":...}` | Saved |
| `{"event":"recording","path":...}` | The video really started |
| `{"event":"video","path":...,"seconds":...,"frames":...}` | Saved |
| `{"event":"error","message":...}` | Plain words to show. With `"stopped":true` it has ended |

The Camera switch is checked at the start, about every eight frames and before each photo. A video cut off by a flat
battery still opens: only its length is wrong.

## Wanted from osmund-shell

- **`Image { cache: false }`.** The shell keeps up to 512 decoded pictures by name. With the live picture that grows to
  about 390 MB before it is emptied (measured: 0.8 MB a picture). With `cache: false` honoured, `serve --sharp` (1008x754
  instead of 504x377) becomes affordable too.
- **`Image.fillMode`.** Pictures are stretched to the item. The live picture has the right shape already, so it is unseen.

## Not there

Flash, night, portrait and sound are not in the app, because nothing behind them exists. The old helper's `qr-scan`
command is gone with it; nothing used it (`mobile-wifi` has its own).
