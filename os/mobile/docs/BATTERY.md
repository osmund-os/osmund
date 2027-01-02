# Battery: what is done, what it saves, and how to try real sleep

Measured on a Pixel 6 Pro (kernel 7.3.0-rc6-osmund) on 1 January 2027, read-only over SSH, and on a laptop in a hidden session. The phone was on a charger at 100 %, so **no battery current could be measured**. What is below is processor time and wake-ups.

## What the phone did in the dark

One minute with the screen off, the owner away, no app open:

| What | Processor time, ms in each second | Wakes, per second | Why |
| --- | --- | --- | --- |
| `osmund-shell` | 64.5 | 16 | Three files were "watched" on `/dev/null`, see below |
| The kernel changing the small cores' speed (`sugov:0`) | 11.5 | 34 | 33 changes each second |
| `osmund-usb-gadget` | about 14, averaged since the start: 342 s of 24,600 s | | Ran `i2cset` and others every 3 s |
| `systemd-journald` | 4.0 | 2 | 3 lines a second, nearly all from the modem's driver |
| `osmund-sound speakers` | 1.7 | 1 | Looks after the speakers each second |
| `tailscaled` | 1.5 | 18 | |
| `osmund-modemd` | 0.5 | 5 | |
| The display | | 270 interrupts | "Off" is a black picture, sent as often as any other |

The processor itself is in good order. All eight cores spend 95 % or more in their deepest state (`c2`). The governor is `schedutil` everywhere.

## Our own programs, before and after

| Where | Before, in the dark | After |
| --- | --- | --- |
| `KeyLink`, `DisplaySafeArea`, `PhoneDamage`: a file named `/dev/null`, used to make the engine look at once | Our engine watches every file it has. The shell woke and read all its files whenever *any* program closed `/dev/null`, which scripts do all day | `/proc/self/comm`, which is not watched |
| `EditLine`, `PhoneEntry`: the blinking beam | 3 timers of 550 ms, for boxes on pages that were closed | Only while the page is open and the screen is on |
| `PhoneLock`: the clock | Every second, always, on an unlocked phone as well | Only while it shows, as the minute begins. Every second only during a wait after wrong PINs, in the dark too |
| `phone-session`, `PhoneAlarms`: the clock | Every second with the screen on, none in the dark | As the minute begins, none in the dark |
| `PhoneAiRows`: the pulsing dot | 600 ms while an answer comes | The same, but not in the dark |
| Wi-Fi and battery in the bar | 15 s with the screen on, none in the dark | The same, and once when the screen goes on |
| `osmund-usb-gadget` | Several programs every 3 s | Every 3 s for two minutes after a start and for 15 s after a cable comes or goes, then once a minute |
| `osmund-mobiled` | Every 5 s, with a line in the log; nobody reads the result on this phone | Every 5 minutes, no line |
| `osmund-mobile-keys` | Woke every 5 s. A touch on the dark glass, as in a pocket, set the larger cores to 85 % of their speed | Woken by a button, and once a minute. Only a button, or a touch on a lit screen, speeds the cores up |
| `phone-apps` | Nothing when all is frozen; every 20 s for a busy app. **The app in front was never frozen in the dark** | Every 60 s for a busy app in the dark, and the app in front rests too |
| `osmund-telephony`, `-clock`, `-assistant`, `-keys`, `inbox` | Wait for something to happen | The same |
| `osmund-battery.timer` | Once a minute | The same: it turns the phone off in time |
| `osmund-sound speakers` | Once a second | The same: it protects the speakers |

The shell in a hidden session on a laptop, same engine, 15 s, twice each:

| | Processor time, ms in each second | Wakes, per second |
| --- | --- | --- |
| Dark, before | 99 and 100 | 13 and 16 (the phone: 15 to 16) |
| Dark, after | 0.7 and 2.7 | 0.7 and 0.9 |
| Home, lit, before | 103 and 115 | 16 |
| Home, lit, after | 8 | 3 |

