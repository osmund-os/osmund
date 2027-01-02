# Bluetooth

Settings, Bluetooth, or hold the Bluetooth switch in the pull-down. Written 1 January 2027. **Everything here ran against a
pretend BlueZ on a laptop. What is marked "try" has not been on the phone.**

## For the person with the phone

- **On and off**, the phone's name as others see it, the devices you know and those near, with what they are and how full their
  battery is when they say so. Tap one you know to connect, disconnect or forget it. Tap one that is near to pair.
- **Pairing always asks.** Compare a number, type a code on the keyboard you pair, or type one here. Nothing pairs without a
  yes on this page.
- **The phone can only be found while this page is open**, on an unlocked phone with its screen on. It also searches only then.
  Leave the page, lock the phone or let the screen go dark, and whatever was going on is off.
- **Sound** goes to headphones as soon as they connect. "Play sound on" chooses another place. The volume is that of the
  place in use. When headphones go, sound is back on the speakers and what was playing is paused.
- **A ring, a text and an alarm** also come from the phone itself while headphones are connected.
- **Buttons on headphones**: play, pause, next, back and volume. Play also answers a ringing phone; this can be turned off.
  Nothing but the phone ends a call for now: earphones say "play" and "pause" by themselves when they go in or out of an ear.
- **A real keyboard** keeps the on-screen one away from apps. Holding the Back button brings it up all the same, and a switch
  under the keyboard keeps both. Our own pages still need the on-screen one.
- **Calls** are heard and spoken on the phone itself, also with headphones on.

## How it works

| Part | What it does |
| --- | --- |
| `crates/osmund-bluetooth` | `bluetooth serve`, started by the shell and ended with it. BlueZ's pairing agent, and the writer of `$XDG_RUNTIME_DIR/bluetooth.json` |
| `crates/osmund-bus` | Our own D-Bus wire, shared with the assistant |
| `panels/PhoneBluez.qml` | Reads the state and asks for things. Requests go in on stdin, so names and codes stay out of the process list |
| `panels/PhoneBluetooth.qml` | The page, and the only place for a question |
| `61-osmund-bluetooth.conf` | WirePlumber's settings for headphones |

- The program says no to every request unless the shell has said that the page is open. It starts closed. Only BlueZ itself may
  ask it, and one question is up at a time, so a second can't slip under a finger.
- Discoverable and Pairable are switched off at every start, and have a limit of three minutes in BlueZ in case the
  program is killed.
- A device that says yes is trusted, so it can connect by itself from then on. Trusted ones may do so while the phone is locked.
- Names are one line, 40 letters at most, without characters that can't be seen or that turn the text around. Two devices with
  the same name show the end of their addresses. Devices without a name aren't shown.
- It sleeps until something happens: no timers run while nothing is going on.
- The phone is only ever the player. It doesn't offer itself as a speaker or a headset (`bluez5.roles`).
- `osmund-bluetooth` and the shell must be installed together. The old tile called `bluetooth get`; the new one reads the state.

## What the phone needs

- Packages: `bluez`, `libspa-0.2-bluetooth`, `rfkill`. They are in `image/phone-packages.txt`.
- **No polkit rule.** BlueZ doesn't use polkit, and its own rules let any program of the phone talk to it. Turning Bluetooth on
  after flight mode needs write access to `/dev/rfkill`; nothing here sets flight mode.
- The modules `uinput` (buttons of headphones), `uhid` and `hidp` (keyboards). All three are in the kernel's modules and load by
  themselves.
- The phone session must be in the group `input`, which `osmund-phone.service` sees to.

### Two things the kernel lacks

`config-apps2`, the newest configuration on 1 January 2027, says:

| Option | Now | Without it |
| --- | --- | --- |
| `CONFIG_BT_LE` | not set | No low-energy devices: most keyboards and mice of the last years, and watches, don't even show up |
| `CONFIG_BT_RFCOMM` | not set | No headset can talk about calls. Nothing below "Calls" can work |

Music (A2DP), headphones' media buttons and older keyboards and mice don't need either. Both are in `image/raven.config` for the
next build. They only change `bluetooth.ko` and add `rfcomm.ko`, so new modules for the same kernel may do without a flash (try).

## Can calls go to a headset?

**By the hardware, yes, and by wire.** Read from the sound processor's driver and from Google's settings for this phone
(`mixer_paths.xml`):

- The sound processor has ports to the Bluetooth chip, `BT_RX` and `BT_TX`: one channel, 16 bits, 16 kHz at start.
- Google sends a call there with `BT_RX Mixer EP5` instead of `TDM_0_RX Mixer EP5`, `EP4 TX Mixer BT_TX` instead of
  `EP4 TX Mixer INTERNAL_MIC_TX`, and `Voice Call Mic Source` on `BT_MIC`. These are the same two streams our calls use, so
  the modem's sound never passes through the processor. `BT Mode` says what the line carries: `SCO` is 8 kHz, `ESCO` 16 kHz.
