# How loud the Pixel 6 Pro's speakers can be

Written 31 December 2026, from Google's files for this phone, the kernel's sources, another project's measurements
on a Pixel 7 Pro and a Pixel 6 Pro, and readings on our own phone. **Everything marked "test" still has to be tried
on the phone.**

## In short

- The reading that "went wrong" was most likely the first real one. Below a certain level the protection firmware
  can't measure the coils and shows its starting value of 23 C plus a guess.
- Nothing is missing in the kernel or the device tree. **No flash is needed for anything here**, and no restart
  either.
- Heat is the limit, not the amplifiers. So the new sound processing spends the power where small speakers and
  ears are good. It sounds about 5 dB louder at today's level with half the power.
- With the amplifiers one step up (777/17) that makes about 7 dB, for the same heat as today. Ten dB takes
  797/17 and twice the power, which only a real measurement of the coils can justify.

| Amplifiers | Dense song | Quiet song | Speech | Power, dense song |
| --- | --- | --- | --- | --- |
| 757/17, old limiter (today) | 0 | 0 | 0 | 0 |
| 757/17, new sound | +4.6 dB | +6.9 dB | +1.9 dB | -2.6 dB |
| 777/17 | +7.0 dB | +9.4 dB | +4.4 dB | -0.2 dB |
| 797/17 | +7.6 dB | +11.9 dB | +6.9 dB | +0.4 dB |
| 817/17, as Android | +8.0 dB | +13.6 dB | +9.4 dB | +0.7 dB |
| 797/17 with twice the power | +9.6 dB | +11.9 dB | +6.9 dB | +2.4 dB |
| 817/17 with twice the power | +10.5 dB | +14.4 dB | +9.4 dB | +3.3 dB |

Computed, not heard: loudness in LUFS (ITU-R BS.1770) after a simple model of a small speaker that plays little
below 800 Hz. The song is our own test tune. `cargo test --release -p osmund-limiter --test loudness -- --nocapture`
prints it. The numbers assume that the amplifiers don't clip, which needs the voltage booster (below).

## 1. Why the coil reading jumps

What speaks for "it starts to measure":

- **23.0 C at rest is not a coil's temperature.** The phone's inside is warmer than that whenever it is on. 23 C
  is what a protection that can't measure starts from.
- **The low readings are too low for the power.** Loud music at 757/17 is roughly half a watt into each coil. A
  rise of 2.8 C after 35 s would be 6 C per watt. On the 7 Pro, where the firmware did measure, it was 38 to 83 C
  per watt. (This takes the coils as 7 ohm and full scale as 1 V at 0 dB gain, so it may be off by a factor of
  two, but not by ten.)
- **The jump always goes to about the same place**, 33 to 37 C, whatever the signal. That fits the inside of a
  phone and not a scaling mistake.
- **The firmware's own measurement agrees.** On the 7 Pro its temperature followed the resistance that it had
  measured, in every run. The other project came to the same view in its last notes on this (31 October), after
  first calling it a runaway.
- **After the music stops there is nothing to measure with**, so the last value stays. That looks "stuck".

What speaks against it: on the 7 Pro, early on, a very quiet tone at 817/17 also read 77 C. That was before that
project had fixed two mistakes in how it drove the amplifiers, and it did not come back in that form.

**If this is right, the coils have been warmer than they looked: perhaps 50 to 70 C with today's loudest music.**
That is not dangerous. Google's tuning for the top speaker is made for 120 C at most (it is in the file's own
description, `17.5dB_100hpf_noRTrace_120Tmax`). But our limit of 65 C only protects while the firmware measures.

So the test doesn't stop at a jump. It asks the firmware for the coil's measured resistance and stops if that says
something else, if the coil doesn't start near the battery's temperature, or if it doesn't cool when the music gets
quiet.

What Android does for its speakers, and we:

