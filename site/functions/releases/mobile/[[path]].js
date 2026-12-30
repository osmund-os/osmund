/**
 * GET /releases/mobile/<tag>/<asset>: streams one OSmund Mobile release asset from GitHub.
 *
 * Browsers can't read GitHub release downloads cross-origin (no CORS headers) and the images are
 * too big for Pages itself. Only mobile-v* assets of osmund-os/osmund can ever be requested, so
 * this is not an open proxy. The body is passed straight through and never buffered.
 */

const RELEASE_BASE = "https://github.com/osmund-os/osmund/releases/download";
const ROUTE = /^\/releases\/mobile\/(mobile-v[0-9A-Za-z.\-]+)\/([0-9A-Za-z._\-]+)$/;

/** Returns the GitHub download URL for an allowed path, or null. */
export function resolveReleaseAsset(pathname) {
  const match = ROUTE.exec(pathname);
  if (!match || /^\.+$/.test(match[2])) return null;
  return `${RELEASE_BASE}/${match[1]}/${match[2]}`;
}

function plain(status, message) {
  return new Response(`${message}\n`, {
    status,
    headers: {
      "Content-Type": "text/plain; charset=utf-8",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      "X-Robots-Tag": "noindex, nofollow",
    },
  });
}

export async function onRequest({ request }) {
  const target = resolveReleaseAsset(new URL(request.url).pathname);
  if (!target || (request.method !== "GET" && request.method !== "HEAD")) {
    return plain(404, "Not found");
  }

  let upstream;
  try {
    // No visitor headers (cookies, IP, user agent) are forwarded to GitHub.
    upstream = await fetch(target, {
      method: request.method,
      headers: { "Accept-Encoding": "identity", "User-Agent": "osmund.uk-release-proxy" },
      redirect: "follow",
    });
  } catch {
    return plain(502, "GitHub could not be reached");
  }
  if (upstream.status !== 200) {
    await upstream.body?.cancel();
    return upstream.status === 404 ? plain(404, "Not found") : plain(502, "GitHub did not return the file");
  }

  const headers = new Headers({
    "Content-Type": "application/octet-stream",
    "Content-Disposition": "attachment",
    // no-transform stops the edge compressing the file, which would drop Content-Length.
    "Cache-Control": "no-store, no-transform",
    "X-Content-Type-Options": "nosniff",
    "X-Robots-Tag": "noindex, nofollow",
  });
  const length = upstream.headers.get("Content-Length");
  if (length) headers.set("Content-Length", length);
  return new Response(upstream.body, { status: 200, headers });
}
