#!/usr/bin/env python3
"""Assemble the 5-Act 60 FPS 3D running-lion launch film + Obuntu->OSmund logo morph + voiceover + native SFX.

Reads 60fps motion-interpolated clips from /tmp/osmund_60fps/clip01_60.mp4 .. clip05_60.mp4
when available (falling back to core/brand/social/clips/clip*.mp4), overlays the 60fps
Obuntu->OSmund Scarlet Light-Sweep morph MOVs (mid-film Act 2 reveal + Act 5 Dover finale),
and mixes voiceover.wav (Jordan's cloned voice + stereo cinematic score bed) with
sidechain-ducked native Veo 3 stereo SFX.
"""
from __future__ import annotations

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
CLIPS_DIR = ROOT / "core" / "brand" / "social" / "clips"
CLIPS_60_DIR = pathlib.Path("/tmp/osmund_60fps")
OUT_MP4 = ROOT / "core" / "brand" / "social" / "osmund-launch-3d-final.mp4"
WORDMARK_SVG = ROOT / "core" / "brand" / "svg" / "osmund-wordmark-dark.svg"
MORPH_MID_MOV = pathlib.Path("/tmp/osmund_morph_mid.mov")
MORPH_FINALE_MOV = pathlib.Path("/tmp/osmund_morph_finale.mov")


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


