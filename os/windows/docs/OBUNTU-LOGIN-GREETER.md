# OSmund Custom Login, Greeter & Fast-Boot on Windows 11 (Zero Security Compromise)

OSmund for Windows replaces the slow, cluttered stock Windows 11 login flow with a cohesive, theme-synced OSmund login experience and sub-second Explorer-free desktop handoff — **without ever bypassing or weakening Windows Hello, PIN, password, BitLocker, Secure Boot, Defender, or UAC**.

## Quick Commands (`osmund-win login`)

| Command | What it does |
| --- | --- |
| `osmund-win login status [--json]` | Inspects active theme, LogonUI policy knobs, Credential Provider status, and Windows Event ID 100 boot/login bottlenecks with estimated seconds saved. |
| `osmund-win login setup [--theme dark\|light\|<id>] [--with-credential-provider]` | Applies full OSmund Lock Screen/LogonUI branding, live `theme.ini` sync, all 15 Lock Screen + 11 Fast-Login Winlogon/zero-GPO policies, and parallelized boot optimization. |
| `osmund-win login optimize` | Runs fast-login policy + delayed-service + ETW AutoLogger + stale `RunOnce` + parallel bloat scheduled-task optimization. |
| `osmund-win login preview` | Launches the instant native Win32/DWM OSmund Login Greeter preview (`<10 ms` startup, ~2.5 MB RAM, zero WebView2/XAML/`LockApp.exe`). |
| `osmund-win lock` / `osmund-win login lock` | Shows the native OSmund lock surface and hands cleanly to Win32 `LockWorkStation()` on Enter/Space/click so Windows LSA authentication remains 100% intact. |
| `osmund-win login enable-provider` | Registers `OSmundCredentialProvider.dll` (`CLSID {7E4D8B12-4F3A-4E81-9C25-0B0A7010B011}`, with legacy `ObuntuCredentialProvider.dll` fallback) as LogonUI's preferred OSmund tile while keeping Windows Hello / PIN / Password available under **Sign-in options**. |
| `osmund-win login disable-provider` | Unregisters the OSmund Credential Provider cleanly and restores the stock LogonUI preferred provider. |

## Three-Tier Architecture

### Tier 1 — Production Default (`osmund-win login setup`)
Applied automatically by `osmund-win apply` and `osmund-win login setup`:

1. **Live OSmund Theme Sync (Dark Admiralty `#040b1c` / Light White Cliffs `#f7f5f0`)**:
   - Copies the active theme wallpaper to `C:\ProgramData\OSmund\wallpapers\osmund-lockscreen.jpg` and sets both `Personalization\LockScreenImage` and `PersonalizationCSP\LockScreenImagePath` (Windows 11 Home & Pro).
   - Writes a tiny `<256 byte` `C:\ProgramData\OSmund\greeter\theme.ini` (`bg`, `surface`, `fg`, `accent`, `accent2`, `green`; mirrored to legacy `C:\ProgramData\Obuntu\greeter\theme.ini` when present) consumed directly by `OSmundCredentialProvider.dll` with zero JSON parsing inside `LogonUI.exe`.
   - Sets `HKEY_USERS\.DEFAULT\Control Panel\Colors\Background` to the active theme RGB (default `4 11 28`) so there is zero blue/white Windows flash during LogonUI → OSmund desktop handoff.
   - Explicitly enforces `NoLockScreen = 0` so authentication is **never** bypassed.
2. **Zero Spotlight / Ads / Cloud / Acrylic Lag**:
   - Disables Lock Screen slideshow, camera, widgets, Spotlight ads, tips, cloud font providers (`EnableFontProviders = 0`), consumer cloud provisioning (`DisableWindowsConsumerFeatures = 1`, `DisableSoftLanding = 1`, `DisableCloudOptimizedContent = 1`), and heavy LogonUI Acrylic blur (`DisableAcrylicBackgroundOnLogon = 1`).
   - Runs WinRT `LockScreen.SetImageFileAsync` asynchronously and skips redundant calls via a `lockscreen.last` cache marker (`login setup` / `theme set` returns in `<15 ms` instead of blocking ~2s on PowerShell).
3. **Sub-Second Winlogon → OSmund Handoff**:
   - Disables synchronous Group Policy and network logon stalls (`SyncForegroundPolicy = 0`, `WaitForNetwork = 0`, `DelayedDesktopSwitchTimeout = 0`, `AsyncScriptDelay = 0`, `RunLogonScriptSync = 0`, `EnableFirstLogonAnimation = 0`, `StartupDelayInMSec = 0`, `WaitForIdleState = 0`).
   - Runs `obuntu-win-shell.exe --supervisor` at `ABOVE_NORMAL_PRIORITY_CLASS` **without** EcoQoS power throttling (EcoQoS is restricted to `--wallpaper` only), spawns wallpaper + Quickshell + tiling WM immediately before background `.old`/`.new` cleanup, and sweeps residual `lockapp.exe` / `searchhost.exe` / `widgets.exe` after logon.
   - Parallelizes bloat scheduled-task disabling across 4 threads during `boot-optimize` and keeps `ObuntuWinLivePatchTask` on a 3-minute logon delay (`PT3M`).

### Tier 2 — Instant Native Win32/DWM Greeter Surface (`obuntu-win-shell.exe --greeter` / `--lock`)
A pure Win32 GDI double-buffered full-screen greeter (`os/windows/rust/obuntu-win/obuntu-win-shell/src/greeter.rs`) with zero WebView2, zero XAML, and zero `LockApp.exe` overhead:
- Syncs active OSmund theme colors directly from `shell.json`.
- Renders geometric OSmund crest + live emerald security dot, live clock/date, and `user@host` session badge.
- Keyboard-first: `Enter`/`Space` or click transitions cleanly into `LockWorkStation()` (or closes `--preview` with `Esc`).

### Tier 3 — Theme-Synced C++20 Credential Provider v2 (`windows/greeter/ObuntuCredentialProvider/`)
A minimal C++20 COM `ICredentialProvider` + `ICredentialProviderCredential2` DLL (`CLSID {7E4D8B12-4F3A-4E81-9C25-0B0A7010B011}`) compiled in CI on `windows-latest`:
- Reads `C:\ProgramData\OSmund\greeter\theme.ini` (falling back to legacy `C:\ProgramData\Obuntu\greeter\theme.ini`) via a single `<512B` `ReadFile` and synthesizes the 192×192 OSmund Ring + British Scarlet Arc emblem using pure squared-distance arithmetic (zero `std::sqrt()` calls -> `<40 µs` render inside `LogonUI.exe`).
- Focuses the password input immediately (`CPFIS_FOCUSED`) and packs credentials with official `CredPackAuthenticationBufferW` + LSA `Negotiate` for both `CPUS_LOGON` and `CPUS_UNLOCK_WORKSTATION`.
- Registered only from `C:\Program Files\OSmund\bin`, because LogonUI runs it as SYSTEM. An install for one user (`%LOCALAPPDATA%`) cannot enable it. `osmund-win login status` warns if an older version registered it from anywhere else.
- **Opt-in by design** (via `osmund-win login enable-provider` or `osmund-win login setup --with-credential-provider`) so stock Microsoft-signed providers remain untouched unless explicitly requested, and revertible in one command via `osmund-win login disable-provider`.
