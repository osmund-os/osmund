#!/usr/bin/env python3
"""Assemble the 5-Act continuous Start->End 3D running-lion film + native Veo 3 SFX/Roar + clean titles + OSmund finale lockup.

If core/brand/social/clips/voiceover.wav (your real recorded voice!) exists, it mixes it cleanly with sidechain ducking;
otherwise it renders a pure cinematic SFX + lion roar + minimal kinetic titles cut with ZERO AI voice.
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


def load_font(size: int, bold: bool = True) -> ImageFont.FreeTypeFont:
    candidates = (
        [
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
        if bold
        else [
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    )
    for p in candidates:
        if pathlib.Path(p).is_file():
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def build_caption_pill(headline: str, sub: str, out_png: pathlib.Path) -> None:
    """Render a sleek minimal Admiralty Dark glass title pill for the bottom-left/center."""
    f_head = load_font(34, bold=True)
    f_sub = load_font(20, bold=False)
    tmp = Image.new("RGBA", (1400, 140), (0, 0, 0, 0))
    d = ImageDraw.Draw(tmp)
    hb = d.textbbox((0, 0), headline, font=f_head)
    sb = d.textbbox((0, 0), sub, font=f_sub)
    hw, hh = hb[2] - hb[0], hb[3] - hb[1]
    sw, sh = sb[2] - sb[0], sb[3] - sb[1]
    w = max(hw, sw) + 64
    h = hh + sh + 46
    canvas = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle([2, 2, w - 3, h - 3], radius=16, fill=(4, 11, 28, 178), outline=(200, 16, 46, 175), width=2)
    # Crisp scarlet left accent bar
    draw.rounded_rectangle([14, 16, 20, h - 16], radius=3, fill=(200, 16, 46, 255))
    draw.text((34, 16), headline, font=f_head, fill=(248, 250, 252, 250))
    draw.text((34, 16 + hh + 12), sub, font=f_sub, fill=(216, 210, 197, 235))
    canvas.save(out_png)


def build_finale_overlay(out_png: pathlib.Path) -> None:
    """Render crisp OSmund wordmark + tagline lockup for the unobstructed top-right storm sky of Clip 5."""
    wm_raw = pathlib.Path("/tmp/osmund_finale_wm_raw.png")
    subprocess.run(["rsvg-convert", "-w", "540", str(WORDMARK_SVG), "-o", str(wm_raw)], check=True)
    wm = Image.open(wm_raw).convert("RGBA")

    canvas = Image.new("RGBA", (780, 224), (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle([8, 8, 772, 216], radius=24, fill=(4, 11, 28, 185), outline=(200, 16, 46, 200), width=2)
    wx = (canvas.width - wm.width) // 2
    canvas.alpha_composite(wm, (wx, 22))

    f_sub = load_font(23, bold=True)
    f_url = load_font(19, bold=False)
    sub = "BUILT FOR YOU. APPROVED FOR WORK."
    url = "OSMUND.UK  ·  OPEN-SOURCE  ·  ZERO BACKDOORS  ·  £0"
    sb = draw.textbbox((0, 0), sub, font=f_sub)
    ub = draw.textbbox((0, 0), url, font=f_url)
    draw.text(((canvas.width - (sb[2] - sb[0])) // 2, 146), sub, font=f_sub, fill=(247, 245, 240, 245))
    draw.text(((canvas.width - (ub[2] - ub[0])) // 2, 180), url, font=f_url, fill=(200, 210, 225, 220))
    canvas.save(out_png)


def main() -> int:
    clips = sorted(CLIPS_DIR.glob("clip*.mp4"))
    if not clips:
        print(f"No clips found in {CLIPS_DIR}.", file=sys.stderr)
        return 1

    wm_png = pathlib.Path("/tmp/osmund_finale_lockup.png")
    build_finale_overlay(wm_png)

    # Minimal, razor-sharp kinetic captions (one per act — never cluttered)
    act_titles = [
        (0.7, 6.4, "Fast. Built to roar.", "Leave Big Tech bloat behind. Obuntu is now OSmund."),
        (8.2, 14.0, "Human-first local AI.", "Sleeps at 0 MB VRAM when idle. 2.5s handover — you own control."),
        (15.7, 21.6, "Security to our core.", "Open-source. Local-first. Zero telemetry. Zero backdoors."),
        (23.4, 29.3, "One lean core. Every machine.", "Ubuntu 26.04 LTS  ·  Explorer-free Windows 11  ·  Headless AI"),
    ]
    cap_pngs: list[tuple[float, float, pathlib.Path]] = []
    for idx, (st, en, head, sub) in enumerate(act_titles):
        p = pathlib.Path(f"/tmp/osmund_cap_{idx}.png")
        build_caption_pill(head, sub, p)
        cap_pngs.append((st, en, p))

    fade = 0.40
    durs = [probe_duration(c) for c in clips]
    all_have_audio = all(has_audio_stream(c) for c in clips)
    total_dur = sum(durs) - fade * max(0, len(clips) - 1)

    inputs: list[str] = []
    for c in clips:
        inputs += ["-i", str(c)]

    wm_idx = len(clips)
    inputs += ["-loop", "1", "-framerate", "30", "-t", f"{total_dur + 0.5:.2f}", "-i", str(wm_png)]

    cap_start_idx = wm_idx + 1
    for _, _, p in cap_pngs:
        inputs += ["-loop", "1", "-framerate", "30", "-t", f"{total_dur + 0.5:.2f}", "-i", str(p)]

    vo_wav = CLIPS_DIR / "voiceover.wav"
    has_vo = vo_wav.is_file()
    vo_idx = cap_start_idx + len(cap_pngs)
    if has_vo:
        inputs += ["-i", str(vo_wav)]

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

    # Overlay clean minimal captions per act (bottom-left, subtle fade in/out)
    for idx, (st, en, _) in enumerate(cap_pngs):
        in_idx = cap_start_idx + idx
        if st >= total_dur - 4.5:
            continue
        en_clamped = min(en, total_dur - 4.5)
        nxt_v = f"[vc{idx}]"
        filters.append(
            f"[{in_idx}:v]format=rgba,fade=t=in:st={st:.2f}:d=0.4:alpha=1,"
            f"fade=t=out:st={en_clamped - 0.4:.2f}:d=0.4:alpha=1[cap{idx}];"
            f"{cur_v}[cap{idx}]overlay=64:H-h-56:shortest=1:enable='between(t,{st:.2f},{en_clamped:.2f})'{nxt_v}"
        )
        cur_v = nxt_v

    # Top-right OSmund lockup over unobstructed storm sky of the Three Lions Dover Climax
    wm_start = max(0.0, total_dur - 4.8)
    filters.append(
        f"[{wm_idx}:v]format=rgba,fade=t=in:st={wm_start:.2f}:d=0.6:alpha=1[wm];"
        f"{cur_v}[wm]overlay=W-w-58:52:shortest=1:enable='gte(t,{wm_start:.2f})'[vout]"
    )

    audio_map: str | None = None
    if all_have_audio:
        cur_a = "[a0]"
        for i in range(1, len(clips)):
            nxt_a = f"[axf{i}]"
            filters.append(f"{cur_a}[a{i}]acrossfade=d={fade}:c1=tri:c2=tri{nxt_a}")
            cur_a = nxt_a
        if has_vo:
            filters.append(f"[{vo_idx}:a]aformat=sample_rates=48000:channel_layouts=stereo,volume=1.15,asplit=2[vo_sc][vo_mix]")
            filters.append(f"{cur_a}volume=0.72[sfx_pre]")
            filters.append(
                "[sfx_pre][vo_sc]sidechaincompress=threshold=0.025:ratio=6:attack=25:release=320:makeup=1[sfx_ducked]"
            )
            filters.append("[sfx_ducked][vo_mix]amix=inputs=2:duration=first:dropout_transition=0:normalize=0,alimiter=limit=0.95[aout]")
            audio_map = "[aout]"
        else:
            # Pure cinematic Veo 3 sound design: footsteps, dragon shield blast, coastal gale & 3-Lion roar!
            filters.append(f"{cur_a}volume=1.25,alimiter=limit=0.95[aout]")
            audio_map = "[aout]"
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
    print(f"ASSEMBLED 5-ACT 3D FILM: {OUT_MP4} ({total_dur:.2f}s, {OUT_MP4.stat().st_size / 1024:.1f} KB, voiceover={has_vo})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
