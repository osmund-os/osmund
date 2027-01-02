# Android apps on OSmund Mobile: what to build

Written 31 December 2026 for the Pixel 6 Pro (`raven`), kernel 7.3.0-rc6-osmund. Web sources were read that day.
Each number says whether it was **measured** by us, **reported** by a source, or is an **estimate**.

## Decision in short

1. Run a real Android system (AOSP) in our own container. Nothing smaller runs apps like X.
2. Write everything around it ourselves in Rust: launcher, window bridge, permission broker, installer.
3. Build our own small AOSP image, leaving out what we don't use so it fits on this laptop (`ANDROID-IMAGE.md`), with a rented machine as a fallback if the build output exceeds our estimate.
4. **Phone, Messages, Contacts and the modem stay outside Android**, as OSmund's own apps. Android has no modem, no
   dialler and no text app.
5. Offer Google's apps as an optional download, as ordinary apps with no special rights. Never ship them.
6. Do not promise the X app. It will probably refuse to log in, and nothing we build can honestly change that.
   The x.com web app already on the phone is the dependable way to use X.

**Settled on 31 December 2026:** AOSP (framework, ART, WebView) is accepted as the part that is not ours. `unsafe`
Rust is allowed in a few files only, and CI names each of them.

**State today (1 January 2027):** in a virtual machine on a PC, real Android 16 starts in our container. An ordinary APK is
installed by our own service, opens in a window of its own, draws, and takes touch and typing. Back, home,
shared folders and uninstalling work. The Android used there is a published PC image, as a throwaway test. **On the phone nothing has run
yet**: it needs the new kernel (`ANDROID-KERNEL.md`) and our own image (`ANDROID-IMAGE.md`).

More: `ANDROID-APPS-API.md` for the install service and permissions, `ANDROID-DRIVERS.md` for the phone's hardware.

## What can be ours and what cannot

The rule is that nothing in our repo is copied or adapted from another project, and new programs are ours, in Rust
or Bloodlang. Waydroid, ATL, GrapheneOS, redroid and scrcpy were read about for this document; no code was taken.

### Cannot be ours

| Part | Why | Licence |
| :--- | :--- | :--- |
| Android framework (activities, views, package manager, system server) | Apps call many thousands of its functions and depend on exact behaviour. A 2026 comparison found 3,093 parts still missing from the best rewrite, across just 200 simple apps [1] | Mostly Apache 2.0 |
| ART, Bionic and Android's other core libraries | APKs hold Dalvik code and native libraries built for them | Apache 2.0, BSD and others |
| WebView (Chromium) | Many apps show web pages inside themselves | BSD and others |
| Changes inside the framework | Some features below only work from inside it, and that code is Java. These would be our own patches, but in Java, to AOSP | Apache 2.0 |
| Google Play services and Play Store | Closed, and many apps need them | Google's, not redistributable |
| The apps, X included | Closed | Their owners' |

AOSP can stay outside our repo: we would keep a build recipe and our own patches, and the image would be a separate
download carrying AOSP's licence notices.

### Ours, in Rust

| Part | How it should work | State |
| :--- | :--- | :--- |
| Container launcher | Separate users, files, processes, network and binder for Android | **Built and tested**, see below |
| Window bridge | Each app gets its own virtual display in Android. One host process per app shows it as one Wayland window | **Works with real Android** on the PC |
| Android's side of the bridge | A small program of ours inside Android opens the displays and passes on touches, keys and Back | **Works** on the PC |
| Install flow | Read the APK's name, icon and signer, show the permissions, install, write a `.desktop` file | **Works** on the PC; hostile APKs are in its tests |
| Files | A file server of ours decides for each app: its own folder, chosen folders, or all | **Works** on the PC. Android's own file picker isn't connected |
| Internet | Each app's switch is a firewall rule outside Android | **Works** on the PC, with a test server instead of the real internet |
| Broker | Decides what an app's request may do: calls, texts, contacts, shares, notifications, clipboard. Camera, microphone, location and files come later | **Rules built and tested**. Not yet connected to our apps |
| Back gesture | `phone-apps back` asks the app first, and goes home only if it has nothing to go back to, or does not answer within a second | **Built and tested** with the stand-in |
| Freezer | See below | **Built and tested** with the stand-in |

Two facts in our code shaped this:

- `phone-apps` keeps one entry **per window process**. If one process drew all Android windows, they would be one
  recents entry. So the bridge is one process per app, with its own `app_id` (`android.` and the package name).
