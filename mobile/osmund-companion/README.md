# OSmund Companion — Native Mobile Apps (Android & iOS)

Native Android (Kotlin + Jetpack Compose + Material 3) and iOS (Swift 5.9+ + SwiftUI) companion apps for **OSmund**, styled in the official **Admiralty Dark** and **White Cliffs of Dover Chalk Light** palettes (`core/themes/manifest.json`) with automatic system theme adaptation and an in-app appearance switcher.

They connect directly to `obuntu-phone.service` over your local network or Tailscale mesh with real-time Server-Sent Events (`GET /api/events`) so permission approvals, USB device prompts, `sudo -A` prompts, and polkit root password prompts wake your phone instantaneously with zero polling delay.

## Architecture

```text
OSmund Desktop
 ├─ Approval / Access / Password cards (cards.py Desk)
 └─ polkit / sudo -A / USBGuard (PermissionBus over 0600 perm.sock)
         │
         ▼
obuntu-phone.service (os/linux/overlay/usr/local/lib/obuntu/companion/server.py)
 ├─ GET  /api/events       (authenticated real-time SSE push stream)
 ├─ GET  /api/native-info  (TLS leaf cert / SPKI SHA-256 pin + capabilities)
 ├─ GET  /api/cards        (backwards-compatible polling endpoint)
 ├─ POST /api/answer       (signed approve / deny / abort)
 └─ POST /api/password     (E2E encrypted password; forwarded unopened for system-auth)
         │  HTTPS (TLS 1.2+ direct leaf/SPKI pin, LAN or Tailscale only)
         ▼
OSmund Companion (Android Kotlin / iOS Swift)
 ├─ Direct TLS certificate SHA-256 / SPKI pinning (no manual CA import or .mobileconfig)
 ├─ Non-extractable P-256 signing key (AndroidKeyStore / iOS Secure Enclave)
 ├─ Post-quantum ML-KEM-768 + P-256 hybrid password & remote-screen encryption
 ├─ BiometricPrompt / Face ID & Touch ID gate for root, USB, and password prompts
 └─ Interactive native notifications with Approve / Deny / Authenticate actions
```

## Security Guarantees

- **Zero telemetry, zero cloud relay**: No FCM, no APNs broker, no analytics, no third-party servers. Every byte stays on your private LAN or Tailscale tailnet.
- **Direct TLS pinning**: Native apps verify the computer's leaf certificate SHA-256, SPKI SHA-256, or P-256 identity key directly—no manual Android CA import and no iOS `.mobileconfig` profile required.
- **Mutual cryptographic identity**: Every phone request is signed with a non-extractable hardware-backed P-256 key (`X-Sig`), and every server response (including the `GET /api/events` handshake) is verified against the computer's pinned P-256 identity key (`X-Srv-Sig`).
- **2FA QR Pairing**: Supports `osm1://pair?...`, legacy `obp1://pair?...`, and `https://<host>:<port>/pair#t=...&k=...` QR codes, verified by the 128-bit identity fingerprint (`k`) plus the computer user's PAM-verified login password encrypted end-to-end.
- **AAD-bound post-quantum E2E password encryption**: Passwords for pairing, secret cards, and `system-auth` (polkit / `sudo -A`) are encrypted with ML-KEM-768 + ephemeral ECDH P-256 + HKDF-SHA256 + AES-256-GCM bound to the prompt's `card.id`. Plaintext buffers are cleared immediately after encryption.
- **Biometric & tap-jacking protection**: `BiometricPrompt` (Android) and `LAContext` Face ID / Touch ID (iOS) gate sensitive root/USB/password submissions, alongside a 900 ms anti-tapjacking unlock delay on newly arriving cards.

## Protocol & Test Vectors

- Full wire specification: [`PROTOCOL.md`](./PROTOCOL.md)
- Deterministic cross-platform cryptographic test vectors: [`test-vectors.json`](./test-vectors.json)
- Verify test vectors against Python `companion/core.py` and the live SSE server:
  ```bash
  (cd os/linux/overlay/usr/local/lib/obuntu && python3 -m unittest -q companion.native_app_tests companion.companion_tests)
  ```

---

## Building & Installing on Android

### Prerequisites
- Android Studio Ladybug+ (or Android SDK 35 + JDK 17 + Gradle 8.11.1)
- Android 8.0+ (API 26+) device on the same LAN or Tailscale tailnet as your OSmund computer

### Build APK
```bash
cd mobile/osmund-companion/android

# Run JVM cryptographic test-vector unit tests
gradle :app:testDebugUnitTest

# Build debug APK
gradle :app:assembleDebug
# Output: app/build/outputs/apk/debug/app-debug.apk
# Debug builds are signed with the fixed, public key in app/debug.keystore (password "android"),
# so a newer test build installs over an older one and the phone stays paired.
# Never use that key for a release.

# Build release APK
gradle :app:assembleRelease
```

### Install via USB or Wireless ADB
```bash
# USB ADB
adb install -r app/build/outputs/apk/debug/app-debug.apk

# Wireless ADB (Android 11+: Developer options -> Wireless debugging)
adb pair <phone-lan-ip>:<pair-port>
adb connect <phone-lan-ip>:<connect-port>
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

---

## Building & Installing on iOS

### Prerequisites
- macOS with Xcode 15.4+ (Swift 5.9+, iOS 16.0+ deployment target; Xcode 26+ enables CryptoKit ML-KEM-768)
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`)

### Run Core Crypto Tests via SwiftPM
```bash
cd mobile/osmund-companion/ios
swift test
```

### Generate Xcode Project & Build for iPhone / iPad
```bash
cd mobile/osmund-companion/ios
xcodegen generate
open ObuntuCompanion.xcodeproj
```
1. Select the **ObuntuCompanion** target (displayed as **OSmund Companion** on iOS) → **Signing & Capabilities** → choose your Apple Development Team.
2. Connect your iPhone or iPad and press **Run (`⌘R`)** to install.
3. On OSmund, open **Super+Space → Connect → Phone companion → Pair a phone** and scan/paste the pairing QR code.

---

## CI Builds & GitHub Release Artifacts

The GitHub Actions workflow [`.github/workflows/ci-mobile-companion.yml`](../../.github/workflows/ci-mobile-companion.yml) automatically builds, tests, and packages both native companion apps on pushes to `main`, pull requests touching `mobile/osmund-companion/**` or the companion server/PWA, version tags (`v*`), and manual `workflow_dispatch` runs:

- **Android (`osmund-companion-android`)**:
  - Runs JVM unit tests (`:app:testDebugUnitTest`) and builds `:app:assembleDebug` + `:app:assembleRelease`.
  - Produces `OSmund-Companion-debug.apk`, `OSmund-Companion-release-unsigned.apk` (or signed `OSmund-Companion-release.apk` when signing secrets are configured), and `SHA256SUMS`.
- **iOS (`osmund-companion-ios`)**:
  - Runs SwiftPM cryptographic test-vector unit tests (`swift test`), generates `ObuntuCompanion.xcodeproj` via XcodeGen, compiles an unsigned Release `iphoneos` bundle, and packages `OSmund-Companion-iOS-unsigned.ipa` plus `SHA256SUMS`.
- **Companion Server & Vectors (`test-companion-python`)**:
  - Runs `companion.native_app_tests`, `companion.view_tests`, and `companion.webauthn_tests` including cross-platform `test-vectors.json` verification and OSmund brand token checks.
