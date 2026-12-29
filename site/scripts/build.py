#!/usr/bin/env python3
"""Build the static OSmund website (https://osmund.uk) into site/dist/.

Pulls canonical design tokens from core/themes/web/tokens.css and real brand assets
from core/brand/ so there is zero drift and zero duplicated binary bloat in Git.
"""
from __future__ import annotations

import datetime
import html
import json
import pathlib
import shutil
import sys

SITE_ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = SITE_ROOT.parent
SRC_DIR = SITE_ROOT / "src"
DIST_DIR = SITE_ROOT / "dist"
CANONICAL_ORIGIN = "https://osmund.uk"

PAGES = [
    {
        "slug": "",
        "src": "index.html",
        "out": "index.html",
        "nav": "home",
        "title": "OSmund — No ads. No telemetry. Local AI. Built for you. Approved for work.",
        "description": "Proudly British shared-core OS layer for Ubuntu 26.04 LTS, Explorer-free Windows 11, and <400 MB Headless AI nodes. £0, zero telemetry, local AI, Cyber Essentials Plus v3.3.1.",
        "priority": "1.0",
        "changefreq": "weekly",
    },
    {
        "slug": "linux/",
        "src": "linux.html",
        "out": "linux/index.html",
        "nav": "linux",
        "title": "OSmund for Linux (Ubuntu 26.04 LTS) — 1.2 GB Idle RAM, Hyprland & Btrfs Rollback",
        "description": "Untouched Ubuntu 26.04 LTS enhanced with Hyprland + 72-component Quickshell, 1.2 GB idle RAM, atomic Btrfs GRUB rollback, osmund-* APT packages, and <2 GiB ISO.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "windows/",
        "src": "windows.html",
        "out": "windows/index.html",
        "nav": "windows",
        "title": "OSmund for Windows 11 — Explorer-Free, 0 MB Explorer RAM, Telemetry Stripped",
        "description": "Explorer-free Windows 11 desktop with native Rust WM, Quickshell & Flea, 22+ Windows AI/Recall/Copilot/telemetry policies stripped, Inno/WinGet installer, 100% reversible.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "headless/",
        "src": "headless.html",
        "out": "headless/index.html",
        "nav": "headless",
        "title": "OSmund Headless — <400 MB RAM Agent Nodes for Spare PCs & VPSs",
        "description": "Agent-first Ubuntu 26.04 LTS nodes under 400 MB RAM. Tailscale-only zero public ports, non-root Bubblewrap sandboxes, LUKS2 + TPM2, deferred restarts, and OSmund Doctor MCP.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "ai/",
        "src": "ai.html",
        "out": "ai/index.html",
        "nav": "ai",
        "title": "Local AI & Agent Safety — 0% Idle, 4-Tier LLM Tuner & 2.5s Takeover Grace | OSmund",
        "description": "Local AI that sleeps at 0% idle, 4-tier VRAM/RAM/NVMe hardware tuner, and built-in MCP Computer Use guarded by a 2.5s pre-takeover grace countdown, mouse-yank override, and Esc×2 kill switch.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "security/",
        "src": "security.html",
        "out": "security/index.html",
        "nav": "security",
        "title": "Cyber Essentials Plus v3.3.1 & Work Compliance — OSmund",
        "description": "Untouched Ubuntu 26.04 LTS and Windows 11 bases with Qualys compatibility, live Cyber Essentials Plus v3.3.1 audit evidence, #![forbid(unsafe_code)] Rust core, and OSmund Doctor self-healing.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "download/",
        "src": "download.html",
        "out": "download/index.html",
        "nav": "download",
        "title": "Download OSmund — Ubuntu ISO, Existing Ubuntu, Windows 11, Headless & Browser Try",
        "description": "Get OSmund for £0: <2 GiB Ubuntu 26.04 LTS ISO, existing Ubuntu APT install, Explorer-free Windows 11 installer, Headless VPS one-liner, or try in your browser.",
        "priority": "0.95",
        "changefreq": "weekly",
    },
]

ERROR_PAGE = {
    "slug": "404.html",
    "src": "404.html",
    "out": "404.html",
    "nav": "",
    "title": "Page Not Found — OSmund",
    "description": "The page you requested does not exist on osmund.uk.",
    "noindex": True,
}

NAV_ITEMS = [
    ("linux", "/linux/", "Linux"),
    ("windows", "/windows/", "Windows"),
    ("headless", "/headless/", "Headless"),
    ("ai", "/ai/", "Local AI"),
    ("security", "/security/", "Security"),
]

