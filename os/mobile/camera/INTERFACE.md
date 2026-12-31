# What the camera app uses

`osmund-camera serve` owns the camera while the app is open. It runs as the user (group `video`), reads one JSON command
a line and writes one JSON event a line. Closing its input ends it and stops the sensor.

    osmund-camera serve --lens 0.7x --live $XDG_RUNTIME_DIR/osmund-camera --photos ~/Pictures/OSmund

| Command | Effect |
|---|---|
| `{"do":"photo"}` (`"path"` optional) | Full-size JPEG. The live picture pauses for a second or two |
| `{"do":"record"}` / `{"do":"stop"}` | Video, 1008x754, AVI with JPEG frames, no sound |
| `{"do":"lens","lens":"1x"}` | Switches. If it can't, an `error` event says why and the lens on screen stays |
| `{"do":"ev","value":0.7}` | Brighter or darker, -3 to 3 |
| `{"do":"quit"}` | Ends; a running video is saved first |

| Event | Meaning |
|---|---|
| `{"event":"ready","lens":"0.7x"}` | Pictures follow |
| `{"event":"frame","path":...,"width":...,"height":...}` | A new live picture (PPM, three files in turn, in memory) |
| `{"event":"photo","path":...}` | Saved |
| `{"event":"recording","path":...}` | The video really started |
| `{"event":"video","path":...,"seconds":...,"frames":...}` | Saved |
| `{"event":"error","message":...}` | Plain words to show. With `"stopped":true` it has ended |

`osmund-camera list` says which lenses work now: `{"lenses":[{"lens":"0.7x","ready":true,...}],"camera_allowed":true}`.
The Camera switch is checked at the start, about every eight frames and before each photo.

## Changes PhoneCamera.qml needs

    property var lenses: []
    property int shown: 0
    Process {
        id: engine
        running: cam.visible && cam.cameraAllowed
        stdinEnabled: true
        command: ["osmund-camera", "serve", "--lens", "0.7x"]
        stdout: SplitParser {
            onRead: line => {
                const e = JSON.parse(line);
                if (e.event === "frame") { cam.shown = 1 - cam.shown; pictures.itemAt(cam.shown).source = "file://" + e.path; }
                else if (e.event === "ready") cam.lens = e.lens;
                else if (e.event === "recording") cam.recording = true;
                else if (e.event === "video") { cam.recording = false; cam.note = "Video saved"; }
                else if (e.event === "photo") cam.note = "Saved " + e.path.split("/").pop();
                else if (e.event === "error") cam.note = e.message;
            }
        }
    }
    // in `view`, under the grid lines; two, so one is always whole while the other loads
    Repeater {
        id: pictures
        model: 2
        Image { anchors.fill: parent; fillMode: Image.PreserveAspectCrop; cache: false; asynchronous: false; z: cam.shown === index ? 1 : 0 }
    }
    // shutter:  engine.write(JSON.stringify({do: "photo"}) + "\n")

This QML has not been run.

1. `found` must come from `osmund-camera list`, not from `/dev/video0` existing.
2. Show only the lenses `list` reports. Today that is 0.7x, and the default `lens` is 1x.
3. Flash, night and portrait do nothing in the engine: hide them. The timer belongs in the QML, counting down.
4. **`/usr/lib/osmund/camera` pretends.** `record-start` answers `"recording": true` and records nothing, so the app then
   says "Video saved". Its `status` lists HDR, 4K60 and other things that don't exist. Replace it when this lands.
