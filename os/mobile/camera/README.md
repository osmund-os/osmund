# Pixel 6 Pro cameras

Status: built on the laptop, **never run on the phone**. The first target is the ultrawide (0.7x).

| Path | What | Licence |
|---|---|---|
| [FINDINGS.md](FINDINGS.md) | How the four cameras are wired, with sources | MIT |
| [RUNBOOK.md](RUNBOOK.md) | The steps to run on the phone, in order | MIT |
| [INTERFACE.md](INTERFACE.md) | How the camera app talks to `osmund-camera` | MIT |
| `../crates/osmund-camera` | Capture, develop, JPEG, video, live picture. Rust, ours | MIT |
| `patches/` | Two kernel patches for 7.3.0-rc6-osmund | GPL-2.0, credit in each |
| `overlays/` | The device tree for the ultrawide | GPL-2.0 |
| `probe/` | A read-only safety check, a kernel module | GPL-2.0, ours |

## Not ours, for Jordan to decide

- **Kernel drivers already in our kernel tree**, GPL, from the Omarchy Mobile kernel: `gs201-csis`,
  `phy-gs201-mipi-dcphy-rx`, `imx386`. Used unchanged. `slg51000-regulator` is mainline's (Dialog), patched here.
- **`v4l2-ctl`** from Ubuntu's `v4l-utils` package (GPL, run as a separate program). `osmund-camera` needs it on the
  phone: CI allows no unsafe Rust in `os/mobile/crates`, and direct camera calls need some.
- **Google's settings for the sensor and the receiver** (two small files made from the phone's own factory image).
  Without them the sensor does not start. They stay in `~/.cache/osmund-raven/private/camera`, are never committed,
  and must not be shipped in a public image. They were made with Omarchy Mobile's MIT `extract-camera-data`, run as is.
- **libcamera is not used.** It would bring autofocus, better colour tools and other apps' support, at the price of
  patches to it that are not ours.