# Real brand assets copied from core/brand/ -> site/dist/assets/brand/
BRAND_ASSETS = [
    ("svg/favicon.svg", "assets/brand/svg/favicon.svg"),
    ("svg/osmund-logo-dark.svg", "assets/brand/svg/osmund-logo-dark.svg"),
    ("svg/osmund-logo-light.svg", "assets/brand/svg/osmund-logo-light.svg"),
    ("svg/osmund-wordmark-dark.svg", "assets/brand/svg/osmund-wordmark-dark.svg"),
    ("svg/osmund-wordmark-light.svg", "assets/brand/svg/osmund-wordmark-light.svg"),
    ("svg/osmund-app-icon-dark.svg", "assets/brand/svg/osmund-app-icon-dark.svg"),
    ("svg/osmund-app-icon-light.svg", "assets/brand/svg/osmund-app-icon-light.svg"),
    ("icons/osmund.ico", "assets/brand/icons/osmund.ico"),
    ("icons/apple-touch-icon.png", "assets/brand/icons/apple-touch-icon.png"),
    ("icons/osmund-icon-dark-512.png", "assets/brand/icons/osmund-icon-dark-512.png"),
    ("icons/osmund-icon-light-512.png", "assets/brand/icons/osmund-icon-light-512.png"),
    ("social/og-card-1280x640.png", "assets/brand/social/og-card-1280x640.png"),
]

# Optimized WebP previews (52x lighter than 4K PNGs for instant Core Web Vitals LCP)
WEB_IMAGES = [
    "admiralty-dark-preview.webp",
    "dover-chalk-light-preview.webp",
    "lion-sentinel.webp",
]

THEME_BOOTSTRAP_SCRIPT = (
    "<script>"
    "(function(){try{"
    "var s=localStorage.getItem('osmund-theme');"
    "var t=(s==='light'||s==='dark')?s:"
    "(window.matchMedia&&window.matchMedia('(prefers-color-scheme: light)').matches?'light':'dark');"
    "document.documentElement.setAttribute('data-theme',t);"
    "}catch(e){document.documentElement.setAttribute('data-theme','dark');}})();"
    "</script>"
)


def render_nav_links(active_nav: str) -> str:
    items = []
    for key, href, label in NAV_ITEMS:
        current = ' aria-current="page"' if key == active_nav else ""
        items.append(f'          <li><a href="{href}"{current}>{html.escape(label)}</a></li>')
    return "\n".join(items)


def render_mobile_links(active_nav: str) -> str:
    items = []
    for key, href, label in NAV_ITEMS + [("download", "/download/", "Download OSmund")]:
        current = ' aria-current="page"' if key == active_nav else ""
        items.append(f'        <li><a href="{href}"{current}>{html.escape(label)}</a></li>')
    return "\n".join(items)


def minify_css(css: str) -> str:
    import re
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    css = re.sub(r"\s+", " ", css)
    css = re.sub(r"\s*([{:;,}])\s*", r"\1", css)
    css = css.replace(";}", "}")
    return css.strip()