On the phone the "after" is not measured yet. Reckoned from the table above, about 80 of the 105 ms in each second should go, and the shell is most of it.

## Apps rest

`phone-apps` gives each app a control group of its own inside `osmund-phone.service`, named `app-` and its number, and moves the app there when its first window opens. That needs no systemd for the user: the service has `Delegate=yes`, so systemd gives the group to the session's owner, who may make groups in it and freeze them. Nothing else is needed from root.

An app is frozen 8 seconds after it leaves the screen, and the one in front 30 seconds after the screen goes dark. It is thawed when it is opened, when the screen goes on with it in front, and when a link is about to be given to Firefox. `phone-apps wake NAME` does that for anything else.

Left running:

- what plays or records sound, which covers calls in a browser;
- a download that is going on (`.part` or `.crdownload` files that are open);
- any terminal with a program in it other than a shell, such as Claude Code, and also what left its terminal, such as `tmux` or `nohup`;
- T3 Code while it uses 3 % of one core or more, which is what an answer coming in does. It works on your computer, not on the phone, so freezing its window never stops the work. The 3 % is a guess until it is measured on the phone;
- everything that isn't an app: the AI, the keyboard, calls, alarms, files through Tailscale and our services. They are never in an app's group.

In Settings, Battery each app can be **Always on**, **Normal**, or **Always frozen**. The last one freezes it 2 seconds after it leaves the screen, even in a call or a download. The choices are in `~/.config/osmund/app-battery.json`.

## Settings, Battery

"What used the processor in the last day", for each app and each part of the system, with how much of it was in the dark. Nobody can measure how much *battery* an app takes, and the page says so. What the kernel counts exactly is how long each group kept the processor busy. What the gauge says went out of the battery is shown apart from that, for the screen on and off, once there are 15 minutes of each.

`osmund-battery-use.service` looks when the screen goes on or dark, and in between every 10 minutes (lit) or 30 (dark). It keeps two days in `/var/lib/osmund/battery-use.json`, readable by the phone's owner only.

## The processor and the display in the dark

Everything is in `/etc/osmund/mobile/battery.conf`. Without that file nothing is changed.

| Setting | Comes as | What it does |
| --- | --- | --- |
| `dark_fastest` | 75 | The middle and big cores stop at 75 % of their fastest: 1,663 and 2,048 MHz. Another team measured on this model that lower limits save nothing while the phone only waits, so this is for what runs in the dark: the same work takes less power and makes less heat |
| `dark_steady` | 10000 | At least 10 ms between two changes of speed, instead of 0.75 |
| `screen` | `black` | `off` really switches the display off with the power button |
| `screen_off` | 0 | How far the display's driver then goes: 0 sends black pictures at 60 a second, 1 sends none, 2 puts the panel to sleep too |

No voltages and no temperature limits are touched. The kernel's own slowing down when it gets warm goes on working beside this. When the screen goes on, or the service ends, everything is put back.

**`screen = off` is the largest saving that is left**, and it is not on because it was never tried on our phone. Another team measured, on this model with this display driver, about 67 mA less with the pictures stopped, of about 420 mA with the screen dark. If the display didn't come back, the phone would look dead while it works: that is why it has to be tried with somebody next to it.

### Trying the display, step by step

Beforehand: SSH open, no call on. After each step press the power button five times, wait a minute in the dark once, and have somebody ring the phone.

1. In `battery.conf` set `screen = off` and leave `screen_off = 0`. Then `systemctl restart osmund-battery-use` and, with no call on, `osmund-safe-restart`. In the dark, `cat /sys/class/drm/card1-DSI-1/dpms` must say `Off`, and `On` after the button.
2. `screen_off = 1`, and restart both again. In the dark the two `gs-decon` lines of `/proc/interrupts` must stop rising.
3. `screen_off = 2`, the same. Waking takes a little longer, as the panel starts from nothing.

