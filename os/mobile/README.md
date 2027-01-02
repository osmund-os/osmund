# OSmund Mobile (`os/mobile/`)

**Native Linux on ANY phone — NOT base Android.**  
**Zero CPU emulation for Apple iOS (`.ipa`) & Android (`.apk`) apps via per-app Bubblewrap/seccomp sandboxes. Apple-grade Liquid Glass UI. Unified Apple `.pkpass` & Google Wallet support. `0 MiB` idle local AI.**

`os/mobile/` is the mobile pillar of the [OSmund](../../README.md) monorepo. Its primary architecture is **Native ARM64 Linux** (`systemd`, LUKS2 FDE, Btrfs snapshots, **`osmund-wm`** mobile Wayland compositor, **`osmund-shell`** Qt6/QML touch UI, `0 MiB` idle local AI, and shared `#![forbid(unsafe_code)]` Rust traits from `osmund-core`, `osmund-mcp`, and `osmund-doctor-core`). Whenever legacy Android apps are needed, OSmund runs them **inverted inside a frozen, zero-trust Linux sandbox** (`osmund-android-sandbox`: Waydroid LXC with `cgroup v2` freezer or KVM microVM) with zero access to host `/home` and `0%` background CPU.

---

## Native-Linux-First Universal Architecture (Supporting Any Phone)

| Track | Role | Target Phones | Host OS | Android Apps | UK Contactless Tap-to-Pay |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`native-mainline`** *(Primary OSmund Mobile)* | Pure upstream Linux ARM64 | **Fairphone 4/5**, **SHIFTphone 8**, **OnePlus 6/6T**, **PinePhone Pro**, **Librem 5**, **FuriPhone**; **dev bring-up** on **Pixel 6 Pro (`google-raven`)** (`linux-postmarketos-gs101`) | **Native Mainline Linux ARM64** (`osmund-wm` + `osmund-shell` + LUKS2) | Inverted **`osmund-android-sandbox`** (Waydroid LXC / KVM microVM, frozen at `0%` idle CPU) or Bubblewrap PWAs | ✅ **Garmin Pay** (direct UK banks: Starling, Monzo, Chase UK, Revolut, Santander — phone NFC OFF) or **Fidesmo** passive ring/strap (via Curve) / physical card |
| **`native-halium`** *(Universal Native Linux Bridge)* | Native Linux on phones whose mainline drivers are WIP | **Any unlockable ARM64 Android phone** with a Halium vendor-kernel tree (Pixel 3a, Pixel 8 Halium 16, Sony Xperia 10, Volla, Motorola, Xiaomi, future `raven` GS101 Halium) | **Native Linux ARM64 userspace** (`systemd` + `osmund-wm` + `osmund-shell`) over thin containerized vendor-kernel HAL | Same inverted **`osmund-android-sandbox`** (Waydroid LXC / Bubblewrap PWAs) | ✅ Same decoupled EMV wearable (**Garmin Pay** / **Fidesmo**) / physical card |
| **`transitional-avb`** *(Optional Temporary Bridge)* | Temporary bridge ONLY while mainline/Halium drivers mature on a specific SoC | Custom-AVB relockable phones (e.g., Pixel 6 Pro `raven` today if telephony/camera is required before GS101 mainline finishes) | Hardened relocked-AVB base (`avb_custom_key`) + pKVM/AVF OSmund Linux | Native + AVF Linux | ✅ Curve Pay (host HCE) or Garmin/Fidesmo |
| **`companion-locked`** *(Locked-Bootloader Fallback)* | Strictly for OEM phones that physically block bootloader unlocking | Locked Samsung / Motorola / corporate Android phones | Stock OEM locked OS + AVF OSmund Linux | Stock + OSmund Linux | ✅ Google Wallet (stock factory attestation untouched) |

> **100% Technical Honesty Guarantee:**
> - **Pure Linux + Sandboxed Android:** Everyday Android apps run cleanly inside `osmund-android-sandbox` (`0%` background CPU when frozen, zero host `/home` access). **Google Wallet** will **never** work inside Waydroid/KVM (requires OEM factory-locked Titan M2 `STRONG_INTEGRITY`), and **Curve Pay** inside a Linux Android sandbox is experimental/unreliable without spoofing — which OSmund strictly forbids ([`TRUST.md`](../../TRUST.md)). For rock-solid UK tap-to-pay on **100% Native Linux today**, use a decoupled EMV Secure Element (**Garmin Pay** directly with Starling/Monzo/Chase/Revolut, or **Fidesmo** passive ring via Curve). Read [`docs/NATIVE-LINUX-ANDROID-SANDBOX.md`](./docs/NATIVE-LINUX-ANDROID-SANDBOX.md) and [`docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md`](./docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md).

