# Pixel 6 Pro (`raven`) Multi-Camera Hardware Map & Bring-Up

Verified against the stock Pixel 6 Pro factory image (`CP3A.261005.002.A1`, `dtbo.img` entry 6, board `0x20204` Raven DVT, `/fragment@lwiscamera` and `/fragment@34`/`78`/`80..84`) and the `gs101` / `gs201-csis` kernel tree (`7.3.0-rc6-osmund`).

`[I]` marks values inferred from the stock camera library (`liblyric_hwl.so`) or Pixel 7 Pro (`cheetah`) that must be confirmed on the phone during bring-up.

## Complete 4-Camera Hardware Map

| Property | Rear Ultrawide (`0.7x`) | Rear Main (`1x`) | Rear Telephoto (`4x`) | Front Selfie (`front`) |
|---|---|---|---|---|
| **Stock DT node** | `sensor@2` (`sensor-imx386`) | `sensor@0` (`sensor-gn1`) | `sensor@3` (`sensor-imx586`) | `sensor@1` (`sensor-imx663`) |
| **Sensor** | Sony IMX386 (12 MP) | Samsung ISOCELL GN1 / S5KGN1 (50 MP, 12.5 MP tetracell) | Sony IMX586 (48 MP, 12 MP quad-Bayer) | Sony IMX663 (11.1 MP) |
| **Chip ID & register width** | `0x0386` @ `0x0016` (16-bit addr / 8-bit val) | `0x08e1` @ `0x0000` (16-bit addr / 16-bit val) | `0x0586` @ `0x0016` (16-bit addr / 8-bit val) | `0x0663` @ `0x0016` (16-bit addr / 8-bit val) |
| **USI / I2C bus** | `usi3` / `hsi2c_3` (`0x10920000`) | `usi1` / `hsi2c_1` (`0x10900000`) | `usi4` / `hsi2c_4` (`0x10930000`) | `usi2` / `hsi2c_2` (`0x10910000`) |
| **I2C address & bus speed** | `0x1a`, 950 kHz (`0xe7ef0`) | `0x3d`, 1 MHz (`0xf4240`) | `0x1a`, 1 MHz (`0xf4240`) | `0x1a`, 1 MHz (`0xf4240`) |
| **I2C pins (`pinctrl_peric0`)** | `gpp6-0`, `gpp6-1` (func 3, pull-up) | `gpp2-0`, `gpp2-1` (func 3, pull-up) | `gpp8-0`, `gpp8-1` (func 3, pull-up) | `gpp4-0`, `gpp4-1` (func 3, pull-up) |
| **Reset GPIO** | `gpp6-3` (`GPIO_ACTIVE_LOW`) | `gpp2-2` (`GPIO_ACTIVE_LOW`) | `gpp6-2` (`GPIO_ACTIVE_LOW`) | `gpp4-2` (`GPIO_ACTIVE_LOW`) |
| **Extra enable GPIO** | none | none | `s2mpg11_gpio 2` (`GPIO_ACTIVE_HIGH`) | none |
| **MCLK, pin & rate** | `CIS_CLK0` (`gpp3-0`, func 2), 24.576 MHz | `CIS_CLK3` (`gpp9-0`, func 2), 24.576 MHz | `CIS_CLK2` (`gpp7-0`, func 2), 24.576 MHz | `CIS_CLK1` (`gpp5-0`, func 2), 24.576 MHz |
| **SLG51000 LDO rails** | `ldo1`, `ldo4` | `ldo1`, `ldo2`, `ldo3` | `ldo1`, `ldo5`, `ldo6` (+ `s2mpg11_gpio 2`) | `ldo1`, `ldo7` |
| **Stock power-up order** | `ldo1` (3 ms) → `ldo4` (1 ms) → MCLK (1 ms) → reset (10 ms) | `ldo1` (1 ms) → `ldo2` (1 ms) → `ldo3` (1 ms) → **reset (1 ms) → MCLK (9 ms)** | `ldo1` (1 ms) → `ldo5` (3 ms) → `enable` (1 ms) → `ldo6` (0 ms) → MCLK (0 ms) → reset (8 ms) | `ldo1` (1 ms) → `ldo7` (1 ms) → MCLK (1 ms) → reset (8 ms) |
| **Focus actuator (DT)** | none (fixed focus) | `act-ak7377` @ `0x0c` (`hsi2c_1`) | `act-sem1215sa` @ `0x34` (`hsi2c_4`) | none (fixed focus) |
| **OIS / EEPROM (DT)** | EEPROM `M24C64` @ `0x50` | OIS + EEPROM `LC898128` @ `0x24` | OIS + EEPROM `SEM1215SA` @ `0x34` | EEPROM `M24C64` @ `0x51` |
| **CSIS link & base** | Link 1 (`csis@1a450000`, `GIC_SPI 295`) [I] | Link 0 (`csis@1a440000`, `GIC_SPI 294`) [I] | Link 2 (`csis@1a460000`, `GIC_SPI 296`) [I] | Link 4 (`csis@1a480000`, `GIC_SPI 298`) [I] |
| **DC-PHY & signalling** | PHY 1, 4-lane D-PHY | PHY 0, 3-trio **C-PHY** | PHY 2 (+3), 4-lane D-PHY | PHY 4 (+5), 4-lane D-PHY |
| **Shared WDMA** | Context 0 (`0x1a4d7000`, `GIC_SPI 302`, `IRQF_SHARED`) | Context 0 (`GIC_SPI 302`) | Context 0 (`GIC_SPI 302`) | Context 0 (`GIC_SPI 302`) |
| **Bayer / V4L2 format** | `RGGB` (`SRGGB10_1X10` / `pRAA`) | `GRBG` (`SGRBG10_1X10` / `pGAA`) | `RGGB` (`SRGGB10_1X10` / `pRAA`) [I] | `RGGB` (`SRGGB10_1X10` / `pRAA`) [I] |
| **Analogue gain curve** | Sony `512 / (512 - code)` (`0..480`) | Samsung linear `code / 32` (`32..512`) | Sony `512 / (512 - code)` [I] | Sony `512 / (512 - code)` [I] |
| **Photo / live sizes** | `4032x3016` / `2016x1508` | `4080x3072` / `2032x1536` | `4000x3000` / `2000x1500` [I] | `3840x2880` / `1920x1440` [I] |