Back: `screen = black`, and restart both. If the glass stays dark: `systemctl restart osmund-phone` over SSH lights it. Without SSH, hold power for 10 seconds, and the phone restarts.

## What else was found

- **The modem wakes the phone about every 5 seconds:** 4,991 times in 6.8 hours, with the link up for 3.6 % of the time. Nearly half come with a message on a channel nobody has open (`oem_ipc1`), which its driver logs as an error. Other phones tell the modem that the screen is off, and it then keeps quiet about such things as the signal. `osmund-modemd` doesn't do that yet. It is for the modem's own work, as its start is delicate.
- The modem's driver also writes most of the log. Quieter lines would save most of `journald`.
- The kernel reads the temperatures often (`thermal_events`, about 3 ms in each second). That is in the device tree, and a slower look while it is cool would be enough. Not changed: it is protection.

---

# Real sleep, on paper

**Nothing here has been tried on our phone.** It comes from reading the sources of the kernel it runs, its device tree, and the notes of another team that had this model asleep with a close relative of this kernel.

## Which sleep

**`s2idle`** ("freeze"): programs stop, drivers put their devices to rest, the cores stay in their deepest state, and any interrupt that may wake ends it. Our kernel starts with it chosen.

**`deep`**: the firmware takes over and cuts the power of most of the chip. The firmware says it offers it. But on this chip Linux must first tell the power controller which parts to switch off and which pins may wake it, and that part isn't written. It could go to sleep and never wake. **Never use `deep`, and never write `mem` to `/sys/power/state` unless `/sys/power/mem_sleep` shows `[s2idle]`.** It is no longer in our `sleep.conf` even as a second choice.

**What to expect.** The other team measured about 384 mA awake and 375 mA in `s2idle` with the Wi-Fi chip left on, and about 408 and 293 mA with Wi-Fi really switched off. So `s2idle` saves little by itself. It is worth having after the display and the modem's wake-ups, and `deep` is a project of its own.

## Part by part

| Part | In sleep | Does it wake the phone? | Trouble |
| --- | --- | --- | --- |
| Modem (`cpif`) | Before sleep it notes that the system is going down. At the very end it refuses (`-EBUSY`) if the modem is asking for the phone just then. Otherwise it tells the modem that the phone sleeps | **Yes**: a call and a text pull the line `cp2ap_wakeup` (gpa8-4), set to wake | **The main one.** Every 5 seconds the modem would end the sleep. Its "stay awake" is only heeded if whoever starts the sleep writes `/sys/power/wakeup_count` first. The driver also allows sleep *during a call* (`CONFIG_CPIF_AP_SUSPEND_DURING_VOICE_CALL`), so our side must forbid that |
| Wi-Fi (`brcmfmac`) | Told to rest (D3), and must answer. If it doesn't, sleep is refused and Wi-Fi needs its driver loaded again | May wake; nothing tells it what for | It stays powered. Connections through Tailscale break after a while: **files don't arrive while it sleeps** |
| Touchscreen (`s6sy761`) | Switched off, and started again on waking | No | None known. No waking by a tap |
| Power and volume buttons | | **Yes**, all three (`wakeup-source`) | Volume would wake it too |
| Charger and USB-C | The charger has an interrupt and is marked as one that wakes. The USB-C chip sets its own to wake | Should, never tried | USB, and with it SSH over the cable, goes away in sleep and comes back after |
| Fuel gauge (`max17042`) | Its one-percent alarms are taken off, its others wake | Yes | The other team saw wakes from it that nobody had asked for |
| Hardware clock (`s2mpg10-rtc`) | | **Yes**, by way of the power chip on gpa0-6 | `osmund-clock-wake.path` is on and sets it 20 s early. It shows nothing now as no alarm is set |
| Display (`gs_decon`) | **Does nothing for sleep**: whatever is on the glass stays | No | The display must be switched off first, by `screen = off`. Otherwise it goes on taking current |
| Sound and sensors (AoC) | Told to rest; it goes on running by itself | Marked as able to | Never unload it. Speaker protection must be looked at after each waking |
| Secure world (Trusty) | Nothing for sleep | No | Never unload it |
| Watchdogs | Stopped for the sleep and started again with a full count | No | systemd feeds the first, every 30 s at most. It is stopped late and started early, so a hang in between is not caught: then only holding power helps |
| Storage (UFS) | Link switched off, and started from nothing | No | `spm_lvl` must be 5. It is |
| Pins | The driver reads and keeps every pin of each controller **at every sleep** | | `17940000` and `17a80000` belong to the secure world, and reading them crashes the phone. In the tree the phone runs with both are `disabled` and have no driver, so sleep does not read them. **Look again after each new device tree** |
| Cores | `exynos-pmu` keeps the idle hint in `s2idle`, so they really rest | | In our sources |
| Our speaker and modem services | Stopped with everything else, go on after | | Not tried |

