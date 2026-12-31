#!/bin/busybox sh
# SPDX-License-Identifier: MIT
# OSmund Mobile Universal Early Init (/init)
#
# Single hardware-agnostic initramfs script supporting ANY ARM64 smartphone
# (Pixel 6/7/8/9/10, Fairphone 5, PinePhone Pro, OnePlus, Generic ARM64, QEMU).
# Zero hardcoded partition numbers or SoC addresses: optional mainline-quirk
# descriptors are loaded declaratively from /etc/osmund/device.conf.

export PATH=/bin:/sbin:/usr/bin:/usr/sbin
B=/bin/busybox

$B mount -t proc proc /proc 2>/dev/null || true
$B mount -t sysfs sysfs /sys 2>/dev/null || true
$B mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
$B mkdir -p /dev/pts /run 2>/dev/null || true
$B mount -t devpts devpts /dev/pts 2>/dev/null || true
$B mount -t configfs none /sys/kernel/config 2>/dev/null || true
$B mount -t tmpfs -o mode=0755,nosuid,nodev tmpfs /run 2>/dev/null || true

# Load optional per-device descriptor generated from os/mobile/profiles/devices/*.toml
DEVICE_ID="generic-arm64-phone"
USB_PRODUCT="OSmund Mobile"
USB_SERIAL="OSMUNDMOBILE"
ROOT_PARTLABEL="userdata"
ROOT_FSLABEL="osmund-mobile"
SIMPLEFB_TRIG_ADDR=""
SIMPLEFB_TRIG_VAL=""
USB_SWITCH_BUS_MATCH=""
USB_SWITCH_ADDR=""
USB_SWITCH_REG=""
USB_SWITCH_VAL=""

if [ -r /etc/osmund/device.conf ]; then
  # shellcheck disable=SC1091
  . /etc/osmund/device.conf
fi

# Early boot display: clear the bootloader logo immediately on tty0.
# Normal boots show a clean OSmund Mobile header; osmund.verbose prints every step.
$B mkdir -p /sys/fs/pstore /run 2>/dev/null || true
CONSOLE_INDENT_COLS="${CONSOLE_INDENT_COLS:-0}"
CONSOLE_TOP_ROWS="${CONSOLE_TOP_ROWS:-0}"
VERBOSE_BOOT=0
$B grep -qw 'osmund\.verbose' /proc/cmdline 2>/dev/null && VERBOSE_BOOT=1
PAD=""
_c=0; while [ "$_c" -lt "$CONSOLE_INDENT_COLS" ]; do PAD="$PAD "; _c=$((_c + 1)); done
printf '\033[2J\033[H' > /dev/tty0 2>/dev/null || true
_r=0; while [ "$_r" -lt "$CONSOLE_TOP_ROWS" ]; do echo > /dev/tty0 2>/dev/null; _r=$((_r + 1)); done
if [ "$VERBOSE_BOOT" -eq 0 ]; then
  echo "${PAD}OSmund Mobile" > /dev/tty0 2>/dev/null || true
fi
say() {
  if [ "$VERBOSE_BOOT" -eq 1 ]; then
    echo "${PAD}osmund: $*" > /dev/tty0 2>/dev/null || true
  fi
  echo "osmund: $*" > /dev/kmsg 2>/dev/null || true
  echo "[$($B cut -d' ' -f1 /proc/uptime)] $*" >> /run/osmund-boot.log 2>/dev/null || true
}
say "OSmund Mobile starting on ${DEVICE_ID} ($($B uname -r))"

# Previous boot's kernel log survives a reset in RAM (ramoops); keep it for diagnosis.
$B mount -t pstore pstore /sys/fs/pstore 2>/dev/null || true
PSTORE_FILES="$($B ls /sys/fs/pstore 2>/dev/null)"
if [ -n "$PSTORE_FILES" ]; then
  say "previous boot left a crash log: $PSTORE_FILES"
fi

