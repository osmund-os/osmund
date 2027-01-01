# The screens for Android apps

What the phone shows when an APK is installed, opened, asked about or removed. The work is done by
`/usr/lib/osmund/android-apps`, as agreed in `ANDROID-APPS-API.md` on the sandbox branch. The screens decide nothing
about safety: they show what the helper says and pass on what was tapped.

| File in `core/ui/quickshell/panels` | What it is |
| :--- | :--- |
| `PhoneAndroid.qml` | The link to the helper. No screen of its own |
| `PhoneInstall.qml` | The install page, and the page shown the first time |
| `PhoneStorageChoice.qml` | Own storage, chosen files, or all files. Used by the two pages above and below |
| `PhoneAppsSettings.qml` | Settings, Apps: the list, and a page for each Android app |
| `PhoneQuestion.qml` | What an app asks while it runs: a permission, a file, a place to save, a contact |
| `PhoneAndroidStart.qml` | An app's start screen while Android gets ready |
| `PhonePickFiles.qml`, `PhonePickPeople.qml` | Files and contacts as pickers |
| `AndroidWords.js` | Every word about permissions, and the cleaning of names from an APK |

## Rules they keep

- Names, versions, signers and messages from an APK are plain text, cut short, and lose the characters that hide or turn
  text round. Right-to-left letters stay. Paths and names go to the helper on standard input, never on a command line.
- Nothing installs before "Install" is tapped. A file from another signer, an older one, or one that does not fit has no
  such button.
- A question lies over the whole screen, both bars too, where no app can draw. Its buttons sleep for 0.7 seconds, so a
  finger that was tapping in the app answers nothing. Back is a no.
- No question shows over the lock screen, a call or a ringing alarm. It waits, and the helper counts two minutes without
  an answer as a no. OSmund's assistant can't read or tap while one is up.
- After every change a page shows what the helper says is true now, not what was tapped.

`files arrivals` (in `osmund-files`) watches Downloads and tells when an app file there is whole. The phone then
offers to look at it. The browser's own "open file" does nothing with an APK, because that would put the file's name on
a command line.

## What the screens would use if the helper gave it

The screens work without these.

| Field | Where | For |
| :--- | :--- | :--- |
| `restart: true` | replies to `storage-set` and `storage-share` | "Start it again now", when a running app can't see the change |
| `log: [{"id": "camera", "at": 1798761600}]`, newest first | reply to `app` | The list of what it used. Without it only the last time of each is shown |
| `badges: {"org.example.app": 3}` | `osmund-android.json` | The number on its icon |

Two things the helper must do itself:

- **Icons:** hand over a PNG it has decoded and made small (192 pixels is plenty). Our engine can't draw one of 7000
  pixels, and says it is ready when it is not.
- **`save-file`:** never write over a file that is there. The page gives a folder and a name, and doesn't look.

## Test

```bash
node os/mobile/tests/test-phone-android.mjs                                     # words and rules only
node os/mobile/tests/test-phone-android.mjs <osmund-shell> <osmund-files> <flea> [part]
```

Parts are `words`, `install`, `page`, `question`, `odd` and `died`; `install-ios` runs one in one style. It needs sway, grim,
foot and a shell. It uses a home and a session folder of its own, and a stand-in for the installer and the modem.
