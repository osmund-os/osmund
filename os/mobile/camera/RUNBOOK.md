# First pictures from the ultrawide, step by step

Steps 0 and 1 ran on the phone on 2026-12-31; nothing after them has. Do the steps in order, one at a time. Stop at the
first result that differs.

## Now, over SSH, without flashing or restarting

**Steps 0 and 1 are done; step 0 has one more look to take. They cannot hang the phone.** Step 0 only reads what the running kernel already shows.
Step 1 only copies files; no driver loads. They are worth doing: they tell us the state of the power chip's pins before
anything is touched, and the camera app then says honestly that there is no camera.
**Everything from step 2 on needs the new device tree, so a flash and a restart: wait for Jordan.**

| Step | Restart | Writes a boot partition | Could hang the phone |
|---|---|---|---|
| **0 Look: done, one more look to take** | no | no | no |
| **1 Copy files: done** | no | no | no |
| **2 New device tree** | **yes** | **yes: `vendor_boot_b`** | a failed boot is possible |
| 3 PMIC pins | no | no | unlikely |
| 4 Camera PMIC | no | no | unlikely |
| 5 Sensor ID | no | no | unlikely |
| **6 First register reads** | no | no | **yes** |
| **7 Receiver, no DMA** | no | no | **yes** |
| **8 First DMA** | no | no | **yes, and a wrong address could damage data in memory** |
| 9 A photo, then the app | no | no | as 8 |

**Always:** `sync` before steps 6 to 9, nothing important running, one SSH window on `dmesg -w`. A hang needs the power
button held for about 10 seconds unless a watchdog fires (step 6 arms one). The undo for steps 3 to 9 is a restart:
no camera driver loads by itself. Jordan's go is needed for step 2 and before step 8.

Rescue, checked on 1 January 2027: the Windows laptop has fastboot (`C:\Users\Jordan\osmund-raven\platform-tools`), its driver, and
has flashed this phone before. Exact copies of what the phone runs (boot_b, vendor_boot_b, dtbo_b) are on jhlinux in
`~/.cache/osmund-raven/private/boot-2027-01-01`. Put them on the Windows laptop and compare checksums first, and keep it awake:
it sleeps after 15 minutes. Battery at 50% or more. Somebody must be at the phone to hold Power and Volume Down.

**Kit** on the laptop: `~/.cache/osmund-raven/camera-kit`. **Private files**: `~/.cache/osmund-raven/private/camera`.