# 1. Generic USB-NCM Ethernet (172.16.42.1/24) + ACM Serial gadget over any UDC
G=/sys/kernel/config/usb_gadget/g1
if [ -d /sys/kernel/config/usb_gadget ]; then
  $B mkdir -p "$G" "$G/strings/0x409" "$G/configs/c.1/strings/0x409" "$G/functions/ncm.usb0" "$G/functions/acm.GS0" 2>/dev/null || true
  $B echo 0x1d6b > "$G/idVendor" 2>/dev/null || true
  $B echo 0x0104 > "$G/idProduct" 2>/dev/null || true
  $B echo "OSmund" > "$G/strings/0x409/manufacturer" 2>/dev/null || true
  $B echo "$USB_PRODUCT" > "$G/strings/0x409/product" 2>/dev/null || true
  $B echo "$USB_SERIAL" > "$G/strings/0x409/serialnumber" 2>/dev/null || true
  $B echo "NCM + ACM" > "$G/configs/c.1/strings/0x409/configuration" 2>/dev/null || true
  $B ln -s "$G/functions/ncm.usb0" "$G/configs/c.1/" 2>/dev/null || true
  $B ln -s "$G/functions/acm.GS0" "$G/configs/c.1/" 2>/dev/null || true
  UDC=""
  for _u in 1 2 3 4 5 6 7 8 9 10; do
    UDC="$($B ls /sys/class/udc 2>/dev/null | $B head -n 1)"
    [ -n "$UDC" ] && break
    $B sleep 0.2
  done
  if [ -n "$UDC" ]; then
    $B echo "$UDC" > "$G/UDC" 2>/dev/null || true
    say "USB gadget bound to $UDC (ssh 172.16.42.1, serial ttyGS0)"
  else
    say "no USB device controller found"
  fi
fi

# 2. Optional board quirk: Type-C USB2 switch AFTER UDC bind (only when declared in device.conf)
if [ -n "$USB_SWITCH_BUS_MATCH" ] && [ -n "$USB_SWITCH_ADDR" ] && [ -n "$USB_SWITCH_REG" ] && [ -n "$USB_SWITCH_VAL" ]; then
  for d in /sys/bus/i2c/devices/i2c-*; do
    [ -e "$d" ] || continue
    case "$($B readlink -f "$d" 2>/dev/null)" in
      *"$USB_SWITCH_BUS_MATCH"*)
        BUS="${d##*i2c-}"
        $B i2cset -f -y "$BUS" "$USB_SWITCH_ADDR" "$USB_SWITCH_REG" "$USB_SWITCH_VAL" 2>/dev/null || true
        ;;
    esac
  done
fi

if $B ip link show usb0 >/dev/null 2>&1; then
  $B ip addr add 172.16.42.1/24 dev usb0 2>/dev/null || true
  $B ip link set usb0 up 2>/dev/null || true
fi

# 3. Paint OSmund Admiralty splash if /dev/fb0 is present (kernel simpledrm flushes command-mode OLED)
for _w in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
  [ -c /dev/fb0 ] && break
  $B sleep 0.2
done
if [ -c /dev/fb0 ] && [ -f /osmund-splash.bgra.gz ] && ! $B grep -qw osmund.verbose /proc/cmdline; then
  $B zcat /osmund-splash.bgra.gz > /dev/fb0 2>/dev/null || true
  $B sleep 0.4
fi

