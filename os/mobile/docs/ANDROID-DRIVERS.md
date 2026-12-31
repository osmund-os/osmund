# Using a phone's own Android drivers in OSmund

Written 31 December 2026. Facts about the Pixel 6 Pro (`raven`) were read from its owner's factory image
CP3A.261005.002.A1, unless a source is given. Web sources were read the same day.

## In short

1. **The idea works for the upper half.** A phone maker's hardware services (HALs) can run in a closed box on OSmund.
   Google's real power service from raven's image ran in ours and answered our own bridge. That was in an emulator, on
   the phone's kernel.
2. **It does not remove the kernel work.** A HAL is only half a driver. The other half is a kernel driver, and those are
   tied to the maker's Android kernel.
3. **Raven:** keep our mainline kernel, and port the few kernel drivers whose HAL is worth having. Use the maker's kernel
   as a lab tool in the second slot, not as the product.
4. **Future phones:** start on the phone's own Android kernel line, rebuilt with the options OSmund needs, and its
   untouched kernel modules. Most hardware could then work early. Move drivers to mainline later, the important ones first.
5. **A new phone still needs a profile and testing**, but should not need new bridges.

## 1. The driver host

```
 OSmund (settings, camera app, compositor ...)
        |  one small, plain protocol for each kind
 ------------------------------------------------- wall: osmund-android-sandbox
 | box:  bridge (ours, Rust)                      |
 |          | binder, private to this box         |
 |       list of services + settings (ours, Rust) |
 |          |                                     |
 |       the maker's HAL, from the owner's image  |
 -------------|-----------------------------------
              |  only the devices its profile names
        kernel driver
```

- **Box:** the launcher built for Android apps, plus named devices. One box for each group of HALs that belong together.
- **Files:** only the HAL and the libraries it needs. For the power service that is **20 MB**, not a whole Android.
- **List of services:** our own `servicemanager`. It accepts only the names in the profile, and only from the right
  user. Asked for anything else, it says "not here" at once, so nothing waits for services only a full Android has.
- **Settings:** our own property store, first written for the fingerprint work. That crate should use this copy once
  both are on main.
- **Bridge:** one for each kind of HAL. It speaks Android's interface on one side and a small protocol on the other.

### One bridge, many phones?

Mostly yes. Android's AIDL interfaces are frozen once published, and new versions only add to them. **But "all AIDL" is
not true for raven.** This is what its image declares:

| HAL | Raven has | Bridge can be shared with newer phones? |
| :--- | :--- | :--- |
| Camera | AIDL `ICameraProvider` 4, named `internal/0` (the program is still called `@2.7`) | Yes |
| Sensors | AIDL `ISensors` 3 | Yes |
| Fingerprint | AIDL `IFingerprint` 3 | Yes |
| GNSS (GPS) | AIDL `IGnss` 3 | Yes |
| Power | AIDL `IPower` 7 | Yes, **built** |
| Thermal | AIDL `IThermal` 3 | Yes |
| Vibration | AIDL `IVibrator` 2 | Yes |
| **Radio** | **HIDL** `IRadio@1.6` | **No.** Older format, needs its own bridge |
| **Audio** | **HIDL** `IDevicesFactory@7.1` | **No** |
| **Screen** | **HIDL** `IComposer@2.4` | **No** |

HIDL has been deprecated since Android 10 [1]. For raven, writing HIDL bridges is not worth it: its modem and sound
already have their own route in OSmund.

### What each bridge involves

| Bridge | Size of the job | What it needs beyond simple calls |
| :--- | :--- | :--- |
| Power, vibration, thermal | Small | Nothing, or simple callbacks |
| GNSS | Small to medium | Callbacks. On raven, three helper programs too (`gpsd`, `lhd`, `scd`), and network for faster fixes, which the box does not give |
| Fingerprint | Medium | Trusty and secure storage. Exists for raven on its own branch, untested on the phone |
| Sensors | Medium | A shared-memory queue for the readings |
| Camera | **Large** | Several streams, graphics buffers, and a queue for settings and results. Months, not weeks (estimate) |
| Radio | Large | Hundreds of calls. Better served by OSmund's own telephony |

`cbd` and `rfsd`, the modem helpers we already run, are the same idea in a looser form: a changed root folder, without
this box around them.

**About the power service:** it proves the method, but is of little use on our kernel. It tunes Google's own scheduler
(`/proc/vendor_sched`), which mainline does not have. Its useful job there is done by the normal kernel.

## 2. The kernel half

### What raven's HALs need from the kernel