- `phone-apps` freezes a window's process and its children. An Android app is not a child of its bridge, so that alone
  would freeze the picture and leave the app running. So `phone-apps` now asks the bridge first, the bridge asks
  Android, and only when Android says the app has stopped is the window frozen too. An app that will not stop is never
  shown as frozen. Inside Android, stopping an app should use the kernel's `BINDER_FREEZE`, so messages are not lost.

When no Android app is wanted, the whole container can be frozen. It then receives no push messages, so that must be a
visible choice.

One virtual display per app is known to work: scrcpy opens a single app in its own window that way [2].

### How a window works

1. Android's window service connects to one socket, `/dev/osmund-window`, once for each app. The bridge checks with the
   kernel that it really is that service, and starts a window process for it.
2. The window appears at once in OSmund's dark blue, so a slow app still shows that it was opened.
3. Android draws in shared memory and hands it over. The compositor reads the same memory; nothing is copied. Memory
   that could shrink later is refused, because it could crash the compositor.
4. The bridge sends touches, size and scale, "draw the next frame", Back, freeze and close.

Typing works from the phone's keyboard. Not done: GPU buffers, turning the phone, and sizes that are not whole multiples.

## Phone, Messages, Contacts and the modem stay ours

**What our image leaves out:** the radio service (`rild`), the telephony provider and service, the dialler and the
messaging app, and the "this device has a phone" flag. Apps then treat it like a Wi-Fi tablet. The redroid image starts
`rild`, so leaving it out is a real change to make.

**What the container cannot reach:** no modem device, no system bus and so no ModemManager. A test lists everything in
`/dev` inside the sandbox and fails if anything is added.

**How Android apps still work with our apps.** A small link app of ours inside Android receives these requests and
passes them to the broker on the host. It would be a Rust native activity, so no Java is needed for it.

| An app does this | What happens |
| :--- | :--- |
| Opens a `tel:` link, or asks to call | Our Phone app opens with the number filled in. The person presses Call |
| Number contains `*` or `#` | The same, but marked as a code, because codes can change settings at the phone company. Phone must say so |
| Opens an `sms:` link, with or without text | Our Messages app opens with a draft. The person presses Send |
| Asks the person to choose a contact | Our picker opens. The app gets only the choice, and only the detail it asked for |
| Reads the whole contact list | It sees only contacts the owner has chosen for it. By default the list is empty |
| Shares text or files | Our share sheet opens. Files travel as open handles, never as paths |
| Shows a notification | It appears with ours, marked with the app. No app can replace or remove another's |
| Copies or pastes | Works for the app on screen only |

Rules the code enforces (`osmund-android-bridge/src/broker.rs`):

- **There is no "call" or "send" outcome at all.** The code has no way to say it, so no mistake in it can place a call.
- Only the app on screen can open something or use the clipboard. Nothing jumps up from the background.
- Numbers are checked, long texts are cut, and characters that disguise text are removed.

**What will not work, by design:** apps that read a text by themselves to confirm a phone number, apps that read your
number or SIM, and apps that want to be the main dialler or text app. Codes have to be typed or pasted.

**Still to do:** Phone and Messages are being built on another branch. They need to accept "open with this number" and
"open with this draft", and nothing in the broker is connected to them yet. Which app is on screen must come from
`phone-apps`, not from Android.

## The three routes

| | Our own small AOSP image | ATL (Android functions rewritten for Linux) | Published AOSP, GSI or redroid image |
| :--- | :--- | :--- | :--- |
| Runs apps like X | Yes, apart from checks on Google's side | No | Yes, same limit |
| Fits our rule | Only the AOSP parts are not ours | No: the core would be someone else's program | No, except as a throwaway lab test |
| Google apps confined | Yes, with our own patches | No: Play Store ends at start [1] | Only with patches, so no longer "published" |
| Memory, one app open | About 1.5 GB (estimate) | About 290 MB (reported [1]) | About 1.5 GB (estimate) |
| Security updates | Ours to do, every month | Theirs | Theirs; the newest redroid 16 image is from June 2025 (measured, Docker Hub) |
| Main cost | A build machine and steady upkeep | Endless gaps | No control |

**ATL:** 7 of 25 simple apps stayed open in a December 2026 test. With a repaired build, 7 had a readable first
screen in a second run of 26 packages. Play Store and Google Services Framework ended at start [1]. It is much lighter, but
not a route to X.

**Google's GSI:** the licence on the download page allows testing apps only, with no redistribution [3].

**redroid:** made for containers, but its instructions use `--privileged` [4], which removes the protection we want.

**Recommendation:** our own image. A published one was started once as a lab test, and nothing from it is kept.

## Will the X app work?

**Running:** probably, once Android and Google Play services run. Not tested.

**Logging in: assume no.**