- `hci_bcm` leaves the chip's own choice of where call sound goes alone unless the device tree has `brcm,bt-pcm-int-params`.
  Ours doesn't. On a Pixel 7 Pro another project found the chip set to the wire. Ours has to be read (step 3).

**Three things are missing:** RFCOMM in the kernel; someone to open the chip's voice link (SCO) for each call; and proof that
the wire's format and clock are right, which Google sets inside its own library and not in a file we can read.

The second way, through the processor (voice link over the serial line, sound in and out of the sound processor as for a
recording), works without the wire but comes later and may bring an echo. Only worth building if the wire fails.

**Built, and off:**

- The talking about calls (`hands_free.rs`): a headset hears that it rings and that a call is on, can answer and end it, and
  tells its battery. It can't dial, and it isn't told who rings. `"calls": true` in `~/.config/osmund/bluetooth.json` turns it
  on. There is no switch on the page.
- `osmund-sound call-headset` shows how the wire is set and changes nothing. `osmund-sound call-headset narrow` (or `wide`) moves
  a running call to the headset for 15 seconds and back, also when a step fails, the call ends or it is interrupted.

Calls sound exactly as before unless someone runs that by hand.

## To try on the phone, in this order

Stop at the first step that fails. Steps 1 and 2 change nothing about calls.

1. **The page.** Install, open it, and check with another phone: found while the page is open, not found with the page closed, the
   screen dark or the phone locked. Pair headphones. Then pair from the other phone and say no, then yes. `journalctl -u bluetooth`
   must stay free of crashes.
2. **Music.** Play something in Firefox. `wpctl status` shows the headphones with a star. Try the volume on the page, with the side
   buttons and on the headphones; pause and play on them; then switch them off: the music pauses. Look at the side buttons'
   volume once more without headphones. An alarm in a minute's time must come from the phone as well, and the headphones must
   not get louder. Measure with `cat /proc/interrupts` or the battery page whether the phone wakes more than before.
3. **New modules** with `CONFIG_BT_LE=y` and `CONFIG_BT_RFCOMM=m` for the kernel that runs. Keep the old `bluetooth.ko`. Then:
   - a low-energy keyboard pairs with a code and types, and the on-screen keyboard stays away;
   - `hcitool cmd 0x3f 0x1d` reads where the chip sends call sound. The first byte after the status is 0 for the wire and 1
     for the serial line. It only reads. (`hcitool` comes with `bluez`.)
4. **Talking about calls, no sound.** Set `"calls": true`, restart the phone's session (not during a call), connect the headset. Its
   battery shows. Let a second phone ring this one: answer and end from the headset. The voices stay on the phone. If a headset
   goes silent or the call's sound changes in any way, set it back to false and stop.
5. **The voice link, no call.** As root, with the headset connected, for 10 seconds:

   ```sh
   python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_BLUETOOTH,socket.SOCK_SEQPACKET,socket.BTPROTO_SCO); s.connect(sys.argv[1].encode()); print("open"); time.sleep(10)' ADDRESS
   ```

   The headset usually clicks. "open" and no error is enough.
6. **A call on the headset.** Call a second phone with someone at it, and have the phone itself at your ear, not the headset at
   full volume. Run `osmund-sound call-headset` and keep what it says. Open the voice link as in step 5 with `time.sleep(40)`, and while
   it is open run `osmund-sound call-headset narrow`. For 15 seconds the call should be in the headset, both ways. Then it is back.
   - Silence or noise: once more with `BT_RX Sample Rate` and `BT_TX Sample Rate` on `SR_8K` (`amixer -c 0 cset`), and put them
     back to what the first command showed.
   - A call that doesn't come back to the phone: end it. The next one starts with the usual route.
   - If the sound processor stops answering (`osmund-sound status`, `journalctl -u osmund-speakers`), restart the phone and don't
     repeat the step.

If step 6 works, what is left to build is small: `osmund-modemd` opens the voice link and uses this route for the whole call when a
headset answers, and the call page gets a button for it. Never use emergency numbers for any of this.

## Tests

```sh
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-bluetooth -p osmund-bus -p osmund-sound
python3 os/mobile/tests/test-bluetooth.py <osmund-bluetooth>             # the program and a pretend BlueZ
node os/mobile/tests/test-phone-bluetooth.mjs <osmund-shell> <osmund-bluetooth>   # the page, in all three styles; HALF=1, PICTURES=
```
