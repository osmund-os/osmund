# OSmund Website (`site/`) — `https://osmund.uk/`

Canonical static website and Cloudflare Pages edge routing for **OSmund**, engineered per [`site/REDESIGN-PLAN.md`](./REDESIGN-PLAN.md).

## Architecture
- **Canonical domain:** `https://osmund.uk/` (`<link rel="canonical">` on all 7 indexable pages + `sitemap.xml`).
- **SEO consolidation & zero-breakage APT passthrough:**
  - `site/functions/_middleware.js` 301-redirects HTML pages on `www.osmund.uk`, `osmund.org`, `osmund.dev`, and legacy `obuntu.dev` to `https://osmund.uk/:splat`, while keeping `/dists/*`, `/pool/*`, `/*.gpg`, and `/fix` served directly (`200 OK`, `X-Robots-Tag: noindex, nofollow`) on `osmund.uk`, `osmund.dev`, and `obuntu.dev`.
  - `site/src/_redirects` handles path-level permanent 301 aliases cleanly.
  - `site/src/_headers` sets strict security headers and `X-Robots-Tag: noindex, nofollow` on APT/binary endpoints.
- **Design system & Core Web Vitals:** Consumes canonical tokens directly from `core/themes/web/tokens.css` (**OSmund Admiralty Dark** + **White Cliffs of Dover Light**), inlines critical tokens, minifies CSS (`<5 KB` gzipped), and serves optimized WebP previews (`<40 KB` each) with zero third-party network requests.
- **Mobile release proxy:** `site/functions/releases/mobile/[[path]].js` streams `/releases/mobile/<mobile-v tag>/<asset>` from this repo's GitHub releases for the browser installer. Everything else under that path is a 404.
- **Zero-breakage APT preservation:** `site/scripts/sync-apt-mirror.py` mirrors & SHA256-verifies `/dists/*`, `/pool/*`, `/*.gpg`, `/obuntu-overlay.tar.gz*`, `/security-backports/*`, and `/fix` into `site/dist/` prior to Cloudflare Pages production deploys (`--project-name=obuntu --branch=master`).
- **Pages:** `/`, `/linux/`, `/windows/`, `/headless/`, `/ai/`, `/security/`, `/download/`, plus `/404.html`.

## Build, Validate & Test Locally

```bash
python3 core/scripts/generate-themes.py --check
python3 site/scripts/build.py
python3 site/scripts/validate.py
node --test site/tests/*.test.mjs
```

Mirror live signed APT repo before a production Cloudflare Pages deploy:

```bash
python3 site/scripts/sync-apt-mirror.py --dest site/dist
(cd site && wrangler pages deploy dist --project-name=obuntu --branch=master --commit-dirty=true)
```

Preview locally:

```bash
python3 -m http.server 8788 --directory site/dist
```
