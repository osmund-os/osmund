# OSmund Launch Video — Timed Voiceover Script (24.5s, Jordan's Voice)

Total duration matches `osmund-launch-announcement.mp4` (`1920×1080`, `30 fps`, `24.5s`).

| Time | Scene | Spoken Script (Natural British Delivery) |
| :--- | :--- | :--- |
| `0.0s – 4.2s` | **Obuntu → OSmund Reveal** | "Obuntu started by stripping down Ubuntu. Today, it's grown into something much bigger: OSmund." |
| `4.2s – 9.0s` | **Optimised to the Bone** | "We strip away ads, bloat, and telemetry across Ubuntu and Windows — giving your RAM, battery, and CPU back to your actual work." |
| `9.0s – 14.8s` | **Humans + AI Agents** | "It's built to feel fast and effortless for everyday use — and native for AI agents, with built-in Computer Use, local models, and hard human safety controls." |
| `14.8s – 19.6s` | **One Shared Core** | "One shared core powers Ubuntu, Windows, headless agent nodes, and native macOS and Windows apps without Wine — optimised cleanly for every machine." |
| `19.6s – 22.0s` | **Dark & White Cliffs Light** | "With Admiralty Dark and White Cliffs Light out of the box." |
| `22.0s – 24.5s` | **Finale Lockup** | "OSmund. Built for you. Approved for work. Free and open source at osmund.uk." |

---

## Local Voice Cloning Workflow (100% On-Device, Zero Cloud)

Record a clean 20–30 second reference clip of your voice (quiet room, normal speaking pace) to `~/.config/osmund/voice/jordan-ref.wav`:

```bash
mkdir -p ~/.config/osmund/voice
pw-record --rate 24000 --channels 1 ~/.config/osmund/voice/jordan-ref.wav
# Speak clearly for ~20-30s, then press Ctrl+C
```

Once `~/.config/osmund/voice/jordan-ref.wav` is saved (or if you drop an existing `.wav`/`.m4a` recording there), we can run local zero-shot voice cloning (**F5-TTS** / **Chatterbox** / **Qwen3-TTS** on your RTX 2000 Ada) and mux your cloned British voice + subtle low-volume ambient bed straight into `osmund-launch-announcement.mp4` (`-c:v copy -c:a aac -b:a 192k`).
