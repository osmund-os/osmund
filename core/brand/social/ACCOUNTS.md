# OSmund Official Accounts & Migration Tracker (Formerly Obuntu)

> **Rebrand Locked:** **29 December 2026** — **Obuntu → OSmund** (*Old English Ōsmund = "Sovereign Protector"*).
> **Owned Domains (Cloudflare Registrar):** `osmund.uk` (primary), `osmund.dev` (global dev/docs), `osmund.org` (open-source redirect), plus legacy `obuntu.dev` (301 redirect + email alias).
> **UKIPO Clearance (Verified Live 29 Dec 2026):** `0` exact hits for `OSmund` / `Osmond` in Classes 9 & 42.
> **Brand Assets:** `/home/jordan/osmund-brand-kit/` (social images mirrored to `pictures/osmund/`).

Don't post anything public without Jordan's explicit approval. Use a unique password + app-based 2FA on every account and store backup codes safely.

---

## Email & DNS (Zoho Mail EU + Cloudflare)
- **Primary Inbox:** `hello@osmund.uk` (add `osmund.uk` to existing **Zoho Mail Forever Free `mail.zoho.eu`** org; add `security@osmund.uk`, `jordan@osmund.uk`).
- **Legacy Alias:** Keep `hello@obuntu.dev` active as an alias/forward so zero historical threads bounce.
- **DNS Records (Cloudflare):**
  - `osmund.uk`: Zoho EU MX (`mx/mx2/mx3.zoho.eu`), SPF (`v=spf1 include:zohomail.eu ~all`), DKIM (`zmail._domainkey`), DMARC (`v=DMARC1; p=quarantine; pct=100`).
  - `obuntu.dev` & `osmund.org`: 301 Permanent Redirect → `https://osmund.uk` (or `https://osmund.dev`).

---

## X (Twitter)
- **Action:** Rename existing live `@ObuntuOS` account → **`@OSmundDev`** *(preserves account age & history — verified OPEN 29 Dec 2026)*.
- **Name:** `OSmund`
- **Username:** `@OSmundDev`
- **Bio (138 chars, mobile-safe):** `Built for you. Approved for work. No ads, no telemetry, local AI that sleeps when idle. £0. Proudly British — Ubuntu, Windows & Headless.`
- **Website:** `https://osmund.uk` *(or `https://osmund.dev`)*
- **Pictures:** `pictures/osmund/profile-800.png` + `pictures/osmund/banner-x-1500x500.png`
- **Previous state (24 Dec 2026):** Live as Obuntu OS (`@ObuntuOS`) on isolated Brave profile (Workspace 3), `https://obuntu.dev`.

## GitHub Organization
- **Action:** Rename `github.com/obuntu-os` → **`github.com/osmund-os`** *(GitHub auto-redirects old `obuntu-os/*` git URLs cleanly! Verified OPEN 29 Dec 2026)*.
- **Repos Target:** `core`, `linux` *(from `obuntu`)*, `windows` *(from `obuntu-windows`)*, `headless`, `ai`, `cloud`, `quickshell`, `flea`, `site`.
- **Avatar & Social Preview:** `pictures/osmund/profile-800.png` + `pictures/osmund/og-card-1280x640.png`

## Hugging Face
- **Action:** Rename existing live `https://huggingface.co/obuntu-os` → **`https://huggingface.co/osmund-os`** *(verified OPEN 29 Dec 2026)*.
- **Avatar:** `pictures/osmund/profile-800.png`
- **Existing Live Assets (25 Dec 2026):** 9 open models (`obuntu-actor-pro-4b-GGUF`, `obuntu-s2-GGUF`, `obuntu-actor-lite-GGUF`, `obuntu-s1-v4`, `obuntu-screen-vision-v2`, `obuntu-screen-vision-v1`, `obuntu-verifier-v2`, `obuntu-actor-pointer`, `obuntu-stt-en`) and 4 audited open datasets (`obuntu-intents-v1`, `obuntu-planner-v1`, `obuntu-desktop-gym-v1`, `obuntu-ui-ocr-v1`) — migrate to `osmund-*` naming on next model release while keeping old repo pointers intact.

## YouTube
- **Action:** Claim **`https://www.youtube.com/@osmund`** immediately *(exact bare handle verified OPEN 29 Dec 2026!)*.
- **Name:** `OSmund`
- **Handle:** `@osmund`
- **Avatar & Channel Banner:** `pictures/osmund/profile-800.png` + `pictures/osmund/banner-youtube-2560x1440.png`

## Bluesky
- **Sign-up:** `https://bsky.app`
- **Handle:** Custom DNS handle **`@osmund.dev`** *(or `@osmund.uk` via Cloudflare TXT record)*; reserve `osmund-os.bsky.social` defensively (verified OPEN).
- **Name:** `OSmund`
- **Bio:** `Sovereign British OS layer for Linux, Windows & Headless AI. Zero telemetry, local AI, Cyber Essentials Plus. Made in England; some posts drafted with AI.`
- **Pictures:** `pictures/osmund/profile-800.png` + `pictures/osmund/banner-x-1500x500.png`

## Mastodon
- **Sign-up:** `https://mastodon.social/auth/sign_up`
- **Username:** `osmund-os` *(or `osmunddev`)*
- **Name:** `OSmund`
- **Bio:** Same as Bluesky *(keep AI disclosure line required by `mastodon.social`)*.
- **Links:** `https://osmund.uk`, `https://osmund.dev`, `https://github.com/osmund-os`
- **Pictures:** `pictures/osmund/profile-800.png` + `pictures/osmund/banner-x-1500x500.png`

## Package Registries (Claim When Publishing First `osmund` CLI)
- **npm / crates.io / Homebrew / AUR:** `osmund` *(all verified OPEN 29 Dec 2026)*
- **PyPI:** `osmundos` *(verified OPEN; bare `osmund` taken)*
- **Containers:** `ghcr.io/osmund-os/*` *(automatic with GitHub Org)*