| HAL | Devices | In our mainline-based kernel |
| :--- | :--- | :--- |
| Camera | 28 `/dev/lwis-*` devices: sensors, lenses, flash, image processor | **No.** `lwis` is not ported |
| Sensors | `/dev/aoc` and its channels, plus `/dev/magcc`, `/dev/hall_effect_service`, `/dev/display_info` | Partly: the AoC core is there |
| GNSS | A Broadcom BCM4776x on its own bus driver | Built (`CONFIG_BCM4775X_GNSS`). Not known to match what `lhd` expects |
| Fingerprint | `/dev/goodix_fp`, Trusty | Patches exist, untested on the phone |
| Power, thermal | Many files in `/sys` and `/proc` | Mostly absent |

Raven's image has **323 kernel modules**, all built for exactly `6.1.162-android14-11`. They cannot be loaded into
another kernel. The ones looked at (`lwis`, `aoc_core`, `mali_kbase`, `bcm47765`, `goodixfp`, `cpif_page`, `heatmap`) all
declare themselves GPL, so their source must be available and porting is allowed.

### The two ways

| | (a) Our mainline-based kernel, drivers ported | (b) The phone's Android kernel, with its own modules |
| :--- | :--- | :--- |
| **At once** | What mainline and our ports cover | Nearly everything. A Pixel 6a, **the same chip as raven**, is reported with GPU, cameras, calls, data, GPS, Wi-Fi and Bluetooth [2] |
| **Not at once** | Camera above all; each driver is a port | That project reports no deep sleep, no ultrawide camera and no fingerprint [2] |
| **Runs OSmund?** | Yes | **Not as shipped.** See below |
| **Kernel fixes** | From mainline, as fast as we take them | The shared core gets fixes until **July 2029** for `android14-6.1` [3]. The maker's modules only for as long as the maker cares |
| **Maker's HALs and firmware** | Same limit | **Google lists the Pixel 6 Pro as no longer getting updates** [4]. No more fixes for either way |
| **Screen** | Standard Linux display drivers, and Mesa for the GPU | The GPU driver works only with Google's closed library, built for Android. Our compositor would need a bridge for drawing too. That is the largest hidden cost of (b) |
| **Suspend** | Ours to get right | The maker's way expects Android to manage it. The Pixel 6a project loses about 1.3% an hour with the screen off [2] |
| **Work for each new phone** | Large | Small to medium |
| **Lasting** | Yes | Ends when the maker's support ends |

### Why the shipped kernel cannot run OSmund

Read from the configuration inside raven's own `boot.img`. All of these are **off**:

| Off in the shipped kernel | Needed for |
| :--- | :--- |
| `USER_NS`, `PID_NS` | our boxes, including the driver host itself |
| `DEVTMPFS`, `FHANDLE`, `AUTOFS_FS`, `CGROUP_PIDS`, `CGROUP_DEVICE` | systemd and Ubuntu |
| `NF_TABLES` | our firewall |
| `SYSVIPC`, `SECURITY_LANDLOCK`, `SECURITY_APPARMOR`, `VT` | some programs, extra walls, a text console |

So (b) means **rebuilding the kernel's core from Google's published source with these on**, and keeping the maker's
modules as they are. That only works if the change does not disturb the interface the modules were built against.
It is delicate: on one phone, Halium's options changed 10,944 of 17,949 checked symbols, and the stock modules would no
longer load [5]. On the Pixel 6a a kernel prepared for this loads all 203 modules of its boot partition unchanged [2]. So
it can be done, but must be checked for each kernel line.

Some modules are also signed and protected (`MODULE_SIG_PROTECT`), which our own build has to handle.

### Licences

| | May we ship it? |
| :--- | :--- |
| Google's kernel source, and modules under the GPL | Yes, as built by us, with the source |
| HALs, their libraries, firmware, the closed GPU library | **No.** Google's factory images are for use on your own device and may not be redistributed [6] |
| Our bridges, box and profiles | Yes, ours |

So the owner's own image is always needed. The phone, or the installer on the owner's computer, takes the files out of
it. Google's terms also forbid modifying the images or taking them apart. Taking files out for use on the same phone
is probably what a user may expect, but **that needs legal advice before release**.

### Both kernels, one in each slot?

**Possible, and useful for development. Not as the normal setup.**

- Each slot has its own `boot`, `vendor_boot` and `dtbo`, so each can start a different kernel. One OSmund system on the
  data partition can serve both, with a modules folder for each kernel.
- The cost: **the second slot is what makes updates safe.** With a different kernel in it, a failed update has nothing to
  fall back to.
- Firmware is also kept per slot, and both kernels must accept it. The bootloader refuses older versions.
- Some things are shared by both and cannot be undone, above all Trusty's secure storage. Only one kernel may use the
  fingerprint reader. See `FINGERPRINT-RAVEN.md` on its branch.

### Recommendation

**Raven: way (a).** Its support has ended, so (b) would build on parts nobody mends, and much of our mainline work is
done. Use (b) in the second slot only to learn how the hardware behaves, which makes porting quicker. For camera, first
find out how much work porting `lwis` is, because Google's HAL then does the rest.

