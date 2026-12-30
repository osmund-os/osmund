#!/usr/bin/env python3
"""Validate the built OSmund website in site/dist/.

Checks:
1. All 10 canonical pages + 404.html exist and parse cleanly with balanced HTML tags.
2. Exact <link rel="canonical" href="https://osmund.uk/..."> on every indexable page; noindex on 404.html.
3. OpenGraph, Twitter Card, title, and description metadata on every page.
4. Every internal href / src / anchor target resolves inside site/dist/ (zero broken links or assets).
5. sitemap.xml is valid XML containing all 10 canonical https://osmund.uk/ URLs and zero non-canonical hosts.
6. robots.txt disallows APT paths and points to https://osmund.uk/sitemap.xml.
7. _redirects uses valid Cloudflare Pages syntax (no invalid '!' force flags).
8. _headers sets X-Robots-Tag: noindex on /dists/*, /pool/*, /*.gpg, /fix AND permits usb=(self) on /mobile/install*.
9. tokens.css matches core/themes/web/tokens.css byte-for-byte, and WebUSB assets match os/mobile/web-installer/.
10. The old name appears once on index.html and where the download page names the old installer. Size budgets.
"""
from __future__ import annotations

import gzip
from html.parser import HTMLParser
import pathlib
import re
import sys
import urllib.parse
import xml.etree.ElementTree as ET

SITE_ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = SITE_ROOT.parent
DIST_DIR = SITE_ROOT / "dist"
CANONICAL_ORIGIN = "https://osmund.uk"

EXPECTED_CANONICAL_PAGES = {
    "index.html": f"{CANONICAL_ORIGIN}/",
    "linux/index.html": f"{CANONICAL_ORIGIN}/linux/",
    "windows/index.html": f"{CANONICAL_ORIGIN}/windows/",
    "mobile/index.html": f"{CANONICAL_ORIGIN}/mobile/",
    "mobile/install/index.html": f"{CANONICAL_ORIGIN}/mobile/install/",
    "headless/index.html": f"{CANONICAL_ORIGIN}/headless/",
    "cloud/index.html": f"{CANONICAL_ORIGIN}/cloud/",
    "ai/index.html": f"{CANONICAL_ORIGIN}/ai/",
    "security/index.html": f"{CANONICAL_ORIGIN}/security/",
    "download/index.html": f"{CANONICAL_ORIGIN}/download/",
}

VOID_TAGS = {
    "area", "base", "br", "col", "embed", "hr", "img", "input",
    "link", "meta", "param", "source", "track", "wbr",
}

FORBIDDEN_CANONICAL_HOSTS = (
    "www.osmund.uk",
    "osmund.org",
    "osmund.dev",
    "obuntu.dev",
)


class PageInspector(HTMLParser):
    def __init__(self, rel_path: str) -> None:
        super().__init__(convert_charrefs=True)
        self.rel_path = rel_path
        self.stack: list[str] = []
        self.errors: list[str] = []
        self.canonicals: list[str] = []
        self.metas: list[dict[str, str]] = []
        self.ids: set[str] = set()
        self.links: list[str] = []
        self.srcs: list[str] = []
        self.title_chunks: list[str] = []
        self._in_title = False
        self.has_h1 = False
        self.has_theme_toggle = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attr_map = {k: (v or "") for k, v in attrs}
        if tag not in VOID_TAGS:
            self.stack.append(tag)
        if tag == "title":
            self._in_title = True
        if tag == "h1":
            self.has_h1 = True
        if "data-theme-toggle" in attr_map:
            self.has_theme_toggle = True
        if "id" in attr_map and attr_map["id"]:
            self.ids.add(attr_map["id"])
        if tag == "link" and attr_map.get("rel") == "canonical":
            self.canonicals.append(attr_map.get("href", ""))
        if tag == "meta":
            self.metas.append(attr_map)
        if tag in ("a", "link") and "href" in attr_map:
            self.links.append(attr_map["href"])
        if tag in ("img", "script", "source") and "src" in attr_map:
            self.srcs.append(attr_map["src"])

    def handle_endtag(self, tag: str) -> None:
        if tag in VOID_TAGS:
            return
        if tag == "title":
            self._in_title = False
        if not self.stack:
            self.errors.append(f"{self.rel_path}: unexpected closing </{tag}>")
            return
        top = self.stack.pop()
        if top != tag:
            self.errors.append(f"{self.rel_path}: mismatched closing </{tag}> (expected </{top}>)")

    def handle_data(self, data: str) -> None:
        if self._in_title:
            self.title_chunks.append(data)

    def finish(self) -> None:
        if self.stack:
            self.errors.append(f"{self.rel_path}: unclosed HTML tags {self.stack}")


