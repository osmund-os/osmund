#!/usr/bin/env python3
"""Build the static OSmund website (https://osmund.uk) into site/dist/.

Colours come from core/themes/web/tokens.css, logos from core/brand/, and the phone installer's
USB driver and device list from os/mobile/web-installer/, so nothing is copied by hand.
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
OG_IMAGE = f"{CANONICAL_ORIGIN}/assets/brand/social/og-card-1280x640.png"

PAGES = [
    {
        "slug": "",
        "src": "index.html",
        "out": "index.html",
        "nav": "home",
        "title": "OSmund: No ads. No telemetry. Local AI.",
        "description": "Built for you. Approved for work. A light, private desktop for Ubuntu 26.04 LTS and Windows 11, made in Britain. Free and open source, with local AI that sleeps until you ask for it.",
        "priority": "1.0",
        "changefreq": "weekly",
    },
    {
        "slug": "linux/",
        "src": "linux.html",
        "out": "linux/index.html",
        "nav": "linux",
        "title": "OSmund for Linux: a light desktop on Ubuntu 26.04 LTS",
        "description": "Tiling windows, a quick launcher and over 30 themes on top of ordinary Ubuntu 26.04 LTS. Install it fresh or add it to the Ubuntu you already have.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "windows/",
        "src": "windows.html",
        "out": "windows/index.html",
        "nav": "windows",
        "title": "OSmund for Windows 11: no ads, no Copilot, no Recall",
        "description": "Swap the Windows 11 desktop for a lighter one. Your apps, games and files stay where they are, and you can go back to the normal desktop whenever you like.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "mobile/",
        "src": "mobile.html",
        "out": "mobile/index.html",
        "nav": "mobile",
        "title": "OSmund Mobile (Coming Soon): real Linux on a phone",
        "description": "An early prototype of OSmund for phones, starting with the Pixel 6 Pro. It only runs in an emulator so far. See what we are building and what works.",
        "priority": "0.95",
        "changefreq": "weekly",
    },
    {
        "slug": "mobile/install/",
        "src": "mobile-install.html",
        "out": "mobile/install/index.html",
        "nav": "mobile",
        "parent": ("Mobile", "mobile/"),
        "crumb": "Browser installer",
        "title": "OSmund Mobile browser installer (Coming Soon)",
        "description": "Prototype, Coming Soon. There is no phone image to install yet, but you can try the whole browser installer as a safe simulation.",
        "priority": "0.95",
        "changefreq": "weekly",
    },
    {
        "slug": "headless/",
        "src": "headless.html",
        "out": "headless/index.html",
        "nav": "headless",
        "title": "OSmund Headless: a small Ubuntu server for AI agents",
        "description": "Turn a spare PC or a rented server into a quiet home for AI agents. Ubuntu 26.04 LTS, no screen, no ports open to the internet and a sandbox for every agent.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "cloud/",
        "src": "cloud.html",
        "out": "cloud/index.html",
        "nav": "cloud",
        "title": "OSmund Cloud: run apps on your own servers",
        "description": "One place to deploy apps, back them up and look after your OSmund machines. Host it yourself. It is optional, free and open source.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "ai/",
        "src": "ai.html",
        "out": "ai/index.html",
        "nav": "ai",
        "title": "OSmund AI: it can use your computer, and you can stop it",
        "description": "Use your own Claude, ChatGPT or Gemini plan, or a local model. The AI waits 2.5 seconds before it takes over, and stops the moment you move the mouse.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "security/",
        "src": "security.html",
        "out": "security/index.html",
        "nav": "security",
        "title": "OSmund security: what it sets up, and what it doesn't",
        "description": "The security settings OSmund uses on each platform: firewall, security updates, app sandboxing and optional disk encryption. No telemetry and no backdoors.",
        "priority": "0.9",
        "changefreq": "weekly",
    },
    {
        "slug": "download/",
        "src": "download.html",
        "out": "download/index.html",
        "nav": "download",
        "title": "Download OSmund for Linux, Windows 11 and servers",
        "description": "Get OSmund for free. Installers for Ubuntu 26.04 LTS and Windows 11, setup steps for servers and OSmund Cloud, and where the phone version has got to.",
        "priority": "0.95",
        "changefreq": "weekly",
    },
]

ERROR_PAGE = {
    "slug": "404.html",
    "src": "404.html",
    "out": "404.html",
    "nav": "",
    "title": "Page not found | OSmund",
    "description": "There is no page at this address on osmund.uk.",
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

# core/brand/ -> site/dist/assets/brand/
BRAND_ASSETS = [
    "svg/favicon.svg",
    "svg/osmund-logo-dark.svg",
    "svg/osmund-logo-light.svg",
    "svg/osmund-wordmark-dark.svg",
    "svg/osmund-wordmark-light.svg",
    "svg/osmund-app-icon-dark.svg",
    "svg/osmund-app-icon-light.svg",
    "icons/osmund.ico",
    "icons/apple-touch-icon.png",
    "icons/osmund-icon-dark-512.png",
    "icons/osmund-icon-light-512.png",
    "social/og-card-1280x640.png",
]

# os/mobile/web-installer/ -> site/dist/assets/web-installer/
MOBILE_INSTALLER_ASSETS = ["fastboot-webusb.js", "devices-catalog.json"]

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


def nav_link(key: str, href: str, label: str, active: str, css_class: str = "") -> str:
    class_attr = f' class="{css_class}"' if css_class else ""
    current = ' aria-current="page"' if key == active else ""
    return f'<a{class_attr} href="{href}"{current}>{html.escape(label)}</a>'


def minify_css(css: str) -> str:
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    css = re.sub(r"\s+", " ", css)
    css = re.sub(r"\s*([{:;,}])\s*", r"\1", css)
    css = css.replace(";}", "}")
    return css.strip()


def json_ld(data: dict) -> str:
    body = json.dumps({"@context": "https://schema.org", **data}, ensure_ascii=False)
    return f'  <script type="application/ld+json">{body}</script>'


def faq_entries(body_html: str) -> list[dict]:
    """Reads the questions from the page, so search engines always see the same answers as people."""

    def plain(fragment: str) -> str:
        return " ".join(html.unescape(re.sub(r"<[^>]+>", "", fragment)).split())

    return [
        {
            "@type": "Question",
            "name": plain(question),
            "acceptedAnswer": {"@type": "Answer", "text": plain(answer)},
        }
        for question, answer in re.findall(
            r"<details[^>]*>\s*<summary>(.*?)</summary>(.*?)</details>", body_html, flags=re.S
        )
    ]


def breadcrumbs(meta: dict) -> list[dict]:
    trail = [("OSmund", "")]
    if "parent" in meta:
        trail += [meta["parent"], (meta["crumb"], meta["slug"])]
    else:
        label = next((lbl for key, _, lbl in NAV_ITEMS if key == meta["nav"]), "Download")
        trail.append((label, meta["slug"]))
    return [
        {"@type": "ListItem", "position": i, "name": name, "item": f"{CANONICAL_ORIGIN}/{slug}"}
        for i, (name, slug) in enumerate(trail, start=1)
    ]


def render_page(meta: dict, body_html: str, inline_tokens_css: str) -> str:
    noindex = bool(meta.get("noindex"))
    url = f"{CANONICAL_ORIGIN}/{meta['slug']}"
    title = html.escape(meta["title"])
    desc = html.escape(meta["description"])
    robots = "noindex, nofollow" if noindex else "index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1"
    canonical = "" if noindex else (
        f'\n  <link rel="canonical" href="{url}">'
        f'\n  <link rel="alternate" hreflang="en-GB" href="{url}">'
        f'\n  <link rel="alternate" hreflang="x-default" href="{url}">'
    )

    org_data = {
        "@type": "Organization",
        "name": "OSmund",
        "url": f"{CANONICAL_ORIGIN}/",
        "logo": f"{CANONICAL_ORIGIN}/assets/brand/icons/osmund-logo-512.png",
        "email": "hello@osmund.uk",
        "sameAs": [
            "https://github.com/osmund-os",
            "https://github.com/osmund-os/osmund",
            "https://www.youtube.com/@OSmundDev",
            "https://huggingface.co/osmund-os",
            "https://x.com/OSmundDev",
        ],
    }

    structured = [
        json_ld(
            {
                "@type": "SoftwareApplication",
                "name": "OSmund",
                "alternateName": "OSmund OS",
                "url": f"{CANONICAL_ORIGIN}/",
                "downloadUrl": f"{CANONICAL_ORIGIN}/download/",
                "screenshot": f"{CANONICAL_ORIGIN}/assets/img/desktop-dark.webp",
                "softwareVersion": "1.0.0",
                "license": "https://github.com/osmund-os/osmund/blob/main/LICENSE",
                "operatingSystem": "Ubuntu 26.04 LTS, Windows 11, Linux",
                "applicationCategory": "OperatingSystem",
                "offers": {"@type": "Offer", "price": "0", "priceCurrency": "GBP"},
                "publisher": org_data,
            }
        )
    ]
    if meta["nav"] == "home":
        structured.append(
            json_ld(
                {
                    "@type": "WebSite",
                    "name": "OSmund",
                    "alternateName": "OSmund OS",
                    "url": f"{CANONICAL_ORIGIN}/",
                    "inLanguage": "en-GB",
                    "publisher": org_data,
                }
            )
        )
        structured.append(json_ld(org_data))
        structured.append(json_ld({"@type": "FAQPage", "mainEntity": faq_entries(body_html)}))
    elif not noindex:
        structured.append(json_ld({"@type": "BreadcrumbList", "itemListElement": breadcrumbs(meta)}))
    structured_html = "\n".join(structured)

    links = "\n      ".join(
        [nav_link(key, href, label, meta["nav"]) for key, href, label in NAV_ITEMS]
        + [nav_link("download", "/download/", "Download", meta["nav"], "get")]
    )

    return f"""<!DOCTYPE html>
