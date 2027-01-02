# Android apps: what the screens can ask for

Version 1, 1 January 2027. For whoever builds the screens. Fields may be added; those here keep their meaning.
**What works today:** everything about installing, starting, files and the internet. Questions of the kinds `permission`,
`pick-files`, `save-file` and `pick-contact` are built and tested on this side, but Android does not send any yet.

## How to ask

`/usr/lib/osmund/android-apps ask`, with one JSON object on one line on standard input. One JSON object comes back.

```
{"cmd": "inspect", "path": "/home/me/Downloads/app.apk"}
{"ok": true, ...}
{"ok": false, "error": "bad-apk", "message": "This file is damaged."}
```

`message` is plain English and can be shown as it is. `error` is for the program and is one of:

| `error` | Meaning |
| :--- | :--- |
| `bad-request` | The request itself is wrong |
| `not-found` | No such app, file, job or question |
| `bad-apk` | Damaged, or not an Android app |
| `not-for-this-phone` | Needs a newer Android, or has only 32-bit or PC code |
| `other-signer` | An app of this name is installed, and this file is not from the same maker |
| `older` | The installed one is newer |
| `already-installed` | `install` was used where `update` is meant |
| `no-space` | Not enough room |
| `android-not-ready` | Android is not set up, or did not start |
| `refused` | The phone's rules do not allow it, such as sharing `~/.ssh` |
| `failed` | Anything else. `message` says what |
| `not-yet` | Agreed here, not built |

## Following what happens

`$XDG_RUNTIME_DIR/osmund-android.json` is always true and is replaced whole when anything changes. Watch the file.

```json
{
  "android": {"state": "off", "message": ""},
  "jobs":    [{"id": "j1", "what": "install", "package": "org.example.app", "name": "Example", "percent": 40,
               "state": "working", "error": "", "message": ""}],
  "questions": [{"id": "q1", "kind": "permission", "package": "org.example.app", "name": "Example",
                 "icon": "/var/.../icon.png", "permission": "camera"}],
  "running": [{"package": "org.example.app", "pid": 1234}],
  "badges":  {"org.example.app": 3}
}
```

- `android.state`: `missing` (no Android system on the phone), `off`, `starting`, `on`, `frozen`, `failed`.
- `badges`: how many notifications an app shows. Apps with none are not in it.
- `jobs[].state`: `working`, `done`, `failed`. Finished jobs stay for a minute.

### Questions: when Android needs the person

Show the newest one over everything. Answer once. One that is not answered within two minutes counts as "no".

| `kind` | Extra fields | Answer with |
| :--- | :--- | :--- |
| `permission` | `permission`, one of the names below | `{"cmd": "answer", "id": "q1", "choice": "always" \| "while-using" \| "once" \| "no"}` |
| `pick-files` | `many` (bool), `write` (bool), `types` (such as `["image/*"]`), `folder` (bool: wants a folder) | `{"cmd": "answer", "id": "q1", "paths": ["/home/me/Pictures/a.jpg"]}`, or `"paths": []` for cancel |
| `save-file` (a file that exists is never written over: the answer is `refused`) | `suggested` (a file name), `types` | `{"cmd": "answer", "id": "q1", "paths": ["/home/me/Documents/new.pdf"]}` |
| `pick-contact` | `want`: `phone`, `email` or `address` | `{"cmd": "answer", "id": "q1", "value": "+44..."}`, or no `value` for cancel |

## Before installing

`{"cmd": "inspect", "path": "..."}` for `.apk`, `.apks`, `.xapk` or `.apkm`. Nothing is installed or run.

```json
{"ok": true,
 "package": "org.example.app", "name": "Example", "icon": "/run/user/1000/osmund-android/icons/ab12.png",
 "version": "1.2.3", "version_code": 123, "size": 10485760,
 "signer": {"sha256": "9f86...", "name": "CN=Example"},
 "min_android": 26, "target_android": 35,
 "fits": true, "why_not": "",
 "native": ["arm64-v8a"],
 "needs_google": "no",
 "permissions": [
   {"id": "camera", "state": "ask", "android": ["android.permission.CAMERA"]},
   {"id": "files", "state": "own", "android": ["android.permission.READ_MEDIA_IMAGES"]}],
 "other_permissions": ["android.permission.VIBRATE"],
 "installed": {"version": "1.2.0", "version_code": 120, "same_signer": true, "newer": true},
 "network": "on",
 "warnings": ["This app was made for a much older Android."]}
```

- `icon` is a PNG of at most 192 by 192 that we decoded and wrote anew, or `""` if the app has none we can show. Then draw the first letter of the name.
- `needs_google`: `no`, `some` (parts will not work) or `probably` (likely will not work). It is a guess from the file.
- `installed` is `null` if the app is not installed.
- `permissions` are only those the app asks for. `other_permissions` need no switch.

## Installing and removing

| Request | Reply |
| :--- | :--- |
| `{"cmd": "install", "path": "..."}` | `{"ok": true, "job": "j1"}`. Then watch the job |
| `{"cmd": "update", "path": "..."}` | the same. Same signer only, and not older |
| `{"cmd": "uninstall", "package": "...", "keep_data": false}` | `{"ok": true, "job": "j2"}` |

A new app appears on home by itself: each gets a `.desktop` file named `android.<package>.desktop`, and its windows have
the app id `android.<package>`.