def render_page(meta: dict, body_html: str, inline_tokens_css: str) -> str:
    is_noindex = bool(meta.get("noindex"))
    canonical_url = f"{CANONICAL_ORIGIN}/{meta['slug']}"
    title_esc = html.escape(meta["title"])
    desc_esc = html.escape(meta["description"])
    og_image = f"{CANONICAL_ORIGIN}/assets/brand/social/og-card-1280x640.png"
    robots_tag = (
        '  <meta name="robots" content="noindex, nofollow">'
        if is_noindex
        else '  <meta name="robots" content="index, follow">'
    )
    canonical_tag = "" if is_noindex else f'  <link rel="canonical" href="{canonical_url}">'

    ld_json = json.dumps(
        {
            "@context": "https://schema.org",
            "@type": "SoftwareApplication",
            "name": "OSmund",
            "alternateName": "OSmund OS",
            "url": f"{CANONICAL_ORIGIN}/",
            "operatingSystem": "Ubuntu 26.04 LTS, Windows 11, Headless Linux",
            "applicationCategory": "OperatingSystem",
            "offers": {"@type": "Offer", "price": "0", "priceCurrency": "GBP"},
            "publisher": {
                "@type": "Organization",
                "name": "OSmund",
                "url": f"{CANONICAL_ORIGIN}/",
                "sameAs": [
                    "https://github.com/osmund-os",
                    "https://huggingface.co/osmund-os",
                    "https://x.com/OSmundDev",
                ],
            },
        },
        ensure_ascii=False,
    )

    extra_ld = ""
    if meta["slug"] == "":
        faq_ld = json.dumps(
            {
                "@context": "https://schema.org",
                "@type": "FAQPage",
                "mainEntity": [
                    {
                        "@type": "Question",
                        "name": "Is OSmund free and open source?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Yes. OSmund is 100% open source under the MIT License and costs £0 forever, with zero ads, zero paywalls, and every line auditable on GitHub.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Does OSmund replace Ubuntu or Windows underneath?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "No. OSmund keeps official upstream Ubuntu 26.04 LTS and Windows 11 intact underneath, adding a lean, zero-bloat Rust and Quickshell layer on top.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Will OSmund pass Cyber Essentials Plus and work security audits?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Yes. Because upstream Ubuntu 26.04 LTS and Windows 11 stay intact, Qualys Cloud Agent, Intune, Defender, and enterprise vulnerability scanners recognise official security feeds while OSmund enforces Cyber Essentials Plus v3.3.1 defaults.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Does OSmund have telemetry, user accounts, or backdoors?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Never. OSmund is local-first with zero telemetry, no central user server, and a public Trust & Zero-Backdoor Charter (TRUST.md) committing to reject any request to weaken security or insert backdoors.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Can I revert OSmund for Windows 11 back to stock Windows Explorer?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Yes. OSmund for Windows 11 is 100% reversible at any time via 'osmund shell --restore-explorer' or standard Windows uninstall.",
                        },
                    },
                ],
            },
            ensure_ascii=False,
        )
        extra_ld = f'\n  <script type="application/ld+json">{faq_ld}</script>'
    elif not is_noindex:
        crumb_label = next((lbl for k, _, lbl in NAV_ITEMS if k == meta["nav"]), "Download")
        crumb_ld = json.dumps(
            {
                "@context": "https://schema.org",
                "@type": "BreadcrumbList",
                "itemListElement": [
                    {"@type": "ListItem", "position": 1, "name": "OSmund", "item": f"{CANONICAL_ORIGIN}/"},
                    {"@type": "ListItem", "position": 2, "name": crumb_label, "item": canonical_url},
                ],
            },
            ensure_ascii=False,
        )
        extra_ld = f'\n  <script type="application/ld+json">{crumb_ld}</script>'

    nav_links = render_nav_links(meta["nav"])
    mobile_links = render_mobile_links(meta["nav"])
    download_current = ' aria-current="page"' if meta["nav"] == "download" else ""

    return f"""<!DOCTYPE html>
<html lang="en-GB" data-theme="dark">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title_esc}</title>
  <meta name="description" content="{desc_esc}">
{robots_tag}
{canonical_tag}
  <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#040B1C">
  <meta name="theme-color" media="(prefers-color-scheme: light)" content="#F7F5F0">

  <meta property="og:type" content="website">
  <meta property="og:site_name" content="OSmund">
  <meta property="og:locale" content="en_GB">
  <meta property="og:url" content="{canonical_url}">
  <meta property="og:title" content="{title_esc}">
  <meta property="og:description" content="{desc_esc}">
  <meta property="og:image" content="{og_image}">
  <meta property="og:image:width" content="1280">
  <meta property="og:image:height" content="640">
  <meta property="og:image:alt" content="OSmund — Built for you. Approved for work.">

  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:site" content="@OSmundDev">
  <meta name="twitter:title" content="{title_esc}">
  <meta name="twitter:description" content="{desc_esc}">
  <meta name="twitter:image" content="{og_image}">

  <link rel="icon" type="image/svg+xml" href="/assets/brand/svg/favicon.svg">
  <link rel="icon" href="/assets/brand/icons/osmund.ico" sizes="any">
  <link rel="apple-touch-icon" href="/assets/brand/icons/apple-touch-icon.png">
  <link rel="alternate" type="application/atom+xml" title="OSmund Releases &amp; Updates" href="https://osmund.uk/feed.xml">

  {THEME_BOOTSTRAP_SCRIPT}
  <style>{inline_tokens_css}</style>
  <link rel="preload" href="/assets/css/site.css" as="style">
  <link rel="stylesheet" href="/assets/css/site.css">
  <script type="application/ld+json">{ld_json}</script>{extra_ld}
</head>
<body>
  <a class="skip-link" href="#main-content">Skip to content</a>
  <div class="scarlet-bar" aria-hidden="true"></div>

  <header class="site-header">
    <div class="container nav-inner">
      <a class="brand-link" href="/" aria-label="OSmund Home">
        <img class="brand-wordmark only-dark" src="/assets/brand/svg/osmund-wordmark-dark.svg" alt="OSmund" width="126" height="30">
        <img class="brand-wordmark only-light" src="/assets/brand/svg/osmund-wordmark-light.svg" alt="OSmund" width="126" height="30">
      </a>

      <nav aria-label="Primary navigation">
        <ul class="nav-links">
{nav_links}
        </ul>
      </nav>

      <div class="nav-actions">
        <button type="button" class="theme-toggle" data-theme-toggle aria-pressed="false" aria-label="Switch to White Cliffs of Dover Light theme">
          <span class="theme-toggle-dot" aria-hidden="true"></span>
          <span data-theme-label>Admiralty Dark</span>
        </button>
        <a class="btn btn--primary btn--sm nav-download-btn" href="/download/"{download_current}>Download</a>
        <button type="button" class="nav-menu-btn" data-mobile-menu-toggle aria-expanded="false" aria-controls="mobile-nav-drawer" aria-label="Open navigation menu">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true">
            <line x1="3" y1="6" x2="21" y2="6"></line>
            <line x1="3" y1="12" x2="21" y2="12"></line>
            <line x1="3" y1="18" x2="21" y2="18"></line>
          </svg>
        </button>
      </div>
    </div>

    <nav id="mobile-nav-drawer" class="mobile-drawer" aria-label="Mobile navigation">
      <ul>
{mobile_links}
      </ul>
    </nav>
  </header>

  <main id="main-content">
{body_html.rstrip()}
  </main>

  <footer class="site-footer">
    <div class="container">
      <div class="footer-grid">
        <div class="footer-col">
          <a class="brand-link" href="/" aria-label="OSmund Home">
            <img class="brand-wordmark only-dark" src="/assets/brand/svg/osmund-wordmark-dark.svg" alt="OSmund" width="126" height="30">
            <img class="brand-wordmark only-light" src="/assets/brand/svg/osmund-wordmark-light.svg" alt="OSmund" width="126" height="30">
          </a>
          <p class="lead" style="font-size: 0.92rem; margin: 14px 0 12px;">
            No ads. No telemetry. Local AI. Built for you. Approved for work.
          </p>
          <p style="font-size: 0.84rem; color: var(--osmund-fg-1); margin: 0;">
            Old English <em>Ōsmund</em> (&ldquo;Sovereign Protector&rdquo;). Proudly British open-source OS layer &mdash; &pound;0 forever.
          </p>
        </div>

        <div class="footer-col">
          <h3>Flavours</h3>
          <ul>
            <li><a href="/linux/">OSmund for Linux (Ubuntu 26.04 LTS)</a></li>
            <li><a href="/windows/">OSmund for Windows 11</a></li>
            <li><a href="/headless/">OSmund Headless (&lt;400 MB)</a></li>
            <li><a href="/download/">Unified OS Picker &amp; Downloads</a></li>
          </ul>
        </div>

        <div class="footer-col">
          <h3>Platform</h3>
          <ul>
            <li><a href="/ai/">Local AI &amp; 2.5s MCP Safety</a></li>
            <li><a href="/security/">Cyber Essentials Plus v3.3.1</a></li>
            <li><a href="https://github.com/osmund-os/osmund/blob/main/TRUST.md" rel="noopener noreferrer">Trust &amp; Zero-Backdoor Charter</a></li>
            <li><a href="/security/#doctor">OSmund Doctor Self-Healing</a></li>
            <li><a href="/#runtimes">Zero-Wine App Runtimes</a></li>
          </ul>
        </div>

        <div class="footer-col">
          <h3>Community &amp; Source</h3>
          <ul>
            <li><a href="https://github.com/osmund-os/osmund" rel="noopener noreferrer">GitHub &mdash; osmund-os/osmund</a></li>
            <li><a href="https://x.com/OSmundDev" rel="noopener noreferrer">X / Twitter &mdash; @OSmundDev</a></li>
            <li><a href="/feed.xml">RSS / Atom Feed</a></li>
            <li><a href="/llms.txt">AI Discovery (llms.txt)</a></li>
            <li><a href="mailto:hello@osmund.uk">hello@osmund.uk</a></li>
          </ul>
        </div>
      </div>

      <div class="footer-bottom">
        <span>&copy; 2026 OSmund Project &middot; Canonical home: <strong>https://osmund.uk/</strong></span>
        <span class="mono" style="font-size: 0.78rem;">Signed APT repository: https://osmund.uk/</span>
      </div>
    </div>
  </footer>

  <script src="/assets/js/site.js" defer></script>
</body>
</html>
"""