def resolve_internal_path(url_path: str) -> pathlib.Path | None:
    if not url_path.startswith("/"):
        return None
    clean = url_path.lstrip("/")
    if not clean:
        candidate = DIST_DIR / "index.html"
        return candidate if candidate.is_file() else None
    direct = DIST_DIR / clean
    if direct.is_file():
        return direct
    nested = DIST_DIR / clean / "index.html"
    if nested.is_file():
        return nested
    return None


def main() -> int:
    errors: list[str] = []
    if not DIST_DIR.is_dir():
        print(f"ERROR: {DIST_DIR} does not exist. Run python3 site/scripts/build.py first.", file=sys.stderr)
        return 1

    page_ids: dict[pathlib.Path, set[str]] = {}
    inspectors: dict[str, PageInspector] = {}

    all_html = list(EXPECTED_CANONICAL_PAGES.keys()) + ["404.html"]
    for rel in all_html:
        path = DIST_DIR / rel
        if not path.is_file():
            errors.append(f"Missing expected HTML page: {rel}")
            continue
        text = path.read_text(encoding="utf-8")
        if not text.lstrip().startswith("<!DOCTYPE html>"):
            errors.append(f"{rel}: missing <!DOCTYPE html>")
        insp = PageInspector(rel)
        insp.feed(text)
        insp.finish()
        errors.extend(insp.errors)
        inspectors[rel] = insp
        page_ids[path.resolve()] = insp.ids

        title = "".join(insp.title_chunks).strip()
        if not title:
            errors.append(f"{rel}: missing <title>")
        if not insp.has_h1:
            errors.append(f"{rel}: missing <h1>")
        if not insp.has_theme_toggle:
            errors.append(f"{rel}: missing Dark/White Cliffs Light toggle button")

        desc = next((m.get("content", "") for m in insp.metas if m.get("name") == "description"), "")
        if len(desc.strip()) < 20:
            errors.append(f"{rel}: missing or too short meta description")

        if rel in EXPECTED_CANONICAL_PAGES:
            expected = EXPECTED_CANONICAL_PAGES[rel]
            if insp.canonicals != [expected]:
                errors.append(f"{rel}: canonical mismatch (got {insp.canonicals}, expected [{expected}])")
            og_url = next((m.get("content", "") for m in insp.metas if m.get("property") == "og:url"), "")
            if og_url != expected:
                errors.append(f"{rel}: og:url mismatch (got {og_url!r}, expected {expected!r})")
            og_img = next((m.get("content", "") for m in insp.metas if m.get("property") == "og:image"), "")
            if not og_img.startswith(f"{CANONICAL_ORIGIN}/assets/brand/"):
                errors.append(f"{rel}: og:image must point to canonical {CANONICAL_ORIGIN}/assets/brand/ (got {og_img!r})")
        else:
            robots = next((m.get("content", "") for m in insp.metas if m.get("name") == "robots"), "")
            if "noindex" not in robots:
                errors.append(f"{rel}: error page must declare robots noindex")
            if insp.canonicals:
                errors.append(f"{rel}: error page must not declare a canonical link")

    # Verify internal links, anchor fragments, and asset srcs
    for rel, insp in inspectors.items():
        current_path = (DIST_DIR / rel).resolve()
        for ref in insp.links + insp.srcs:
            if not ref or ref.startswith(("http://", "https://", "mailto:", "tel:", "data:")):
                continue
            parsed = urllib.parse.urlsplit(ref)
            if not parsed.path and parsed.fragment:
                if parsed.fragment not in page_ids.get(current_path, set()):
                    errors.append(f"{rel}: broken same-page fragment #{parsed.fragment}")
                continue
            target = resolve_internal_path(parsed.path)
            if target is None:
                errors.append(f"{rel}: broken internal target {ref!r}")
                continue
            if parsed.fragment and target.suffix == ".html":
                if parsed.fragment not in page_ids.get(target.resolve(), set()):
                    errors.append(f"{rel}: broken fragment {ref!r} (id #{parsed.fragment} not found in {target.relative_to(DIST_DIR)})")

    # Validate sitemap.xml
    sitemap_path = DIST_DIR / "sitemap.xml"
    if not sitemap_path.is_file():
        errors.append("Missing sitemap.xml")
    else:
        sitemap_text = sitemap_path.read_text(encoding="utf-8")
        for host in FORBIDDEN_CANONICAL_HOSTS:
            if host in sitemap_text:
                errors.append(f"sitemap.xml must not contain non-canonical host {host!r}")
        try:
            root = ET.fromstring(sitemap_text)
            ns = {"sm": "http://www.sitemaps.org/schemas/sitemap/0.9"}
            locs = {el.text.strip() for el in root.findall("sm:url/sm:loc", ns) if el.text}
            expected_locs = set(EXPECTED_CANONICAL_PAGES.values())
            if locs != expected_locs:
                errors.append(f"sitemap.xml URL set mismatch: missing={expected_locs - locs}, extra={locs - expected_locs}")
        except ET.ParseError as exc:
            errors.append(f"sitemap.xml invalid XML: {exc}")

    # Validate robots.txt
    robots_path = DIST_DIR / "robots.txt"
    if not robots_path.is_file():
        errors.append("Missing robots.txt")
    else:
        robots_text = robots_path.read_text(encoding="utf-8")
        for required in (
            f"Sitemap: {CANONICAL_ORIGIN}/sitemap.xml",
            "Disallow: /dists/",
            "Disallow: /pool/",
            "Disallow: /*.gpg$",
            "Disallow: /fix",
        ):
            if required not in robots_text:
                errors.append(f"robots.txt missing required directive: {required!r}")

    # Validate Cloudflare Pages _redirects syntax
    redirects_path = DIST_DIR / "_redirects"
    if not redirects_path.is_file():
        errors.append("Missing _redirects")
    else:
        for lineno, raw in enumerate(redirects_path.read_text(encoding="utf-8").splitlines(), start=1):
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split()
            if len(parts) not in (2, 3):
                errors.append(f"_redirects:{lineno}: expected 2-3 columns, got {parts}")
                continue
            src, dst = parts[0], parts[1]
            code = parts[2] if len(parts) == 3 else "302"
            if not src.startswith("/"):
                errors.append(f"_redirects:{lineno}: Cloudflare Pages _redirects source must be a relative path (got {src!r})")
            if code.endswith("!"):
                errors.append(f"_redirects:{lineno}: Cloudflare Pages does not support '!' status suffix ({code!r})")
            if code not in {"200", "301", "302", "303", "307", "308"}:
                errors.append(f"_redirects:{lineno}: unsupported status code {code!r}")
            if dst.startswith("/"):
                parsed_dst = urllib.parse.urlsplit(dst)
                if resolve_internal_path(parsed_dst.path) is None:
                    errors.append(f"_redirects:{lineno}: destination {dst!r} does not resolve in dist/")

    # Validate Cloudflare Pages _headers
    headers_path = DIST_DIR / "_headers"
    if not headers_path.is_file():
        errors.append("Missing _headers")
    else:
        headers_text = headers_path.read_text(encoding="utf-8")
        for path_rule in ("/dists/*", "/pool/*", "/*.gpg", "/fix"):
            pattern = rf"(?m)^{re.escape(path_rule)}\s*\n(?:[ \t]+.+\n)*?[ \t]+X-Robots-Tag:\s*noindex"
            if not re.search(pattern, headers_text):
                errors.append(f"_headers missing 'X-Robots-Tag: noindex' under {path_rule!r}")
        for path_rule in ("/mobile/install*", "/download/*"):
            rule = re.search(rf"(?m)^{re.escape(path_rule)}\s*\n((?:[ \t]+.+\n)+)", headers_text)
            if not rule or "! Content-Security-Policy" not in rule[1]:
                errors.append(f"_headers {path_rule!r} must detach the site-wide CSP or the GitHub API stays blocked")
        if "usb=(self)" not in headers_text:
            errors.append("_headers must permit Permissions-Policy usb=(self) for /mobile/install/")

    # Validate canonical tokens.css & Mobile WebUSB installer byte-for-byte sync
    core_tokens = (REPO_ROOT / "core" / "themes" / "web" / "tokens.css").read_text(encoding="utf-8")
    dist_tokens = (DIST_DIR / "assets" / "css" / "tokens.css").read_text(encoding="utf-8")
    if dist_tokens != core_tokens:
        errors.append("dist/assets/css/tokens.css drifted from core/themes/web/tokens.css")
    for hex_token in ("#040B1C", "#06132E", "#012169", "#C8102E", "#F7F5F0", "#EFECE4", "#0D1B2A", "#2E5E4E"):
        if hex_token not in dist_tokens.upper():
            errors.append(f"tokens.css missing required OSmund brand token {hex_token}")

    for fname in ("fastboot-webusb.js", "devices-catalog.json"):
        src_m = REPO_ROOT / "os" / "mobile" / "web-installer" / fname
        dst_m = DIST_DIR / "assets" / "web-installer" / fname
        if not dst_m.is_file() or dst_m.read_bytes() != src_m.read_bytes():
            errors.append(f"dist/assets/web-installer/{fname} drifted from os/mobile/web-installer/{fname}")

    # Enforce strict OSmund rebranding across all rendered HTML pages:
    # legacy "Obuntu" may appear ONLY ONCE across the entire site (the single "Formerly Obuntu" note on index.html).
    # The Linux ISOs are the exception: they have not been rebuilt under the new name yet, so the download page
    # links to the old addresses and says so. Remove this once OSmund ISOs are published.
    old_iso = r"https://assets\.obuntu\.dev/iso/latest/[\w.-]+|still carries our old name, Obuntu\."
    legacy_hits: list[tuple[str, int]] = []
    for rel in all_html:
        path = DIST_DIR / rel
        if not path.is_file():
            continue
        html_text = path.read_text(encoding="utf-8")
        if rel == "download/index.html":
            html_text = re.sub(old_iso, "", html_text)
        matches = re.findall(r"obuntu", html_text, flags=re.IGNORECASE)
        if matches:
            legacy_hits.append((rel, len(matches)))
            if rel != "index.html" or len(matches) != 1 or "Formerly Obuntu" not in html_text:
                errors.append(
                    f"{rel}: unexpected legacy 'obuntu' mention ({len(matches)} hits); "
                    "only a single 'Formerly Obuntu' note on index.html is permitted"
                )
    if sum(c for _, c in legacy_hits) != 1:
        errors.append(f"Expected exactly 1 'Formerly Obuntu' mention across site/dist HTML, found {legacy_hits}")

    # OSmund holds no security certificate: the site must never suggest that it does.
    for rel in all_html + ["llms.txt", "llms-full.txt", "feed.xml", "assets/js/site.js"]:
        path = DIST_DIR / rel
        text = " ".join(path.read_text(encoding="utf-8").split()) if path.is_file() else ""
        text = text.replace("not Cyber Essentials certified", "").replace("such as Cyber Essentials?", "")
        claim = re.search(r"cyber essentials|\bCE\+|\bassessor", text, flags=re.IGNORECASE)
        if claim:
            errors.append(f"{rel}: {claim[0]!r} suggests a certification that OSmund does not hold")

    # Validate AI discovery, Atom RSS feed, RFC 9116 security.txt, and IndexNow key
    for req_file in ("llms.txt", "llms-full.txt", "osmund-indexnow-2026.txt", ".well-known/security.txt"):
        fp = DIST_DIR / req_file
        if not fp.is_file() or fp.stat().st_size == 0:
            errors.append(f"Missing or empty discoverability file: {req_file}")
    sec_txt = DIST_DIR / ".well-known/security.txt"
    if sec_txt.is_file():
        st = sec_txt.read_text(encoding="utf-8")
        if "Contact: mailto:security@osmund.uk" not in st or "Canonical: https://osmund.uk/.well-known/security.txt" not in st:
            errors.append(".well-known/security.txt missing required RFC 9116 Contact or Canonical field")
    feed_path = DIST_DIR / "feed.xml"
    if not feed_path.is_file():
        errors.append("Missing feed.xml")
    else:
        try:
            ET.fromstring(feed_path.read_text(encoding="utf-8"))
        except ET.ParseError as exc:
            errors.append(f"feed.xml invalid XML: {exc}")

    # Enforce tight Core Web Vitals asset budgets (zero bloat, instant load)
    budgets = {
        "assets/css/site.css": (30_000, 6_000),
        "assets/js/site.js": (12_000, 4_500),
        "assets/js/web-installer-ui.js": (14_000, 5_000),
        "assets/fonts/onest-400-700.woff2": (40_000, None),
        "assets/img/hero-dark.svg": (24_000, None),
        "assets/img/hero-light.svg": (24_000, None),
        "assets/img/desktop-dark.webp": (60_000, None),
        "assets/img/desktop-light.webp": (60_000, None),
    }
    for rel_asset, (max_raw, max_gz) in budgets.items():
        ap = DIST_DIR / rel_asset
        if not ap.is_file():
            errors.append(f"Missing budgeted CWV asset: {rel_asset}")
            continue
        raw_bytes = ap.read_bytes()
        if len(raw_bytes) > max_raw:
            errors.append(f"{rel_asset} exceeds raw CWV budget ({len(raw_bytes)} > {max_raw} bytes)")
        if max_gz is not None:
            gz_len = len(gzip.compress(raw_bytes, compresslevel=9))
            if gz_len > max_gz:
                errors.append(f"{rel_asset} exceeds gzip CWV budget ({gz_len} > {max_gz} bytes)")

    if errors:
        print("SITE VALIDATION FAILED:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        f"OK: Validated {len(all_html)} HTML pages, canonicals, internal links, sitemap.xml, "
        "robots.txt, _redirects, _headers, WebUSB assets, and Admiralty/White Cliffs theme tokens."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