---

## Documentation Index

| Document | Contents |
| :--- | :--- |
| [`web-installer/index.html`](./web-installer/index.html) | **GrapheneOS-style Zero-CLI WebUSB Browser Installer (`https://osmund.uk/mobile/install`):** real WebUSB Android Fastboot bulk driver (`fastboot-webusb.js`), auto-detects connected phones, verifies every SHA-256 digest via Web Crypto before flashing, and supports custom AVB relock |
| [`docs/APPLE-ANDROID-AOT-AND-WALLET.md`](./docs/APPLE-ANDROID-AOT-AND-WALLET.md) | **Zero-Emulation Apple iOS & Android AOT Sandboxes + Unified Wallet (`osmund-wallet`):** `osmund-abi-core` static Wayland/Vulkan/PipeWire bridge, Bubblewrap/seccomp/W^X per-app isolation, Apple `.pkpass` + Google Wallet passes, Google Wallet EMV OEM/eSE roadmap & Apple-grade Liquid Glass alignment |
| [`docs/NATIVE-LINUX-ANDROID-SANDBOX.md`](./docs/NATIVE-LINUX-ANDROID-SANDBOX.md) | **Inverted Sandbox Blueprint:** Native Linux host + Waydroid LXC (`cgroup v2` freezer) / KVM microVM / Bubblewrap PWA, `nftables` netns isolation, `osmund-nfcd` experimental NCI passthrough & honest UK payment boundaries |
| [`docs/ARCHITECTURE.md`](./docs/ARCHITECTURE.md) | Universal phone abstraction, shared `osmund-core` / `osmund-mcp` / `osmund-doctor-core` traits, `osmund-shell` QML touch UI, `osmund-wm` mobile compositor, and `0 MiB` idle local AI |
| [`docs/RESEARCH-OMARCHY-MOBILE-LINUX.md`](./docs/RESEARCH-OMARCHY-MOBILE-LINUX.md) | Research on Omarchy Mobile (`Omamobile`, `Omdroid`, `Omalauncher`, `Portal`), postmarketOS (`linux-postmarketos-gs101`), Ubuntu Touch/Halium, Droidian, Mobian, Sailfish OS, Phosh/Plasma Mobile/Hyprland Mobile, and GrapheneOS |
| [`docs/ANDROID-SANDBOX.md`](./docs/ANDROID-SANDBOX.md) | Decision on running Android apps without Waydroid: what must be AOSP, what is ours, which apps will refuse, and what the first container tests prove |
| [`docs/ANDROID-DRIVERS.md`](./docs/ANDROID-DRIVERS.md) | Running a phone maker's own hardware services in a closed box: what is generic, what each phone needs, and which kernel to use |
| [`docs/MODEM.md`](./docs/MODEM.md) | How calls, texts, mobile data and sound work on the Pixel 6 Pro: our own Rust services, how the modem's memory is kept safe, and how to move a phone over |
| [`docs/BLUETOOTH.md`](./docs/BLUETOOTH.md) | Pairing, headphones and keyboards, what the kernel lacks, and how calls could go to a headset |
| [`docs/SPEAKERS.md`](./docs/SPEAKERS.md) | How loud the Pixel 6 Pro's speakers can be: what limits them, how music gets louder for the same heat, and the test that finds the level |
| [`docs/GPU.md`](./docs/GPU.md) | The Pixel 6 Pro's graphics chip: what Mesa and the kernel need, the tests from harmless to heavy, and what comes after |
| [`docs/PIXEL6PRO-HARDWARE-MATRIX.md`](./docs/PIXEL6PRO-HARDWARE-MATRIX.md) | Subsystem-by-subsystem hardware support matrix for **Pixel 6 Pro (`raven` / Tensor GS101)** + cross-family comparison across Pixel 8/9/10, Fairphone 5, PinePhone Pro, and generic ARM64 phones |
| [`docs/FINGERPRINT-RAVEN.md`](./docs/FINGERPRINT-RAVEN.md) | Pixel 6 Pro under-screen fingerprint sensor: what it needs, what it would write to the phone, and the staged plan. Not run on a phone yet |
| [`docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md`](./docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md) | Cryptographic reality of Play Integrity, Titan M2 `avb_custom_key`, UK banks, Curve Pay, Garmin Pay, Fidesmo, Linux `neard`/`libnfc`, and sandboxed NFC limits |

