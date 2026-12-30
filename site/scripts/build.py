#!/usr/bin/env python3
"""Build the static OSmund website (https://osmund.uk) into site/dist/.

Pulls canonical design tokens from core/themes/web/tokens.css, real brand assets
from core/brand/, and the live WebUSB Fastboot driver + device catalog straight from
os/mobile/web-installer/ so there is zero drift and zero duplicated binary bloat in Git.
"""
from __future__ import annotations

import datetime
import hashlib
import html
import json
import pathlib
import re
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
        "title": "OSmund — One Sovereign OS. Every Device. Linux, Windows 11, Mobile, Headless & Cloud.",
        "description": "Proudly British, £0 open-source OS ecosystem across Ubuntu 26.04 LTS, Explorer-free Windows 11, Native Linux smartphones (Coming Soon), <400 MB Headless nodes & OSmund Cloud.",
        "priority": "1.0",
        "changefreq": "weekly",
    },
    {
        "slug": "linux/",
        "src": "linux.html",
        "out": "linux/index.html",
        "nav": "linux",
        "title": "OSmund for Linux (Ubuntu 26.04 LTS) — Bloodlang Shell, Liquid Glass & <50ms Layouts",
        "description": "Untouched Ubuntu 26.04 LTS enhanced with pure-Bloodlang osmund-shell, 73 Liquid Glass QML components, <50ms declarative layouts, 1.2 GB idle RAM, Btrfs GRUB rollback, and osmund-* APT packages.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "windows/",
        "src": "windows.html",
        "out": "windows/index.html",
        "nav": "windows",
        "title": "OSmund for Windows 11 — Explorer-Free, Optional 1:1 Layout & Telemetry Stripped",
        "description": "Explorer-free Windows 11 desktop with native Rust WM, 73-QML Liquid Glass shell, optional 1:1 Windows 11 layout, 22+ Recall/Copilot/telemetry policies stripped, 100% reversible.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "mobile/",
        "src": "mobile.html",
        "out": "mobile/index.html",
        "nav": "mobile",
        "title": "OSmund Mobile (Coming Soon) — Native ARM64 Linux Phone OS & Honest UK Tap-to-Pay",
        "description": "Prototype, Coming Soon: Native Linux for Pixel 6 Pro (raven), Fairphone 5, Pixel 8/9/10 & PinePhone Pro. Zero-emulation Apple & Android AOT sandboxes, Liquid Glass shell, honest UK Tap-to-Pay & WebUSB preview.",
        "priority": "0.95",
        "changefreq": "weekly",
    },
    {
        "slug": "mobile/install/",
        "src": "mobile-install.html",
        "out": "mobile/install/index.html",
        "nav": "mobile",
        "parent": ("Mobile", "mobile/"),
        "crumb": "WebUSB Installer",
        "title": "OSmund Mobile WebUSB Installer (Coming Soon) — Developer Preview | OSmund",
        "description": "Prototype, Coming Soon: Browser installer for OSmund Mobile. No phone image has been released yet, but you can try the full install flow as a safe simulation.",
        "priority": "0.95",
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
        "slug": "cloud/",
        "src": "cloud.html",
        "out": "cloud/index.html",
        "nav": "cloud",
        "title": "OSmund Cloud — Self-Hosted App Deploys, S3 Backups & Fleet Management",
        "description": "Optional self-hosted SQLite or Cloudflare Workers + D1 console for zero-SSH rootless Podman app deploys, live browser terminals, S3 backups, and signed security reports.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "ai/",
        "src": "ai.html",
        "out": "ai/index.html",
        "nav": "ai",
        "title": "Local AI & Agent Safety — 0% Idle, 4-Tier LLM Tuner & 2.5s Takeover Grace | OSmund",
        "description": "Local AI sleeping at 0% idle, 4-tier VRAM/RAM/NVMe hardware tuner, Falcon hybrid attention, and built-in MCP Computer Use guarded by a 2.5s grace countdown, mouse-yank override & Esc×2.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "security/",
        "src": "security.html",
        "out": "security/index.html",
        "nav": "security",
        "title": "Security Settings, Zero-Backdoor Charter & OSmund Doctor — OSmund",
        "description": "The security settings OSmund uses on each platform: firewall, security updates, app sandboxing and optional disk encryption. Plus the TRUST.md zero-backdoor charter & OSmund Doctor.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "download/",
        "src": "download.html",
        "out": "download/index.html",
        "nav": "download",
        "title": "Download & Install OSmund — Linux, Windows 11, Mobile (Coming Soon), Headless & Cloud",
        "description": "Get OSmund for £0 across every device: Ubuntu 26.04 LTS ISO & APT (v1.0.0), Explorer-free Windows 11 (windows-v0.3.0), OSmund Mobile (Coming Soon), Headless VPS one-liner & OSmund Cloud.",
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
    ("mobile", "/mobile/", "Mobile"),
    ("headless", "/headless/", "Headless"),
    ("cloud", "/cloud/", "Cloud"),
    ("ai", "/ai/", "AI"),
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

# Canonical Mobile WebUSB installer assets synced directly from os/mobile/web-installer/
MOBILE_INSTALLER_ASSETS = [
    ("fastboot-webusb.js", "assets/web-installer/fastboot-webusb.js"),
    ("devices-catalog.json", "assets/web-installer/devices-catalog.json"),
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
    extra = [
        ("mobile-install", "/mobile/install/", "Mobile WebUSB Preview (Coming Soon)"),
        ("download", "/download/", "Download OSmund"),
    ]
    items = []
    for key, href, label in NAV_ITEMS + extra:
        current = ' aria-current="page"' if key == active_nav else ""
        items.append(f'        <li><a href="{href}"{current}>{html.escape(label)}</a></li>')
    return "\n".join(items)


def minify_css(css: str) -> str:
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
            "operatingSystem": "Ubuntu 26.04 LTS, Windows 11, ARM64 Mobile Linux, Headless Linux, OSmund Cloud",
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
                        "name": "Is OSmund just another Linux distro?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "No. OSmund is a sovereign multi-OS ecosystem sharing one zero-unsafe Rust core across Ubuntu 26.04 LTS, Explorer-free Windows 11, Native Linux smartphones (Pixel 6 Pro, Fairphone 5 & more), <400 MB Headless agent nodes, and optional self-hosted OSmund Cloud.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "When will OSmund Mobile be available to install?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "OSmund Mobile is an early prototype and is Coming Soon. Its images have only started in an emulator, not on a real phone, so there is nothing to install yet. Once an image has been tested on a real phone, you will be able to install it from https://osmund.uk/mobile/install/. You can try the installer as a simulation today.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Can Windows 11 still look like Windows 11 without Explorer bloat?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Yes. Run 'osmund layout set windows-11' for a 1:1 Windows 11 centered taskbar with 0 MB Explorer RAM, or restore stock Windows Explorer anytime via 'osmund shell --restore-explorer'.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Is OSmund certified for work, such as Cyber Essentials?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "No. OSmund is not Cyber Essentials certified, and using it doesn't make you or your employer certified. It keeps the official Ubuntu 26.04 LTS or Windows 11 underneath, blocks incoming connections with a firewall, gets security updates and sandboxes apps. Ask your IT team before using it on a work computer.",
                        },
                    },
                    {
                        "@type": "Question",
                        "name": "Is OSmund free, open source, and free of backdoors?",
                        "acceptedAnswer": {
                            "@type": "Answer",
                            "text": "Yes. OSmund is 100% open source (MIT), costs £0 forever, has zero telemetry or central user server, and follows our public Trust & Zero-Backdoor Charter (TRUST.md).",
                        },
                    },
                ],
            },
            ensure_ascii=False,
        )
        extra_ld = f'\n  <script type="application/ld+json">{faq_ld}</script>'
    elif not is_noindex:
        crumbs = [{"@type": "ListItem", "position": 1, "name": "OSmund", "item": f"{CANONICAL_ORIGIN}/"}]
        if "parent" in meta:
            p_name, p_slug = meta["parent"]
            crumbs.append({"@type": "ListItem", "position": 2, "name": p_name, "item": f"{CANONICAL_ORIGIN}/{p_slug}"})
            crumbs.append({"@type": "ListItem", "position": 3, "name": meta.get("crumb", "Install"), "item": canonical_url})
        else:
            crumb_label = next((lbl for k, _, lbl in NAV_ITEMS if k == meta["nav"]), "Download")
            crumbs.append({"@type": "ListItem", "position": 2, "name": crumb_label, "item": canonical_url})
        crumb_ld = json.dumps(
            {"@context": "https://schema.org", "@type": "BreadcrumbList", "itemListElement": crumbs},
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
  <meta property="og:image:alt" content="OSmund — One Sovereign OS. Every Device.">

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
        <img class="brand-wordmark only-dark" src="/assets/brand/svg/osmund-wordmark-dark.svg" alt="OSmund" width="118" height="28">
        <img class="brand-wordmark only-light" src="/assets/brand/svg/osmund-wordmark-light.svg" alt="OSmund" width="118" height="28">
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
            <img class="brand-wordmark only-dark" src="/assets/brand/svg/osmund-wordmark-dark.svg" alt="OSmund" width="118" height="28">
            <img class="brand-wordmark only-light" src="/assets/brand/svg/osmund-wordmark-light.svg" alt="OSmund" width="118" height="28">
          </a>
          <p class="lead" style="font-size: 0.9rem; margin: 14px 0 10px;">
            One Sovereign OS. Every Device. Built for you. Approved for work.
          </p>
          <p style="font-size: 0.83rem; color: var(--osmund-fg-1); margin: 0;">
            Old English <em>Ōsmund</em> (&ldquo;Sovereign Protector&rdquo;). Proudly British open-source OS platform &mdash; &pound;0 forever.
          </p>
        </div>

        <div class="footer-col">
          <h3>Platforms</h3>
          <ul>
            <li><a href="/linux/">OSmund for Linux (Ubuntu 26.04 LTS)</a></li>
            <li><a href="/windows/">OSmund for Windows 11</a></li>
            <li><a href="/mobile/">OSmund Mobile (Coming Soon)</a></li>
            <li><a href="/mobile/install/">Mobile WebUSB Preview (Coming Soon)</a></li>
            <li><a href="/headless/">OSmund Headless (&lt;400 MB)</a></li>
            <li><a href="/cloud/">OSmund Cloud (Self-Host)</a></li>
          </ul>
        </div>

        <div class="footer-col">
          <h3>Architecture</h3>
          <ul>
            <li><a href="/#layouts">Liquid Glass &amp; &lt;50ms Layouts</a></li>
            <li><a href="/#runtimes">Zero-Wine App Runtimes (AOT)</a></li>
            <li><a href="/ai/">Local AI &amp; 2.5s MCP Safety</a></li>
            <li><a href="/security/">Security Settings</a></li>
            <li><a href="/security/#doctor">OSmund Doctor Self-Healing</a></li>
            <li><a href="https://github.com/osmund-os/osmund/blob/main/TRUST.md" rel="noopener noreferrer">Trust &amp; Zero-Backdoor Charter</a></li>
          </ul>
        </div>

        <div class="footer-col">
          <h3>Community &amp; Source</h3>
          <ul>
            <li><a href="/download/">Unified Download &amp; Install Hub</a></li>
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


def version_assets(page_html: str) -> str:
    """Adds a content hash to JS/CSS URLs: /assets/* is cached as immutable for a year."""

    def add_hash(match: re.Match[str]) -> str:
        digest = hashlib.sha256((DIST_DIR / match[1].lstrip("/")).read_bytes()).hexdigest()[:10]
        return f'"{match[1]}?v={digest}"'

    return re.sub(r'"(/assets/[^"?]+\.(?:js|css))"', add_hash, page_html)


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
    js_dir = DIST_DIR / "assets" / "js"
    js_dir.mkdir(parents=True, exist_ok=True)
    for js_file in ("site.js", "web-installer-ui.js"):
        src_js = SRC_DIR / "assets" / "js" / js_file
        if not src_js.is_file():
            print(f"ERROR: missing site JS {src_js}", file=sys.stderr)
            return 1
        shutil.copy2(src_js, js_dir / js_file)

    # 3. Copy real brand assets from core/brand/, WebUSB installer from os/mobile/web-installer/ & WebP previews
    brand_root = REPO_ROOT / "core" / "brand"
    for rel_src, rel_dst in BRAND_ASSETS:
        src_path = brand_root / rel_src
        if not src_path.is_file():
            print(f"ERROR: missing brand asset {src_path}", file=sys.stderr)
            return 1
        dst_path = DIST_DIR / rel_dst
        dst_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src_path, dst_path)

    mobile_installer_root = REPO_ROOT / "os" / "mobile" / "web-installer"
    for rel_src, rel_dst in MOBILE_INSTALLER_ASSETS:
        src_path = mobile_installer_root / rel_src
        if not src_path.is_file():
            print(f"ERROR: missing mobile web-installer asset {src_path}", file=sys.stderr)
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

    # 5. Render all 10 canonical pages + 404.html
    for meta in PAGES + [ERROR_PAGE]:
        page_src = SRC_DIR / "pages" / meta["src"]
        if not page_src.is_file():
            print(f"ERROR: missing page source {page_src}", file=sys.stderr)
            return 1
        body_html = page_src.read_text(encoding="utf-8")
        rendered = version_assets(render_page(meta, body_html, inline_tokens_css))
        out_path = DIST_DIR / meta["out"]
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(rendered, encoding="utf-8")

    # 6. Generate canonical sitemap.xml
    today = datetime.date.today().isoformat()
    (DIST_DIR / "sitemap.xml").write_text(build_sitemap(today), encoding="utf-8")

    print(
        f"Built {len(PAGES) + 1} HTML pages + {len(BRAND_ASSETS)} brand assets + "
        f"{len(MOBILE_INSTALLER_ASSETS)} WebUSB assets + {len(WEB_IMAGES)} WebP previews into {DIST_DIR}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
