# Fingerprint on the Pixel 6 Pro (raven)

Status, 31 December 2026: **prepared on a computer. Nothing has run on a phone, and nobody is known to have done this on raven.** The nearest working case is the Pixel 7 and 7 Pro (gs201) in [Omamobile](https://github.com/omamobile), which has no fingerprint plan for raven or gs101.

Two steps need the owner, never a script: **stage 5 writes the phone's secure storage (RPMB) and cannot be undone**, and any use of `fastboot oem udfps` writes the calibration partition.

Sources: the owner's factory image CP3A.261005.002.A1 (vendor, vendor_dlkm, dtbo, tzsw, abl), kernel 7.3.0-rc6-osmund, Google's published GPL panel driver and AOSP interfaces, and Omamobile's notes on how gs201 behaves.

## What raven has

| | Raven | Pixel 7 Pro, where it works | Seen in |
|---|---|---|---|
| Sensor | Goodix G6, optical, under the screen | Goodix G7 | `libgf_hal.so`: `vendor/goodix/udfps/g6_trusty/`; same `Delmar` code family |
| Trusty app | `g6.app`, 11 MB, signed and encrypted | `g7.app` | `init.raviole.rc:45` |
| Service | `fingerprint-service.goodix`, AIDL version 3 | the same interface | `vintf/manifest/fingerprint-goodix.xml` |
| Interrupt | `gpa9-2`, rising | the same | dtbo entry 6 (MP1.0), `goodixfp` |
| Reset | **`gpp4-3`**, active low | `gpp1-1`, which on raven is the GPS chip | dtbo entry 6 |
| Power | **main PMIC LDO27M**, "L27M_UDFPS_AVDD" | second PMIC LDO15S | dtbo entry 6 |
| SPI bus | owned by Trusty. The stock driver uses no SPI or clock function | the same | symbols of `goodixfp.ko` |
| Driver interface | `/dev/goodix_fp`, ioctl `'g'`, netlink 25 | the same | code of `goodixfp.ko` |
| Place | 720, 2361 | the same | touchscreen node, `sec,fod_coords` |
| Panel | S6E3HC3; its light works **only at 120 Hz** | S6E3HC4, any rate | Google's `panel-samsung-s6e3hc3.c`, `s6e3hc3_extra_lhbm_settings` |
| Trusty | "Project: slider", build 15644732 | "cloudripper" | `tzsw.img`; Omamobile started this same build on a raven |

Stock starts the storage service, then loads `g6.app`, then starts the fingerprint service. Capture and matching happen inside Trusty, so a plain Linux driver for the sensor is not possible.

## What was missing

| | State |
|---|---|
| Trusty driver, binder, RPMB access, shared memory for the loader | already in our kernel |
| Sensor's power rail | already described, `avdd_udfps` in `gs101-pixel-common.dtsi:426` |
| Sensor driver | `kernel-patches/gs101/0001`, by Derek Ross |
| Light over the sensor | `0002` and `0003`: the panel's own colour has to be read first, and the screen has to be at 120 Hz |
| Device tree node | `0004`, disabled |
| Android's side of it | `os/mobile/crates/osmund-fingerprint`, `os/mobile/fingerprint-android` |

The patches apply to the raven tree (`e1e6adb69`) and compile without warnings. No full kernel was built.

## What would be written to the phone

| Where | Written? |
|---|---|
| **RPMB** (secure storage, cannot be backed up) | **Yes, from stage 5 on, at every start.** Trusty starts a new store for things that a factory reset clears. Android's fingerprints and PIN checks do not come back |
| **persist:/ss/0** (Trusty's lasting store) | Not by us. Trusty gets a copy. **See below: on this phone that matters more than on a Pixel 7 Pro** |
| mfg_data (the sensor's calibration) | Never. The service opens it for writing, so it gets a copy that is thrown away |
| efs, modem, boot, everything else | Never |
| Linux's own disk | copies, Trusty's files, one random secret, who the owner is |

**The lasting store is in use on this phone.** In the backup of 30 December it is 7 MB and was last written that same day. On Omamobile's Pixel 7 Pro it had not changed since 2022, and never changed afterwards. Here Trusty may write to its copy. The RPMB then agrees with the copy and no longer with persist, and Android may treat its secure storage as tampered with. Keys that Android keeps there, such as those that prove this is a genuine phone, could be lost for good. If the copy changes, our program stops and asks the owner again.

**mfg_data is not in the existing backup.** Back it up before anything else.

**OSmund does not yet protect persist and mfg_data by itself.** Omamobile makes them read-only at boot. Our program does it only when it runs.

**`sg` gives root raw access to every partition.** It is now kept from loading by itself.

## Plan

Each stage is one step, with the phone's owner there from stage 4. Stop at the first surprise. "Undo" is a restart unless it says otherwise.

| Stage | Do | Expect | Stop if |
|---|---|---|---|
| **1. Look** (changes nothing) | `ls -l /dev/trusty-ipc-dev0 /dev/dma_heap/system`; the trusty lines in `dmesg`; find `mfg_data` and `persist` in `/sys/class/block/*/uevent`; the state and voltage of `avdd_udfps` in `regulator_summary` | Trusty "slider", API 5; both partitions there; 2.5 to 3.3 V | anything is missing, or either partition is mounted |
| **2. Back up** (only reads the phone) | read `mfg_data` and `persist` to another computer, and compare their sha256 | the same on both. Note whether `mfg_data` is all zeros | they differ |
| **3. New kernel** (writes the boot partitions) | patches 0001 to 0004, node still disabled. Undo: the previous boot images | everything as before; `local_hbm_mode` reads 0 | screen, touch, sound or Wi-Fi changed |
| **4a. Trusty** (writes nothing) | `osmund-fingerprint look` | loader, keymaster and gatekeeper answer; the fingerprint app does not yet | one of the three does not |
| **4b. Light** | screen on at 120 Hz: `osmund-fingerprint light` | a very bright circle over the sensor for a second, and the panel's colour in `dmesg` | it is elsewhere, flickers, or stays |
| **4c. Power** | the node set to "okay", then open `/dev/goodix_fp` for two seconds. Undo: the previous boot images | the rail goes on, interrupts count, the rail goes off | another rail changes, or no interrupt comes |
| **5. Secure storage. CANNOT BE UNDONE** | the owner: `osmund-fingerprint copy`, then `agree`, then `start storage` | "the secure storage is ready"; Trusty's log loads `tp` and `tdp` and starts a new `td` | "corrupt", a MAC or RPMB error, or `tdp` not loaded. Restart. Do not try again |
| **6. App, keys, service** | after a restart each: `start loader`, `start keys`, `start hal` | "g6.app is loaded"; the service reports its sensor | the service waits for something, or ends |
| **7. A finger** | after a restart: `start bridge` and `osmund-fingerprint reader`, then `osmund-fingerprint finger enroll` and `verify` | about 20 touches; the right finger matches, another does not | "touch-again 9" (too dark) each time: the light. "blocked": wait |
| **8. Lock screen** | turn on `osmund-fingerprint.service` and `osmund-finger.service` | the target shows over the sensor; the PIN still works | the PIN does not work: turn both off |

Run a start in the background, for example `systemd-run --unit=fp osmund-fingerprint start storage`, and end it with `osmund-fingerprint stop`. There is one start per boot, because a second one crashed Trusty on a Pixel 7 Pro.

After stages 5, 7 and 8, compare `store/0` with its recorded sha256. If it changed, talk to the owner before the next start.

## Can it work?

Probably, about two in three. The sensor family, the driver interface, the service and the Trusty interface are those that work on gs201, and Omamobile has already started this Trusty build on a raven. In the way of that:

1. **The light has never been lit on this panel by Linux.** Wrong colour or flicker means dark pictures. The most likely trouble, and it can be tested in stage 4b before anything is written.
2. **`g6.app` has never run without Android.** It may want something the newer app does not. It can only be tried after stage 5.
3. **Trusty's log on raven has an error** at its start that was not seen on gs201: `gsaproxy: Failed (-1) to set GSA mbox DMA buf`. It did not stop sound. It is not known whether the sensor's bus needs that.

## Not checked without the phone

Binder calls to Google's service, the light, the sensor's power, and everything inside Trusty. Checked on a computer: under emulation, six of Google's seven programs start with our stand-ins and settings, and stop only at the missing binder or Trusty device. The seventh, `vndservicemanager`, was not tried with them.

## What is not ours

| | Whose | Can we do without it? |
|---|---|---|
| `g6.app`, the fingerprint service and its libraries | Google and Goodix, proprietary | No. Never shipped: `osmund-fingerprint extract` takes them from the owner's own image |
| KeyMint, Gatekeeper, storage and loader services, binder, C library | Google, from the same image | No, `g6.app` needs them |
| Trusty itself | Google, in the phone's firmware | No |
| Kernel patches 0001 and 0002, and part of 0003 | Derek Ross and Google/Samsung, GPL-2.0 | Only by writing them again |
| `rustix`, `flate2` | Rust libraries, MIT or Apache-2.0 | Yes, with more code |
| `fprintd` and `libfprint` | freedesktop.org | Not used on raven. The same helper asks fprintd on phones with an ordinary reader |