## What our side needs before it can sleep by itself

Not built: it makes sense only once the steps below have passed.

1. The modem is told that the screen is off, and wakes the phone for calls and texts only.
2. One program starts the sleep, and only if: the screen has been dark for a while, no call, nothing ringing or due within a minute, no app is left running for a reason (`busy` in `apps.json`), no SSH, no cable to a computer, and the time in `clock-next` is set in the hardware clock. It reads `/sys/power/wakeup_count`, writes it back, and only then writes `freeze`. That way a call that comes in between stops it.
3. `osmund-modem-awake.service` is taken away only then. Until that day it stays.

## The steps

To be run with the owner next to the phone. **One step at a time, each in full, and the next only if all was well.** All can be undone by a restart; nothing here is kept over one.

### Before the first step

```sh
sudo grep -c '"calls":\[\]' /run/osmund-modem/state.json     # 1: no call. Look before every step
ls /sys/bus/platform/drivers/samsung-pinctrl/                 # must NOT show 17940000 or 17a80000. If it does: stop here
for p in 17940000 17a80000; do tr -d '\0' < /proc/device-tree/soc@0/pinctrl@$p/status; echo; done   # disabled, twice
cat /sys/power/mem_sleep                                      # [s2idle] deep
cat /sys/bus/platform/devices/14700000.ufs/spm_lvl            # 5
cat /sys/class/rtc/rtc0/device/power/wakeup                   # enabled
```

Battery above 50 %. SSH over Wi-Fi, not the cable. Files saved, apps closed. The screen goes on showing what it did, unless it is really switched off.

Every step runs by itself, as SSH goes away in sleep. Make this once (`/run` is empty after a restart):

```sh
sudo tee /run/sleep-try >/dev/null <<'T'
#!/bin/sh
# sleep-try LEVEL SECONDS: one sleep, woken by the hardware clock. It does nothing during a call
set -u
L=/var/log/sleep-try.log
say() { echo "$(date +%T) $*" >> "$L"; sync; }
grep -q '"calls":\[\]' /run/osmund-modem/state.json || { say "a call is on, or nobody knows"; exit 1; }
grep -q '\[s2idle\]' /sys/power/mem_sleep || { say "not s2idle"; exit 1; }
[ "$(cat /sys/class/rtc/rtc0/wakealarm)" = "" ] || { say "an alarm is set: take it off first"; exit 1; }
say "== $1 $2"
echo 1 > /sys/power/pm_print_times
echo "$1" > /sys/power/pm_test || exit 1
if [ "$1" = none ]; then echo "+$2" > /sys/class/rtc/rtc0/wakealarm || exit 1; fi
# Read and written back: if anything woke up since, such as the modem, this or the next line says no
c="$(cat /sys/power/wakeup_count)"
if echo "$c" > /sys/power/wakeup_count; then echo freeze > /sys/power/state; say "answer $?"; else say "something was awake"; fi
echo none > /sys/power/pm_test
echo 0 > /sys/class/rtc/rtc0/wakealarm
echo 0 > /sys/power/pm_print_times
say "slept $(cat /sys/power/suspend_stats/success), failed $(cat /sys/power/suspend_stats/fail) $(cat /sys/power/suspend_stats/last_failed_dev), woken by $(cat /sys/power/pm_wakeup_irq 2>/dev/null)"
dmesg | grep -E 'PM:|suspend|resume|ufshcd|hibern8|D3|brcm|failed' | grep -v cpif | tail -60 >> "$L"
T
sudo chmod 700 /run/sleep-try
```