<html lang="en-GB" data-theme="dark">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title}</title>
  <meta name="description" content="{desc}">
  <meta name="author" content="OSmund">
  <meta name="robots" content="{robots}">{canonical}
  <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#040B1C">
  <meta name="theme-color" media="(prefers-color-scheme: light)" content="#F7F5F0">

  <meta property="og:type" content="website">
  <meta property="og:site_name" content="OSmund">
  <meta property="og:locale" content="en_GB">
  <meta property="og:url" content="{url}">
  <meta property="og:title" content="{title}">
  <meta property="og:description" content="{desc}">
  <meta property="og:image" content="{OG_IMAGE}">
  <meta property="og:image:type" content="image/png">
  <meta property="og:image:width" content="1280">
  <meta property="og:image:height" content="640">
  <meta property="og:image:alt" content="OSmund — No ads. No telemetry. Local AI.">
  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:site" content="@OSmundDev">
  <meta name="twitter:title" content="{title}">
  <meta name="twitter:description" content="{desc}">
  <meta name="twitter:image" content="{OG_IMAGE}">

  <link rel="icon" type="image/svg+xml" href="/assets/brand/svg/favicon.svg">
  <link rel="icon" href="/assets/brand/icons/osmund.ico" sizes="any">
  <link rel="apple-touch-icon" href="/assets/brand/icons/apple-touch-icon.png">
  <link rel="sitemap" type="application/xml" title="Sitemap" href="{CANONICAL_ORIGIN}/sitemap.xml">
  <link rel="alternate" type="application/atom+xml" title="OSmund news" href="{CANONICAL_ORIGIN}/feed.xml">

  {THEME_BOOTSTRAP_SCRIPT}
  <style>{inline_tokens_css}</style>
  <link rel="preload" href="/assets/fonts/onest-400-700.woff2" as="font" type="font/woff2" crossorigin>
  <link rel="stylesheet" href="/assets/css/site.css">
{structured_html}
</head>
<body class="{'home' if meta['nav'] == 'home' else 'inner'}">
  <a class="skip-link" href="#main-content">Skip to content</a>
  <header class="top"><div class="top-in">
    <a class="brand" href="/" aria-label="OSmund home">
      <img class="only-dark" src="/assets/brand/svg/osmund-wordmark-dark.svg" alt="" width="118" height="28">
      <img class="only-light" src="/assets/brand/svg/osmund-wordmark-light.svg" alt="" width="118" height="28">
    </a>
    <button class="shade" type="button" data-theme-toggle aria-label="Switch between light and dark"><i aria-hidden="true"></i></button>
    <button class="menu" type="button" aria-expanded="false" aria-controls="site-links" aria-label="Menu"><i aria-hidden="true"></i></button>
    <nav class="links" id="site-links" aria-label="Main">
      {links}
    </nav>
  </div></header>

  <main id="main-content">
{body_html.rstrip()}
  </main>

  <footer class="foot"><div class="w">
    <p>OSmund is free and open source under the <a href="https://github.com/osmund-os/osmund/blob/main/LICENSE">MIT License</a>. It is made in Britain by an independent project, and is not affiliated with or endorsed by Canonical, Microsoft, Google, Apple or Hyprland. Trademarks belong to their owners.</p>
    <nav aria-label="Footer">
      <a href="/download/">Download</a>
      <a href="/mobile/install/">Phone installer</a>
      <a href="/security/#doctor">Doctor</a>
      <a href="https://github.com/osmund-os/osmund/blob/main/TRUST.md">Our promise</a>
      <a href="https://github.com/osmund-os/osmund">GitHub</a>
      <a href="https://x.com/OSmundDev">@OSmundDev</a>
      <a href="/feed.xml">News feed</a>
      <a href="mailto:hello@osmund.uk">hello@osmund.uk</a>
    </nav>
  </div></footer>

  <script src="/assets/js/site.js" defer></script>
