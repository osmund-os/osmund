# OSmund Website (`site/`) — `https://osmund.uk/`

Canonical static website and Cloudflare Pages edge routing for **OSmund**, engineered per [`site/REDESIGN-PLAN.md`](./REDESIGN-PLAN.md).

## Architecture
- **Canonical domain:** `https://osmund.uk/` (`<link rel="canonical">` on all 7 indexable pages + `sitemap.xml`).
- **SEO consolidation & zero-breakage APT passthrough:**
  - `site/functions/_middleware.js` 301-redirects HTML pages on `www.osmund.uk`, `osmund.org`, `osmund.dev`, and legacy `obuntu.dev` to `https://osmund.uk/:splat`, while keeping `/dists/*`, `/pool/*`, `/*.gpg`, and `/fix` served directly (`200 OK`, `X-Robots-Tag: noindex, nofollow`) on `osmund.uk`, `osmund.dev`, and `obuntu.dev`.
  - `site/src/_redirects` handles path-level permanent 301 aliases cleanly.
  - `site/src/_headers` sets strict security headers and `X-Robots-Tag: noindex, nofollow` on APT/binary endpoints.
- **Design system:** Consumes canonical tokens directly from `core/themes/web/tokens.css` (**OSmund Admiralty Dark** + **White Cliffs of Dover Light**) and copies real SVG/PNG/JPG brand assets from `core/brand/` at build time into `site/dist/`.
- **Pages:** `/`, `/linux/`, `/windows/`, `/headless/`, `/ai/`, `/security/`, `/download/`, plus `/404.html`.

## Build, Validate & Test Locally

```bash
python3 core/scripts/generate-themes.py --check
python3 site/scripts/build.py
python3 site/scripts/validate.py
node --test site/tests/middleware.test.mjs
```

Preview locally:

```bash
python3 -m http.server 8788 --directory site/dist
```