- PiunikaWeb reported on 18 May 2026 that from version 11.88.0 the app's login requires Play Integrity's *strong* level.
  Phones that are rooted, unlocked or uncertified fail [5]. This is a press report of a researcher's finding; X has
  published nothing we could find.
- Google says strong integrity needs a certified device with recent updates, and that on Android 13 and later even the
  *device* level needs hardware proof of a locked bootloader and a certified manufacturer's system [6].
  OSmund can never give that proof.
- GrapheneOS lists apps that ban it through Play Integrity, and X is not on that list [7]. So the evidence is mixed.
- Some users report that logging in with a passkey still works on custom systems [5]. Others say it failed for them
  [8]. It could close at any time.

We will not fake the check. `TRUST.md` and our sandbox policy forbid it, and it breaks often.

### Which apps will refuse

| Kind | Expect |
| :--- | :--- |
| Tap to pay with Google Wallet | Never works |
| Banks | Varies by bank and changes often. GrapheneOS results are a best case, because it runs on locked phones and we do not |
| Apps on GrapheneOS's list: McDonald's (many countries), Authy, Volkswagen, some government ID apps [7] | Refuse |
| Games with anti-cheat, and films in high quality | Likely refuse or drop quality (our judgement, not sourced) |
| 32-bit-only apps | Refuse: our filter stops 32-bit programs on purpose |
| Open-source apps, and most apps without an integrity check | Should work |

Play Integrity's licence check also expects the app to come from Google Play [6]. An APK from elsewhere can fail
even where the device would pass.

## Google's apps and the law

This is our reading, not legal advice.

- Google's mobile services are not part of AOSP and are only available under licence from Google [9]. Only certified
  devices may include them [10]. We must not put them in our image or on our servers.
- Google Play's terms forbid redistributing what is downloaded from it [11]. The same goes for the X APK.
- What we can do: install them at the user's request, downloaded to the phone from Google. Whether an uncertified
  device may use them is Google's decision, and Google can block it. **Get legal advice before release.**

## GrapheneOS ideas worth having

GrapheneOS puts its own work under the MIT licence, and its changed AOSP files stay under Apache 2.0 (checked in
its repositories). Both would allow reuse with notices kept. Under our rule we use the **ideas only**.

| Idea | What it does there [12][13] | Our version |
| :--- | :--- | :--- |
| Sandboxed Google Play | Play gets "absolutely no special access or privileges"; a layer teaches it to live as a normal app | Our own framework patches. This is the hardest single piece |
| Network switch | Blocks an app's network, including to the phone itself, and tells it the network is down | Firewall rule on the host for the app's user number. Telling the app needs a framework patch |
| Sensors switch | App reads zeros | Our own sensor service in the container answers zeros |
| Storage scopes | App believes it has access but only sees its own files | Broker hands over chosen files. The full disguise needs a framework patch |
| Contact scopes | App sees only chosen contacts | Broker answers with the chosen ones |
| Hardened malloc | Makes memory bugs harder to use | Use AOSP's own Scudo. The Pixel 6 has no memory tagging, so part of the benefit is missing anyway |

Google's apps should be off by default. If wanted, they go in a separate Android profile, so apps outside it cannot see them.
A second container would separate them better but costs about another 1 GB (estimate).

## Speed and size

| | Value | Kind |
| :--- | :--- | :--- |
| Launcher program | 0.7 MB, no other files | Measured |
| Start and finish of an empty sandbox | 0.4 to 0.9 s | Measured in the emulator, which is far slower than the phone |
| Freezing one process | 24 to 35 ms | Measured in the emulator |
| Android with one app, no Google | 1.2 to 1.6 GB of memory | Estimate; Waydroid with one app was reported at about 1,460 MB [1] |
| Google's apps on top | 0.3 to 0.6 GB | Estimate |
| First start of Android | 15 to 40 s | Estimate; Waydroid was reported at 24 s on a PC virtual machine [1] |
| Opening an app with Android already up | 1 to 5 s without a GPU | Estimate |
| Processor use while frozen | None: a counter did not move for 1 s | Measured, for the container |
| Android image | 2 to 3 GB on disk | Estimate; redroid's 64-bit Android 16 is a 734 MB download (measured, Docker Hub) |
| Android's data with Google and X | 2 to 4 GB | Estimate |

12 GB of memory is enough. The 220 MB figure in `NATIVE-LINUX-ANDROID-SANDBOX.md` and `sandbox.rs` has no
measurement behind it and should not be used. To be light, Android starts on the first tap and is then kept frozen.

## Building AOSP

