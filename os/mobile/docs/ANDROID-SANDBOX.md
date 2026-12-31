# Android apps on OSmund Mobile: what to build

Written 31 December 2026 for the Pixel 6 Pro (`raven`), kernel 7.3.0-rc6-osmund. Web sources were read that day.
Each number says whether it was **measured** by us, **reported** by a source, or is an **estimate**.

## Decision in short

1. Run a real Android system (AOSP) in our own container. Nothing smaller runs apps like X.
2. Write everything around it ourselves in Rust: launcher, window bridge, permission broker, installer.
3. Build our own small AOSP image on a rented machine. This laptop cannot do it.
4. Offer Google's apps as an optional download, as ordinary apps with no special rights. Never ship them.
5. Do not promise the X app. It will probably refuse to log in, and nothing we build can honestly change that.
   The x.com web app already on the phone is the dependable way to use X.

**State today:** the outer container works on the phone's own kernel in an emulator. No Android system, no APK and no
Android window has been run yet.

## What can be ours and what cannot

The rule is that nothing in our repo is copied or adapted from another project, and new programs are ours, in Rust
or Bloodlang. Waydroid, ATL, GrapheneOS, redroid and scrcpy were read about for this document; no code was taken.

### Cannot be ours: Jordan to decide

| Part | Why | Licence |
| :--- | :--- | :--- |
| Android framework (activities, views, package manager, system server) | Apps call many thousands of its functions and depend on exact behaviour. A 2026 comparison found 3,093 parts still missing from the best rewrite, across just 200 simple apps [1] | Mostly Apache 2.0 |
| ART, Bionic and Android's other core libraries | APKs hold Dalvik code and native libraries built for them | Apache 2.0, BSD and others |
| WebView (Chromium) | Many apps show web pages inside themselves | BSD and others |
| Changes inside the framework | Some features below only work from inside it, and that code is Java. These would be our own patches, but in Java, to AOSP | Apache 2.0 |
| Google Play services and Play Store | Closed, and many apps need them | Google's, not redistributable |
| The apps, X included | Closed | Their owners' |

If AOSP is not acceptable, the answer is web apps only. There is no third way that runs the X app.
AOSP can stay outside our repo: we would keep a build recipe and our own patches, and the image would be a separate
download carrying AOSP's licence notices.

### Ours, in Rust

| Part | How it should work | State |
| :--- | :--- | :--- |
| Container launcher | Separate users, files, processes, network and binder for Android | **Built and tested**, see below |
| Window bridge | Each app gets its own virtual display in Android. One host process per app shows it as one Wayland window | Design |
| Install flow | Read the APK's name, icon and signer, show the permissions, install, write a `.desktop` file | Design |
| Permission broker | Host service that holds camera, microphone, location, files and contacts. Android's side asks it; the phone shows our dialog | Design |
| Notifications, share, clipboard | Small messages through the broker. Clipboard only moves for the app in front | Design |
| Back gesture | `phone-apps back` sends Android's Back key to the bridge, and goes home only if the app has nothing to go back to | Design |
| Freezer | See below | Container part tested |

Two facts in our code shape this:

- `phone-apps` keeps one entry **per window process**. If one process drew all Android windows, they would be one
  recents entry. So the bridge must be one process per app, with its own `app_id`.
- `phone-apps` freezes a window's process and its children. An Android app is not a child of its bridge, so that alone
  would freeze the picture and leave the app running. The bridge has to pass the freeze on. An app in the background is
  frozen inside Android, using the kernel's `BINDER_FREEZE` so messages are not lost. When no Android app is wanted,
  the whole container is frozen. A frozen container receives no push messages, so that must be a visible choice.

One virtual display per app is known to work: scrcpy opens a single app in its own window that way [2].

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

**Recommendation:** our own image. Before renting a machine, boot a published image once under our launcher as a lab
test. That tells us what must change in Android, and nothing from it is kept.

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

Google asks for 400 GB of free disk and 64 GB of memory. A full build takes about 40 minutes on 72 cores or 6 hours on
6 cores [14].

