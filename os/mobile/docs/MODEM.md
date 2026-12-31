# The phone's modem and sound

This is how OSmund makes calls, sends texts, uses mobile data and plays sound on the Pixel 6 Pro. All of it
is our own Rust. It replaces the test software that ran on the phone while we learned how the hardware works.

| Program | What it does |
| --- | --- |
| `osmund-modemd start` | Switches the modem on, on copies of its memory. Runs once per start of the phone. |
| `osmund-modemd serve` | Registers on the network. Serves calls, texts and mobile data. May restart at any time. |
| `osmund-sound` | Starts the sound processor. Protects the speakers and watches them. Opens the sound of calls. |

The phone app (`osmund-telephony`) talks to `serve` through `/run/osmund-modem/socket`.

## What is ours and what is not

Three things on this phone are Google's and stay that way: the modem's firmware, and the two small programs
that go with it. `cbd` sends the modem its firmware. `rfsd` serves the modem its memory while it runs. The
modem can't start without them. They come from the phone's own factory image and are never in this repository.

They run closed off: their own folder, no network, no view of other programs, and only copies of the modem's
partitions. They were made for Android and expect Android's settings, so we write the settings file they read
and answer the socket they change settings through. Nothing is loaded into them.

## The modem's memory is never written

The modem's identity and radio calibration live in five partitions: `efs`, `efs_backup`, `modem_userdata`,
`modem_a` and `modem_b`. If they are damaged, the phone can never make a call again. So:

1. They are made read-only at the block layer, and that is checked before anything else happens.
2. They are copied into RAM. Each copy must match the checksum in `/etc/osmund/modem/memory.sha256`.
   If one doesn't, the modem stays off. That happens after Android has run, and then a new backup and new
   checksums are needed.
3. The checksums inside the modem's memory must be right too, or the modem crashes on purpose.
4. Whatever the modem writes goes to the copies and is lost when the phone restarts.

## Starting without getting stuck

- The modem starts once. A second start without a restart of the phone hangs, so it is refused.
- Before the first driver loads, a note goes to disk. It is removed once the modem runs. If the phone hangs in
  between, the next start finds the note and leaves the modem off.
- If the phone hangs while the modem is on, the next start tries again. After two in a row it stays off.
- `osmund-modemd forgive` clears both, once a person has looked at the logs.
- When the phone shuts down, the modem gets five seconds to go off. The phone doesn't wait longer.
- The phone doesn't go into deep sleep while the modem is on. That was never tried on this phone.

## The order that registers

Found by testing on the phone with a Lebara SIM. Changing it breaks things in ways that look like bad signal.

1. Wait for the SIM. Read which network it belongs to.
2. With the radio off: the internet access point **with its sign-in**, the same as a data profile, 5G off,
   and the modem's own profile for the carrier. Wait until the modem says that the profile is in place.
3. Switch the radio on (`AT+CFUN=1`), then off, one SIM, on again, and allow data.
4. Wait for the network. Start mobile data. Tell the modem that there is room for texts.

The off and on in step 3 gives us calls as well as data, but only with the carrier's profile in place. Without
it the phone loses 4G, so then that step is left out and there is only data.

Once the radio is on, it is never switched off again. If `serve` restarts, it finds a note about how far the
start came. It keeps the data connection that is still up and tells the modem nothing twice. The one thing it
checks again is that 5G is off, because the modem can take that back.

The carrier is chosen by the SIM: UK networks and a few that share them are built in, and the modem's profile
comes from the list in its firmware. `/etc/osmund/modem.conf` overrides all of it.

## Calls

- Ordinary calls. If there is no 4G calling, the modem moves to 2G for the call by itself.
- 999 and 112 are dialled as typed, with no SIM, no registration, or during another call. If the radio is
  still off, it is switched on first.
- Numbers that start with `*` or `#` are not dialled. They are commands: they can show the IMEI, bar calls or
  change the SIM's PIN.
- Restarting `osmund-modemd` by hand ends a running call. If the service fails by itself, the call goes on and is
  found again.
- The call goes out first, and its sound is set up after that.
- A call is private: only the top speaker plays, quietly. The loudspeaker plays both. Afterwards the everyday
  levels come back.
- Recording keeps both sides as a WAV file in the user's `Recordings/Calls`, a private folder. A helper that
  runs as that user writes it, so root never touches the user's files. File names carry the time, not the
  number.

## Texts

An arriving text is written to disk before the network is told that we have it. If the disk fails, the network
is told nothing and brings the text again. A text that comes twice shows once. Parts of a long text wait for
each other for a week.

A text is sent once for each token the app gives it. If nobody knows whether it went, it says so and is not
sent again by itself.

## What may be sent to the modem