## 0. Look (read only; can be done now)

    uname -r                                   # 7.3.0-rc6-osmund, or the modules won't load: stop
    for m in imx386 phy_gs201_mipi_dcphy_rx gs201_csis; do modinfo -F filename $m; done    # three paths
    grep -E "csis|pdp" /sys/kernel/debug/pm_genpd/pm_genpd_summary       # both off-0: expected before step 2
    grep -E " (cam|int|dout_cmu_cis_clk0) " /sys/kernel/debug/clk/clk_summary
    ls /sys/kernel/debug/regmap/ | grep pmic
    grep -hE "^9[89a-e]:" /sys/kernel/debug/regmap/*pmic-2*pmic/registers

Write the seven PMIC values down: 98 input, 99 output, 9a output enable, 9b/9c pulls, 9d strength, 9e "remote".
**Stop** if bit 0, 1, 3 or 4 is set in both `99` and `9a` (already on).

Measured on 2026-12-31: `98=00 99=00 9a=3f 9b=00 9c=00 9d=00 9e=3f`. That is fine. An earlier version of this page said
to stop when `9e` has bits set. That was wrong: stock never writes `9e`, so it very likely starts from the same value, and
it switches these pins all the same (FINDINGS.md, "The PMIC's remote register"). Never write `9e` by hand.

One more look, at the main PMIC, whose pins stock uses for charging in the same way:

    grep -hE "^c[7-9a-d]:" /sys/kernel/debug/regmap/*pmic-1*pmic/registers

c7 to cd mean the same as 98 to 9e.

| Result | Meaning |
|---|---|
| `cd` is 3f (`c9` is probably 0f: the bootloader makes pins 4 and 5 inputs) | Set bits are normal on both chips, also on pins stock switches itself. Go on |
| the same, and `c7` has bit 4 or 5 set where `c9` has it clear | Better still: the direction bit really lets go of a pin although its `cd` bit is set |
| `cd` is 00 | The chips differ, so somebody chose 3f for the camera's PMIC, or its default is another. **Ask before step 3** |
| `cd` is anything else | Set pin by pin on purpose. **Ask before step 3**, with all seven values |

This can support the finding, not prove it. Only step 4 proves it: the camera PMIC answers when its pins really go high.

## 1. Copy files (can be done now)

From the laptop, as the parent usually connects (`$PHONE`):

    cd ~/.cache/osmund-raven
    ssh $PHONE 'mkdir -p /root/camera /usr/lib/firmware/osmund/camera'
    scp camera-kit/*.ko $PHONE:/root/camera/
    scp camera-kit/osmund-camera $PHONE:/usr/local/bin/
    scp private/camera/{imx386-uw,gs101-dcphy}.bin $PHONE:/usr/lib/firmware/osmund/camera/
    ssh $PHONE 'printf "blacklist %s\n" imx386 phy_gs201_mipi_dcphy_rx gs201_csis > /etc/modprobe.d/osmund-camera.conf; cat /etc/modprobe.d/osmund-camera.conf'

The private files are for this phone only: `osmund-camera-settings` made them from its own factory image (README.md).
For the app, also copy `os/mobile/rootfs-overlay/usr/lib/osmund/camera` to `/usr/lib/osmund/camera` (mode 0755) and
`core/ui/quickshell/panels/PhoneCamera.qml` to the same place in the phone's shell folder. Then as the phone's user:

    /usr/lib/osmund/camera list                # "ready":false, "camera_allowed":true, "error":null
    /usr/lib/osmund/camera capture             # "ok":false, "The 0.7x lens isn't running: its driver isn't loaded"

What the live picture will cost can be measured on the phone without a camera, in about 45 seconds (it only
calculates, and removes its file):

    scp camera-kit/osmund-camera-speed $PHONE:/root/camera/ && ssh $PHONE /root/camera/osmund-camera-speed

**30 a second needs well under 33 ms "from start to end".** Expect three blacklist lines. **They must be there before step 2.** Leave the `.ko` files in `/root/camera`: in
`/lib/modules` they could load by themselves.
Undo: `rm -r /root/camera /usr/lib/firmware/osmund/camera /etc/modprobe.d/osmund-camera.conf /usr/local/bin/osmund-camera`

## 2. New device tree (restart, writes `vendor_boot_b`)

The image is ready: `camera-kit/vendor_boot-camera.img`, made from `flash2/vendor_boot.img` with only the device trees
changed. Check it, and that the phone still has the image it was made from:

    cd ~/.cache/osmund-raven/camera-kit; sha256sum -c SHA256
    ./vendor_boot-tool check ../flash2/vendor_boot.img vendor_boot-camera.img raven-camera-ultrawide.changes
    sha256sum ../flash2/vendor_boot.img        # 5f67a6e2..., as long as nothing newer was flashed

Expect `OK` at the end, and for each of the two trees `5201 of 5206 old entries untouched, 5 changed, 122 added`.
**Stop** if the phone's `vendor_boot_b` is not that old image any more: flashing this one would undo what is newer. Make
it again from the newer image, with its two device trees as `n0.dtb` and `n1.dtb`:

    F=../oma/out/scripts/dtc/fdtoverlay
    for n in 0 1; do $F -i n$n.dtb -o cam$n.dtb raven-camera-ultrawide.dtbo || echo STOP; done
    ./vendor_boot-tool make NEWER.img vendor_boot-camera.img cam0.dtb cam1.dtb

and check it against `NEWER.img`. Keep the image it replaces. Flash and restart the way the parent already does. Then:

    dmesg | grep -i camera-pool                                  # 96 MiB somewhere in 0xa0000000-0xdfffffff
    grep -E "csis|pdp" /sys/kernel/debug/pm_genpd/pm_genpd_summary    # nothing: the kernel leaves them alone now
    lsmod | grep -E "imx386|dcphy|csis|slg51000|s2mpg11"         # nothing
    ls /sys/bus/platform/devices | grep 1a450000                 # 1a450000.csis

Also check screen, touch, Wi-Fi, sound, calls and torch.
**Stop** if any of that is worse, or a camera module loaded.
Undo: flash the kept `vendor_boot` back. If the phone does not start: fastboot, then the same.

## 3. The PMIC's pins

    insmod /root/camera/gpio-s2mpg11.ko; sleep 1
    grep -A8 s2mpg11 /sys/kernel/debug/gpio
    grep -hE "^9[89a-e]:" /sys/kernel/debug/regmap/*pmic-2*pmic/registers
    cat /sys/kernel/debug/regulator/regulator_summary | grep cam_

(Another pin controller's list once crashed this phone, so read no pin lists.) Expect a chip with `6 GPIOs`; `cam_bb` and
`cam_buck`, unused. **All seven values must be as in step 0**: pins 1 and 3 are already outputs held low, so there is
nothing to write. **Stop** if any value changed. Undo: restart.

## 4. The camera PMIC (supplies on, outputs off)

    insmod /root/camera/slg51000-regulator.ko; sleep 1; dmesg | tail -8
    grep -E "cam_|ldo" /sys/kernel/debug/regulator/regulator_summary
    grep -hE "^9[89a-e]:" /sys/kernel/debug/regmap/*pmic-2*pmic/registers

This raises pins 1, 3, 0 and 4, in stock's order. **It is the real test of `9e`.** Expect `99=1b`, `9a` and `9e` still 3f.
Note `98` too: `1b` would show the levels at the pins, but 00 is no fault, as outputs may not be read back.
Expect `pattern ID 0x......` and the outputs, unused. Write the ID and the voltages of `cam_ldo1` and `cam_ldo4_uw` down.
Stock's limits: LDO1 2.25-3.3 V, LDO4 1.2-3.75 V. Then try the torch, which shares the bus.
**Stop** on `no answer`, an I2C error, a voltage outside those limits, or a dead torch.
`no answer` means that the driver has put the pins low again. It may be `9e`, a supply or the bus: send the `dmesg`
lines and do not write `9e` to try.
Undo: `rmmod slg51000_regulator` (chip and supplies off; `99` is 00 again).

## 5. The sensor's name (sensor on for a moment)

    modprobe imx386; sleep 2; dmesg | tail -6
    grep cam_ /sys/kernel/debug/regulator/regulator_summary

Expect **`model 0x0386`**, then `cam_ldo1` and `cam_ldo4_uw` unused again: the sensor's power, clock, reset and bus work.
**Stop** on another ID or `chip ID read failed` (power, clock or bus: don't go on). `-2` means the firmware file is
missing. Undo: `rmmod imx386`.

## 6. Is the camera block safe to touch? (first possible hang)

The first command asks only the kernel's PMU map and is safe. `No such device` from `insmod` is the normal end.

    insmod /root/camera/osmund-cam-probe.ko; dmesg | tail -2

Expect `CSIS domain on (0x1), PDP domain on (0x1), PHY isolated (0x0)`. **Stop if either is OFF: any later step would
hang.** Now a watchdog, so that a hang restarts the phone by itself (skip it if something else holds `/dev/watchdog0`):

    nohup sh -c 'exec 3>/dev/watchdog0; while :; do echo >&3; sleep 2; done' >/dev/null 2>&1 & echo $! > /run/camera-wd
    sync; insmod /root/camera/osmund-cam-probe.ko block=link1; dmesg | tail -2
    sync; insmod /root/camera/osmund-cam-probe.ko block=sysreg; dmesg | tail -2
    sync; insmod /root/camera/osmund-cam-probe.ko block=wdma; dmesg | tail -2

Expect `CSIS link 1 version = 0x05040000` (gs201's; another plausible number is worth noting, not a stop) and two plain
values. **Stop** on a hang, an abort in `dmesg`, or 0xffffffff.
To disarm the watchdog: `kill $(cat /run/camera-wd); (printf V > /dev/watchdog0)`

## 7. The receiver sees the sensor (no DMA)

    modprobe phy_gs201_mipi_dcphy_rx; modprobe gs201_csis link_only=1 cam_khz=664000 int_khz=0; sleep 1
    dmesg | tail -4                                       # link 1 -> WDMA context 0, 4 D-PHY data lanes
    grep . /sys/class/video4linux/*/name                  # imx386 ..., gs201-csis link 1, gs201-csis-wdma0

    osmund-camera list                                    # 0.7x "ready":true
    sync; osmund-camera check --pattern 2 --seconds 5 & sleep 2
    cat /sys/kernel/debug/1a450000.csis/stats /sys/kernel/debug/1a450000.csis/scan; wait; dmesg | tail -14

