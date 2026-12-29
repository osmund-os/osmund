# OSmund Website Redesign & SEO Canonical Plan (`https://osmund.uk`)

## 1. SEO Domain Consolidation (Zero Duplicate Content, Zero APT Breakage)
Serving identical HTML across `osmund.uk`, `www.osmund.uk`, `osmund.dev`, `osmund.org`, and `obuntu.dev` splits SEO authority. Consolidate strictly onto **`https://osmund.uk/`**:

| Host | HTML Pages (`/`, `/linux/`, `/windows/`, etc.) | APT / Binary Endpoints (`/dists/*`, `/pool/*`, `/*.gpg`, `/fix`) |
| :--- | :--- | :--- |
| **`osmund.uk`** *(Canonical)* | **200 OK** — `<link rel="canonical" href="https://osmund.uk/...">` | **200 OK** (`X-Robots-Tag: noindex`) |
| **`www.osmund.uk`** | **301** → `https://osmund.uk/$1` | **301** → `https://osmund.uk/$1` |
| **`osmund.org`** | **301** → `https://osmund.uk/$1` | **301** → `https://osmund.uk/$1` |
| **`osmund.dev`** | **301** → `https://osmund.uk/$1` | **200 OK** (`X-Robots-Tag: noindex`) |
| **`obuntu.dev`** *(Legacy)* | **301** → `https://osmund.uk/$1` *(transfers all existing SEO & backlinks!)* | **200 OK** *(zero breakage for existing Ubuntu machines until `obuntu-core` auto-migrates them to `osmund.uk`!)* |

## 2. Full Bespoke OSmund Redesign (Replacing Legacy Obuntu Styling)
- **Visual System:** Full **OSmund Admiralty Dark** (`#040B1C`, `#06132E`, `#012169`, `#C8102E`) + **OSmund White Cliffs of Dover Light** (`#F7F5F0`, `#EFECE4`, `#0D1B2A`, `#2E5E4E`, `#C8102E`) with an explicit manual **Dark / White Cliffs Light toggle** in the navbar (respecting system preference on first load).
- **Information Architecture (Dual-OS + Headless First):**
  - `/` — **OSmund Home:** *"No ads. No telemetry. Local AI. Built for you. Approved for work."* Interactive **Linux / Windows / Headless** tabs right in the hero, live Dark ↔ White Cliffs Light preview, Three Lions / Made in Britain heritage strip, zero-Wine Apple & Windows app showcase.
  - `/linux/` — **OSmund for Linux (Ubuntu 26.04 LTS):** 1.2 GB idle RAM, Hyprland + Quickshell, Btrfs GRUB rollback, `osmund-*` APT packages, `<2 GiB` ISO & in-browser live try.
  - `/windows/` — **OSmund for Windows (Windows 11):** Explorer-free (`0 MB` Explorer RAM), 22+ Windows AI/Recall/Copilot/telemetry policies stripped, native Rust WM + Quickshell + Flea, Inno/WinGet installer, reversible.
  - `/headless/` — **OSmund Headless:** `<400 MB` RAM agent-only nodes for spare PCs & VPSs, Tailscale-only zero-public-ports, Bubblewrap sandboxes, LUKS2 + TPM2, deferred restarts.
  - `/ai/` — **Local AI & Agent Safety:** 0% idle local AI, 4-tier LLM tuner, built-in MCP + Computer Use (`2.5s` pre-takeover grace countdown, mouse-yank override, `Esc×2` kill switch).
  - `/security/` — **Cyber Essentials Plus v3.3.1 & Work Compliance:** Untouched upstream bases, live audit evidence, OSmund Doctor self-healing.
  - `/download/` — Unified OS picker (**Ubuntu ISO / Existing Ubuntu / Windows 11 Installer / Headless One-Liner / Try in Browser**).
