#!/usr/bin/env python3
"""Assemble the 4 continuous Start->End 3D running-lion clips + OSmund finale wordmark + British voiceover.

Drop clip01.mp4 .. clip04.mp4 (and optional clip05.mp4) into core/brand/social/clips/,
optionally place your narration audio at core/brand/social/clips/voiceover.wav,
and run:
    python3 core/scripts/assemble-launch-film.py
"""
from __future__ import annotations

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
CLIPS_DIR = ROOT / "core" / "brand" / "social" / "clips"
OUT_MP4 = ROOT / "core" / "brand" / "social" / "osmund-launch-3d-final.mp4"
WORDMARK_SVG = ROOT / "core" / "brand" / "svg" / "osmund-wordmark-dark.svg"


def probe_duration(path: pathlib.Path) -> float:
    out = subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(path)],
        text=True,
    ).strip()
    return float(out)


def main() -> int:
    clips = sorted(CLIPS_DIR.glob("clip*.mp4"))
    if not clips:
        print(f"No clips found in {CLIPS_DIR}. Drop clip01.mp4 .. clip04.mp4 there first.", file=sys.stderr)
        return 1

    # Render crisp white/scarlet OSmund wordmark overlay PNG for the final 4 seconds
    wm_png = pathlib.Path("/tmp/osmund_finale_wm.png")
    subprocess.run(["rsvg-convert", "-w", "720", str(WORDMARK_SVG), "-o", str(wm_png)], check=True)

    # Normalize each clip to 1920x1080 30fps and chain with 0.45s smooth crossfades
    fade = 0.45
    durs = [probe_duration(c) for c in clips]
    inputs: list[str] = []
    for c in clips:
        inputs += ["-i", str(c)]
    inputs += ["-i", str(wm_png)]
    wm_idx = len(clips)

    vo_wav = CLIPS_DIR / "voiceover.wav"
    has_vo = vo_wav.is_file()
    if has_vo:
        inputs += ["-i", str(vo_wav)]
        vo_idx = wm_idx + 1

    filters: list[str] = []
    for i in range(len(clips)):
        filters.append(
            f"[{i}:v]scale=1920:1080:force_original_aspect_ratio=increase,crop=1920:1080,fps=30,setsar=1,format=yuv420p[v{i}]"
        )

    cur = "[v0]"
    offset = durs[0] - fade
    for i in range(1, len(clips)):
        nxt = f"[xf{i}]"
        filters.append(f"{cur}[v{i}]xfade=transition=fade:duration={fade}:offset={offset:.3f}{nxt}")
        cur = nxt
        offset += durs[i] - fade

    total_dur = sum(durs) - fade * max(0, len(clips) - 1)
    wm_start = max(0.0, total_dur - 4.2)
    filters.append(
        f"[{wm_idx}:v]format=rgba,fade=t=in:st={wm_start:.2f}:d=0.6:alpha=1[wm];"
        f"{cur}[wm]overlay=(W-w)/2:90:enable='gte(t,{wm_start:.2f})'[vout]"
    )

    cmd = ["ffmpeg", "-y", *inputs, "-filter_complex", ";".join(filters), "-map", "[vout]"]
    if has_vo:
        cmd += ["-map", f"{vo_idx}:a", "-c:a", "aac", "-b:a", "192k", "-shortest"]
    else:
        cmd += ["-an"]
    cmd += ["-c:v", "libx264", "-preset", "medium", "-crf", "17", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(OUT_MP4)]

    subprocess.run(cmd, check=True)
    print(f"ASSEMBLED 3D FILM: {OUT_MP4} ({total_dur:.2f}s, {OUT_MP4.stat().st_size / 1024:.1f} KB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