### Shared Power Rails (`s2mpg11` & `slg51000@75` on `hsi2c_7`)

- **S2MPG11 sub-PMIC GPIOs** (`pmic-2`, registers `0x98..0x9e`, driven by patch `0001`):
  - `0`: `dlg,cs-gpios` (SLG51000 chip select, active-high)
  - `1`: `cam_bb` buck-boost supply (active-high, 2 ms startup)
  - `2`: `cam_tele_en` telephoto enable rail (active-high, 1 ms startup; unreserved in `raven-camera-multi.dtso`)
  - `3`: `cam_buck` buck supply (active-high, 2 ms startup)
  - `4`: `dlg,pu-gpios` (SLG51000 power-up, active-high)
  - `5`: unused (remains reserved)
- **Dialog SLG51000** (`0x75` on `hsi2c_7`, shared with `flash-lm3644@63` and NFC, driven by patch `0002`):
  - Stock voltage windows (left unmodified in our DTBO so OTP defaults stay intact):
    - `ldo1`: 2.25–3.30 V (shared I/O supply for all 4 sensors and EEPROMs)
    - `ldo2`: 2.25–3.30 V (main `s5kgn1` + `ak7377` + `lc898128`)
    - `ldo3`: 1.20–3.75 V (main `s5kgn1` + `ak7377` + `lc898128`)
    - `ldo4`: 1.20–3.75 V (ultrawide `imx386`)
    - `ldo5`: 0.50–1.20 V (telephoto `imx586` + `sem1215sa`)
    - `ldo6`: 0.50–1.20 V (telephoto `imx586` + `sem1215sa`)
    - `ldo7`: 1.20–3.75 V (front `imx663`)

## Kernel Driver Status & Patches

All four CSIS links (`csis@1a440000`, `1a450000`, `1a460000`, `1a480000`) are driven by `gs201-csis` (`CONFIG_VIDEO_GS201_CSIS=m`), which already uses `devm_ioremap` for shared DMA/WDMA/EBUF regions and `IRQF_SHARED` for WDMA IRQ `GIC_SPI 302`, registering one `/dev/media*` and one `/dev/video*` (`gs201-csis-wdma0`) per link. Only one lens streams at a time; `osmund-camera` closes the active stream before starting the newly selected lens.

| Patch | Target | Purpose |
|---|---|---|
| `0001-gpio-add-a-driver-for-the-GPIOs-of-the-Samsung-S2MPG.patch` | `drivers/gpio/gpio-s2mpg11.c` | S2MPG11 sub-PMIC 6-pin GPIO controller (existing) |
| `0002-regulator-slg51000-support-boards-that-switch-the-ch.patch` | `drivers/regulator/slg51000-regulator.c` | SLG51000 board rails (`vbb`, `vbuck`) and `dlg,pu-gpios` (existing) |
| `0003-media-i2c-s5kgn1-make-vaux-supply-optional-for-gs101.patch` | `drivers/media/i2c/s5kgn1.c` | Make `vaux` optional on `samsung,s5kgn1` so Raven's 3-LDO (`ldo1`/`ldo2`/`ldo3`) wiring probes cleanly without double-requesting a rail |
| `0004-media-i2c-imx386-add-imx663-and-imx586-variants.patch` | `drivers/media/i2c/imx386.c` | Generalise `imx386` with a variant table for `sony,imx386` (`0x0386`), `sony,imx663` (`0x0663`, front selfie), and `sony,imx586` (`0x0586`, 4x telephoto with optional `vaux` enable rail), setting distinct subdev names (`imx386`, `imx663`, `imx586`) |
| `0005-media-i2c-ak7375-add-ak7377-compatible.patch` | `drivers/media/i2c/ak7375.c` | Add `asahi-kasei,ak7377` compatible entry (same 12-bit position and standby register map as AK7375) for the rear main 1x VCM at `0x0c` |