`check` sets the links, sizes and colour bars, starts the sensor and counts what arrives.

Expect, in `stats`, `frame_start` and `frame_end` growing by about 30 a second. `check` itself ends after three seconds
with `"pictures":0` and "the camera sent no picture": that is right without DMA.
Any other error from `check` names the part that refused: stop and keep it.
About one link error a frame of the kind "wrong config" is known.

- Sensor counts frames (`frame_count a -> b` in `dmesg`), link 1 counts none: wrong link. **Stop**; `scan` shows whether
  another link moved. The next guess is link 2: a change to the overlay, so step 2 again.
- Growing CRC, ECC or SOT errors: PHY settings or clock. **Stop**, keep `dmesg`.

Undo: `rmmod gs201_csis phy_gs201_mipi_dcphy_rx imx386`

## 8. First DMA (ask Jordan first)

The DMA writes to memory by physical address with nothing in between to catch a mistake. Smallest picture, colour bars.

    rmmod gs201_csis; modprobe gs201_csis cam_khz=664000 int_khz=533000; sleep 1
    sync; osmund-camera check --pattern 2 --seconds 2 --raw /tmp/bars.raw
    cat /sys/kernel/debug/1a450000.csis/stats; dmesg | tail -20
    osmund-camera develop /tmp/bars.raw --size 2016x1508 --out /tmp/bars.jpg

Expect about 60 `pictures`, `wdma_done` the same or a few more, `wdma_errors` 0, and eight straight bars: white, yellow,
cyan, green, magenta, red, blue, black. Other colours in clean bars: another Bayer order, tell the laptop agent.
**Stop and restart at once** on `LASTADDR`, `LASTDATA`, `FIFO_FULL`, a torn picture, or anything else misbehaving.
Afterwards run `dmesg | grep -iE "ext4|corrupt|bad page"`: expect nothing.

## 9. A photo, then the app

    osmund-camera capture --out /tmp/one.jpg --raw /tmp/one.raw

Expect `"ok":true` and a picture of the room, lit and the right way up. Copy both files to the laptop: the raw one lets
colours and rotation be tuned without the phone. Upside down or sideways is one number (`turns` in `lens.rs`).
Then open Camera on the phone: live picture, a photo, a short video, and leaving in the middle of a video.
If it says there is no camera although `list` as root finds one, the phone's user is not in the group `video`.

Only when this has worked over several restarts: install the modules and delete the blacklist. That is a separate step.