# 4. Universal rootfs discovery across UFS, eMMC, NVMe, and VirtIO (by PARTNAME or filesystem LABEL)
ROOT_DEV=""
for _i in 1 2 3 4 5 6 7 8 9 10; do
  for uev in /sys/class/block/*/uevent; do
    if $B grep -q "^PARTNAME=${ROOT_PARTLABEL}$" "$uev" 2>/dev/null; then
      DEVNAME="$($B sed -n 's/^DEVNAME=//p' "$uev")"
      if [ -b "/dev/$DEVNAME" ] && $B mount -t ext4 -o rw "/dev/$DEVNAME" /newroot 2>/dev/null; then
        if [ -x /newroot/usr/lib/systemd/systemd ] || [ -x /newroot/sbin/init ]; then
          ROOT_DEV="/dev/$DEVNAME"
          break
        fi
        $B umount /newroot 2>/dev/null || true
      fi
    fi
  done
  [ -n "$ROOT_DEV" ] && break
  # Fallback for VirtIO / QEMU / raw ext4 disks without GPT PARTNAME
  for dev in /dev/vda /dev/vda1 /dev/mmcblk0p2 /dev/sda1; do
    if [ -b "$dev" ] && $B mount -t ext4 -o rw "$dev" /newroot 2>/dev/null; then
      if [ -x /newroot/usr/lib/systemd/systemd ] || [ -x /newroot/sbin/init ]; then
        ROOT_DEV="$dev"
        break
      fi
      $B umount /newroot 2>/dev/null || true
    fi
  done
  [ -n "$ROOT_DEV" ] && break
  $B sleep 1
done

# Rescue-first guard: a boot that never reached the OSmund session leaves this marker behind,
# so the next boot stays in this RAM environment (USB + serial + on-screen log) instead of
# looping into the same failure. osmund-boot-ok.service removes it once the session is up.
if [ -n "$ROOT_DEV" ]; then
  say "root filesystem found on $ROOT_DEV"
  $B mkdir -p /newroot/var/log/osmund /newroot/var/lib/osmund 2>/dev/null || true
  BOOT_TAG="$($B cat /proc/sys/kernel/random/boot_id 2>/dev/null | $B cut -c1-8)"
  for f in $PSTORE_FILES; do
    $B cp "/sys/fs/pstore/$f" "/newroot/var/log/osmund/pstore-${BOOT_TAG}-$f" 2>/dev/null || true
  done
  if [ -e /newroot/var/lib/osmund/boot-pending ] && ! $B grep -qw osmund.force_root /proc/cmdline; then
    say "previous boot did not reach the OSmund session; holding in rescue mode"
    say "logs: /newroot/var/log/osmund  (rm /newroot/var/lib/osmund/boot-pending to retry)"
    $B cp /run/osmund-boot.log "/newroot/var/log/osmund/initramfs-${BOOT_TAG}.log" 2>/dev/null || true
    $B sync
    ROOT_DEV=""
  else
    $B cat /proc/sys/kernel/random/boot_id > /newroot/var/lib/osmund/boot-pending 2>/dev/null || true
    $B cp /run/osmund-boot.log "/newroot/var/log/osmund/initramfs-${BOOT_TAG}.log" 2>/dev/null || true
    $B sync
  fi
else
  say "no root filesystem with systemd found; staying in rescue mode"
fi

if [ -n "$ROOT_DEV" ]; then
  say "handing over to systemd"
  # Propagate per-device descriptor, USB gadget keeper & watchdog config into rootfs before switch_root
  if [ -r /etc/osmund/device.conf ]; then
    $B mkdir -p /newroot/etc/osmund 2>/dev/null || true
    $B cp /etc/osmund/device.conf /newroot/etc/osmund/device.conf 2>/dev/null || true
  fi
  if [ -x /usr/lib/osmund/usb-gadget-keeper ]; then
    $B mkdir -p /newroot/usr/lib/osmund /newroot/etc/systemd/system/multi-user.target.wants 2>/dev/null || true
    $B cp /usr/lib/osmund/usb-gadget-keeper /newroot/usr/lib/osmund/usb-gadget-keeper 2>/dev/null || true
    $B chmod 755 /newroot/usr/lib/osmund/usb-gadget-keeper 2>/dev/null || true
    $B cp /bin/busybox /newroot/usr/local/bin/busybox 2>/dev/null || true
    $B chmod 755 /newroot/usr/local/bin/busybox 2>/dev/null || true
  fi
  if [ -r /etc/systemd/system/osmund-usb-gadget.service ]; then
    $B cp /etc/systemd/system/osmund-usb-gadget.service /newroot/etc/systemd/system/osmund-usb-gadget.service 2>/dev/null || true
    $B ln -sf /etc/systemd/system/osmund-usb-gadget.service /newroot/etc/systemd/system/multi-user.target.wants/osmund-usb-gadget.service 2>/dev/null || true
  fi
  if [ -r /etc/systemd/system.conf.d/10-osmund-watchdog.conf ]; then
    $B mkdir -p /newroot/etc/systemd/system.conf.d 2>/dev/null || true
    $B cp /etc/systemd/system.conf.d/10-osmund-watchdog.conf /newroot/etc/systemd/system.conf.d/10-osmund-watchdog.conf 2>/dev/null || true
  fi
  # Development builds only (osmund.dev on the kernel command line): carry the payload packed
  # into this initramfs onto the root filesystem before handover — updated OSmund files under
  # /dev-payload/root and SSH public keys for the paired development computer. Release images
  # never set osmund.dev and never contain /dev-payload.
  if $B grep -qw osmund.dev /proc/cmdline && [ -d /dev-payload/root ]; then
    $B cp -a /dev-payload/root/. /newroot/ 2>/dev/null && say "development payload applied"
    if [ -s /dev-payload/authorized_keys ]; then
      $B mkdir -p /newroot/home/osmund/.ssh
      $B cp /dev-payload/authorized_keys /newroot/home/osmund/.ssh/authorized_keys
      $B chown -R 1001:1001 /newroot/home/osmund/.ssh
      $B chmod 0700 /newroot/home/osmund/.ssh
      $B chmod 0600 /newroot/home/osmund/.ssh/authorized_keys
      say "development SSH key installed for osmund"
    fi
    if [ -s /dev-payload/sudoers-osmund-dev ]; then
      $B mkdir -p /newroot/etc/sudoers.d
      $B cp /dev-payload/sudoers-osmund-dev /newroot/etc/sudoers.d/90-osmund-dev
      $B chown 0:0 /newroot/etc/sudoers.d/90-osmund-dev
      $B chmod 0440 /newroot/etc/sudoers.d/90-osmund-dev
    fi
  elif [ -e /newroot/etc/sudoers.d/90-osmund-dev ]; then
    # Booted without osmund.dev: development rights must not survive into a normal boot
    $B rm -f /newroot/etc/sudoers.d/90-osmund-dev /newroot/home/osmund/.ssh/authorized_keys
    say "development access removed (no osmund.dev)"
  fi
  # Keep tty1 clean for the OSmund graphical UI (serial-getty@ttyGS0 stays active for USB diagnostics)
  $B rm -f /newroot/etc/systemd/system/getty.target.wants/getty@tty1.service 2>/dev/null || true
  $B ln -sf /dev/null /newroot/etc/systemd/system/getty@tty1.service 2>/dev/null || true
  # Move virtual filesystems cleanly into /newroot so systemd inherits /dev/watchdog0 & USB gadget
  for m in /dev /proc /sys /run; do
    $B mkdir -p "/newroot$m" 2>/dev/null || true
    $B mount --move "$m" "/newroot$m" 2>/dev/null || true
  done
  if [ -x /newroot/usr/lib/systemd/systemd ]; then
    exec $B switch_root /newroot /usr/lib/systemd/systemd
  fi
  exec $B switch_root /newroot /sbin/init
fi

# Never exit PID 1 (prevents kernel panic): rescue shells on USB serial and on the screen
say "rescue mode: serial shell on ttyGS0, ssh-less shell on tty1"
( while true; do $B setsid -c $B sh </dev/tty1 >/dev/tty1 2>&1 || true; $B sleep 1; done ) &
while true; do
  if [ -c /dev/ttyGS0 ]; then
    $B sh </dev/ttyGS0 >/dev/ttyGS0 2>&1 || true
  fi
  $B sleep 2
done