</body>
</html>
"""


def version_assets(page_html: str) -> str:
    """Adds a content hash to JS/CSS/image URLs: /assets/* is cached as immutable for a year."""

    def add_hash(match: re.Match[str]) -> str:
        path = DIST_DIR / match[1].lstrip("/")
        if not path.is_file():
            return match[0]
        digest = hashlib.sha256(path.read_bytes()).hexdigest()[:10]
        return f'"{match[1]}?v={digest}"'

    return re.sub(r'"(/assets/[^"?]+\.(?:js|css|webp|png|jpg|svg))"', add_hash, page_html)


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


def copy(src: pathlib.Path, dst: pathlib.Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)


def build() -> None:
    if DIST_DIR.exists():
        shutil.rmtree(DIST_DIR)
    assets = DIST_DIR / "assets"

    # Everything in src/assets goes out as it is, apart from the stylesheet, which is minified.
    shutil.copytree(SRC_DIR / "assets", assets)
    site_css = assets / "css" / "site.css"
    site_css.write_text(minify_css(site_css.read_text(encoding="utf-8")) + "\n", encoding="utf-8")

    tokens = REPO_ROOT / "core" / "themes" / "web" / "tokens.css"
    copy(tokens, assets / "css" / "tokens.css")
    for rel in BRAND_ASSETS:
        copy(REPO_ROOT / "core" / "brand" / rel, assets / "brand" / rel)
    for rel in MOBILE_INSTALLER_ASSETS:
        copy(REPO_ROOT / "os" / "mobile" / "web-installer" / rel, assets / "web-installer" / rel)

    for rel in (
        "_redirects",
        "_headers",
        "robots.txt",
        "llms.txt",
        "llms-full.txt",
        "feed.xml",
        "osmund-indexnow-2026.txt",
        ".well-known/security.txt",
    ):
        copy(SRC_DIR / rel, DIST_DIR / rel)

    inline_tokens_css = minify_css(tokens.read_text(encoding="utf-8"))
    for meta in PAGES + [ERROR_PAGE]:
        body_html = (SRC_DIR / "pages" / meta["src"]).read_text(encoding="utf-8")
        out_path = DIST_DIR / meta["out"]
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(version_assets(render_page(meta, body_html, inline_tokens_css)), encoding="utf-8")

    (DIST_DIR / "sitemap.xml").write_text(build_sitemap(datetime.date.today().isoformat()), encoding="utf-8")


def main() -> int:
    try:
        build()
    except FileNotFoundError as err:
        print(f"ERROR: missing file {err.filename}", file=sys.stderr)
        return 1
    print(f"Built {len(PAGES) + 1} pages into {DIST_DIR}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