Google asks for 400 GB of free disk and 64 GB of memory for the full tree with history. A full build takes about
40 minutes on 72 cores or 6 hours on 6 cores [14].

**Leaving out what we don't use, it fits on this laptop.** Measuring every file of `android-16.0.0_r4` (newest version
only) brings the source from 107.5 GB down to 42.7 GB (`image/android/leave-out.txt`), putting the estimated peak
without git's copies at 95 to 120 GB against 130 GB of headroom before the 83% stop; see `ANDROID-IMAGE.md` for the
breakdown and the rented-machine fallback if the build output exceeds that estimate.

## Graphics

- The Mali-G78 needs `panfrost`, not `panthor`. Our kernel source has a G78 entry in `panfrost`; Linux's own main branch
  has the close relative G68 but not the G78 (checked in both).
- Mesa's main branch also lists the G68 and not the G78 (checked). OpenGL would need one added table entry on our side.
  Vulkan on this GPU generation is experimental.
- **Without a GPU:** text, lists, forms and simple apps are usable. Feeds will scroll unevenly. Video, maps, camera
  effects and games will be poor, and battery use high. X's feed is the kind of app that suffers.
- So a working GPU matters more to how this feels than any container choice. The bridge should pass shared memory first,
  and GPU buffers later without changing its design.

## The security boundary

| Wall | Built |
| :--- | :--- |
| Own user range: 100,000 numbers from 1,900,000,000. Linux's usual 65,536 are too few, because Android goes up to 99,999 | Yes |
| No modem, camera, sound, input or graphics device, and no system bus | Yes |
| Own files, processes, network, messages, host name and control group | Yes |
| Only the image (read only) and Android's data. No home folder; `/sys` holds only processor facts | Yes |
| No setuid: the launcher is started by a system service, and setuid files do nothing inside | Yes |
| Own binder for each container | Yes |
| System call filter over everything, on top of Android's own filter for each app | Yes |
| Network off unless given | Yes. With it, each app has its own rule outside Android |
| Memory and process limits | Yes |

What this does **not** give:

- **One kernel.** A kernel bug reachable from Android can break out. Binder is the largest risk. Only a virtual machine
  is stronger, and it costs more memory and makes graphics harder.
- **No SELinux.** Android normally relies on it to separate its own services. Our kernel has it off, and it cannot be
  given to a container separately. Inside, apps are kept apart by user numbers, Android's permissions and filters only.
- **AppArmor is not active either.** It is built in, but `CONFIG_LSM` does not list it.
- `mount` and `setns` stay allowed, because Android's init needs them.
- Android's root keeps most capabilities, because its services stop without them. They count only inside its own user
  range. Loading modules, raw hardware, making devices, tracing and BPF are taken away.

### Kernel changes

`ANDROID-KERNEL.md` lists them, with the files and the steps. AppArmor (`CONFIG_LSM`) is left for a decision, because it
affects the whole phone.

## What broke when real Android started

This was the first try, in December. All of it has since been worked round from outside, without changing Android's files
(`os/mobile/android-guest`), and Android starts completely.

A published Android 16 image (redroid, 734 MB, built June 2025) was started under our launcher as a throwaway test, on
the phone's exact kernel in an emulator. **It never finished starting.** It got as far as about 150 processes, with
its service managers, log, key store, drawing service and the Zygote running. The system server, which comes next, never
started.
The image and everything made from it were deleted.

**Faults in our launcher, now fixed and tested:**

| What broke | Fix |
| :--- | :--- |
| Android's settings did not fit in our 1 MB `/dev` | 64 MB |
| It could not make control groups for its apps | It may now, below its own. Our limits stay ours |
| It must set two kernel protections, or it stops | It gets files of its own to write. The phone's real settings do not change |
| Log and key services want certain capabilities and limits | Kept where they only count inside; ceilings raised by the launcher |
| Its first boot stage mounts over what we prepared | Our launcher does that stage's work, and Android starts at the second |

**What our own image must change:**

| What broke | Why | Change |
| :--- | :--- | :--- |
| APEX modules cannot be mounted | A container gets no loop devices | Unpack them when the image is built |
| `ueventd` stops, and takes Android down | It listens for new hardware, which a container never hears of | Leave it out |
| `netd` stops, and restarts the Zygote each time | It needs BPF, which we refuse | Our own network rules on the host, and a `netd` that does without |
| A limit on locked memory is lowered, then raised again | Raising it needs the phone's real root | Remove the line from `init.rc` |
| Sound and camera services ask for real-time priority | We do not give it | Remove those lines; both go through the broker anyway |
| Drawing service: "output buffer not gpu writeable" | The container offers no graphics memory | Our own buffer allocator, using ordinary shared memory first |
| Wi-Fi, USB, GPU and modem services keep ending | There is no such hardware inside | Leave them out |

