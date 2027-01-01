# Our sign-in on Windows, and a damaged screen outside the desktop

Plan of 1 January 2027. "Documented" means Microsoft says so; "to test" means we do not know yet.

## Sign-in: what can be ours

| Part | Ours? | How |
| --- | --- | --- |
| Lock surface inside the session | Yes, fully | Our own full-screen lock (`osmund-win lock`), which then hands over to Windows. It is a cover, not the security boundary. |
| Who signs in, field text, picture, messages, order | Yes | A credential provider (documented). We have one: `windows/greeter/`. |
| Background picture | Partly | Windows' lock screen picture. Editions differ, so test on Home. |
| Layout, fonts, clock, other sign-in options, power button | No | LogonUI draws these. A provider supplies fields, not a page. |
| UAC prompt, Ctrl+Alt+Del screen | No | Windows' secure desktop. |

So the same flow as Linux and the phone is possible: our lock, then our tile already selected with the
password box ready. The page around the tile stays Windows' own.

**Not doing:** replacing LogonUI or Winlogon, patching system files, injecting into LogonUI, signing in
automatically and showing our own lock on top, hiding Windows' own options with a filter, or wrapping its PIN
provider. Each either breaks with updates, breaks BitLocker or Hello's promises, or can lock someone out.
Signing in automatically is the worst: the session and its keys are open before anyone has proved who they are.

**PIN and fingerprint:** Windows Hello stays Windows' own tile. Ours takes the password only.

### Rules
1. Windows' password and PIN options are always there. No provider filter, and never `ProhibitFallbacks`, so
   third-party providers stay out of Safe Mode, where Windows' password sign-in still works.
2. No password kept or logged. It is held only while typed, and cleared after use, on cancel and on failure.
3. The DLL runs as SYSTEM: loaded only from Program Files, signed before we offer it to anyone, no network, and
   nothing read but a small colour file.
4. Off by default, and one command to remove it.

### Steps, in a virtual machine with snapshots
1. Review the provider: clearing the password on every path, wrong password, expired password, locked account, long
   and non-English passwords, accessibility (Narrator, on-screen keyboard).
2. Break it on purpose: crash, hang, missing DLL, wrong DLL. Windows' own sign-in must still appear each time.
3. Recovery, written down and tested: another sign-in option; then Safe Mode; then the recovery environment.
4. BitLocker and Hello before and after. Windows feature update with the tile active.
5. Sign the DLL. Then ask Jordan about one laptop.

## Damaged screen outside the desktop

Our window manager and shell can keep to the good part only while they run. For the sign-in screen, UAC and
full-screen games the whole picture has to be smaller. Three routes, best first:

| Route | Would cover | State |
| --- | --- | --- |
| **A. Windows' own display setting.** `SetDisplayConfig` with `DISPLAYCONFIG_DESKTOP_IMAGE_INFO`, whose `DesktopImageRegion` is documented as where the desktop image is placed inside the screen | Perhaps everything, as Windows believes the desktop is that size. Saved with `SDC_SAVE_TO_DATABASE` | **To test.** Windows 10 and later, no driver of ours. The documentation does not promise that graphics drivers honour a smaller, off-centre region, and we found no example. Jordan's PC reports that its Intel screen path supports virtual modes, and returns this structure. |
| **B. The graphics driver's custom scaling** (Intel, NVIDIA and AMD each differ) | Same as A where it works | To test. Different for each maker; one source says Intel's sliders are for external screens only. |
| **C. Our own indirect display driver** | Apps and games on a virtual screen | Poor fit. Microsoft describes it for screens that are *not* on a normal graphics output. We would still have to copy its picture onto the damaged panel, and that copy is missing exactly where we need it: sign-in and UAC. It adds delay to games. |

A plain custom resolution does not do it: Windows offers centred or stretched, so only damage that leaves the centre
good would be helped.

**Signing a driver (C):** Microsoft's Hardware Developer Program, an extended-validation certificate, and for the
public the full Hardware Lab Kit tests. Microsoft now describes the lighter "attestation" signing as for testing.

**If A fails**, these stay outside our control, and we say so plainly: sign-in, UAC, exclusive full-screen games. Games
set to borderless windowed mode can still be kept to the good part.

### Testing A safely
- It changes the real screen, so: revert by itself after 15 seconds from a separate process, never save until confirmed,
  and know the way back (`SDC_USE_DATABASE_CURRENT`, or Safe Mode).
- A virtual machine's graphics driver may not support it, so a failure there proves nothing. The answer needs real
  Intel and NVIDIA hardware, which means asking Jordan first.
- Check: position exact, mouse and touch line up, sleep and wake, restart, sign-in screen, UAC, a full-screen game, an
  external monitor, and a driver update.

## Sources
- [Credential providers in Windows](https://learn.microsoft.com/en-us/windows/win32/secauthn/credential-providers-in-windows)
- [DISPLAYCONFIG_DESKTOP_IMAGE_INFO](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-displayconfig_desktop_image_info)
- [SetDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setdisplayconfig)
- [Scaling the desktop image](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/scaling-the-desktop-image)
- [Indirect display driver overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/indirect-display-driver-model-overview)
- [Driver signing options](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings)
- Safe Mode behaviour of third-party providers: [LoginTC](https://www.logintc.com/docs/connectors/windows-rdp-logon/) and
  [RCDevs](https://docs.rcdevs.com/openotp-credential-provider-for-windows/). Vendor pages, so we test it ourselves.