**A future phone: way (b) first, (a) over time.** Choose phones by these rules:

1. Shipped with a recent Android, so its HALs are mostly AIDL. Check its `vintf` files before choosing it.
2. Several years of updates left. Google promises seven for the Pixel 8 and later [4].
3. A bootloader the owner can unlock, and kernel source that is really published.
4. A GPU that Mesa supports, because that avoids the drawing bridge.

Move to mainline in this order: display and GPU, then power and suspend, then storage and USB. Camera and fingerprint can
stay in their boxes longest.

## 3. The profile: what is written for each phone

`osmund-driver-host` reads this format today. This one is real and was used in the test
(`os/mobile/profiles/drivers/google-raven.profile`):

```
phone google,gs101-raven
set ro.hardware raven
set vendor.powerhal.init 1

service power
  run /vendor/bin/hw/android.hardware.power-service.pixel-libperfmgr
  user 0
  offers android.hardware.power.IPower/default
  device /dev/cpu_dma_latency
```

It holds names and numbers only, never the maker's files. A profile that asks for a disk, memory, input or a terminal is
refused.

| Written for each phone | The same for all |
| :--- | :--- |
| Which programs, users and devices | Box, list of services, settings, log |
| Settings the HALs expect, such as `vendor.powerhal.init` | Bridges |
| Helper programs that must run first | Taking files out of the image, and finding the libraries |
| Quirks: calibration files, start order | Checks that a profile asks for nothing dangerous |
| Which kernel, and its options | Tests |

**Still missing from the format:** files in `/sys` that a HAL may write, folders for calibration (`persist`, always as a
copy), helpers and start order, which image a profile was tested with and its checksum, and the kernel section.

Much of a first draft could be made by a program, because the image itself lists its HALs (`vintf`), their users
(`init/*.rc`) and their devices (`ueventd.rc`). A person must still check it on the phone.

## 4. Security

A HAL is closed code that talks to hardware. The box assumes it may be hostile.

| Rule | State |
| :--- | :--- |
| Only the devices in its profile, each for that service's user alone. The phone's own device files are not changed | **Tested** |
| No network | **Tested** (inherited from the launcher) |
| No user files, no system bus, no other binder | **Tested** (inherited) |
| Its user numbers belong to nobody on the phone | **Tested** (inherited) |
| It can offer only what its profile says: the power service cannot pose as the modem | **Tested** |
| Our bridge runs as another user than the HAL | **Tested** |
| Limits on memory and processes | Built. A HAL that keeps ending is left alone after five starts |
| OSmund treats what a bridge says as untrusted | To do, for each bridge |

**What the box cannot do:** a device can be powerful in itself. A camera or GPU driver can often reach memory through the
hardware, and only the kernel driver and the memory guard in the chip limit that. A bug in the maker's kernel driver is a
bug in our kernel. The camera box should run only while the camera is in use, and the privacy switches must cut the
device, not just ask the HAL.

## What was proved

`tests/test-android-sandbox-vm.sh`, on raven's own kernel image in an emulator:

- **With a stand-in HAL (11 checks):** version, questions, a launch, a touch, nonsense refused, posing as another
  service refused, its own device and no other, and a request for all memory refused.
- **With Google's real `IPower` service (3 checks):** unchanged, from the owner's image. It started, read its own settings
  for raven, registered with our list of services, answered version 7, and acted: told of heavy drawing, it set
  `vendor.powerhal.rendering` in our store.

The maker's files were used from memory, are not in this repository, and were deleted afterwards. The real test runs only
if `MAKER` points to such a folder. CI runs the unit tests, not this emulator test.

**Not proved:** any HAL that touches real hardware, callbacks from a HAL to us, shared-memory queues, HIDL, way (b), and
anything on the phone.

## Next steps

1. Vibration or thermal on the phone: small, visible, and on hardware that already works.
2. Callbacks and the shared-memory queue, then the sensors bridge. That is what raven lacks and what every phone needs.
3. Find out what porting `lwis` takes, before anything is written for the camera.
4. Build an `android14-6.1` kernel with OSmund's options and count how many of raven's 323 modules still load. That can be
   checked without the phone, and it decides whether way (b) is real for us.

## Sources

1. Android, HIDL: https://source.android.com/docs/core/architecture/hidl
2. Ubuntu Touch for the Pixel 6a, an unofficial project, status of 16 October 2026:
   https://github.com/logicalangel/ubuntu-touch-bluejay
3. Android common kernels and their end dates:
   https://source.android.com/docs/core/architecture/kernel/android-common
4. Google, Pixel update times: https://support.google.com/pixelphone/answer/4457705
5. Motorola G73 port, seen through a search summary: https://github.com/dmdhrumilmistry/motog73/pull/6
6. Google, factory images and terms: https://developers.google.com/android/images