| | Android | We |
| --- | --- | --- |
| Gain of both amplifiers | 817/17 | 757/17 |
| Peak current of the booster for music | 1.70 A top, 1.90 A bottom | the same, already in the device tree on the phone |
| Peak current of the booster for calls | 3.50 A bottom, top off | 1.90 A. Needs another device tree (**flash**) or a changed driver module |
| Places for the voltage and current feedback | 0 2 4 6 and 1 3 5 7 | the same, already in the device tree on the phone |
| Feedback stream into the sound processor | on (`NoHost1 TX Mixer TDM_0_TX`, stream 15) | off |
| The firmware's resistance logger | read for statistics | read by the test |

**The feedback stream is not the cure.** The protection firmware sits in the amplifier and gets voltage and current
there, without the line to the sound processor. On the 7 Pro it measured well with that stream off. We leave it
off. Never lead `TDM_0_TX` into a normal recording stream: that brought the sound processor down there until the
next restart.

## 2. The voltage booster

Without it (`boost_en=N`, as now) the output can't go past the battery, about 3.7 to 4.3 V. It may be a good deal
less: with the booster off the driver also leaves its bypass switch off, and the 7 Pro was measured to run out at
about 2 V.

| Level | Voltage at full scale | Peaks at -3 dBFS |
| --- | --- | --- |
| 737/10 | 1.5 V | 1.1 V |
| 757/17 | 4.5 V | 3.2 V |
| 777/17 | 6.0 V | 4.2 V |
| 797/17 | 8.0 V | 5.6 V |
| 817/17 | 10.6 V | 7.5 V |

So today's peaks may already clip, and **every level above today's needs the booster**. It crackled at 737/10
because it hardly had a load there. At gain 17 it did not on the 7 Pro. The first two steps of the test play the
same sound with and without it, and the microphones tell the difference in dB. The driver only takes the setting
while it loads; the test and the service reload it. That needs no restart.

## 3. Calls on the loudspeaker

- **A kept level counts for calls too.** 777/17 is 2.5 dB louder, 797/17 is 5 dB, 817/17 is 7.5 dB. Speech has little
  power, so heat is no problem. This is the simplest gain and needs nothing else.
- **How loud the other side arrives** decides how much more there is. In a call: `osmund-sound call-level`. It
  measures ten seconds and keeps no sound. The one call known so far peaked at -5 dBFS, both sides together.
- **The sound processor has a gain for each stream**, and 1000 means full. `osmund-sound call-gain 1258` asks for
  2 dB more, 1778 for 5 dB at most. Whether it takes more than 1000 is a **test**. There is no limiter behind it,
  so stay below the distance from the measured peak to 0. The next call starts at 1000 again. If the sound
  processor doesn't answer any more, the phone needs a **restart**.
- **Android sends tunings from `HANDSFREE.dat`** and a volume table for each call, through a library of its maker
  (Fortemedia). We don't, and the format is theirs. Our calls run with the sound processor's defaults, also its
  echo canceller. There may be loudness in there; it takes work of its own.
- **Our own limiter in the call's way** would mean taking the sound out of the sound processor and playing it again.
  That comes some 40 ms later than its echo canceller expects, so the other side might hear itself. Only worth
  building if the measurement shows that calls arrive very quietly.

## 4. The new sound for music

`osmund_loud` in `crates/osmund-limiter`, loaded by PipeWire in front of the phone's speakers only:

1. Below 250 Hz nothing goes out: these speakers turn that into heat, not into bass.
2. 6 dB more around 2.6 kHz, where ears are keenest.
3. Three bands (split at 700 Hz and 4 kHz) are evened out separately, so a drum doesn't push the singer down.
4. A governor keeps the power into the coils under a budget, slowly and on both sides alike.
5. The limiter keeps peaks at -3 dBFS.

It holds the sound back 5 ms, adds less than 0.2 % distortion to a tone, and takes about 1 % of one laptop core.
It does sound different: less deep, more present. All five numbers are in
`/usr/share/pipewire/pipewire.conf.d/60-osmund-limiter.conf`.