`try LEVEL SECONDS` below means: `sudo systemd-run --collect --unit=sleep-try /run/sleep-try LEVEL SECONDS`, then after a minute `sudo tail -70 /var/log/sleep-try.log`.

### The dry runs: nothing really sleeps

The kernel goes down that far, waits 5 seconds and comes back **by itself**.

| Step | Do | What it tries | Look at |
| --- | --- | --- | --- |
| 1 | `try freezer 0` | Programs only. Nearly harmless | `answer 0`. The shell, touch and SSH go on. Apps that were frozen still are, and open |
| 2 | `try devices 0` | Drivers rest and start again: Wi-Fi, touchscreen, sound, storage | `answer 0`, no `failed`, no `ufshcd` or `hibern8` error. Touch, sound, Bluetooth, Wi-Fi within a minute. Then **a call out, a call in, and a text each way**, as the modem must still be there |
| 3 | `try platform 0` | The last stage too, where the modem can say no and the pins are read | The same. `-EBUSY` or "something was awake" is **not** a fault: the modem was talking. Try again, up to five times, and write down how often |

`processors` and `core` are not for `s2idle`: leave them out.

### Real sleep

| Step | Do | Look at |
| --- | --- | --- |
| 4 | `try none 30`. It sleeps, and the hardware clock wakes it | `answer 0`, and "woken by" the number of `s2mpg10` in `/proc/interrupts`. If it woke earlier: which line of `/proc/interrupts` rose? |
| 5 | Step 4 ten times, a minute apart | How long it slept each time. Everything from step 2 once more |
| 6 | `try none 300`, and press the **power button** after 20 s | It wakes at once. The screen lights, or lights with a second press |
| 7 | `try none 300`, and **ring the phone** after 20 s | It rings before the caller hears voicemail. How many seconds? Answer, talk, hang up. Then the same with a **text** |
| 8 | `try none 300`, and plug the **charger** in after 20 s, then again and pull it out | Does it wake? Does it charge? |
| 9 | An **alarm** in 4 minutes. `try` refuses while one is set, so by hand: `echo s2idle > /sys/power/mem_sleep; echo freeze > /sys/power/state` in a `systemd-run` | It wakes 20 s before and rings on time |
| 10 | The cable out, the display really off: an hour of `try none 600` again and again, against an hour of only dark | `charge_now` of the gauge at both ends. Only this says whether it is worth anything |

Stop the series at the first of: a driver that says `failed`, an error of the storage, a modem that doesn't come back, or a phone that had to be restarted.

### If it doesn't wake

1. Wait a full minute after the time it should have woken. Then press power once, briefly.
2. Plug the charger in.
3. Ring it.
4. Hold power for 30 seconds. That restarts it whatever Linux is doing. Nothing is lost but what wasn't saved, and the restart also undoes every setting made here.
5. Still dark: hold volume down and power for 20 seconds, which leads to the bootloader's menu, and choose "Start".

Afterwards read `/var/log/sleep-try.log`, which ends where it stopped, and `sudo ls /sys/fs/pstore`. Go no further: that step is what has to be solved.

### Never

- `echo mem` while `mem_sleep` says `[deep]`, or anything else with `deep`.
- Read `17940000` or `17a80000`, also not through debugfs, which reads all pin controllers at once.
- Unload `aoc_core`, the Trusty modules or `cpif`.
- Take `osmund-modem-awake.service` away to let systemd do it. The steps above don't need that.
