# Building our own Android image

Written 1 January 2027. **Nothing has been rented and nothing has been built.** The list of
changes below comes from starting a published Android 16 in our sandbox; see `ANDROID-SANDBOX.md`.

## It fits on the laptop

Worked out on 1 January 2027 from the size of every file of `android-16.0.0_r4`, as Google's source server gives it
(`image/android-sizes.py`). Google's advice of 400 GB is for everything, with its history.

| | GB | Kind |
| :--- | ---: | :--- |
| The whole source, newest version only, 1,013 parts | 107.5 | Measured |
| Without what we don't use (`image/android/leave-out.txt`), 891 parts | 42.7 | Measured |
| Room that 1.09 million small files waste on the disk | about 2 | Estimate |
| Git's own compressed copy; can go once the files are there | about 13 | Estimate, from two parts that were fetched |
| What the build makes: one target, no debug information, no tests | 50 to 75 | **Estimate. The one real unknown** |
| **Highest point, without git's copies** | **95 to 120** | |
| **Room on the laptop until it stops itself at 83% full** | **130** | Measured |

What is left out: everything for Macs and Windows, other chips and boards, the emulator, Google's test suites, old compilers, and ten of
the eleven web engines. The web engine comes ready-made with Android (Chromium 141); building our own needs about 100 GB more.
"Left out" has not been tried in a build yet, so some parts may have to come back.

- **Memory:** 62 GB, of which others use 20 to 25. The build gets a limit of its own, so that it is stopped before the laptop suffers.
- **Time:** with 8 jobs at low priority, 8 to 15 hours for the first build. Estimate, from Google's 6 hours on 6 cores that do nothing else.

## What a rented machine would cost

Only if the above turns out not to fit.

Prices read on 1 January 2027, before VAT. Times are estimates from the sources given.

| | Hetzner CCX63 | AWS c7a.16xlarge |
| :--- | :--- | :--- |
| Machine | 48 threads, 192 GB memory, 960 GB disk | 64 cores, 128 GB memory, disk extra |
| Price an hour | **€1.16** in Helsinki [1], €1.37 in Germany [2] | **$3.28**, or about $1.19 as "spot", which can be taken away at any time [3] |
| Disk, 600 GB | included | about $0.07 an hour ($0.08 per GB a month [4]) |
| Fetching the source | about 1 hour | about 1 hour |
| One full build | 2 to 2.5 hours | 1 to 1.5 hours |
| Packing, tests, copying it home | about 0.5 hour | about 0.5 hour |
| **One image, start to finish** | **4 hours, about €5** | **3 hours, about $10**, or $4 with spot |
| **Each monthly update** | **about €5** | **about $10** |
| **Getting the first one right**, 20 to 40 hours with many small rebuilds | **€25 to €55** | **$67 to $135** |

- Both charge by the hour and the machine is deleted afterwards. Keeping 600 GB at AWS between updates costs $48 a month,
  more than fetching the source again.
- **Hetzner's page shows this machine as "currently unavailable" for new orders** [1]. Check that first. It also more than
  doubled these prices in June 2026 [2].
- A cheaper Hetzner machine, CCX53 (32 threads, 128 GB, 600 GB disk, €0.73 an hour [1]), takes about 3.5 hours for a
  build and costs about the same in the end.
- Build times: a 32-core machine is reported at 1 hour 46 minutes for Android 16 [5]. Google says 400 GB of free disk and
  64 GB of memory at least [6]. Fetching the source is reported at 35 to 50 minutes [7].
- Sending a finished image of about 1 GB home is within both providers' free amount.

**Suggestion:** Hetzner in Helsinki if it can be ordered, with a limit of €60 for the first image. Otherwise AWS spot with a
limit of $60.

## Recipe

**None of these steps has been run.** The changes marked "lab" were tried on the published image in another form.

1. **Machine:** Ubuntu 24.04, `git`, `repo`, `rsync`, `zip`, `unzip`, `curl`, `libncurses`. No Google account is needed. Log in with
   a key made for this machine only. The signing key never goes there.
2. **Source:** `repo init -u https://android.googlesource.com/platform/manifest -b android-16.0.0_r4 --depth=1`, then
   `repo sync -c -j16 --no-tags`. Write down the exact version of every part (`repo manifest -r`), so that the same image
   can be built again. Use the newest release of Android 16 that exists on the day.
3. **Our own product**, in a folder of ours (`device/osmund/box`), kept in our repository: 64-bit only, no Google software, for
   `arm64`, as a "user" build.
4. **Our changes**, as patches of our own:

   | Change | Why | Seen in the lab |
   | :--- | :--- | :--- |
   | Modules (APEX) unpacked in the image, with our `osmund-guest` to put them in place and list them | A container gets no loop devices | yes |
   | Shared memory by `memfd`, without the old `ashmem` questions | Linux does not have them | yes, as a shim |
   | No kernel tables (BPF) for the network | The sandbox refuses them | yes, as a shim |
   | `netd` replaced by our `osmund-guest network` | The phone does the network, outside | yes |
   | No `ueventd`, no raised memory limit, no real-time priority | A container may not | yes |
   | No Bluetooth, Wi-Fi, NFC, USB, telephony, dialler, messages, `rild` | They belong to the phone | yes, by feature list |
   | Storage from our file server instead of Android's own | Our rules for files | not yet |
   | Our agent instead of a launcher, with permission questions sent to us | Our windows and questions | windows yes, questions not yet |
   | Android's own time limits tripled | On a busy PC its watchdog took a slow start for a hang, and restarted its system | yes |
   | Graphics: Google's software drawing first, Mesa for the Mali later | No GPU yet | software yes |
   | Time zone, languages and a smaller set of built-in apps | Size | no |

5. **Build:** `lunch osmund_box-user && m systemimage vendorimage`.
6. **Pack** as one read-only EROFS file with a dm-verity checksum, and write its licence notices beside it
   (`NOTICE`, and the source offer for the GPL parts).
7. **Test** in the emulator with the same checks as the lab image, before it goes near a phone.
8. **Sign** the checksum at home, with the OSmund release key. Delete the machine and its disk.

**Each month:** the same with the newest security release. Google publishes the fixes at the start of the month.

## Sources

1. https://www.hetzner.com/cloud/general-purpose/
2. https://cloudtally.eu/hetzner-cloud-prices and https://costsignal.org/blog/hetzner-price-increase-2026-alternatives, seen through a search
   summary
3. https://instances.vantage.sh/aws/ec2/c7a.16xlarge (the page does not name the region; taken as US East)
4. https://cloudconsole.dev/aws-pricing/ebs-pricing, prices checked there on 17 November 2026, seen through a search summary
5. https://docs.incredibuild.com/linux/aospb, a seller's comparison, seen through a search summary
6. https://source.android.com/docs/setup/start/requirements
7. https://aspect.build/docs/aspect-workflows/platform/benchmarks/aosp-remote-execution, seen through a search summary
