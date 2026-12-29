import assert from "node:assert/strict";
import test from "node:test";
import {
  CANONICAL_ORIGIN,
  evaluateCanonicalRouting,
  isAptOrBinaryEndpoint,
  onRequest,
} from "../functions/_middleware.js";

test("detects APT, GPG keyring, overlay, backports, and /fix endpoints accurately", () => {
  for (const p of [
    "/dists/resolute/InRelease",
    "/dists/resolute/main/binary-amd64/Packages.gz",
    "/pool/main/o/osmund-core/osmund-core_1.0.0_amd64.deb",
    "/osmund-archive-keyring.gpg",
    "/obuntu-archive-keyring.gpg",
    "/obuntu-overlay.tar.gz",
    "/obuntu-overlay.tar.gz.asc",
    "/security-backports/status.json",
    "/fix",
    "/fix/apt",
  ]) {
    assert.equal(isAptOrBinaryEndpoint(p), true, `expected APT endpoint: ${p}`);
  }

  for (const p of [
    "/",
    "/linux/",
    "/windows/",
    "/mobile/",
    "/mobile/install/",
    "/headless/",
    "/cloud/",
    "/ai/",
    "/security/",
    "/download/",
    "/sitemap.xml",
    "/robots.txt",
    "/assets/css/site.css",
    "/assets/web-installer/fastboot-webusb.js",
  ]) {
    assert.equal(isAptOrBinaryEndpoint(p), false, `expected non-APT endpoint: ${p}`);
  }
});

test("canonical osmund.uk serves HTML 200 OK and APT 200 OK with noindex", async () => {
  const htmlRes = await onRequest({
    request: new Request("https://osmund.uk/linux/"),
    next: async () => new Response("<html>ok</html>", { status: 200 }),
  });
  assert.equal(htmlRes.status, 200);
  assert.equal(htmlRes.headers.get("X-Robots-Tag"), null);

  const aptRes = await onRequest({
    request: new Request("https://osmund.uk/dists/noble/InRelease"),
    next: async () => new Response("Origin: OSmund", { status: 200 }),
  });
  assert.equal(aptRes.status, 200);
  assert.match(aptRes.headers.get("X-Robots-Tag") || "", /noindex/);
});

test("www.osmund.uk and osmund.org 301 redirect ALL paths (HTML and APT) to https://osmund.uk", async () => {
  const cases = [
    ["https://www.osmund.uk/", `${CANONICAL_ORIGIN}/`],
    ["https://www.osmund.uk/windows/?ref=nav", `${CANONICAL_ORIGIN}/windows/?ref=nav`],
    ["https://www.osmund.uk/dists/noble/InRelease", `${CANONICAL_ORIGIN}/dists/noble/InRelease`],
    ["https://osmund.org/", `${CANONICAL_ORIGIN}/`],
    ["https://osmund.org/security/", `${CANONICAL_ORIGIN}/security/`],
    ["https://osmund.org/osmund-archive-keyring.gpg", `${CANONICAL_ORIGIN}/osmund-archive-keyring.gpg`],
    ["https://www.osmund.org/download/", `${CANONICAL_ORIGIN}/download/`],
  ];

  for (const [input, expectedLocation] of cases) {
    const res = await onRequest({
      request: new Request(input),
      next: async () => {
        throw new Error(`next() should not be called for ${input}`);
      },
    });
    assert.equal(res.status, 301, `expected 301 for ${input}`);
    assert.equal(res.headers.get("Location"), expectedLocation);
  }
});

test("osmund.dev and legacy obuntu.dev 301 redirect HTML pages to https://osmund.uk", async () => {
  const htmlUrls = [
    ["https://osmund.dev/", `${CANONICAL_ORIGIN}/`],
    ["https://osmund.dev/linux/", `${CANONICAL_ORIGIN}/linux/`],
    ["https://osmund.dev/ai/?demo=1", `${CANONICAL_ORIGIN}/ai/?demo=1`],
    ["https://obuntu.dev/", `${CANONICAL_ORIGIN}/`],
    ["https://obuntu.dev/windows/", `${CANONICAL_ORIGIN}/windows/`],
    ["https://obuntu.dev/legacy-blog-post", `${CANONICAL_ORIGIN}/legacy-blog-post`],
    ["https://www.obuntu.dev/download/", `${CANONICAL_ORIGIN}/download/`],
  ];

  for (const [input, expectedLocation] of htmlUrls) {
    const res = await onRequest({
      request: new Request(input),
      next: async () => {
        throw new Error(`next() should not be called for HTML on ${input}`);
      },
    });
    assert.equal(res.status, 301, `expected 301 for ${input}`);
    assert.equal(res.headers.get("Location"), expectedLocation);
  }
});

test("osmund.dev and legacy obuntu.dev serve APT/GPG/fix directly (200 OK + X-Robots-Tag: noindex)", async () => {
  const aptUrls = [
    "https://osmund.dev/dists/noble/InRelease",
    "https://osmund.dev/pool/main/o/osmund-desktop_1.0_amd64.deb",
    "https://osmund.dev/osmund-archive-keyring.gpg",
    "https://osmund.dev/fix",
    "https://obuntu.dev/dists/noble/InRelease",
    "https://obuntu.dev/pool/main/o/obuntu-core_2.0_amd64.deb",
    "https://obuntu.dev/obuntu-archive-keyring.gpg",
    "https://obuntu.dev/fix",
  ];

  for (const input of aptUrls) {
    const res = await onRequest({
      request: new Request(input),
      next: async () => new Response("apt-payload", { status: 200 }),
    });
    assert.equal(res.status, 200, `expected 200 OK for APT endpoint ${input}`);
    assert.match(
      res.headers.get("X-Robots-Tag") || "",
      /noindex/,
      `expected X-Robots-Tag: noindex on ${input}`
    );
  }
});

test("Cloudflare Pages preview domains and localhost pass through untouched", () => {
  for (const previewUrl of [
    "https://pr-42.obuntu.pages.dev/",
    "https://pr-42.obuntu.pages.dev/linux/",
    "http://localhost:8788/download/",
    "http://127.0.0.1:8788/ai/",
  ]) {
    const decision = evaluateCanonicalRouting(previewUrl);
    assert.equal(decision.action, "passthrough", `expected passthrough for ${previewUrl}`);
    assert.equal(decision.status, 200);
  }
});
