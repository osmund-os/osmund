# OSmund — Continuous 3D Running-Lion Launch Film (Start-Frame → End-Frame Pack)

> **Zero static slides:** Each clip uses **Start-Frame → End-Frame (First + Last Keyframe Interpolation)** in **Google Veo 3 / Flow** or **Kling 2.1** so the real British Lion **runs continuously between every scene** in one unbroken cinematic flow.

## 5 Storyboard Keyframes (`core/brand/social/storyboard/`)
1. `british_lion_shot01_leaving_bloat.jpg` — Stepping fast out of tangled cables & bloat through the glowing Scarlet arch
2. `british_lion_shot02_optimised_studio.jpg` — Striding past two cleanly snapped dark glass workspaces
3. `british_lion_shot03_dover_office.jpg` — Sunlit British studio overlooking the real White Cliffs of Dover + glowing Scarlet 2.5s handover ring
4. `british_lion_shot04_shared_core.jpg` — Striding past the central glowing OSmund Core ring linking laptop, desktop, headless cube & glass apps
5. `british_lion_shot05_dover_roar.jpg` — Surging onto the White Cliffs of Dover with chalk dust flying, unleashing a mighty roar over the Channel

---

## 4 Continuous Running-Transition Clips (Generate in Flow / Veo 3 / Kling 2.1 — 16:9, 8s each)

Save rendered MP4s into `core/brand/social/clips/` as `clip01.mp4` through `clip04.mp4` (and optional `clip05.mp4`):

### Clip 1 (`clip01.mp4`): Start = `shot01` → End = `shot02`
- **Prompt:** *"Continuous fluid 3D cinematic tracking shot. The majestic living British Lion accelerates from a fast stride into a powerful run straight through the glowing scarlet light arch, leaving the dark tangled cables and debris behind as the camera smoothly dollies ahead of him across the gleaming dark Admiralty Navy floor. Two razor-sharp translucent glass desktop workspaces glide smoothly into geometric symmetry behind him as he runs effortlessly forward. Photorealistic fur and mane streaming in motion, shallow depth of field, zero text."*

### Clip 2 (`clip02.mp4`): Start = `shot02` → End = `shot03`
- **Prompt:** *"Continuous fluid 3D cinematic transition. The powerful golden British Lion runs smoothly forward past the dark glass studio workspaces as a warm shaft of British coastal daylight opens ahead, transitioning seamlessly into the modern oak-and-glass studio overlooking the real White Cliffs of Dover and shimmering English Channel. The lion slows gracefully into a calm, loyal stance beside the developer's oak desk while a glowing translucent scarlet circular progress ring smoothly illuminates between the lion and the ultrawide monitor. Natural motion, warm coastal light, zero text."*

### Clip 3 (`clip03.mp4`): Start = `shot03` → End = `shot04`
- **Prompt:** *"Continuous fluid 3D cinematic camera push. From the sunlit White Cliffs studio, the camera sweeps smoothly forward through the glowing scarlet circular progress ring, seamlessly transforming the ring into the massive luminous brushed-white and scarlet OSmund Core ring inside a vast pristine dark Admiralty Navy architectural chamber. The living British Lion strides powerfully into the foreground past the glowing core as crisp scarlet light streams radiate outward to a floating laptop, desktop tower, compact headless server cube, and clean glass app windows. Smooth orbital motion, zero text."*

### Clip 4 (`clip04.mp4`): Start = `shot04` → End = `shot05`
- **Prompt:** *"Epic continuous 3D cinematic climax. The majestic British Lion breaks into a thunderous, fast sprint out of the dark Admiralty Navy core chamber toward a blinding break of golden British morning light, bursting straight onto the windswept green grass edge of the towering White Cliffs of Dover overlooking the crashing English Channel. Chalk dust kicks up under his muscular paws, his thick golden-russet mane whips in the coastal gale, and he plants himself on the cliff edge and unleashes a mighty, heroic ROAR out over the sea as the camera rises into the dramatic sky. IMAX photorealism, zero text, zero flags."*

---

> **Pronunciation Guide:** **OSmund** = *OZ-mund* (`/ˈɒzmənd/`). **Obuntu** = *Oh-BOON-too* (same as *Ubuntu*, starting with an **O** instead of **U**).

## Assemble Final Film (`clip01..04.mp4` + Voiceover + Subtle OSmund Finale Lockup)

```bash
python3 core/scripts/assemble-launch-film.py
```

Outputs `core/brand/social/osmund-launch-3d-final.mp4` (`1920×1080`, `30fps`, H.264 + 192 kbps stereo AAC, `+faststart`).