`src/ids.rs` holds two lists: the 27 requests this service sends, and requests that must never be sent even if
someone adds them to the first list. The second has everything that writes the modem's memory, reads or
changes the phone's identity, or uses up a try at a PIN or lock. Two requests are checked down to their
contents: reading a SIM file is only allowed for the carrier's name, and the carrier profile only from the
firmware's own folder.

Phone numbers, message text, and the numbers that identify the SIM and the phone are never logged.

## Mobile data

The modem gives an address, and we put it on `rmnet0`. Its route has a higher number than Wi-Fi's, so Wi-Fi is
used while it is there. The carrier's name servers are only used while nothing else leads out. If packets go
out for a minute and none come back, the connection is made again. Data abroad is off unless switched on.

## The speakers

The speakers can be burned out by the amplifiers when nothing watches the heat of their coils. The rule is that
**both amplifiers stay muted unless their protection firmware runs with this phone's own calibration**.

- The calibration comes from the `persist` partition, which is only ever read.
- The unmute is the last step. Any failure before it leaves both muted.
- After that they are checked every second: the levels, the firmware, its heartbeat, the calibration, the heat,
  and the kernel's messages. Any fault mutes them. If muting fails, their driver is taken away, which switches
  them off.
- Levels are never above digital 737 and analog 10.
- If the protection stops during a call, the call goes on without sound.

The sound processor has the same note on disk against hangs. After one, run it once with `--retry`.

## What is not there

| Missing | Why |
| --- | --- |
| 4G calling | The network refuses its connection on our SIM (2253, the same answer as for a made-up name). Nothing after that point could be tested, so none of it is written. The status says `"ims": "off"`. |
| SIM PIN entry | A wrong try costs one of three, so it waits until it can be tested. A locked SIM is shown as locked. |
| Switching between SIM and eSIM | The slots are shown, but changing them is on the never-send list. |
| 5G | It registered on this phone but carried nothing. |
| IPv6 on mobile data | Only IPv4 was ever tried. |
| Setting the clock | The network's time is in the status; nothing sets the clock from it. |
| Deep sleep with the modem on | Never tried. |

## Tests

`cargo test -p osmund-modemd -p osmund-sound` runs the whole service against a pretend modem, through the phone
app's own code. It covers the order above, the sign-in, texts on disk before they are acknowledged, the states
of calls, restarts, and what must never be sent.

The parts that need root were run in a virtual machine with stand-ins for Google's programs: the write
protection, the copies, the closed-off folder and its settings, a failed start, changed partitions, and sound
streams on a pretend sound card. Google's real programs were run on an emulator without a modem: they read our
settings file, change settings through our socket, and log to us.

**None of it has run on the phone yet.** On the phone, look out for:

- Google's programs with a real modem behind them, and the services' isolation (`PrivatePIDs`,
  `PrivateNetwork`). If the start fails there, take those two lines out of `osmund-modem.service` first.
- Reading the carrier's name from the SIM. If it doesn't answer, a Lebara SIM looks like Vodafone. The plan
  below types the access point in, so this can't matter on the first day.
- Holding one call while answering another, and turning a waiting call away.
- The loudspeaker and recording.

## Moving a phone over from the test software

You need root over SSH, preferably by USB, and one restart. Sound can be changed without a restart. The modem
can't: it starts once.

### 1. Get ready. This changes nothing that runs.

On the computer:

```sh
OWN=~/.cache/osmund-raven/own
ssh root@PHONE mkdir -p /root/new
scp $OWN/osmund-modemd $OWN/osmund-sound $OWN/osmund-telephony root@PHONE:/root/new/
(cd os/mobile/rootfs-overlay && tar cf - \
    etc/osmund/modem.conf etc/modprobe.d/osmund-raven.conf etc/udev/rules.d/65-osmund-modem.rules \
    etc/NetworkManager/conf.d/99-osmund-mobile-privacy.conf \
    etc/systemd/system/osmund-{aoc,speakers,modem-awake,modem,modemd}.service \
    usr/share/alsa/ucm2 usr/share/wireplumber/wireplumber.conf.d/60-osmund-raven-sound.conf) > switch.tar
scp switch.tar root@PHONE:/root/
```

On the phone:

```sh
# What gets replaced, for the way back
cd / && tar czf /root/before-switch.tgz --ignore-failed-read \
    etc/modprobe.d/osmund-raven.conf etc/NetworkManager/conf.d/99-osmund-mobile-privacy.conf \
    usr/local/bin/osmund-telephony usr/share/alsa/ucm2/conf.d/aoc-snd-card usr/share/wireplumber/wireplumber.conf.d
systemctl list-unit-files 'omamobile-*' --state=enabled --no-legend | awk '{print $1}' > /root/old-units

install -m 755 /root/new/osmund-modemd /root/new/osmund-sound /usr/local/bin/
tar xf /root/switch.tar -C / --no-same-owner
systemctl daemon-reload

# Google's files, the checksums and the board's number, from where the test software keeps them
cp -a /usr/lib/omamobile-vendor/modem/root /usr/lib/osmund/modem-vendor
install -d -m 700 /etc/osmund/modem
install -m 600 /etc/omamobile/modem-nv.sha256 /etc/osmund/modem/memory.sha256
(umask 077; grep cdt_hwid /var/lib/omamobile-vendor/modem/props.conf > /etc/osmund/modem/board.props)

# This SIM's access point, typed in for the first day
sed -i 's/^apn = auto/apn = uk.lebara.mobi/; s/^apn_user =$/apn_user = wap/; s/^apn_password =$/apn_password = wap/' /etc/osmund/modem.conf

osmund-modemd check          # reads the partitions, touches nothing
```

**Go on only if it says "everything is in place".** Open Messages once, so that no text is left in the old
service.

### 2. Sound, without a restart

```sh
systemctl disable omamobile-speaker-protection omamobile-aoc
mkdir -p /root/old-wireplumber && mv /usr/share/wireplumber/wireplumber.conf.d/5?-omamobile-* /root/old-wireplumber/
systemctl start osmund-aoc osmund-speakers     # this also stops the old watcher, which mutes first
osmund-sound status                            # protected
systemctl restart osmund-phone                 # the sound server looks at the card again
```

Play something quiet. Then test the mute: `systemctl stop osmund-speakers` must silence it, and
`systemctl start osmund-speakers` must bring it back within half a minute. If that is good:

```sh
systemctl enable osmund-aoc osmund-speakers
```

If it isn't, `journalctl -u osmund-speakers` says why. The speakers are muted, not in danger.

### 3. The modem, with a restart

```sh
install -m 755 /root/new/osmund-telephony /usr/local/bin/
grep -v -e speaker -e aoc -e audio -e earpiece /root/old-units | xargs -r systemctl mask
systemctl enable osmund-modem osmund-modemd
systemctl reboot
```

Mask the old units, don't stop them: stopping the old modem by hand is not needed and can hang.

### 4. Look

```sh
systemctl --no-pager status osmund-modem osmund-modemd osmund-speakers | grep -E '●|Active'
journalctl -b --no-pager -u osmund-modem -u osmund-modemd
cat /run/osmund-modem/state.json
```

A good start says, in this order: `its memory and firmware are copied and checked`, `running`, `SIM: ready`,
`carrier: …`, `carrier profile: 1`, `network: home LTE`, `calls and texts: home`, `ready`,
`mobile data is up`.

Then try, one at a time:

1. `ping -I rmnet0 -c 3 1.1.1.1`. Then Wi-Fi off: pages still load. Wi-Fi on again: it is used again.
2. A text out and a text in.
3. A call out and a call in. Listen both ways. Then mute, loudspeaker and recording.
4. `systemctl restart osmund-modemd`. The log must say `the data connection from before is still up`, and the
   ping must go on.
5. `systemctl reboot`. It must not hang, and all of the above must come back by itself.

### 5. The way back

Needs a restart too, for the same reason.

```sh
systemctl disable osmund-modem osmund-modemd osmund-speakers osmund-aoc
xargs -r systemctl unmask < /root/old-units
xargs -r systemctl enable < /root/old-units
rm /etc/udev/rules.d/65-osmund-modem.rules /usr/share/wireplumber/wireplumber.conf.d/60-osmund-raven-sound.conf
mv /root/old-wireplumber/* /usr/share/wireplumber/wireplumber.conf.d/
tar xzf /root/before-switch.tgz -C /
systemctl daemon-reload
systemctl reboot
```

The new phone app works with the old service as well, so it doesn't matter if it stays. Texts that arrived on
the new service are in the app already; any that weren't fetched yet are in `/var/lib/osmund-modem/texts.db`.

If the phone doesn't come up at all, start the other slot from the bootloader. Nothing here touches the boot
images or any partition but the root one.

### When something is wrong

| What you see | What it means |
| --- | --- |
| `the partition … is not as it was` | Android ran since the backup. Make a new one, then new checksums. |
| `the last start never came to its end` | It hung. Read `journalctl -b -1`, then `osmund-modemd forgive`, then restart the phone. |
| `the modem did not take its firmware` | Look at `/run/osmund-modem/google.log`. Long numbers are taken out of it. |
| `carrier profile: 0` or nothing about it | Data only. Try `carrier_profile = 937e5d14385e87512c69a1b1048f6c3a5f602a98`, which is the Vodafone UK one. |
| `IT HAS CRASHED` | Restart the phone. The reason is in `/var/lib/osmund-modem/crashes.log`. |
| `this call has no sound` | The speakers' protection isn't running: `journalctl -u osmund-speakers`. |
