# Files

The Files app on the phone. The page is ours (`core/ui/quickshell/panels/PhoneFiles.qml`), the engine is Flea's, and a small Rust program of ours, `crates/osmund-files`, stands between them.

```
PhoneFiles.qml  --one request at a time, on stdin-->  files ask  --socket-->  files serve  --JSON lines-->  flea --backend
                <------------------ events, one line of JSON each ----------------'
```

## Why there is a program in between

- The shell gives a program its input once and then closes it. Flea's engine ends when its input closes, so the page can't talk to it directly.
- The shell reads only PNG. `osmund-files` decodes JPEG, PNG, WebP, GIF and BMP in memory-safe code and hands over what fits the screen.
- Flea makes thumbnails only inside `bwrap`, and looks into the Trash only through GNOME's `gvfs`. The phone needs neither: `osmund-files` does both itself. Putting things in the Trash, and Undo, are Flea's.
- Row numbers mean nothing once a folder has changed. `osmund-files` takes rows only for the listing they belong to, and always gives Flea whole paths.

It starts when Files opens and leaves 30 seconds after it closes, unless something is still being copied. Its socket is in `$XDG_RUNTIME_DIR`, for its owner only. No file name is ever in the process list.

## What it does not do

- Videos, PDFs and web pages open in Firefox. HEIC, AVIF, TIFF and camera RAW pictures can't be shown yet, and it says so.
- A picture gets bigger with a double tap, not with two fingers: the shell passes on one finger only.
- MP3, Ogg and FLAC play and pause, but only WAV (call recordings are WAV) can go to another place in the sound.
- There is no unpacking of archives.
- Folders that belong to the system stay shut until "Show system files" is on, in the settings of Files. The phone's own partitions are never listed.

## Flea and its licence

Flea is by GM (github.com/thisisgm/flea) under the **MIT licence**; we use our fork, github.com/osmund-os/flea. We may ship it, changed or not, also in something that is sold, as long as its copyright notice and licence text go with it. What is built into it is under MIT, Apache-2.0, BSD, ISC, Zlib, CC0, Unicode-3.0 and, for the fonts of its window, OFL-1.1. None of these asks us to publish our own code. Their notices are in `THIRD-PARTY-LICENSES.txt`.

An image takes only the engine: `/usr/bin/flea` as `/usr/lib/osmund/flea`, and both texts in `/usr/share/doc/osmund-flea/`. Flea's window (`flea-gui`), AirDrop, its services and its desktop file are left out.

## Build and test

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-files --release --target aarch64-unknown-linux-musl
OSMUND_FLEA_TEST=/usr/bin/flea cargo test --manifest-path os/mobile/Cargo.toml -p osmund-files
os/mobile/tests/test-phone-files.py <osmund-shell> <osmund-files> <flea>
```

Without `OSMUND_FLEA_TEST` the tests that need a real Flea are skipped; the ones about late and wrong answers use a pretend one. `test-phone-files.py` needs sway and ffmpeg.

`build-osmund-mobile-os.sh --files-bin <osmund-files> --flea-deb <flea_arm64.deb>` puts both into an image. The packages it needs are `shared-mime-info` (what kind a file is) and `udisks2` (cards and USB drives).

## Choosing a file, for other panels

```qml
PhoneFiles {
    service: "chooser"                          // small letters; its own service, so Files itself isn't disturbed
    choosing: ({ title: "Choose a picture", kinds: ["picture"], many: false })
    onChosen: paths => use(paths)
    onCloseRequested: putAway()                 // Back at the start page
}
```

`kinds` are the words `osmund-files` has for files: `picture`, `photo` (can't be shown), `sound`, `video`, `film`, `text`, `pdf`, `web`, `archive`, `file`. Leave it out for any file. Set `choosing` again for a new question. A path whose name isn't proper text carries a mark (see `names.rs`): hand it back to `osmund-files`, or refuse it.

## The browser's file dialog

Firefox asks `xdg-desktop-portal` when `widget.use-xdg-desktop-portal.file-picker` is 1. To answer with this chooser we need:

1. The packages `xdg-desktop-portal` and, as it insists on them, its `pipewire` parts (already here). It must run on the session's own D-Bus, with `XDG_CURRENT_DESKTOP=OSmund`, which the session sets already.
2. A backend: a program with the bus name `org.freedesktop.impl.portal.desktop.osmund` that offers `org.freedesktop.impl.portal.FileChooser` at `/org/freedesktop/portal/desktop`, with three methods:
   - `OpenFile(o handle, s app_id, s parent_window, s title, a{sv} options) -> (u response, a{sv} results)`. Of the options we need `multiple`, `directory`, `filters`, `current_filter` and `accept_label`. The results are `uris` (`as`, `file://`, percent-encoded) and `current_filter`. The response is 0 for done, 1 for put away, 2 for anything else.
   - `SaveFile`, with `current_name` and `current_folder` too. This needs a "save here" way of the chooser, which it doesn't have yet: a folder, a name, and a question when the name is taken.
   - `SaveFiles`, with the names in `files`.
   It also has to put up an `org.freedesktop.impl.portal.Request` at `handle`, whose `Close` puts the chooser away.
3. Two files: `/usr/share/xdg-desktop-portal/portals/osmund.portal` (`DBusName`, `Interfaces`, `UseIn=OSmund`) and `/usr/share/xdg-desktop-portal/osmund-portals.conf` with `default=osmund`; and a D-Bus service file for the backend.
4. A way for the backend to open the chooser in the shell and hear the answer: an `IpcHandler` to ask, and a socket for the answer. It must refuse while the phone is locked.
5. Kinds by MIME type and pattern, since `filters` come as those and not as our words. `apps.rs` has the lookup.

Two warnings. `xdg-desktop-portal` keeps a FUSE mount in `$XDG_RUNTIME_DIR/doc`, so a test needs a runtime folder of its own. And only apps in a sandbox are held to what was chosen; Firefox as a Debian package can read the whole home folder anyway.