**The budget belongs to the amplifiers' level.** It is -13 dBFS at 757/17 and goes down 1 dB for every dB the
amplifiers go up. The script below sees to that.

## The test

Install (the old programs go on until the restart of the service at the end):

```sh
cd ~/.cache/osmund-raven/own/speaker-level
scp osmund-sound root@PHONE:/usr/local/bin/osmund-sound.new
scp osmund-modemd root@PHONE:/usr/local/bin/osmund-modemd.new
scp osmund_limiter.so root@PHONE:/usr/lib/osmund/ladspa/osmund_limiter.so.new
scp 60-osmund-limiter.conf speaker-level.sh root@PHONE:/root/
ssh root@PHONE 'set -e
  cp -a /usr/local/bin/osmund-sound /root/osmund-sound.before
  cp -a /usr/local/bin/osmund-modemd /root/osmund-modemd.before
  cp -a /usr/lib/osmund/ladspa/osmund_limiter.so /root/osmund_limiter.so.before
  cp -a /usr/share/pipewire/pipewire.conf.d/60-osmund-limiter.conf /root/60-osmund-limiter.conf.before
  mv /usr/local/bin/osmund-sound.new /usr/local/bin/osmund-sound
  mv /usr/local/bin/osmund-modemd.new /usr/local/bin/osmund-modemd
  mv /usr/lib/osmund/ladspa/osmund_limiter.so.new /usr/lib/osmund/ladspa/osmund_limiter.so
  cp /root/60-osmund-limiter.conf /usr/share/pipewire/pipewire.conf.d/
  systemctl restart osmund-speakers osmund-modemd; pkill -x pipewire'
```

Not during a call. `osmund-modemd` belongs to it: it sets the levels of calls and puts the everyday ones back
afterwards, and the old one knows nothing above 757/17. Its restart keeps the data connection.

From then on music has the new sound at 757/17. Then, with the phone unplugged on a table in a quiet room:

```sh
ssh root@PHONE /root/speaker-level.sh                  # about four minutes, keeps nothing
ssh root@PHONE /root/speaker-level.sh --keep           # and uses the highest level that passed, up to 797/17
ssh root@PHONE /root/speaker-level.sh --warm --keep    # the same with twice the power
ssh root@PHONE /root/speaker-level.sh --stock --keep   # also tries 817/17
ssh root@PHONE /root/speaker-level.sh --back           # back to 757/17
```

| Step | What it tells |
| --- | --- |
| as today | The reading at rest, and whether the coils are measured at all |
| booster on | The microphones' difference to the first step is what the battery's voltage cut off |
| 2.5 dB more | The setting that made the readings jump. Now with the measured resistance beside it |
| new sound, 757 | Loudness against the first step, for less power |
| new sound, 777, 797, (817) | How far it goes |
| a whole minute | The highest that passed must also hold 65 C for 60 s, or the next lower one is taken |

It stops, mutes, and brings the everyday sound back when a coil is over 65 C, a reading makes no sense (section 1),
the firmware reports a fault or stands still, the kernel reports a broken amplifier, a call comes in, or it is
interrupted. The first three steps may fail without ending the test, because they are there to compare. A level
above today's only passes with coils that were really measured.

**Decide by this:** a "measured" value close to the reading in step three means the explanation in section 1 is
right. "Not measured" there means it is wrong, and then 757/17 with the new sound is as far as we go.

All the way back, without the new sound too:

```sh
ssh root@PHONE 'set -e
  /root/speaker-level.sh --back
  mv /root/osmund-sound.before /usr/local/bin/osmund-sound
  mv /root/osmund-modemd.before /usr/local/bin/osmund-modemd
  mv /root/osmund_limiter.so.before /usr/lib/osmund/ladspa/osmund_limiter.so
  mv /root/60-osmund-limiter.conf.before /usr/share/pipewire/pipewire.conf.d/60-osmund-limiter.conf
  systemctl restart osmund-speakers osmund-modemd; pkill -x pipewire'
```
