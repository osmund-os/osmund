# The kernel options Android apps need

Built 1 January 2027 from the same source and configuration as the phone's 7.3.0-rc6-osmund. **Tested in an emulator
only. It has never run on the phone.** The files are not in this repository; see "Files".

## What changes

| Option | On the phone now | New | Why |
| :--- | :--- | :--- | :--- |
| `USERFAULTFD` | off | on | **Needed.** Without it Android refuses all its ready-made code and starts far too slowly. Tested |
| `EROFS_FS`, with LZ4, LZMA and ZSTD | off | on | The format of our own Android image |
| `DM_VERITY` | off | on | To check that image while it is used |
| `FUSE_FS` | module | built in | The file server for apps. Built in, so that it is there before anything asks |
| `UDMABUF` | off | on | Lets ordinary shared memory be used as graphics memory later |
| `SLG51000`, `GPIO_S2MPG11` | built separately | module | The camera's drivers, from our patches in `os/mobile/camera` |
| Version name | `-osmund` | `-osmund-apps1` | See below |

Already right: binder with binderfs (`binder,hwbinder,vndbinder`), all namespaces, seccomp, `INET_DIAG` with `DESTROY`, cgroup
freezer, 4K pages, dma-buf heaps, `NF_TABLES` and `VETH` as modules.

Not changed, for a decision later: AppArmor is built in but not switched on (`CONFIG_LSM`). Switching it on affects every
program on the phone, not only Android.

**Why it has a name of its own.** `USERFAULTFD` changes how the kernel lays out its memory records. A driver built for the old
kernel would load into the new one without complaint and then damage memory. With another name the kernel refuses it,
and both sets of modules can be on the phone at once, which also makes going back easy.

## Files

In `~/.cache/osmund-raven/kernel-apps1/` on the laptop:

| File | What |
| :--- | :--- |
| `boot-apps1.img` | The kernel, packed like the phone's present `boot.img` |
| `modules-apps1.tar.zst` | 1822 modules for `/lib/modules/7.3.0-rc6-osmund-apps1`, with `osmund_sun` |
| `by-hand-apps1.tar.zst` | The camera's four modules, which are loaded by hand on the phone and must not load by themselves |
| `config-apps1`, `config.diff`, `source-changes.diff` | The whole configuration, the difference, and the one change to the source (our amplifier patch) |
| `SHA256` | Checksums |

Checks made on them: taking the present `boot.img` apart and packing it again the same way gives the same bytes; its kernel
is exactly the one built from this source; and the new modules are the same set as the present ones, apart from `fuse`, which
is built in now, and the five above.

`vendor_boot` and its device tree do not change.

## Installing it

Somebody has to be at the phone, with the cable in. **Not during a call.** The modem starts once in each start of the phone.

1. `cd ~/.cache/osmund-raven/kernel-apps1 && sha256sum -c SHA256`.
2. On the phone, note what is there: `uname -r`, and the slot that is used (`grep -o 'slot_suffix=[^ ]*' /proc/cmdline /proc/bootconfig`).
3. Keep the present image: read the running slot's `boot` partition to a file, compare its checksum with
   `~/.cache/osmund-raven/flash/boot.img` (`cf7227d0...`), and **keep that file on the laptop**. If it differs, keep the one
   from the phone: that is the one to go back to.
4. Modules first, while the old kernel runs. They do not touch the old ones:
   `tar -C /usr -xf modules-apps1.tar.zst` (it has `lib/modules/...`), then `depmod 7.3.0-rc6-osmund-apps1`. Needs about 60 MB.
5. Camera modules, if they are used: put them where the old ones are, in a folder of their own.
6. Restart to the bootloader, and **try it without writing anything**: `fastboot boot boot-apps1.img`. If this bootloader refuses
   that, go to step 8 with the kept image ready.
7. Look: `uname -r` says `-osmund-apps1`; screen, touch, Wi-Fi, sound, a call, brightness and the camera work; `dmesg` has no new errors;
   `zcat /proc/config.gz | grep -E 'USERFAULTFD|EROFS_FS=|FUSE_FS'` shows `y`. A restart brings the old kernel back.
8. Only then write it: `fastboot flash boot_<slot> boot-apps1.img`.

## Going back

- After step 6: just restart.
- After step 8: `fastboot flash boot_<slot> <the image kept in step 3>`. The old modules are still there.
- Afterwards, if wanted: `rm -r /usr/lib/modules/7.3.0-rc6-osmund-apps1`.

## What was tested

TESTED