**It cannot be done on this laptop.** It has 241 GB free and 62 GB of memory, and the disk is already 87% full, which
is over the 85% limit before we start. Rent a machine with 32 or more cores, 128 GB of memory and 600 GB of SSD for a
day at a time, and again for each monthly security update.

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
| Own files, processes, network, messages, host name and control group | Yes |
| Only the image (read only) and Android's data. No home folder; `/sys` holds only processor facts | Yes |
| No setuid: the launcher is started by a system service, and setuid files do nothing inside | Yes |
| Own binder for each container | Yes |
| System call filter over everything, on top of Android's own filter for each app | Yes |
| Network off unless given | Yes, off. Giving it is not built |
| Memory and process limits | Yes |

What this does **not** give:

- **One kernel.** A kernel bug reachable from Android can break out. Binder is the largest risk. Only a virtual machine
  is stronger, and it costs more memory and makes graphics harder.
- **No SELinux.** Android normally relies on it to separate its own services. Our kernel has it off, and it cannot be
  given to a container separately. Inside, apps are kept apart by user numbers, Android's permissions and filters only.
- **AppArmor is not active either.** It is built in, but `CONFIG_LSM` does not list it.
- `mount` and `setns` stay allowed, because Android's init needs them.

### Kernel changes to make

| Option | Now | Why |
| :--- | :--- | :--- |
| `CONFIG_USERFAULTFD` | off | Android's current memory cleaner uses it; a crash without it has been reported [15] |
| `CONFIG_EROFS_FS` | off | Usual format for Android images |
| `CONFIG_DM_VERITY` | off | Lets us check the image has not been changed |
| `CONFIG_LSM` | no `apparmor` | A second wall around the launcher |

Already there: binder with binderfs, all namespaces, seccomp, Landlock, memfd, dma-buf heaps, 4K pages and the freezer.

Known clashes with Android 16 on a normal Linux kernel, reported by others [16]: its network loader checks the kernel
version, wants `bpf` (which our filter refuses), and reboots Android on failure; and its shared memory expects a
patch only Android kernels have. Android's packaged modules (APEX) also want loop devices, which a container does not
get, so our image must unpack them when it is built. **Expect Android not to boot unchanged.**

## What was proved

`os/mobile/crates/osmund-android-sandbox` is our own Rust. Its only outside code is the standard `libc` crate, for the
kernel's numbers. `tests/test-android-sandbox-vm.sh KERNEL` starts the phone's exact kernel image in an emulator and
runs the launcher as real root, with a test program in place of Android:

- 63 of 63 checks pass. Eight of them run the same probe outside first, to show the checks can fail.
- Two containers each ran their own binder at the same time. A message was sent and answered, and the kernel gave the
  true user number of the sender, which is what the permission broker will rely on.
- One pretend app could not read another's files or see other processes.
- Freeze, continue, stop, the memory limit, and a socket for the window bridge all work.
- The test found a real fault, now fixed: killing the launcher would have left Android running.

Not proved: Android starting, any APK, windows, graphics, network, sound, real speed or memory, or anything on the phone.

**One rule clash to settle:** CI refuses any `unsafe` code under `os/mobile/crates`. Asking the kernel for namespaces and
filters is not possible without it. It is confined to `src/sys.rs`, plus the two test programs. CI will fail on
this branch until that check allows those files. The check was left as it is.

## Next steps

1. Decide on AOSP as the part that is not ours, and on the `unsafe` exception.
2. Boot a published AOSP image once under this launcher on the laptop, as a throwaway test, and list what breaks.
3. Write the window bridge with a stand-in for Android, so windows, recents, back and freezing can be tested early.

Then turn on the kernel options, rent the build machine, and build the first image. The current `android-apps` helper
still installs Waydroid and should be replaced once an image starts.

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
15. simee issue 6241, seen through a search summary: https://github.com/auto-mobile-oss/simee/issues/6241
16. Holtdroid's notes on Android 16 with a mainline kernel: https://github.com/holtdroid/holtdroid-redroid
