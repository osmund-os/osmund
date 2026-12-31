# How the Pixel 6 Pro's cameras are wired

Sources, all read on the laptop on 2026-12-31:

- **DT**: stock device tree, factory image CP3A.261005.002.A1: `dtbo.img` entry 6 (board 0x20204, "Raven DVT") for the
  cameras, `vendor_boot.img`'s B0 base (soc_id 0x9845001) for the camera block.
- **HAL**: `liblyric_hwl.so` (sha256 42ab61e0...) in `vendor.img`'s `com.google.pixel.camera.hal.apex`. Facts only.
- **GPL**: Google's gs101 kernel, `android.googlesource.com/kernel/gs`, branch `android-gs-raviole-5.10-android13-qpr3`.
- **OMA**: Omarchy Mobile's `device/cheetah/CAMERA-PLAN.md` (Pixel 7 Pro, measured on their phone) and `device/raven/*.md`.
- **[I]** marks what is inferred and must be checked on the phone.

## The four cameras

| | Ultrawide 0.7x | Main 1x | Telephoto 4x | Front |
|---|---|---|---|---|
| Sensor (DT) | Sony IMX386 | Samsung GN1 | Sony IMX586 | Sony IMX663 |
| Bus, address (DT) | I2C 3 `10920000`, 0x1a | I2C 1 `10900000`, 0x3d | I2C 4 `10930000`, 0x1a | I2C 2 `10910000`, 0x1a |
| Bus speed, pins (DT) | 950 kHz, gpp6-0/1 | 1 MHz, gpp2-0/1 | 1 MHz, gpp8-0/1 | 1 MHz, gpp4-0/1 |
| Reset (DT) | gpp6-3 | gpp2-2 | gpp6-2 | gpp4-2 |
| Clock, pin (DT), 24 MHz asked | CIS_CLK0, gpp3-0 | CIS_CLK3, gpp9-0 | CIS_CLK2, gpp7-0 | CIS_CLK1, gpp5-0 |
| Camera PMIC outputs (DT) | LDO1, LDO4 | LDO1, 2, 3 | LDO1, 5, 6 and PMIC GPIO 2 | LDO1, LDO7 |
| Focus (DT) | **none: fixed focus** | AK7377, 0x0c | SEM1215SA, 0x34 | none |
| Stabiliser (DT) | none | LC898128, 0x24 | SEM1215SA, 0x34 | none |
| EEPROM (DT) | M24C64, 0x50 | in the LC898128 | in the SEM1215SA | M24C64, 0x51 |
| Receiver link [I, HAL] | **1** | 0 | 2 (with PHY 3) | 4 (with PHY 5) |
| Lanes, signalling (HAL) | 4, D-PHY | 3, **C-PHY** | 4, D-PHY | 4, D-PHY |

Power-up order (DT). Ultrawide: LDO1, 3 ms, LDO4, 1 ms, clock, 1 ms, reset released, 10 ms. The GN1 takes its reset
before its clock. Every camera, the EEPROMs included, needs LDO1.

The links come from the HAL's static table of modules, one 0x250-byte record a sensor. The C-PHY flag at 0xbc is proven
by the code that prints it. The link at 0xb4 and the lanes at 0xb8 are read by position [I]. They fit the hardware:
four lanes only on links that can have four. For the ultrawide the neighbouring candidate field also says 1.

## Power

1. The S2MPG11's GPIOs (DT, `dlg,*-gpios`): 0 camera PMIC chip select, 1 buck-boost, 3 buck, 4 "pu", 2 telephoto.
   One bit a pin in PMIC registers 0x98-0x9e (GPL, `s2mpg1x-gpio-gs101.c`). **No Linux driver existed: patch 0001.**
2. A Dialog **SLG51000** at 0x75 on I2C 7, the torch's bus (DT). Mainline has a driver, but it can't switch the chip's
   own supplies: **patch 0002**. The Pixel 7 has a different chip there (SLG51002).
3. Order (GPL, `slg51000-core.c`): buck-boost, 2 ms, buck, 2 ms, chip select, 10 ms, pu, 1 ms. Stock sets no voltages.

### The PMIC's "remote" register, 0x9e

On the phone, on 2026-12-31, before any camera driver: `98=00 99=00 9a=3f 9b=00 9c=00 9d=00 9e=3f`. So all six pins
are outputs held low, and all six bits of 9e are set.

**What 9e does exactly is not known.** Google's driver calls it "Remote GPIO" and says no more; no public document
explains it. Whether a set bit turns something on or off, and what "remote" is, stays open.

**A set 9e does not stop stock from switching these pins** [I, from the evidence below; proven only by runbook step 4]:

| Evidence | Where |
|---|---|
| Google's pin driver names the register but never reads or writes it | GPL source, and the shipped `s2mpg1x-gpio.ko`: it uses offsets 0 to 5 of 0x98, never 6 |
| No fixed register number in the shipped modules that write this PMIC is 0x9e; the ones worked out while running were followed only in the pin driver | `vendor_dlkm`, disassembled |
| Stock's debug file for such writes is never used | no mention of it in `vendor.img` |
| The bootloader never writes any S2MPG11 pin register. Its own pin function writes output, direction and pulls only | `abl` in the bootloader image, disassembled |
| So stock Linux very likely starts from these same values, and its camera works by writing 99 and 9a alone | follows from the above |
| The main PMIC's pins have the same register (0xcd). Stock and the bootloader use those for charging, and neither writes 0xcd | the same files |