def main() -> int:
    clips_60 = sorted(CLIPS_60_DIR.glob("clip*_60.mp4"))
    clips_raw = sorted(CLIPS_DIR.glob("clip*.mp4"))
    clips = clips_60 if len(clips_60) >= len(clips_raw) and clips_60 else clips_raw
    if not clips:
        print(f"No clips found in {CLIPS_DIR}. Drop clip01.mp4 .. clip05.mp4 there first.", file=sys.stderr)
        return 1

    print(f"Using {len(clips)} clips from {clips[0].parent}: {[c.name for c in clips]}")

    fade = 0.45
    durs = [probe_duration(c) for c in clips]
    total_dur = sum(durs) - fade * max(0, len(clips) - 1)
    all_have_sfx = all(has_audio_stream(c) for c in clips)

    inputs: list[str] = []
    for c in clips:
        inputs += ["-i", str(c)]

    next_idx = len(clips)

    has_mid_morph = MORPH_MID_MOV.is_file()
    mid_idx = None
    if has_mid_morph:
        inputs += ["-i", str(MORPH_MID_MOV)]
        mid_idx = next_idx
        next_idx += 1

    has_finale_morph = MORPH_FINALE_MOV.is_file()
    finale_idx = None
    wm_idx = None
    if has_finale_morph:
        inputs += ["-i", str(MORPH_FINALE_MOV)]
        finale_idx = next_idx
        next_idx += 1
    else:
        wm_png = pathlib.Path("/tmp/osmund_finale_wm.png")
        subprocess.run(["rsvg-convert", "-w", "720", str(WORDMARK_SVG), "-o", str(wm_png)], check=True)
        inputs += ["-loop", "1", "-framerate", "60", "-t", f"{total_dur:.3f}", "-i", str(wm_png)]
        wm_idx = next_idx
        next_idx += 1

    vo_wav = CLIPS_DIR / "voiceover.wav"
    has_vo = vo_wav.is_file()
    vo_idx = None
    if has_vo:
        inputs += ["-i", str(vo_wav)]
        vo_idx = next_idx
        next_idx += 1

    filters: list[str] = []

    # 1. Video: normalize every clip to 1920x1080 @ 60fps and chain with 0.45s smooth crossfades
    for i in range(len(clips)):
        filters.append(
            f"[{i}:v]scale=1920:1080:force_original_aspect_ratio=increase,crop=1920:1080,"
            f"fps=60,setsar=1,format=yuv420p[v{i}]"
        )

    cur_v = "[v0]"
    offset = durs[0] - fade
    for i in range(1, len(clips)):
        nxt = f"[xf{i}]"
        filters.append(f"{cur_v}[v{i}]xfade=transition=fade:duration={fade}:offset={offset:.3f}{nxt}")
        cur_v = nxt
        offset += durs[i] - fade

    # 2. Mid-film Obuntu -> OSmund Scarlet Light-Sweep morph (Act 2: Dover office, t=7.6s..13.2s)
    if has_mid_morph and mid_idx is not None:
        mid_start = 7.60
        mid_dur = probe_duration(MORPH_MID_MOV)
        mid_end = mid_start + mid_dur
        filters.append(
            f"[{mid_idx}:v]format=rgba,setpts=PTS-STARTPTS+{mid_start:.3f}/TB[morph_mid];"
            f"{cur_v}[morph_mid]overlay=64:H-h-56:eof_action=pass:enable='between(t,{mid_start:.3f},{mid_end:.3f})'[vmid]"
        )
        cur_v = "[vmid]"

    # 3. Finale Obuntu -> OSmund Scarlet Light-Sweep morph lockup (Act 5: Three Lions Dover Climax)
    if has_finale_morph and finale_idx is not None:
        fin_dur = probe_duration(MORPH_FINALE_MOV)
        fin_start = max(0.0, total_dur - fin_dur + 0.05)
        filters.append(
            f"[{finale_idx}:v]format=rgba,setpts=PTS-STARTPTS+{fin_start:.3f}/TB[morph_fin];"
            f"{cur_v}[morph_fin]overlay=W-w-58:48:eof_action=pass:enable='gte(t,{fin_start:.3f})'[vout]"
        )
    elif wm_idx is not None:
        wm_start = max(0.0, total_dur - 4.2)
        filters.append(
            f"[{wm_idx}:v]format=rgba,fade=t=in:st={wm_start:.2f}:d=0.6:alpha=1[wm];"
            f"{cur_v}[wm]overlay=(W-w)/2:90:enable='gte(t,{wm_start:.2f})'[vout]"
        )

    # 4. Audio: chain native Veo 3 stereo SFX with matching 0.45s acrossfade & duck cleanly under voiceover
    map_audio = None
    if has_vo and vo_idx is not None and all_have_sfx:
        for i in range(len(clips)):
            filters.append(f"[{i}:a]aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo[a{i}]")
        cur_a = "[a0]"
        for i in range(1, len(clips)):
            nxt_a = f"[axf{i}]"
            filters.append(f"{cur_a}[a{i}]acrossfade=d={fade}:c1=tri:c2=tri{nxt_a}")
            cur_a = nxt_a
        # Subtle warmth + highpass on native SFX, ducked cleanly whenever narration speaks
        filters.append(
            f"[{vo_idx}:a]aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,asplit=2[vo_main][vo_sc];"
            f"{cur_a}volume=0.42,highpass=f=45[sfx_pre];"
            f"[sfx_pre][vo_sc]sidechaincompress=threshold=0.04:ratio=6:attack=15:release=320:makeup=1[sfx_ducked];"
            f"[vo_main][sfx_ducked]amix=inputs=2:duration=first:dropout_transition=2:normalize=0,"
            f"alimiter=limit=0.95:attack=5:release=50,afade=t=out:st={max(0.0, total_dur - 0.6):.3f}:d=0.6[aout]"
        )
        map_audio = "[aout]"
    elif has_vo and vo_idx is not None:
        filters.append(
            f"[{vo_idx}:a]aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,"
            f"afade=t=out:st={max(0.0, total_dur - 0.6):.3f}:d=0.6[aout]"
        )
        map_audio = "[aout]"
    elif all_have_sfx:
        for i in range(len(clips)):
            filters.append(f"[{i}:a]aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo[a{i}]")
        cur_a = "[a0]"
        for i in range(1, len(clips)):
            nxt_a = f"[axf{i}]"
            filters.append(f"{cur_a}[a{i}]acrossfade=d={fade}:c1=tri:c2=tri{nxt_a}")
            cur_a = nxt_a
        filters.append(f"{cur_a}afade=t=out:st={max(0.0, total_dur - 0.6):.3f}:d=0.6[aout]")
        map_audio = "[aout]"

    cmd = ["ffmpeg", "-y", *inputs, "-filter_complex", ";".join(filters), "-map", "[vout]"]
    if map_audio:
        cmd += ["-map", map_audio, "-c:a", "aac", "-b:a", "192k"]
    else:
        cmd += ["-an"]
    cmd += [
        "-t", f"{total_dur:.3f}",
        "-c:v", "libx264", "-preset", "medium", "-crf", "17",
        "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        str(OUT_MP4),
    ]

    subprocess.run(cmd, check=True)
    print(f"ASSEMBLED 60FPS 3D FILM: {OUT_MP4} ({total_dur:.2f}s, {OUT_MP4.stat().st_size / (1024 * 1024):.2f} MB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
