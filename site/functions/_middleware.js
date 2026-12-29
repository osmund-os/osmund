/**
 * OSmund Cloudflare Pages Edge Middleware — SEO Domain Consolidation & Zero-Breakage APT Passthrough.
 *
 * Implements the canonical domain matrix in site/REDESIGN-PLAN.md:
 *   - osmund.uk (canonical):     HTML 200 OK; APT/binary endpoints 200 OK + X-Robots-Tag: noindex
 *   - www.osmund.uk:             ALL paths 301 -> https://osmund.uk/:splat
 *   - osmund.org / www:          ALL paths 301 -> https://osmund.uk/:splat
 *   - osmund.dev:                HTML 301 -> https://osmund.uk/:splat; APT/binary endpoints 200 OK + noindex
 *   - obuntu.dev (legacy):       HTML 301 -> https://osmund.uk/:splat; APT/binary endpoints 200 OK + noindex
 *   - www.osmund.dev / www.obuntu.dev: ALL paths 301 -> https://osmund.uk/:splat
 *   - *.pages.dev / localhost:   Passthrough untouched for PR previews and local dev
 */

export const CANONICAL_ORIGIN = "https://osmund.uk";
export const CANONICAL_HOST = "osmund.uk";

const ALWAYS_REDIRECT_HOSTS = new Set([
  "www.osmund.uk",
  "osmund.org",
  "www.osmund.org",
  "www.osmund.dev",
  "www.obuntu.dev",
]);

const APT_PASSTHROUGH_HOSTS = new Set([
  "osmund.dev",
  "obuntu.dev",
]);

/**
 * Returns true if the pathname is an APT repository, GPG keyring, or repair script endpoint
 * that must continue returning 200 OK directly on osmund.uk, osmund.dev, and obuntu.dev.
 */
export function isAptOrBinaryEndpoint(pathname) {
  if (
    pathname === "/dists" ||
    pathname.startsWith("/dists/") ||
    pathname === "/pool" ||
    pathname.startsWith("/pool/") ||
    pathname === "/fix" ||
    pathname.startsWith("/fix/") ||
    pathname === "/security-backports" ||
    pathname.startsWith("/security-backports/")
  ) {
    return true;
  }
  if (/^\/[^/]+\.(gpg|tar\.gz|tar\.gz\.asc)$/i.test(pathname)) {
    return true;
  }
  return false;
}

/**
 * Evaluates the routing decision for a given URL.
 * Exported separately so unit tests can assert every host x path combination.
 */
export function evaluateCanonicalRouting(urlInput) {
  const url = typeof urlInput === "string" ? new URL(urlInput) : urlInput;
  const host = url.hostname.toLowerCase();
  const pathname = url.pathname || "/";
  const search = url.search || "";
  const isApt = isAptOrBinaryEndpoint(pathname);

  if (ALWAYS_REDIRECT_HOSTS.has(host)) {
    return {
      action: "redirect",
      status: 301,
      location: `${CANONICAL_ORIGIN}${pathname}${search}`,
      noindex: false,
    };
  }

  if (APT_PASSTHROUGH_HOSTS.has(host)) {
    if (isApt) {
      return {
        action: "passthrough",
        status: 200,
        location: null,
        noindex: true,
      };
    }
    return {
      action: "redirect",
      status: 301,
      location: `${CANONICAL_ORIGIN}${pathname}${search}`,
      noindex: false,
    };
  }

  if (host === CANONICAL_HOST) {
    return {
      action: "passthrough",
      status: 200,
      location: null,
      noindex: isApt,
    };
  }

  // Preview deployments (*.pages.dev) and local development (localhost / 127.0.0.1)
  return {
    action: "passthrough",
    status: 200,
    location: null,
    noindex: isApt,
  };
}

export async function onRequest(context) {
  const decision = evaluateCanonicalRouting(context.request.url);

  if (decision.action === "redirect") {
    return new Response(null, {
      status: decision.status,
      headers: {
        Location: decision.location,
        "Cache-Control": "public, max-age=3600",
      },
    });
  }

  const response = await context.next();
  if (!decision.noindex) {
    return response;
  }

  const headers = new Headers(response.headers);
  headers.set("X-Robots-Tag", "noindex, nofollow");
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}
