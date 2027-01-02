# The graphics chip of the Pixel 6 Pro

Written 1 January 2027, from the kernel's and Mesa's sources, Arm's and Google's published drivers, and reports by
others who run this chip. **We have not sent it a single job yet.** What is marked "test" has to be tried on the phone.

## In short

- **It should work, for OpenGL ES.** Three other people draw with this chip on Linux: on a Pixel 6 Pro [1][2], a
  Pixel 6 [3] and a Pixel 6a [4]. The first uses the kernel we use.
- Ubuntu's Mesa refuses the chip only because its name is missing from a table. Our patch adds it, and the build goes
  into a folder of its own. The system's Mesa stays as it is.
- One optimisation is off in our build. Somebody reports that it leaves old tiles on the screen and hangs the chip
  within seconds [5].
- The kernel is ready for the first job. **There is one trap:** on a Pixel 6 the chip failed to start in about half of
  the boots and then needed the phone switched off, not just restarted [6]. The test looks for that first.
- **Vulkan: not in Mesa for this generation.** Patches by others exist. Flea doesn't need it.

| | |
| --- | --- |
| Chip | Mali-G78, 20 cores, revision r0p1, Valhall v9.2 with a job manager |
| Kernel driver | panfrost. Not panthor, which is for v10 and later |
| OpenGL ES | 3.1, by Mesa's panfrost |
| Clock | 151 to 762 MHz, voltages set by the phone's own firmware |

## 1. Mesa

Mesa asks the kernel for the chip's number (0x9202) and looks it up in `src/panfrost/model/pan_model.c`. Not found
means "no driver", and everything is drawn by the processor. An entry has the name, the sizes of the tile buffer, and
some rates that are only used for statistics. The code for v9 is complete since the G57, and Mesa 26.3 has the G68,
which is the same design as the G78 with fewer cores [7].

Our two patches are in [`gpu/mesa`](../gpu/mesa):

1. **The entry.** The same lines were offered to Mesa on 31 December 2026 [4]. When they are in, ours can go. There is
   nothing for us to send.
2. **Transaction elimination stays off** for this chip. It skips writing tiles that did not change, by comparing
   checksums. One person saw old tiles and hangs with it, and none without [5]. Another has used the same phone for
   months with it on and reports nothing [2]. The cause is unknown. Mesa 26.3.2 repairs a race between two readers of
   the checksum state that could give the chip a broken description; with the feature off that can't happen.
   `PAN_MESA_DEBUG=crc` turns it on for a test.

What else could have gone wrong, and why it doesn't:

| | |
| --- | --- |
| Gaps between the cores (`shader_present` 0x779fff) | 20 cores with numbers up to 22. Mesa sizes the thread storage by the highest number (`pan_query_core_id_range`), not by the count |
| One group of cores | `l2_present` is 1, so the kernel uses all 20 |
| Core stacks | Arm's driver leaves their power to the hardware unless told otherwise. So does panfrost |
| Tiler heap | 128 MB of address space that the kernel fills 2 MB at a time when the chip asks. "many triangles" tests it |
| Coherency | The chip is not coherent with the processor in our device tree. Kernel and Mesa both treat it so. [2] also ran it that way |
| IDVS | The group size (15) is set as Arm's driver does |
| AFBC | Used between programs and for textures. The display driver takes plain lines only, so never for the screen itself |

**Vulkan.** PanVK, in 26.2.4 and in today's development version, answers "not supported" for v9. One project has
patches that pass 126,127 conformance tests, with known gaps [3]. That is somebody's large patch, not support.

## 2. The kernel

Compared with Arm's driver in Google's tree for this phone (`android-gs-raviole-5.10-android13`) [8]:

- **Faults of the chip:** of Arm's ten for r0p1, panfrost knows two, and both are on (the log's
  `issues 80000400`). Another submission to the kernel has the same list [4]. One that panfrost doesn't know,
  TTRX_921, wants the cache written back before the cores are switched off. Panfrost does that at the end of every
  job anyway.
- **Page tables:** they have to be of the AArch64 kind. With the old kind every drawing job failed [1]. The driver file
  for 7.3.0-rc6-osmund has this switched on; we read it in the file itself.