def build_sitemap(today: str) -> str:
    urls = []
    for page in PAGES:
        loc = f"{CANONICAL_ORIGIN}/{page['slug']}"
        urls.append(
            "  <url>\n"
            f"    <loc>{loc}</loc>\n"
            f"    <lastmod>{today}</lastmod>\n"
            f"    <changefreq>{page['changefreq']}</changefreq>\n"
            f"    <priority>{page['priority']}</priority>\n"
            "  </url>"
        )
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        + "\n".join(urls)
        + "\n</urlset>\n"
    )


def main() -> int:
    if DIST_DIR.exists():
        shutil.rmtree(DIST_DIR)
    DIST_DIR.mkdir(parents=True, exist_ok=True)

    # 1. Copy canonical web theme tokens from core/themes/web/tokens.css & prepare inline critical tokens
    tokens_src = REPO_ROOT / "core" / "themes" / "web" / "tokens.css"
    if not tokens_src.is_file():
        print(f"ERROR: missing canonical tokens at {tokens_src}", file=sys.stderr)
        return 1
    tokens_dst = DIST_DIR / "assets" / "css" / "tokens.css"
    tokens_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(tokens_src, tokens_dst)
    inline_tokens_css = minify_css(tokens_src.read_text(encoding="utf-8"))

    # 2. Minify bespoke site CSS & copy JS cleanly
    raw_css = (SRC_DIR / "assets" / "css" / "site.css").read_text(encoding="utf-8")
    (DIST_DIR / "assets" / "css" / "site.css").write_text(minify_css(raw_css) + "\n", encoding="utf-8")
    js_dst = DIST_DIR / "assets" / "js" / "site.js"
    js_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(SRC_DIR / "assets" / "js" / "site.js", js_dst)

    # 3. Copy real brand assets from core/brand/ + optimized WebP previews
    brand_root = REPO_ROOT / "core" / "brand"
    for rel_src, rel_dst in BRAND_ASSETS:
        src_path = brand_root / rel_src
        if not src_path.is_file():
            print(f"ERROR: missing brand asset {src_path}", file=sys.stderr)
            return 1
        dst_path = DIST_DIR / rel_dst
        dst_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src_path, dst_path)

    img_dst_dir = DIST_DIR / "assets" / "img"
    img_dst_dir.mkdir(parents=True, exist_ok=True)
    for img_name in WEB_IMAGES:
        src_img = SRC_DIR / "assets" / "img" / img_name
        if not src_img.is_file():
            print(f"ERROR: missing optimized web image {src_img}", file=sys.stderr)
            return 1
        shutil.copy2(src_img, img_dst_dir / img_name)

    # 4. Copy Cloudflare Pages _redirects, _headers, robots.txt & discoverability files
    for cfg in (
        "_redirects",
        "_headers",
        "robots.txt",
        "llms.txt",
        "llms-full.txt",
        "feed.xml",
        "osmund-indexnow-2026.txt",
        ".well-known/security.txt",
    ):
        src_cfg = SRC_DIR / cfg
        dst_cfg = DIST_DIR / cfg
        dst_cfg.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src_cfg, dst_cfg)

    # 5. Render all 7 canonical pages + 404.html
    for meta in PAGES + [ERROR_PAGE]:
        page_src = SRC_DIR / "pages" / meta["src"]
        if not page_src.is_file():
            print(f"ERROR: missing page source {page_src}", file=sys.stderr)
            return 1
        body_html = page_src.read_text(encoding="utf-8")
        rendered = render_page(meta, body_html, inline_tokens_css)
        out_path = DIST_DIR / meta["out"]
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(rendered, encoding="utf-8")

    # 6. Generate canonical sitemap.xml
    today = datetime.date.today().isoformat()
    (DIST_DIR / "sitemap.xml").write_text(build_sitemap(today), encoding="utf-8")

    print(
        f"Built {len(PAGES) + 1} HTML pages + {len(BRAND_ASSETS)} brand assets + "
        f"{len(WEB_IMAGES)} WebP previews into {DIST_DIR}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
