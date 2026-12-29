#!/usr/bin/env python3
"""Assemble the 4 continuous Start->End 3D running-lion clips + native SFX/Roar + British voiceover + OSmund finale lockup.

Drop clip01.mp4 .. clip04.mp4 into core/brand/social/clips/,
optionally place narration audio at core/brand/social/clips/voiceover.wav,
and run:
    python3 core/scripts/assemble-launch-film.py
"""
from __future__ import annotations

import pathlib
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont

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


def has_audio_stream(path: pathlib.Path) -> bool:
    out = subprocess.check_output(
        ["ffprobe", "-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_type", "-of", "csv=p=0", str(path)],
        text=True,
    ).strip()
    return bool(out)


def build_finale_overlay(out_png: pathlib.Path) -> None:
    """Render clean OSmund wordmark + subtle osmund.uk caption with soft shadow for the top sky of Clip 4."""
    wm_raw = pathlib.Path("/tmp/osmund_finale_wm_raw.png")
    subprocess.run(["rsvg-convert", "-w", "540", str(WORDMARK_SVG), "-o", str(wm_raw)], check=True)
    wm = Image.open(wm_raw).convert("RGBA")

    canvas = Image.new("RGBA", (760, 210), (0, 0, 0, 0))
    # Soft dark Admiralty glass pill behind the wordmark so it reads crisply on any sky
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle([10, 10, 750, 200], radius=24, fill=(4, 11, 28, 170), outline=(200, 16, 46, 190), width=2)

    wx = (canvas.width - wm.width) // 2
    canvas.alpha_composite(wm, (wx, 24))

    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 24)
    except OSError:
        font = ImageFont.load_default()

    sub = "BUILT FOR YOU. APPROVED FOR WORK.  ·  OSMUND.UK"
    bbox = draw.textbbox((0, 0), sub, font=font)
    tw = bbox[2] - bbox[0]
    draw.text(((canvas.width - tw) // 2, 154), sub, font=font, fill=(247, 245, 240, 235))
    canvas.save(out_png)


def main() -> int:
    clips = sorted(CLIPS_DIR.glob("clip*.mp4"))
    if not clips:
        print(f"No clips found in {CLIPS_DIR}. Drop clip01.mp4 .. clip04.mp4 there first.", file=sys.stderr)
        return 1

    wm_png = pathlib.Path("/tmp/osmund_finale_lockup.png")
    build_finale_overlay(wm_png)

    fade = 0.40
    durs = [probe_duration(c) for c in clips]
    all_have_audio = all(has_audio_stream(c) for c in clips)

    inputs: list[str] = []
    for c in clips:
        inputs += ["-i", str(c)]
    inputs += ["-loop", "1", "-framerate", "30", "-t", "32", "-i", str(wm_png)]
    wm_idx = len(clips)

    vo_wav = CLIPS_DIR / "voiceover.wav"
    has_vo = vo_wav.is_file()
    if has_vo:
        inputs += ["-i", str(vo_wav)]
        vo_idx = wm_idx + 1

    filters: list[str] = []
    for i in range(len(clips)):
        filters.append(
            f"[{i}:v]scale=1920:1080:flags=lanczos:force_original_aspect_ratio=increase,"
            f"crop=1920:1080,fps=30,setsar=1,format=yuv420p[v{i}]"
        )
        if all_have_audio:
            filters.append(f"[{i}:a]aformat=sample_rates=48000:channel_layouts=stereo[a{i}]")

    cur_v = "[v0]"
    offset = durs[0] - fade
    for i in range(1, len(clips)):
        nxt_v = f"[xf{i}]"
        filters.append(f"{cur_v}[v{i}]xfade=transition=fade:duration={fade}:offset={offset:.3f}{nxt_v}")
        cur_v = nxt_v
        offset += durs[i] - fade

    total_dur = sum(durs) - fade * max(0, len(clips) - 1)
    wm_start = max(0.0, total_dur - 3.8)
    filters.append(
        f"[{wm_idx}:v]format=rgba,fade=t=in:st={wm_start:.2f}:d=0.55:alpha=1[wm];"
        f"{cur_v}[wm]overlay=W-w-64:54:shortest=1:enable='gte(t,{wm_start:.2f})'[vout]"
    )

    audio_map: str | None = None
    if all_have_audio:
        cur_a = "[a0]"
        for i in range(1, len(clips)):
            nxt_a = f"[axf{i}]"
            filters.append(f"{cur_a}[a{i}]acrossfade=d={fade}:c1=tri:c2=tri{nxt_a}")
            cur_a = nxt_a
        if has_vo:
            # Duck native clip SFX cleanly under British voiceover so footsteps, coastal wind & Lion Roar shine through!
            filters.append(f"[{vo_idx}:a]aformat=sample_rates=48000:channel_layouts=stereo,volume=1.15,asplit=2[vo_sc][vo_mix]")
            filters.append(f"{cur_a}volume=0.72[sfx_pre]")
            filters.append(
                "[sfx_pre][vo_sc]sidechaincompress=threshold=0.025:ratio=6:attack=25:release=320:makeup=1[sfx_ducked]"
            )
            filters.append("[sfx_ducked][vo_mix]amix=inputs=2:duration=first:dropout_transition=0:normalize=0,alimiter=limit=0.95[aout]")
            audio_map = "[aout]"
        else:
            audio_map = cur_a
    elif has_vo:
        filters.append(f"[{vo_idx}:a]aformat=sample_rates=48000:channel_layouts=stereo[aout]")
        audio_map = "[aout]"

    cmd = ["ffmpeg", "-y", *inputs, "-filter_complex", ";".join(filters), "-map", "[vout]"]
    if audio_map:
        cmd += ["-map", audio_map, "-c:a", "aac", "-b:a", "192k", "-t", f"{total_dur:.3f}"]
    else:
        cmd += ["-an"]
    cmd += [
        "-c:v", "libx264", "-preset", "fast", "-crf", "17",
        "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(OUT_MP4),
    ]

    subprocess.run(cmd, check=True)
    print(f"ASSEMBLED 3D FILM: {OUT_MP4} ({total_dur:.2f}s, {OUT_MP4.stat().st_size / 1024:.1f} KB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