---

## Calls, texts and contacts

`crates/osmund-telephony` is the one program behind Phone, Messages and Contacts. It keeps everything in one SQLite file only its owner can read (`~/.local/share/osmund/comms.db`), and `telephony watch` writes the small state file the shell follows. The modem is behind the `Modem` trait in `src/modem.rs`; `src/socket_modem.rs` is a stand-in until OSmund's own modem service takes over.

It has SQLite in it, so building it for the phone needs a C compiler for arm64 (`gcc-aarch64-linux-gnu` on Ubuntu). Plain `cargo build` leaves it out:

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-telephony --release --target aarch64-unknown-linux-gnu
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-telephony
```

It goes to `/usr/local/bin/osmund-telephony` (`build-osmund-mobile-os.sh --telephony-bin`). `/usr/lib/osmund/telephony` starts it, and `telephony --help` lists what it does.

## Alarms, timers and the stopwatch

`crates/osmund-clock` is the one program behind Clock. It keeps everything in `~/.local/share/osmund/clock.json`, which only its owner can read. `clock watch` belongs to the shell: it sleeps on a kernel timer until the next thing is due, rings, and writes the small state file the shell follows. It has no C in it, so no C compiler is needed:

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-clock --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-clock
```

It goes to `/usr/local/bin/osmund-clock` (`build-osmund-mobile-os.sh --clock-bin`). `/usr/lib/osmund/clock` starts it, and `clock --help` lists what it does. It needs the `tzdata` package.

- An alarm sounds in Silent. Its own volume (`volume set alarm`) never goes below 30, and it rises over 30 seconds. If the speaker is turned down or muted, it is turned up while the alarm rings and put back afterwards.
- If the phone was off when an alarm was due, it still rings within 5 minutes. After that it is reported as missed. So is one that rings for 10 minutes with nobody there.
- During a call it makes one soft note, and rings properly if it is still waiting when the call ends.

### When the phone learns to sleep

Alarms ring today because the phone never suspends. Before suspend is turned on, all of this must be true:

1. The kernel has a driver for the hardware clock and can wake from it: `/sys/class/rtc/rtc0/wakealarm` exists, and `rtcwake -m mem -s 60` wakes the phone.
2. `osmund-clock-wake.path` is enabled. When the next ring changes, it runs `clock arm-rtc` as root, which sets the wake-up 20 seconds early. Nothing else may use `rtc0`'s wake-up, or the last one to write wins.
3. Whatever suspends the phone waits until that has run, and does not suspend while something rings or is due within a minute. `$XDG_RUNTIME_DIR/clock-next` has the time of the next ring, in seconds since 1970, or 0.

The kernel may not start a phone that is fully off for an alarm. That depends on the bootloader, and is not planned here.

## Picking text

Hold a word, or tap it twice, in any of our own panels: two handles, a magnifier, and a bar with what can be done. A panel has one `controls/PhoneSelect.qml`; `PhoneText`, `PhoneEntry` and `EditLine` hand it the finger. `controls/TextPlaces.js` works out where letters are and never cuts one in half. `controls/PhoneClip.qml` is the only file that knows the clipboard.

`crates/osmund-text` says what a text is (link, phone number, address, time, code, sum), with no network. It offers; the person taps. Calls, texts, contacts and alarms are only filled in. A link that is not encrypted, or is written to look like another, asks first. Which map and mail service opens an address is in Settings, Maps & Email; `src/choices.rs` is the only file that knows them.

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-text --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-text
node os/mobile/tests/test-text-places.mjs <osmund-shell>
os/mobile/tests/test-text-select.py <osmund-shell> <osmund-text> <osmund-keys>
```

It goes to `/usr/local/bin/osmund-text` (`build-osmund-mobile-os.sh --text-bin`). `/usr/lib/osmund/text` starts it.

Apps pick text their own way. Firefox and web apps have handles and a menu, which `/usr/lib/osmund/firefox-touch` makes large enough. In the terminal two taps pick a word, four a line, and a hold and a drag the rest; it is copied at once.

## The assistant

`crates/osmund-assistant` understands simple commands by itself, and asks an AI only if the owner turned one on. How it works, what is shared with the desktop, and what a wake word would cost: [`docs/ASSISTANT.md`](./docs/ASSISTANT.md). The OSmund AI app, with threads on the phone and on your computer, is in the same program: [`docs/AI-APP.md`](./docs/AI-APP.md).

`crates/osmund-notify` takes notifications from apps and from the phone itself, and says what the shell may show where: [`docs/NOTIFICATIONS.md`](./docs/NOTIFICATIONS.md).

`crates/osmund-speech` turns speech into words on the phone, with our own engine and nothing sent. The model, its licence, how many mistakes it makes, and voice typing: [`docs/SPEECH.md`](./docs/SPEECH.md).

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-assistant --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-assistant
os/mobile/tests/test-phone-assistant.sh <osmund-shell> <osmund-assistant>
```

