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
$B mount -t configfs none /sys/kernel/config 2>/dev/null || true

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

# 1. Generic SoC hardware watchdog petter (if present)
if [ -c /dev/watchdog0 ]; then
  (exec 3>/dev/watchdog0; while true; do $B printf '1' >&3 2>/dev/null || true; $B sleep 10; done) &
fi

# 2. Generic USB-NCM Ethernet (172.16.42.1/24) + ACM Serial gadget over any UDC
G=/sys/kernel/config/usb_gadget/g1
if [ -d /sys/kernel/config/usb_gadget ]; then
  $B mkdir -p "$G" "$G/strings/0x409" "$G/configs/c.1/strings/0x409" "$G/functions/ncm.usb0" "$G/functions/acm.GS0" 2>/dev/null || true
  $B echo 0x1d6b > "$G/idVendor" 2>/dev/null || true
  $B echo 0x0104 > "$G/idProduct" 2>/dev/null || true
  $B echo "OSmund" > "$G/strings/0x409/manufacturer" 2>/dev/null || true
  $B echo "$USB_PRODUCT" > "$G/strings/0x409/product" 2>/dev/null || true
  $B echo "$USB_SERIAL" > "$G/strings/0x409/serialnumber" 2>/dev/null || true
  $B ln -s "$G/functions/ncm.usb0" "$G/configs/c.1/" 2>/dev/null || true
  $B ln -s "$G/functions/acm.GS0" "$G/configs/c.1/" 2>/dev/null || true
  UDC="$($B ls /sys/class/udc 2>/dev/null | $B head -n 1)"
  if [ -n "$UDC" ]; then
    $B echo "$UDC" > "$G/UDC" 2>/dev/null || true
    $B ip link set usb0 up 2>/dev/null || true
    $B ip addr add 172.16.42.1/24 dev usb0 2>/dev/null || true
  fi
fi

# Optional board quirk: Type-C USB2 switch (only when declared in device.conf)
if [ -n "$USB_SWITCH_BUS_MATCH" ] && [ -n "$USB_SWITCH_ADDR" ] && [ -n "$USB_SWITCH_REG" ] && [ -n "$USB_SWITCH_VAL" ]; then
  (
    while true; do
      for busdir in /sys/devices/platform/*/*"$USB_SWITCH_BUS_MATCH"*/i2c-* /sys/bus/platform/devices/*"$USB_SWITCH_BUS_MATCH"*/i2c-*; do
        if [ -d "$busdir" ]; then
          BUS="$($B basename "$busdir" | $B sed 's/i2c-//')"
          $B i2cset -f -y "$BUS" "$USB_SWITCH_ADDR" "$USB_SWITCH_REG" "$USB_SWITCH_VAL" 2>/dev/null || true
        fi
      done
      $B sleep 2
    done
  ) &
fi

# 3. Paint OSmund Admiralty splash if /dev/fb0 is present (+ optional command-mode trigger from device.conf)
for _w in 1 2 3 4 5 6 7 8 9 10; do
  [ -c /dev/fb0 ] && break
  $B sleep 0.2
done
if [ -c /dev/fb0 ] && [ -f /osmund-splash.bgra.gz ]; then
  $B zcat /osmund-splash.bgra.gz > /dev/fb0 2>/dev/null || true
  if [ -n "$SIMPLEFB_TRIG_ADDR" ] && [ -n "$SIMPLEFB_TRIG_VAL" ]; then
    $B devmem "$SIMPLEFB_TRIG_ADDR" 32 "$SIMPLEFB_TRIG_VAL" 2>/dev/null || true
  fi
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

if [ -n "$ROOT_DEV" ]; then
  if [ -x /newroot/usr/lib/systemd/systemd ]; then
    exec $B switch_root /newroot /usr/lib/systemd/systemd
  fi
  exec $B switch_root /newroot /sbin/init
fi

# Never exit PID 1 (prevents kernel panic): keep recovery shell alive on USB serial
while true; do
  if [ -c /dev/ttyGS0 ]; then
    $B sh </dev/ttyGS0 >/dev/ttyGS0 2>&1 || true
  fi
  $B sleep 2
done