- **Clock:** the cache's clock is set before the cores' clock, both up and down. Google's driver does the same.
- **Voltages:** no regulators in Linux's hands. They are always on, and the firmware (ACPM) sets them with the clock.

| Missing, compared with Android | What it means | Before the first job? |
| --- | --- | --- |
| Waiting for the processor's clock control at start-up [6] | The chip may fail to start, until the phone has been off | No: the test looks for it. **Worth adding before daily use** |
| Faster memory at 701 MHz and up (Google asks for 845 MHz) | Less speed at the top | No |
| Protection when the battery can't keep up (BCL) | A weak battery and 762 MHz could switch the phone off | No: the test wants 40 %, and goes to 572 MHz first |
| Switching off the chip's power domain when idle | Some battery. The cores themselves are switched off after 50 ms | No |
| Not running below 250 MHz | Android doesn't; others do [1][3] | No |
| Older chips have a shorter list of clocks (670 MHz at most) | The firmware may refuse some of ours | No: compare the wanted and the real clock in "load" |

**When a job hangs,** the kernel notices after half a second, stops it, and resets the chip: first softly, then hard,
10 ms each. Only the program that sent the job loses its picture. The screen has its own driver and our shell draws on
the processor, so the phone stays usable. Two worse cases:

- **The reset fails too.** The kernel ignores that and tries again with the next job. The phone may stutter, as
  some waits are up to 0.1 s long. Nothing else uses the chip today. Switch the phone off and on.
- **The chip blocks the bus.** Then the phone freezes. The watchdog restarts it after 30 s if the whole kernel stands
  still, but not if only one core does. Otherwise: hold the power button for about 30 s. Calls are impossible until
  then. Nobody reports this for G78 jobs.

Nothing here writes to storage or firmware, so nothing stays after a restart.

## 3. Trying it on the phone

Build on a PC (needs podman), then copy `run.sh`, `osmund-gpu`, `osmund-mesa-arm64.tar.xz` and `SHA256SUMS` into one
folder on the phone:

```bash
os/mobile/gpu/mesa/build.sh ~/mesa-work          # osmund-mesa-arm64.tar.xz
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-gpu --release --target aarch64-unknown-linux-gnu
```

As root on the phone: `./run.sh setup`, then one step after the other. The script refuses during a call, after trouble
at start-up, if the step before has not passed, and after any fault. It holds the chip at 151 MHz until `load`. Nothing
is shown on the screen.

| Step | What it does | What has to come out | Worst case |
| --- | --- | --- | --- |
| `look` | Asks kernel and Mesa. No job | `Mali-G78 MC20 (Panfrost)`, 0 jobs | The program ends with an error |
| `empty-job` | One job that does nothing | The chip marks it as done | The first time the chip wakes for work: it does not start. Off and on |
| `one-number` | The chip writes one number | That number, and nothing beside it | A page fault, which the kernel handles |
| `clear` | Small pictures in one colour | Every pixel exact | As above, or a hang of half a second |
| `draw` | Triangles, textures, blending, depth, 1440 x 3120 | At most 1 % of the pixels differ from the processor's | As above |
| `moving` | 60 pictures that change a little | Every pixel exact | As above |
| `share` | Draws into the display's memory | Every pixel exact, read by the processor | As above. 256 KB of the display's memory, never shown |
| `load-slow` | 20 s of hard work at 151 MHz | Exact results | Warmth. Stops at 75 C (chip) or 42 C (battery) |
| `load` | 60 s at up to 572 MHz | The same | The same |
| `load-full` | 60 s at up to 762 MHz | The same | A weak battery could switch the phone off |
| `moving-crc` | `moving` with the optimisation on | Tells whether our second patch is needed | **A hang is likely if [5] is right.** Only if we want to know |

Stop at the first step that doesn't say PASSED. Keep `/var/log/osmund-gpu` and, if the phone restarted by itself,
`/sys/fs/pstore`: the last line that starts with `osmund-gpu:` is what it was doing.

