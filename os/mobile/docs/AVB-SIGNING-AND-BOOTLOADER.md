# OSmund Mobile — Verified Boot, AVB Signing Key Policy & Bootloader Ownership

> **Core Principle:** Users always own their phone. OSmund verifies the OS cryptographically via Android Verified Boot (`avb_custom_key`) without ever locking users out of reinstalling another OS or flashing their own key.

## 1. Honest Power-On Reality on Google Pixel 6 Pro (`raven`)

- **First power-on logo (`ABL` / bootloader):** Drawn by Google's hardware-signed bootloader before Linux starts. Replacing or patching the Pixel bootloader is **forbidden** because Titan M2 signature checks would brick the device.
- **Orange vs. Yellow Verified Boot screen (AOSP Boot Flow):**
  - **Unlocked bootloader:** Shows the **Orange** warning screen on boot (auto-continues after 10 s).
  - **Relocked bootloader with OSmund's custom AVB key (`avb_custom_key`):** Performs real cryptographic verification via Titan M2 and replaces the Orange warning with the **Yellow** custom-OS screen (*"Your device is loading a different operating system"*).
- **Zero Google/Android after bootloader handoff:** As soon as the Linux kernel starts, OSmund displays only the OSmund mark on Admiralty `#040b1c`, then the OSmund Lock Screen / Setup (`core/ui/quickshell/shell.qml` with `OSMUND_FORM=phone`).

## 2. Production vs. Development AVB Signing Keys (Approved Policy)

| Environment | Key Location | Usage |
| :--- | :--- | :--- |
| **Production Releases (`mobile-v*`)** | **Offline with Jordan** — hardware-encrypted USB / YubiKey + 1 encrypted offline backup (air-gapped, NEVER committed to Git, NEVER stored in GitHub Actions secrets or CI logs) | Signs production `vbmeta.img`, `boot.img`, `vendor_boot.img`, and `dm-verity` rootfs descriptor; public half (`osmund-avb-pkmd.bin`) published in release assets & WebUSB installer |
| **CI & Development Builds** | Ephemeral dev test key generated per build / local dev machine | Verifies AVB signing pipeline without exposing production trust material |

## 3. Safe Lock / Unlock Rules (WebUSB Installer & `/usr/lib/osmund/bootloader`)

- Both **Lock** and **Unlock** remain available in the WebUSB installer and each clearly warns that changing lock state erases user data.
- **Locking is refused** unless:
  1. The installed release is AVB-signed,
  2. The matching public key (`avb_custom_key`) is flashed on the phone,
  3. That build has booted cleanly, and
  4. `get_unlock_ability` is `1` (preventing a locked device that cannot be unlocked).
- **OEM unlocking stays allowed by default** — OSmund never disables OEM unlocking behind the user's back, and users can flash their own custom AVB key anytime.
- Settings integration uses `/usr/lib/osmund/bootloader status|allow-unlock|forbid-unlock|reboot-bootloader` (returning structured JSON).