**What the phone's kernel must change:** `CONFIG_USERFAULTFD`. Without it Android chose an older memory cleaner and
refused its ready-made code ("read barrier state mismatch"). With only that option turned on in a private copy of the
same kernel, the refusal was gone.

Others report trouble with shared memory on kernels without Android's patches [15]. We answer those calls with ordinary shared memory.

## What was proved

Everything is our own Rust. The only outside code is the standard `libc` crate, for the kernel's numbers.

**The container:** `tests/test-android-sandbox-vm.sh KERNEL` runs the launcher as real root on a phone kernel, in an
emulator. All checks pass on the new kernel for the phone (`ANDROID-KERNEL.md`), 95 of them,
and 15 more when it is also given that kernel's modules. They cover the walls listed above, two containers with their own binder at once, the true sender of a
message, freezing, limits, and what happens when the launcher is killed. The same probe runs outside first, to show the
checks can fail.

**The windows:** `tests/test-android-windows.py` uses a real Sway and the phone's real `phone-apps`, with a stand-in for
Android. All 27 checks pass.

**Files:** `tests/test-android-files.py` tries to get past the file server as different apps. All checks pass.

**The install service:** unit and service tests, with broken and hostile APKs.

**Real Android, on a PC:** started in 54 to 79 s when the PC was quiet and in 110 to 200 s when it was very busy. Two real apps were installed
through our service:

- **Fossify Notes:** its window appeared in about 0.6 s. It draws, takes touch and typing ("£5, café" too), and was uninstalled.
- **FOSS Browser:** opens, draws and takes touch. It loaded and showed a web page from a test server.

**Internet, in the same run:** the browser's user reached a test server by name and by number. Switched off, it reached neither, and switched
on again it did. The notes app, which doesn't ask for internet, and Android's own system user reached nothing. The browser's user couldn't
reach the phone itself, and root inside Android couldn't change the network. The test computer had no real internet.

**A fault this found:** once the network belonged to the phone, our own commands could no longer go into the running container, so the
service never saw that Android was ready. That is fixed and has a check now. Opening an app while Android was still off failed
too, and after Android's system had crashed no app could be opened at all. Both are fixed: the request now waits. After a crash made on
purpose the next request was accepted after 37 s. Android then reported the app on
screen 7 s later; our own picture was taken just before that.

**The broker:** unit tests for every rule in the table above.

Not proved: anything on the phone, an APK on the phone's kind of processor, graphics by the GPU, sound, real speed, memory or battery use.

**Missing:** camera, microphone, location, contacts, notifications, sensors and the clipboard have a switch and a question in
our service, but nothing inside Android is connected to them. Apps get none of these. The service says `works: false`.

## Next steps

1. Put the new kernel on the phone (`ANDROID-KERNEL.md`).
2. Build our own image (`ANDROID-IMAGE.md`). Nobody can use Android apps on the phone before that.
3. Connect notifications and the file picker, then camera, microphone and location.
4. Connect the broker to Phone and Messages.

## Sources

All read 31 December 2026. Dates are the source's own where it gives one.

1. NeoDesk, replacing Waydroid with ATL, 29 December 2026: https://github.com/RandyNorthrup/neodesk/issues/182
2. scrcpy, virtual displays: https://github.com/Genymobile/scrcpy/blob/master/doc/virtual-display.md
3. Google, GSI releases and licence: https://developer.android.com/topic/generic-system-image/releases
4. redroid: https://github.com/remote-android/redroid-doc
5. PiunikaWeb, 18 May 2026: https://piunikaweb.com/2026/05/18/x-twitter-play-integrity-android-login-block/
6. Google, Play Integrity verdicts: https://developer.android.com/google/play/integrity/verdicts
7. GrapheneOS, attestation guide and list of apps: https://grapheneos.org/articles/attestation-compatibility-guide
8. Piko issue 714, reports from January and February 2026 about a modified X app, seen through a search summary:
   https://github.com/crimera/piko/issues/714
9. Google Mobile Services: https://www.android.com/gms/
10. Google, certified devices: https://support.google.com/googleplay/answer/7165974
11. Google Play terms: https://play.google.com/about/play-terms/index.html
12. GrapheneOS features: https://grapheneos.org/features
13. GrapheneOS usage: https://grapheneos.org/usage
14. Android build requirements: https://source.android.com/docs/setup/start/requirements
15. Holtdroid's notes on Android 16 with a mainline kernel: https://github.com/holtdroid/holtdroid-redroid