Tried on a PC: the pictures on the processor, and the order of the steps and all refusals on a pretend phone
(`tests/test-gpu-check.sh`). `gpu/mesa/test.sh` runs the arm64 build against Mesa's pretend chip, which says it is a G78
but computes nothing: our Mesa accepts it, and each step that needs a result notices that there is none. Mesa's list of
jobs shows that `look` sends none, and that the optimisation is off unless asked for. `share` and `load` have never run
with our Mesa, and no real chip has been used.

## 4. What comes after

| | |
| --- | --- |
| **Sway** | The next step, and where the gain is: moving windows and scrolling without copying on the processor. `mobile-phone-session` already has a switch, `/etc/osmund/mobile/use-gpu`, but it is not enough: with Ubuntu's Mesa, Sway quietly goes back to the processor. The session has to run through `with-gpu` and set `WLR_RENDERER=gles2`, so that a failure is seen. wlroots 0.19 then opens the display's device, and Mesa finds the chip that belongs to it. `share` tries just that. The display takes only XRGB8888 in plain lines of 5,760 bytes, which is what Mesa should ask for at 1440 pixels |
| **osmund-wm** | Composes on the processor only. The chip would need a new renderer there, in OpenGL ES, or Sway until then |
| **osmund-shell** | Keep it on the processor. With Sway on the chip, each change of the shell is copied into a texture once more, so **measure that first**. The cheap gain: let the shell draw into memory from the kernel's DMA heap, which Sway can use without a copy. The heap is in our kernel |
| **Firefox** | `app-env` runs Firefox and `phone-webapp` through `/opt/osmund-mesa/with-gpu` over Wayland (`MOZ_ENABLE_WAYLAND=1`) when `/etc/osmund/mobile/use-gpu` is set, giving WebRender and WebGL the Mali-G78. `libavcodec-extra` adds H.264/AAC decoding so sites do not fall back to heavy software AV1/VP9 alone |
| **Flea** | **OpenGL ES is enough.** Its toolkit draws with wgpu, which tries Vulkan on a real chip first and then OpenGL ES on one, and has shaders for chips without storage buffers |
| **Apps in Flatpak** | Bring their own Mesa, so they stay on the processor until theirs has the entry |
| **Video** | Separate hardware: Samsung's MFC (H.264, HEVC, VP8, VP9) and Google's BigOcean (AV1). The kernel's MFC driver doesn't know this chip's version. Nothing is there to use today. The graphics chip only helps with colours and scaling |

## Not found out

- Why the optimisation fails for one person and not for another.
- Why the chip sometimes doesn't start, and whether our kernel does it too. Count it: `journalctl -k -b -N | grep
  "error powering"`.
- Whether this phone's chip has the long or the short list of clocks.
- How much battery it saves. Measure the same minute of scrolling with and without.

## Sources

1. Kernel side on a Pixel 6 Pro: <https://github.com/derekross/linux-omarchy-mobile/pull/3>
2. Mesa side on the same phone: <https://github.com/derekross/omarchy-mobile/pull/8>
3. Pixel 6: <https://github.com/TheNoswad/pixel6-mainline-nura>, `HARDWARE.md`
4. Pixel 6a: <https://gitlab.freedesktop.org/mesa/mesa/-/merge_requests/47915> and
   <https://patchwork.kernel.org/project/linux-arm-kernel/patch/20261231122812.32826-1-michaelvowles571@gmail.com/>
5. <https://github.com/m8l8th814n-eng/mesa-gs101>, patch 0003
6. The same as 3, kernel patch 0012: 20 of 27 boots failed when the chip started first, 4 of 31 otherwise
7. <https://gitlab.freedesktop.org/mesa/mesa/-/merge_requests/43414>
8. <https://android.googlesource.com/kernel/google-modules/gpu/>, `mali_base_hwconfig_issues.h`, `pixel_gpu_dvfs.c`,
   and `gs101-gpu.dtsi` in <https://android.googlesource.com/kernel/gs/>

Arm's and Google's drivers and the other projects' patches were read to learn. Nothing of them is copied here. Mesa is
MIT, the kernel GPL-2.0.