Not ruled out: the power firmware (ACPM, inside `bl2`) changing 9e while Android runs. A search of it for the register's
number found nothing, but a number put together while running would escape that. That all bits are the chip's
power-on default is likely, not proven: ACPM could also have set them before the bootloader ran.

The Pixel 7 Pro does not settle it. Its S2MPG13 has the same idea as a two-bit mode in each pin's own register. OMA read
0 there on all eight pins, and the pins worked. A different chip, so 0 there says nothing about 1 here.

**Who uses the pins** (DT, all six raven entries of `dtbo.img` agree):

| Pin | Wired to | Stock |
|---|---|---|
| 0 | camera PMIC chip select | high when its driver starts, at every boot |
| 1 | camera buck-boost supply | the same |
| 2 | telephoto supply | high while the telephoto runs |
| 3 | camera buck supply | the same as 0 |
| 4 | camera PMIC "pu" | the same as 0 |
| 5 | nothing named | never |

Nothing in the device tree gives a pin to ACPM, the TPU, the GPU or the modem. Their supplies are switched by other
pins of the PMIC, which are named signals (`G3D_EN`, `AOC_VDD`, `UFS_EN`), not these GPIOs.

**How stock takes a pin over:** its bit in 99 (level), then its bit in 9a (output). It sets no pulls or strength for these
pins. Our driver does the same in the same order, for 0, 1, 3 and 4 only: the overlay reserves 2 and 5, and the kernel
refuses to hand those out. As 9a is already set and 99 clear, step 3 should write nothing at all.

If one of the four were not the camera's, step 4 would raise an unknown supply or signal. Stock raises the same four at
every boot, so the risk is small.

## The camera receiver: gs101 against gs201's driver

| | gs101 (this phone) | gs201 (the driver's) | Effect |
|---|---|---|---|
| Link, DMA, PHY, system register addresses (DT) | `1a440000`+, `1a4d0000`, `1a4f0000`, `1a420000` | the same | none |
| Interrupt bits (GPL `lwis/.../csi.h`) | | the two headers differ only in the copyright year | none |
| Register names and offsets (HAL table) | | every offset the driver uses that the table names is the same | none |
| Routing code (HAL): 0x408, 0x430, 0x488, 0x500 | | the same registers and rule | none |
| PHY windows, reset bits, isolation at PMU 0x3ebc (DT) | | the same | none |
| Interrupt numbers (DT) | links 294-301, DMA context 0 302 | links 189-196, 197 | overlay |
| Power domains (DT) | csis, pdp at PMU 0x2400, 0x2480 | the same offsets, other base | see below |
| Clock domains (DT) | CAM and INTCAM 67-664 MHz, INT 100-533 MHz | the same roles | overlay |

So `gs201-csis` and `phy-gs201-mipi-dcphy-rx` should run unchanged. **Not proven until the phone does it.**

**The real difference is on our side.** Our kernel turns `csis` and `pdp` off 0.4 s into the boot, without saving their
TrustZone settings (`gs101.dtsi` says so in a comment). Turning such a domain back on can leave its registers closed to
Linux, and OMA's try at the save and restore calls on another block hung the phone (`raven/AUDIO-PLAN.md`, R2.1c-d; that
block turned out to be off, so the cause may differ). The overlay avoids all this: it disables those two nodes, so the
domains stay on as the bootloader left them. Cost: part of the 22 mA OMA measured for nine camera domains.

The DMA limit OMA measured (about 400 MB/s within a line) should apply too [I]: full-size frames come slower.

## Which sensors have a driver

| Sensor | Driver | State |
|---|---|---|
| IMX386 | `imx386`, in our tree | Runs on OMA's Pixel 7 Pro: photos and video. Settings made for this phone |
| GN1 | `s5kgn1`, in our tree | Runs on OMA's Pixel 7 Pro (12.5 MP at about 9 fps). Settings made; other supplies here, C-PHY |
| IMX586 | none found in mainline | Out-of-tree ones exist; its HAL tables can probably be extracted like the IMX386's |
| IMX663 | none found | The same |
| AK7377 (main focus) | `ak7375` knows the AK7345 and AK7375 only | Needs checking |

**First target: the ultrawide.** The only sensor with a proven driver, D-PHY, two PMIC outputs, no focus motor, and its
own bus.

## What to expect

| Camera | Will it work? | Pictures, against Android |
|---|---|---|
| Ultrawide | Likely, about 80%. The risks are the link number and the first DMA | Sharp in daylight from about half a metre. More noise and less range; soft, noisy evenings. Colours by eye |
| Main | Possible, about 60%, after the ultrawide. C-PHY and focus are the work | Could be the best of ours, still well short of Android |
| Front | Possible, about 50%. Needs a new sensor driver; fixed focus helps | Fine for video calls |
| Telephoto | About 35%. New sensor driver, and OMA's lens controller of the same type would not drive | Distant things only, without focus and stabiliser |

Android's pictures are 5 to 15 frames aligned and merged by Google's own chips. None of that exists here: no HDR+, no
night mode, no portrait, no phase focus. A fair comparison is a good webcam in poor light, a mid-range phone of about
2015 in good light. Video is a 1008x754 run of JPEGs without sound, not 4K.
The percentages are judgement, not measurement.
