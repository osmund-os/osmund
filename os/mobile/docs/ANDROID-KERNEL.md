# One new kernel: for Android apps, and a safer start of the graphics chip

Built 1 January 2027. **Tested in an emulator only. It has never run on the phone.** The files are not in this repository; see
"Files".

**Built from:** the phone's kernel source on the laptop, `~/.cache/osmund-raven/oma/raven`, branch `omamobile-gs101-int-power`, commit
`e1e6adb69`, with our amplifier change, our two camera patches and our graphics patch on top (`source-changes.diff`). The configuration
is the phone's own, with the changes below (`config.diff`). The result calls itself `7.3.0-rc6-osmund-apps2`.

## What changes

| Option | On the phone now | New | Why |
| :--- | :--- | :--- | :--- |
| `USERFAULTFD` | off | on | **Needed.** Without it Android refuses all its ready-made code and starts far too slowly. Tested |
| `EROFS_FS`, with LZ4, LZMA and ZSTD | off | on | The format of our own Android image |
| `DM_VERITY` | off | on | To check that image while it is used |
| `FUSE_FS` | module | built in | The file server for apps. Built in, so that it is there before anything asks |
| `UDMABUF` | off | on | Lets ordinary shared memory be used as graphics memory later |
| `SLG51000`, `GPIO_S2MPG11` | built separately | module | The camera's drivers, from our patches in `os/mobile/camera` |
| Graphics chip | starts at once | waits for the processor's clock control | See below. Our own patch, `os/mobile/image/kernel-patches/gs101/0020-panfrost-wait-for-cpufreq.patch` |
| Version name | `-osmund` | `-osmund-apps2` | See below |

Already right: binder with binderfs (`binder,hwbinder,vndbinder`), all namespaces, seccomp, `INET_DIAG` with `DESTROY`, cgroup
freezer, 4K pages, dma-buf heaps, `NF_TABLES` and `VETH` as modules.

Not changed, for a decision later: AppArmor is built in but not switched on (`CONFIG_LSM`). Switching it on affects every
program on the phone, not only Android.

**Why the graphics chip waits.** One small processor in the phone sets the clocks and voltages of both the main processor and the
graphics chip. Others with a Pixel 6 saw the chip fail to start in most boots when it came up first, until the phone had been switched
off completely (`GPU.md`, source 6). Now it waits until every processor core has its clock control. If that never comes, it
starts anyway, after the kernel's usual 10 seconds for late drivers. `feat/mobile-gpu` (b97c2fff) recommends the wait but has
no code for it, so this is our own. Whether our phone has the fault at all isn't known. The
emulator has no such chip, so the wait has been compiled but **not tried**.

**Why it has a name of its own.** `USERFAULTFD` changes how the kernel lays out its memory records. A driver built for the old
kernel would load into the new one without complaint and then damage memory. With another name the kernel refuses it,
and both sets of modules can be on the phone at once, which also makes going back easy.

## Files

In `~/.cache/osmund-raven/kernel-apps2/` on the laptop:

| File | What |
| :--- | :--- |
| `boot-apps2.img` | The kernel, packed like the phone's present `boot.img` |
| `modules-apps2.tar.zst` | 1822 modules for `/lib/modules/7.3.0-rc6-osmund-apps2`, with `osmund_sun` |
| `by-hand-apps2.tar.zst` | The camera's four modules, which are loaded by hand on the phone and must not load by themselves |
| `config-apps2`, `config.diff`, `source-changes.diff` | The whole configuration, the difference, and the changes to the source (amplifier, camera, graphics chip) |
| `SHA256` | Checksums |

Checks made on them: taking the present `boot.img` apart and packing it again the same way gives the same bytes; its kernel
is exactly the one built from this source; and the new modules are the same set as the present ones, apart from `fuse`, which
is built in now, and the five above.

`vendor_boot` and its device tree do not change.

## Installing it

Somebody has to be at the phone, with the cable in. **Not during a call.** The modem starts once in each start of the phone.

1. `cd ~/.cache/osmund-raven/kernel-apps2 && sha256sum -c SHA256`.
2. On the phone, note what is there: `uname -r`, and the slot that is used (`grep -o 'slot_suffix=[^ ]*' /proc/cmdline /proc/bootconfig`).
3. Keep the present image: read the running slot's `boot` partition to a file, compare its checksum with
   `~/.cache/osmund-raven/flash/boot.img` (`cf7227d0...`), and **keep that file on the laptop**. If it differs, keep the one
   from the phone: that is the one to go back to.
4. Modules first, while the old kernel runs. They do not touch the old ones:
   `tar -C /usr -xf modules-apps2.tar.zst` (it has `lib/modules/...`), then `depmod 7.3.0-rc6-osmund-apps2`. Needs about 60 MB.
5. Camera modules, if they are used: put them where the old ones are, in a folder of their own.
6. Restart to the bootloader, and **try it without writing anything**: `fastboot boot boot-apps2.img`. If this bootloader refuses
   that, go to step 8 with the kept image ready.
7. Look: `uname -r` says `-osmund-apps2`; screen, touch, Wi-Fi, sound, a call, brightness and the camera work; `dmesg | grep -i panfrost` shows the chip starting, without `error powering`; `dmesg` has no new errors;
   `zcat /proc/config.gz | grep -E 'USERFAULTFD|EROFS_FS=|FUSE_FS'` shows `y`. A restart brings the old kernel back.
8. Only then write it: `fastboot flash boot_<slot> boot-apps2.img`.

## Going back

- After step 6: just restart.
- After step 8: `fastboot flash boot_<slot> <the image kept in step 3>`. The old modules are still there.
- Afterwards, if wanted: `rm -r /usr/lib/modules/7.3.0-rc6-osmund-apps2`.

## What was tested

In an emulator with an ARM processor (not a Pixel), with the exact kernel that is inside `boot-apps2.img`:

- It starts, and all checks of `os/mobile/tests/test-android-sandbox-vm.sh` pass: our container, binder, freezing, limits, its network and the
  driver box.
- Fifteen of its modules load: the network ones for apps, and the graphics driver. The emulator has no such chip, so the driver only loads.

Not tested: anything that needs the phone, so screen, touch, modem, Wi-Fi, sound, camera, battery and the graphics chip's wait. Android itself
has not been started on this kernel: an ARM Android in the emulator is too slow to be useful here.

An earlier build, `kernel-apps1`, lacks the graphics change. Use `apps2`.
