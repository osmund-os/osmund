# OSmund Mobile Architecture (Native Linux First)

> **Design Principle:** **Native Linux is always the host OS** — never base Android. One hardware-agnostic `#![forbid(unsafe_code)]` Rust & QML mobile core (`os/mobile/`) supports **any smartphone** via pure mainline Linux (`native-mainline`) or a thin vendor-kernel Halium HAL bridge (`native-halium`), isolating legacy Android apps inside an inverted, frozen zero-trust sandbox (`osmund-android-sandbox`).

---

## 1. Monorepo Trait Integration (`#![forbid(unsafe_code)]`)

`os/mobile/crates/osmund-mobile` implements the exact shared traits from `core/crates/` used by `os/linux`, `os/windows`, and `os/headless`, with zero `unsafe` code and zero `dyn` dispatch on hot paths:

| Shared Crate | Trait / Contract | OSmund Mobile Implementation (`osmund-mobile`) |
| :--- | :--- | :--- |
| `osmund-core` | `OsAdapter` | `MobileAdapter` reports Native Linux host health, telemetry status (`telemetry_disabled = true`), idle RAM budget, and Btrfs / A-B slot snapshots (`btrfs-native-mainline-*`, `btrfs-native-halium-*`) |
| `osmund-core` | `ThemeTarget` | Applies canonical `OSMUND_ADMIRALTY` (`#040b1c`, OLED deep-navy power savings) and `OSMUND_WHITE_CLIFFS` (`#f7f5f0`) across `osmund-shell` QML and `osmund-wm` |
| `osmund-core` | `SecurityAuditor` | Audits all 5 **Cyber Essentials Plus v3.3.1** controls: default-deny `nftables` + isolated Android sandbox netns, LUKS2/FBE encryption, kernel/vendor EOL advisories, zero telemetry, and strict zero-trust sandbox enforcement (forbidding host `/home` mounts, privileged GMS, and Play Integrity spoofing) |
| `osmund-mcp` | `ComputerDriver` + `TakeoverGate` + `SemanticUiBackend` + `serve_semantic_mcp_stdio` | `MobileTouchDriver` and `MobileSemanticBackend` (`osmund-mobile mcp`) wire directly to Core PR #58's canonical `servers.osmund-ui` contract (13 `ui_*` tools: `ui_observe`, `ui_find`, `ui_click`, `ui_right_click`, `ui_hover`, `ui_type`, `ui_key`, `ui_scroll`, `ui_focus`, `ui_set_prop`, `ui_ipc_call`, `ui_set_layout`, `ui_stop`) with **0 vision tokens** and **< 1 ms** local round-trip, guarded by `takeover_grace_ms = 2500`, physical **touch-yank override**, **lock-screen pause**, **password/PIN masking & `redact_pii_cow()`**, and **hard payment/banking/NFC isolation** |
| `osmund-doctor-core` | `DoctorProbe` + `DoctorFixer` | `MobileDoctor` detects and repairs stuck NFC while locked, idle local AI RAM leaks (`> 0 MiB`), stale HUD state, telemetry regressions, and vendor EOL advisories |

---

## 2. Native-Linux-First Stack + Inverted Android Sandbox

```mermaid
flowchart TD
    Profile["Declarative Device Profile TOML\n(google-raven, qualcomm-fairphone5,\nlinux-first-pinephonepro, google-pixel-modern,\nor generic-arm64-phone)"] --> Classifier["Universal Device Classifier\n(Native Linux Preferred)"]

    Classifier --> T1["Track 1 (Primary): native-mainline\nPure Mainline Linux ARM64 Kernel"]
    Classifier --> T2["Track 2 (Universal Bridge): native-halium\nNative Linux Userspace + Thin Halium HAL"]
    Classifier --> T3["Track 3 (Temporary Only): transitional-avb\nCustom-AVB Bridge while SoC drivers WIP"]
    Classifier --> T4["Track 4 (Locked OEM Only): companion-locked\nStock Locked + AVF Linux"]

    T1 --> Host["Native OSmund Mobile Linux Host\n• osmund-wm (Wayland 10-120Hz LTPO VRR)\n• osmund-shell (Qt6/QML Touch)\n• OSmund Local AI (0 MiB Idle)\n• Bubblewrap Native Apps & Bank Web PWAs"]
    T2 --> Host

    Host --> Sandbox["Inverted osmund-android-sandbox\n• Waydroid LXC (cgroup v2 freezer = 0% idle CPU)\n• OR KVM/crosvm ARM64 microVM\n• Isolated nftables netns + zero host /home mount"]
```

For the full sandbox, `cgroup v2` freezer, `nftables` netns, and NFC passthrough specification, see [`NATIVE-LINUX-ANDROID-SANDBOX.md`](./NATIVE-LINUX-ANDROID-SANDBOX.md).

---

## 3. OSmund Compositor (`osmund-wm`) & Shell (`osmund-shell` QML)

- **`osmund-wm` Mobile Mode ([`compositor/osmund-wm-mobile.conf`](../compositor/osmund-wm-mobile.conf)):** Full-bleed portrait monocle stack that automatically switches to 2-pane tiling on landscape/tablets/USB-C DisplayPort monitors; 10–120Hz LTPO VRR (`select_ltpo_refresh_hz` verified at ~2.3–3.5 ns/op); `noscreenshare` privacy rules on banking/payment/PIN windows.
- **`osmund-shell` QML Touch Profile ([`shell/MobileShell.qml`](../shell/MobileShell.qml)):** Consumes the 11 canonical tokens from [`core/themes/manifest.json`](../../core/themes/manifest.json), shows live **Native Linux Host + Frozen Android Sandbox (`0% CPU`) + `0 MiB` Local AI** posture, and enforces `48dp` minimum touch targets.

---