## Device Tree Overlay

`overlays/raven-camera-multi.dtso` (with allowlist `overlays/raven-camera-multi.changes`) supersedes `raven-camera-ultrawide.dtso` once the three new patches (`0003`–`0005`) are built into the kernel:

- Keeps `pd_csis` and `pd_pdp` disabled (left powered by the bootloader) and reserves the 96 MiB `camera-pool` below 4 GiB.
- Exposes all 7 SLG51000 LDOs and `cam_tele_en` (`s2mpg11_gpio 2`, leaving only GPIO 5 reserved).
- Enables `usi1..4` / `hsi2c_1..4` with stock bus speeds and `pinctrl_peric0` pull-ups.
- Wires:
  - `1x` main: `s5kgn1@3d` (+ `ak7377@0c`) on `hsi2c_1` → `csis@1a440000` (link 0, PHY 0, 3-trio C-PHY).
  - `0.7x` ultrawide: `imx386@1a` on `hsi2c_3` → `csis@1a450000` (link 1, PHY 1, 4-lane D-PHY).
  - `4x` telephoto: `imx586@1a` on `hsi2c_4` → `csis@1a460000` (link 2, PHY 2, 4-lane D-PHY).
  - `front` selfie: `imx663@1a` on `hsi2c_2` → `csis@1a480000` (link 4, PHY 4, 4-lane D-PHY).

## Firmware Data Files (`/usr/lib/firmware/osmund/camera/`)

Never commit proprietary sensor or PHY register tables. Generate them locally on the owner's machine from the phone's own factory image:

| Lens | File | Status |
|---|---|---|
| Shared DC-PHY | `gs101-dcphy.bin` | Generated by `osmund-camera-settings` |
| `0.7x` (`imx386`) | `imx386-uw.bin` | Generated by `osmund-camera-settings` (ready) |
| `1x` (`s5kgn1`) | `s5kgn1-main.bin` | `OSCS` v2 format (`4080x3072` / `2032x1536`, `GRBG`, `931229968` Hz C-PHY, ready) |
| `front` (`imx663`) | `imx663-front.bin` | `OSCS` v1 format (`chip_id = 0x0663`); requires `imx663` mode table extraction from `liblyric_hwl.so` before loading `imx386` for `front` |
| `4x` (`imx586`) | `imx586-tele.bin` | `OSCS` v1 format (`chip_id = 0x0586`); requires `imx586` mode table extraction from `liblyric_hwl.so` before loading `imx386` for `4x` |

Note: If `imx663-front.bin` or `imx586-tele.bin` is not yet present on the phone, `imx386_probe()` returns `-ENOENT` cleanly for that sensor without affecting `imx386` (`0.7x`) or `s5kgn1` (`1x`).

## Bring-Up Order (Next Kernel Build)

1. Apply patches `0001`–`0005` to the Raven kernel tree and rebuild `gpio-s2mpg11.ko`, `slg51000-regulator.ko`, `imx386.ko`, `s5kgn1.ko`, `ak7375.ko`, `phy-gs201-mipi-dcphy-rx.ko`, and `gs201-csis.ko`.
2. Compile `overlays/raven-camera-multi.dtso` with `dtc -@ -I dts -O dtb` and merge into `vendor_boot` (verifying against `overlays/raven-camera-multi.changes` via `vendor_boot check`).
3. Keep all camera modules blacklisted in `/etc/modprobe.d/osmund-camera.conf` during initial testing, then load one sensor at a time:
   - First verify `1x` (`modprobe s5kgn1`): expect `S5KGN1, model 0x08e1`, then `osmund-camera check --lens 1x --pattern 2 --seconds 3`.
   - Next verify `front` (`imx663` once `imx663-front.bin` is installed): expect `model 0x0663` on `hsi2c_2`, then `osmund-camera check --lens front --pattern 2 --seconds 3` and verify viewfinder mirroring.
   - Finally verify `4x` (`imx586` once `imx586-tele.bin` is installed): expect `model 0x0586` on `hsi2c_4` with `cam_tele_en` high.
4. Confirm `osmund-camera list` reports all ready lenses (`0.7x`, `1x`, `4x`, `front`) with `"facing": "rear"` / `"front"`, and test live switching via `osmund-camera tell lens 1x` and `osmund-camera tell lens front` (or `tell lens flip`).
