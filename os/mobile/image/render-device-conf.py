#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""Generate /etc/osmund/device.conf from any os/mobile/profiles/devices/<id>.toml.

Keeps /init 100% generic across all smartphones (Pixel, Fairphone, PinePhone,
OnePlus, Generic ARM64) by emitting declarative shell variables only.
"""
from __future__ import annotations

import pathlib
import sys
import tomllib

# Optional mainline-bringup hardware quirks keyed by device id (empty for devices
# whose upstream DRM/USB drivers already work out of the box).
MAINLINE_QUIRKS: dict[str, dict[str, str]] = {
    "google-raven": {
        "SIMPLEFB_TRIG_ADDR": "0x1c300030",
        "SIMPLEFB_TRIG_VAL": "0x3061",
        "USB_SWITCH_BUS_MATCH": "10d50000.i2c",
        "USB_SWITCH_ADDR": "0x25",
        "USB_SWITCH_REG": "0x93",
        "USB_SWITCH_VAL": "0x09",
    },
}


def render_device_conf(profile_path: pathlib.Path) -> str:
    data = tomllib.loads(profile_path.read_text(encoding="utf-8"))
    dev = data.get("device") or data
    dev_id = str(dev.get("id", profile_path.stem))
    name = str(dev.get("name", dev_id))
    serial = "OSMUND" + "".join(c for c in dev_id.upper() if c.isalnum())[:12]

    lines = [
        f"# Auto-generated from {profile_path.name} — do not hand-edit",
        f'DEVICE_ID="{dev_id}"',
        f'USB_PRODUCT="OSmund Mobile ({name})"',
        f'USB_SERIAL="{serial}"',
        'ROOT_PARTLABEL="userdata"',
        'ROOT_FSLABEL="osmund-mobile"',
    ]
    # Boot console margins (8x16 font, physical pixels) so early text clears curved edges and
    # rounded corners: derived from the profile's safe-area insets, 0 on flat panels.
    disp = data.get("display") or {}
    scale = float(disp.get("scale_factor", 1.0) or 1.0)
    side_px = int(disp.get("side_edge_inset_dp", 0)) * scale
    top_px = int(disp.get("top_safe_inset_dp", 0)) * scale
    lines.append(f'CONSOLE_INDENT_COLS="{int(-(-side_px // 8))}"')
    lines.append(f'CONSOLE_TOP_ROWS="{int(-(-top_px // 16))}"')
    for k, v in MAINLINE_QUIRKS.get(dev_id, {}).items():
        lines.append(f'{k}="{v}"')
    return "\n".join(lines) + "\n"


def main() -> int:
    if len(sys.argv) != 2:
        print("Usage: render-device-conf.py <path/to/device.toml>", file=sys.stderr)
        return 2
    print(render_device_conf(pathlib.Path(sys.argv[1])), end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