## 4. Zero-Bloat Power, RAM & Local AI Budgets

| Resource | Native Mainline / Halium Budget | Enforcement |
| :--- | :--- | :--- |
| **Native Linux Host Idle RAM** | `<= 320–360 MiB` | `zram`, `systemd-oomd`, zero Electron/GMS daemons |
| **Android Sandbox Idle CPU** | **`0%` CPU** (frozen) / `<= 220–340 MiB` active | `osmund-android-sandbox.slice` (`cgroup v2` freezer + `MemoryMax`) |
| **Local OSmund AI Idle RAM** | **`0 MiB`** | Socket-activated on-demand runner; unloads weights after `60s` idle |
| **Compositor Frame Budget** | `<= 8.33 ms` @ 120Hz / `<= 16.67 ms` @ 60Hz | Damage-tracked Wayland repaints, VFR enabled |
| **Alignment with `TRUST.md`** | Zero backdoors, zero telemetry, zero Play Integrity spoofing | Audited continuously by `SecurityAuditor` & CI |

---

## 5. Native AI MCP & Live Semantic Mobile UI Tree (`0 Vision Tokens`, `< 1 ms`)

`osmund-mobile mcp` embeds a zero-`unsafe`, zero-dependency **JSON-RPC 2.0 MCP stdio & Unix-socket server** (`os/mobile/crates/osmund-mobile/src/mcp_server.rs` + `semantic_ui.rs`) wired directly to Core PR #58's **`osmund_mcp::semantic::SemanticUiBackend` + `serve_semantic_mcp_stdio`** (`core/mcp-spec/osmund-mcp-contract.json` → `servers.osmund-ui`):

- **Live Semantic UI Tree:** Every screen in `os/mobile/shell/` (`MobileShell.qml`, `LockScreen.qml`, `QuickSettingsDrawer.qml`, `AppLauncherGrid.qml`, `PaymentSandboxCard.qml`, `VirtualKeyboard.qml`) exposes matching `objectName`, `Accessible.role`, and `Accessible.name` identifiers synced over local IPC (`/run/osmund/mobile-mcp.sock` + atomic `/run/osmund/mobile-ui-tree.json` & `/run/osmund/mobile-ipc-cmd.json` via `osmund-mobile-mcp.service`).
- **Canonical `osmund-ui` Tool Set (13 `ui_*` Tools):** `ui_observe`, `ui_find`, `ui_click`, `ui_right_click`, `ui_hover`, `ui_type` (`submit`), `ui_key`, `ui_scroll`, `ui_focus`, `ui_set_prop`, `ui_ipc_call`, `ui_set_layout`, and `ui_stop` (plus touch-native `tap`/`long_press`/`swipe` mapping in `MobileMcpServer`).
- **Measured Local Round-Trip Latency (Release):**
  - `osmund-mobile mcp-selftest` (full 17-tool JSON-RPC 2.0 suite): **`39.2 µs` avg** (`< 1 ms` budget)
  - `mcp_observe_jsonrpc` (full live semantic mobile tree): **`117.7 µs/op`** (`8,493 ops/s`)
  - `mcp_find_and_tap_rt` (deterministic semantic query + action): **`29.7 µs/op`** (`33,618 ops/s`)
- **Non-Negotiable Safety & Privacy Guards (`TRUST.md`):**
  - **`TakeoverGate` (`2500 ms` grace + touch-yank abort):** Any physical finger touch immediately cancels autonomous input; `stop` disarms immediately.
  - **Lock-Screen Pause:** While `LockScreen.qml` is active, PIN digits are never exposed (`<REDACTED_PIN_SURFACE>`) and all mutating actions (plus any `set_prop`/`ipc_call` lock-bypass attempts) are unconditionally blocked.
  - **Payment / Banking / NFC Hard Block:** `nfc-arm-button`, `wallet.armNfc`, `qs-nfc-toggle`, and any active banking/wallet window are redacted (`<REDACTED_PAYMENT_SURFACE>`) and hard-blocked from AI automation.
  - **Automatic PII Redaction:** All tool outputs pass through `osmund_core::redact_pii_cow` (redacting emails, secrets, tokens, PEM keys, and Luhn payment card numbers).

---

## 6. Display Safe Area & Broken-Screen Dead-Zone Masking

Shares the cross-OS **`~/.config/osmund/display-safe-areas.json`** contract (`DisplaySafeArea`, `EdgeInsets { top, bottom, left, right }`, `DeadZoneRect`) across Linux, Windows, and Mobile (`os/mobile/crates/osmund-mobile/src/safe_area.rs`):

- **Compositor (`osmund-wm`):** `osmund-mobile safe-area render-wm` and `render_wm_mobile_config_with_safe_area()` emit `monitor = DSI-1, addreserved, <top>, <bottom>, <left>, <right>` so every native Linux, Apple `.ipa` AOT, and Android `.apk` AOT app window tiles strictly inside the unobstructed healthy screen area.
- **Liquid Glass Touch Shell (`MobileShell.qml` + `GesturePhysics.js`):** Live-watches `~/.config/osmund/display-safe-areas.json`, anchors the entire touch shell (StatusBar, Wallet, Quick Settings, App Launcher, Virtual Keyboard, Dock, Gesture Pill, and LockScreen PIN pad) inside `safeViewport`, paints masked broken regions pure `#000000` OLED black, swallows phantom digitizer ghost touches, and remaps edge gestures (`home`, `overview`, `back`, `quick-privacy`) to the new healthy screen borders.
- **Phone session (`phone-session.qml`):** see [DAMAGED-SCREEN.md](./DAMAGED-SCREEN.md).
- **Usability Safety Clamp:** Always guarantees `>= 320×400 dp` minimum usable viewport so misconfigured insets can never lock the user out of their phone.


