#!/usr/bin/env python3
"""Zero-dependency Android Boot Image v4 (`boot.img` & `vendor_boot.img`) packer & verifier.

Matches the exact Android Boot Image v4 binary specification used by Google Pixel 6 Pro
(`google-raven`, Tensor GS101), Pixel 8/9/10, Fairphone 5, and modern GKI ARM64 bootloaders.
"""

from __future__ import annotations

import argparse
import hashlib
import pathlib
import struct
import sys

BOOT_MAGIC = b"ANDROID!"
VENDOR_BOOT_MAGIC = b"VNDRBOOT"
BOOT_V4_PAGE_SIZE = 4096
BOOT_V4_HEADER_SIZE = 1584
VENDOR_BOOT_V4_HEADER_SIZE = 2128


def align_up(size: int, page_size: int) -> int:
    return ((size + page_size - 1) // page_size) * page_size


def pad_to_page(data: bytes, page_size: int) -> bytes:
    padded = align_up(len(data), page_size)
    if padded == len(data):
        return data
    return data + (b"\x00" * (padded - len(data)))


def encode_os_version(os_version: str, patch_level: str) -> int:
    parts = [int(x) for x in os_version.split(".")]
    while len(parts) < 3:
        parts.append(0)
    a, b, c = parts[0] & 0x7F, parts[1] & 0x7F, parts[2] & 0x7F
    year_s, month_s = patch_level.split("-")
    y = max(0, int(year_s) - 2000) & 0x7F
    m = int(month_s) & 0x0F
    os_ver_bits = (a << 14) | (b << 7) | c
    patch_bits = (y << 4) | m
    return (os_ver_bits << 11) | patch_bits


def build_boot_img_v4(
    kernel_bytes: bytes,
    ramdisk_bytes: bytes,
    cmdline: str,
    os_version: str = "16.0.0",
    patch_level: str = "2026-12",
) -> bytes:
    cmdline_raw = cmdline.encode("utf-8")[:1536]
    cmdline_padded = cmdline_raw.ljust(1536, b"\x00")
    os_ver_word = encode_os_version(os_version, patch_level)
    header = struct.pack(
        "<8sIIII4II1536sI",
        BOOT_MAGIC,
        len(kernel_bytes),
        len(ramdisk_bytes),
        os_ver_word,
        BOOT_V4_HEADER_SIZE,
        0,
        0,
        0,
        0,  # reserved[4]
        4,  # header_version = 4
        cmdline_padded,
        0,  # signature_size (AVB signing appended separately by avbtool)
    )
    assert len(header) == BOOT_V4_HEADER_SIZE, f"unexpected v4 header size {len(header)}"
    return (
        pad_to_page(header, BOOT_V4_PAGE_SIZE)
        + pad_to_page(kernel_bytes, BOOT_V4_PAGE_SIZE)
        + pad_to_page(ramdisk_bytes, BOOT_V4_PAGE_SIZE)
    )


def build_vendor_boot_img_v4(
    vendor_ramdisk_bytes: bytes,
    dtb_bytes: bytes,
    cmdline: str,
    board_name: str,
    bootconfig: str,
    page_size: int = 4096,
    kernel_addr: int = 0x80008000,
    ramdisk_addr: int = 0x84000000,
    tags_addr: int = 0x80000100,
    dtb_addr: int = 0x81F00000,
) -> bytes:
    cmdline_padded = cmdline.encode("utf-8")[:2048].ljust(2048, b"\x00")
    name_padded = board_name.encode("utf-8")[:16].ljust(16, b"\x00")
    bootconfig_bytes = bootconfig.encode("utf-8")

    # Vendor Boot Image Header v4 (2128 bytes):
    # magic[8], header_version(4), page_size(4), kernel_addr(4), ramdisk_addr(4),
    # vendor_ramdisk_size(4), cmdline[2048], tags_addr(4), name[16], header_size(4),
    # dtb_size(4), dtb_addr(8), vendor_ramdisk_table_size(4),
    # vendor_ramdisk_table_entry_num(4), vendor_ramdisk_table_entry_size(4),
    # bootconfig_size(4)
    header = struct.pack(
        "<8sIIIII2048sI16sIIQIIII",
        VENDOR_BOOT_MAGIC,
        4,
        page_size,
        kernel_addr,
        ramdisk_addr,
        len(vendor_ramdisk_bytes),
        cmdline_padded,
        tags_addr,
        name_padded,
        VENDOR_BOOT_V4_HEADER_SIZE,
        len(dtb_bytes),
        dtb_addr,
        0,  # vendor_ramdisk_table_size
        0,  # vendor_ramdisk_table_entry_num
        108,  # vendor_ramdisk_table_entry_size (spec standard)
        len(bootconfig_bytes),
    )
    assert len(header) == VENDOR_BOOT_V4_HEADER_SIZE, f"unexpected vendor v4 header size {len(header)}"
    return (
        pad_to_page(header, page_size)
        + pad_to_page(vendor_ramdisk_bytes, page_size)
        + pad_to_page(dtb_bytes, page_size)
        + pad_to_page(bootconfig_bytes, page_size)
    )


def verify_boot_img_v4(path: pathlib.Path) -> dict[str, object]:
    data = path.read_bytes()
    if len(data) < BOOT_V4_PAGE_SIZE:
        raise ValueError(f"{path}: truncated boot.img ({len(data)} bytes)")
    (
        magic,
        ksize,
        rsize,
        os_ver,
        hdr_size,
        _r0,
        _r1,
        _r2,
        _r3,
        ver,
        cmdline_raw,
        sig_size,
    ) = struct.unpack_from("<8sIIII4II1536sI", data, 0)
    if magic != BOOT_MAGIC:
        raise ValueError(f"{path}: invalid magic {magic!r}")
    if ver != 4 or hdr_size != BOOT_V4_HEADER_SIZE:
        raise ValueError(f"{path}: expected v4 header ({BOOT_V4_HEADER_SIZE}B), got v{ver} ({hdr_size}B)")
    expected_min = (
        BOOT_V4_PAGE_SIZE
        + align_up(ksize, BOOT_V4_PAGE_SIZE)
        + align_up(rsize, BOOT_V4_PAGE_SIZE)
    )
    if len(data) < expected_min:
        raise ValueError(f"{path}: file shorter than declared sections ({len(data)} < {expected_min})")
    return {
        "kind": "boot_v4",
        "header_version": ver,
        "kernel_size": ksize,
        "ramdisk_size": rsize,
        "os_version_word": os_ver,
        "signature_size": sig_size,
        "cmdline": cmdline_raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace"),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def verify_vendor_boot_img_v4(path: pathlib.Path) -> dict[str, object]:
    data = path.read_bytes()
    if len(data) < BOOT_V4_PAGE_SIZE:
        raise ValueError(f"{path}: truncated vendor_boot.img ({len(data)} bytes)")
    (
        magic,
        ver,
        page_size,
        _,
        _,
        vramdisk_size,
        cmdline_raw,
        _,
        name_raw,
        hdr_size,
        dtb_size,
        dtb_addr,
        _,
        _,
        _,
        bootconfig_size,
    ) = struct.unpack_from("<8sIIIII2048sI16sIIQIIII", data, 0)
    if magic != VENDOR_BOOT_MAGIC:
        raise ValueError(f"{path}: invalid vendor magic {magic!r}")
    if ver != 4 or hdr_size != VENDOR_BOOT_V4_HEADER_SIZE:
        raise ValueError(f"{path}: expected vendor v4 header, got v{ver} ({hdr_size}B)")
    return {
        "kind": "vendor_boot_v4",
        "header_version": ver,
        "page_size": page_size,
        "board": name_raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace"),
        "vendor_ramdisk_size": vramdisk_size,
        "dtb_size": dtb_size,
        "dtb_addr": hex(dtb_addr),
        "bootconfig_size": bootconfig_size,
        "cmdline": cmdline_raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace"),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="OSmund Mobile Android Boot Image v4 Packer & Verifier")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_boot = sub.add_parser("pack-boot")
    p_boot.add_argument("--kernel", required=True, type=pathlib.Path)
    p_boot.add_argument("--ramdisk", required=True, type=pathlib.Path)
    p_boot.add_argument("--cmdline", required=True)
    p_boot.add_argument("--output", required=True, type=pathlib.Path)

    p_vendor = sub.add_parser("pack-vendor-boot")
    p_vendor.add_argument("--vendor-ramdisk", required=True, type=pathlib.Path)
    p_vendor.add_argument("--dtb", required=True, type=pathlib.Path)
    p_vendor.add_argument("--board", required=True)
    p_vendor.add_argument("--cmdline", required=True)
    p_vendor.add_argument("--bootconfig", required=True)
    p_vendor.add_argument("--output", required=True, type=pathlib.Path)

    p_verify = sub.add_parser("verify")
    p_verify.add_argument("--boot", type=pathlib.Path)
    p_verify.add_argument("--vendor-boot", type=pathlib.Path)

    args = parser.parse_args()
    if args.cmd == "pack-boot":
        img = build_boot_img_v4(
            args.kernel.read_bytes(),
            args.ramdisk.read_bytes(),
            args.cmdline,
        )
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(img)
        print(f"Packed boot.img v4: {args.output} ({len(img)} bytes)")
    elif args.cmd == "pack-vendor-boot":
        img = build_vendor_boot_img_v4(
            args.vendor_ramdisk.read_bytes(),
            args.dtb.read_bytes(),
            args.cmdline,
            args.board,
            args.bootconfig,
        )
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(img)
        print(f"Packed vendor_boot.img v4: {args.output} ({len(img)} bytes)")
    elif args.cmd == "verify":
        if args.boot:
            print(verify_boot_img_v4(args.boot))
        if args.vendor_boot:
            print(verify_vendor_boot_img_v4(args.vendor_boot))
    return 0


if __name__ == "__main__":
    sys.exit(main())