It goes to `/usr/local/bin/osmund-assistant` (`build-osmund-mobile-os.sh --assistant-bin`). `/usr/lib/osmund/assistant` starts it, and `assistant --help` lists what it does. It needs `curl`, `at-spi2-core` (to read apps) and `pipewire` (for the microphone).

## Battery

`crates/osmund-battery` counts what uses the processor, app by app, and slows the larger cores while the screen is dark. `phone-apps` freezes apps that are out of sight. What was found, what it saves, the settings, and how to try real sleep: [`docs/BATTERY.md`](./docs/BATTERY.md).

```bash
RUSTFLAGS="-C linker=rust-lld" \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-battery --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-battery
python3 os/mobile/tests/test-phone-freeze.py
node os/mobile/tests/test-phone-dark.mjs <osmund-shell>
```

It goes to `/usr/local/bin/osmund-battery` (`build-osmund-mobile-os.sh --battery-bin`). `osmund-battery-use.service` runs it, and `/usr/lib/osmund/battery-use` answers Settings.

## Files

`crates/osmund-files` stands between the Files page and Flea's engine: folders, search, the Trash, pictures, text and call recordings. How it works, Flea's licence, choosing a file from another panel, and what the browser's file dialog would need: [`docs/FILES.md`](./docs/FILES.md).

## The everyday apps

`crates/osmund-everyday` is behind Calculator, Notes, Calendar and Weather; Photos uses `osmund-files`. What each keeps and where, what they don't do, and why a new page of ours is made only when it is opened: [`docs/EVERYDAY.md`](./docs/EVERYDAY.md). Where weather may come from: [`docs/WEATHER.md`](./docs/WEATHER.md).

## Quick Verification

```bash
# 1. Build & test zero-unsafe Rust crate
cargo test --manifest-path os/mobile/Cargo.toml --all-targets

# 2. Inspect Native Linux status, inverted Android sandbox, payments, universal classifier & native MCP server
cargo run --manifest-path os/mobile/Cargo.toml -- devices
cargo run --manifest-path os/mobile/Cargo.toml -- status --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- sandbox --device qualcomm-fairphone5
cargo run --manifest-path os/mobile/Cargo.toml -- payments --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- classify --soc qualcomm --mainline-ready
cargo run --manifest-path os/mobile/Cargo.toml -- mcp-selftest --device google-raven
# Configure Display Safe Area / broken-screen dead-zone masking (~/.config/osmund/display-safe-areas.json):
cargo run --manifest-path os/mobile/Cargo.toml -- safe-area set --device google-raven --preset cracked-bottom --json
# Start native JSON-RPC 2.0 MCP stdio server (0 vision tokens, <1 ms local round-trip):
cargo run --manifest-path os/mobile/Cargo.toml -- mcp --device google-raven

# 3. Run reproducible RAM, startup, compositor & deep-sleep benchmarks
bash os/mobile/scripts/bench-mobile.sh --all

# 4. Build QEMU test images (they do not boot on a phone, so never flash them)
bash os/mobile/image/build-osmund-mobile-os.sh --device google-raven --arch aarch64

# 5. Boot and verify the real ARM64 OSmund Mobile OS inside QEMU ARM64 (executed automatically in CI!)
bash os/mobile/scripts/qemu-boot-test.sh --device google-raven --arch aarch64

# 6. Validate all manifests, canonical theme parity, Liquid Glass QML screens & touch gesture physics
python3 os/mobile/tests/test-mobile-profiles.py
node os/mobile/tests/test-gesture-physics.mjs
```
