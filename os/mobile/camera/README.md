# Pixel 6 Pro cameras

Status: built and tested on the laptop. On the phone only runbook steps 0 and 1 have run: **no camera driver has yet**. The first target is the ultrawide (0.7x).

| Path | What | Licence |
|---|---|---|
| [FINDINGS.md](FINDINGS.md) | How the four cameras are wired, with sources | MIT |
| [MULTI-CAMERA-RAVEN.md](MULTI-CAMERA-RAVEN.md) | Verified 4-camera hardware map, patches and multi-lens bring-up for Pixel 6 Pro (`raven`) | MIT |
| [RUNBOOK.md](RUNBOOK.md) | The steps to run on the phone, in order | MIT |
| [INTERFACE.md](INTERFACE.md) | How the camera app talks to `osmund-camera` | MIT |
| `../crates/osmund-camera` | Capture, develop, JPEG, video, live picture, and the settings maker. Rust, ours | MIT |
| `../crates/osmund-camera/examples/vendor_boot.rs` | Puts device trees into a `vendor_boot` image and proves nothing else changed. Laptop only | MIT |
| `patches/` | Kernel patches for 7.3.0-rc6-osmund (PMIC GPIOs, SLG51000, S5KGN1, IMX663/IMX586, AK7377) | GPL-2.0, credit in each |
| `overlays/` | Device tree overlays for ultrawide (`raven-camera-ultrawide.dtso`) and all four lenses (`raven-camera-multi.dtso`) | GPL-2.0 |
| `probe/` | A read-only safety check, a kernel module | GPL-2.0, ours |

`osmund-camera` talks to the kernel itself: no v4l-utils, no libcamera. The kernel calls, and the crate's only unsafe
code, are in `src/sys.rs`, written from the kernel's headers; CI names that one file. It uses two Rust libraries,
`libc` and `serde_json`.

## The settings files, once for each phone

The sensor and the receiver need two small files of settings that Google has not published. Each owner makes them on
their own computer from their own phone's factory image:

    cargo run --release --manifest-path os/mobile/Cargo.toml -p osmund-camera --bin osmund-camera-settings -- \
      --from raven-...-factory-....zip --out ~/my-phone-camera

It takes about 25 seconds and needs 650 MB free for a moment. Copy the two files to `/usr/lib/firmware/osmund/camera` on
that phone. They are Google's: never commit them, and never put them in an image (the image script stops if they are).

It reads the zip, the disk image and the library with code of our own, then works two small functions of the library
through in an interpreter of our own; the library never runs. An unknown version of the library gives a plain error.
Checked with CP3A.261005.002.A1 (2026-12-31) against files made earlier by another project's tool with a full emulator:
the receiver's file is identical, and so are three of the sensor's four picture sizes. In the fourth, 4032x2272, ours is
the right one: the library picks it by the chip's revision, which the other tool misread. We don't use that size.

## Tests

    cargo test --manifest-path os/mobile/Cargo.toml -p osmund-camera
    os/mobile/tests/camera-vm-test.sh [KERNEL]     # against the kernel's vimc and vivid, in a virtual machine
    os/mobile/tests/test-phone-camera.sh OSMUND-SHELL OSMUND-CAMERA     # the app itself, without a screen

## Not ours

Three kernel drivers already in our kernel tree, GPL, from the Omarchy Mobile kernel, used unchanged: `gs201-csis`,
`phy-gs201-mipi-dcphy-rx` and `imx386`. `slg51000-regulator` is mainline's (Dialog), patched here.