## Installed apps

`{"cmd": "list"}`

```json
{"ok": true, "apps": [
  {"package": "org.example.app", "name": "Example", "icon": "/var/lib/osmund/android/apps/org.example.app/icon.png",
   "version": "1.2.3", "version_code": 123, "installed_at": 1798761600, "updated_at": 1798761600,
   "app_size": 10485760, "data_size": 2048, "running": false, "storage": "own",
   "signer": {"sha256": "9f86...", "name": "CN=Example"}}]}
```

| Request | Reply |
| :--- | :--- |
| `{"cmd": "app", "package": "..."}` | `{"ok": true, "app": {...}, "permissions": [...], "storage": {...}, "log": [{"id": "camera", "at": 1798761600}]}`: one app with everything for its settings page. `log` is what it used, newest first, at most 50 |
| `{"cmd": "start", "package": "..."}` | `{"ok": true}`. Android is started first if it is off, which can take a while: see `android.state` |
| `{"cmd": "stop", "package": "..."}` | `{"ok": true}`. Also stops what it does in the background |
| `{"cmd": "clear-data", "package": "..."}` | `{"ok": true}`. As new. Its permissions and shared files go too |

## Permissions

`{"cmd": "permissions", "package": "..."}`

```json
{"ok": true, "permissions": [
  {"id": "network", "state": "on", "choices": ["off", "on"], "asked_for": true, "last_used": 0, "works": true},
  {"id": "camera", "state": "ask", "choices": ["no", "ask", "while-using"], "asked_for": true, "last_used": 0, "works": false}]}
```

`{"cmd": "permission-set", "package": "...", "id": "camera", "state": "while-using"}` gives the same list back.

| `id` | Choices | At first |
| :--- | :--- | :--- |
| `network` | `off`, `on` | `on`, with the switch on the install page. Everything else waits to be asked for |
| `camera`, `microphone`, `location` | `no`, `ask`, `while-using`, `always` | `ask` |
| `contacts` | `none`, `chosen` | `none` |
| `notifications` | `ask`, `no`, `on` | `ask` |
| `sensors` | `off`, `on` | `off`. The app reads zeros |
| `clipboard` | `off`, `on` | `off`. `on` is still only while it is on screen |

- `works` says whether the phone can give this to an app at all yet. Today only `network` is `true`. For the others the
  choice is kept, but **Android has no camera, microphone, location, contacts, sensors or notifications of the phone**, so an
  app gets nothing whatever is chosen. Please show such a switch greyed, with "Not available yet".
- "Only this time" (`once`) is an answer to a question, not a state. It ends when the app leaves the screen for a minute
  or is stopped, and the state is `ask` again.
- `always` is not offered for an app that did not ask to work in the background.
- `contacts` with `chosen`: `{"cmd": "contacts-set", "package": "...", "ids": ["12", "40"]}`.
- The phone's own privacy switches win over all of these.

## Files

`{"cmd": "storage", "package": "..."}`

```json
{"ok": true, "storage": {
  "mode": "chosen",
  "shared": [
    {"path": "/home/me/Pictures/Holiday", "folder": true, "write": false, "from": "person", "exists": true},
    {"path": "/home/me/Documents/cv.pdf", "folder": false, "write": true, "from": "picker", "exists": true}]}}
```

| Request | Does |
| :--- | :--- |
| `{"cmd": "storage-set", "package": "...", "mode": "own" \| "chosen" \| "all", "write": true}` | Changes the mode. `write` is for `all` only, and is `false` if left out |
| `{"cmd": "storage-share", "package": "...", "path": "...", "write": false}` | Adds a file or folder, or changes one that is there. The mode becomes `chosen` if it was `own` |
| `{"cmd": "storage-unshare", "package": "...", "path": "..."}` | Takes one back |

All three give the new `storage` back, and `"restart": true` if the running app will only see the change after it is
started again.

- **`own`** (at first): the app has storage of its own and sees nothing of the person's. It believes this is all there is.
- **`chosen`**: that, and what was picked.
- **`all`**: that, and the person's files. Never hidden files, other apps' data, keys, messages, contacts or call
  recordings. Say so on the page.
- Sharing one of those gives `refused`, with a message that says why.
- `from` is `picker` when the app asked for it with Android's own file picker. Show those too, so they can be taken back.
- Changing `all` or `chosen` back takes effect at once, without restarting the app.

## Android itself

| Request | Reply |
| :--- | :--- |
| `{"cmd": "status"}` | `{"ok": true, "android": {"state": "frozen", "message": "", "version": "16", "warm_ready": true, "warm_boot_ms": 12000, "last_freeze_us": 420, "last_thaw_us": 180}, "apps": 3}` |
| `{"cmd": "android-warm"}` | `{"ok": true, "state": "frozen", "warm_boot_ms": 12000, "last_freeze_us": 420}`. Boots Android in the background and freezes it at 0% CPU until an app opens |
| `{"cmd": "android-freeze"}` | `{"ok": true, "state": "frozen", "last_freeze_us": 420}`. Freezes the running Android container in RAM |
| `{"cmd": "android-thaw"}` | `{"ok": true, "state": "on", "last_thaw_us": 180}`. Thaws a frozen Android container immediately |
| `{"cmd": "android-stop"}` | `{"ok": true}`. Closes every Android app |
