import assert from "node:assert/strict";
import test from "node:test";
import { onRequest, resolveReleaseAsset } from "../functions/releases/mobile/[[path]].js";

const BASE = "https://github.com/osmund-os/osmund/releases/download";

async function request(path, { method = "GET", upstream } = {}) {
  const calls = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    calls.push({ url, init });
    if (!upstream) throw new Error("unexpected upstream request");
    return upstream();
  };
  try {
    const headers = { Cookie: "secret=1", Range: "bytes=0-1" };
    const response = await onRequest({ request: new Request(`https://osmund.uk${path}`, { method, headers }) });
    return { response, calls };
  } finally {
    globalThis.fetch = realFetch;
  }
}

test("maps allowed paths to this repository's release assets only", () => {
  assert.equal(resolveReleaseAsset("/releases/mobile/mobile-v0.1.0/manifest.json"), `${BASE}/mobile-v0.1.0/manifest.json`);
  assert.equal(
    resolveReleaseAsset("/releases/mobile/mobile-v1.0.0-rc.1/raven_userdata-001.img"),
    `${BASE}/mobile-v1.0.0-rc.1/raven_userdata-001.img`
  );
});

test("everything else is a 404 that never reaches GitHub", async () => {
  for (const path of [
    "/releases/mobile/",
    "/releases/mobile/mobile-v1.0.0",
    "/releases/mobile/mobile-v1.0.0/",
    "/releases/mobile/mobile-v/boot.img",
    "/releases/mobile/v1.0.0/boot.img",
    "/releases/mobile/windows-v0.4.0/setup.exe",
    "/releases/mobile/xmobile-v1.0.0/boot.img",
    "/releases/mobile/mobile-v1.0.0/sub/boot.img",
    "/releases/mobile/mobile-v1.0.0/..%2f..%2fv1.0.0%2fx",
    "/releases/mobile/mobile-v1.0.0/%2e%2e/%2e%2e/x",
    "/releases/mobile/mobile-v1.0.0%2f..%2fv1/boot.img",
    "/releases/mobile/mobile-v1.0.0/boot%20.img",
    "/releases/mobile/mobile-v1.0.0/boot.img%0a",
    "/releases/mobile/mobile-v1.0.0/https:%2f%2fevil.example",
    "/releases/mobile/https://evil.example/boot.img",
    "/releases/mobile//evil.example/boot.img",
  ]) {
    const { response, calls } = await request(path);
    assert.equal(response.status, 404, path);
    assert.equal(calls.length, 0, path);
  }
  for (const name of [".", "..", "..."]) {
    assert.equal(resolveReleaseAsset(`/releases/mobile/mobile-v1.0.0/${name}`), null);
  }
  const post = await request("/releases/mobile/mobile-v1.0.0/boot.img", { method: "POST" });
  assert.equal(post.response.status, 404);
  assert.equal(post.calls.length, 0);
});

test("the query string can't change the target", async () => {
  const { calls } = await request("/releases/mobile/mobile-v1.0.0/boot.img?url=https://evil.example", {
    upstream: () => new Response("x"),
  });
  assert.equal(calls[0].url, `${BASE}/mobile-v1.0.0/boot.img`);
});

test("streams the body with its length, without buffering or forwarding visitor headers", async () => {
  let pulled = 0;
  const body = new ReadableStream(
    {
      pull(controller) {
        pulled++;
        controller.enqueue(new Uint8Array(4));
        if (pulled === 3) controller.close();
      },
    },
    { highWaterMark: 0 }
  );
  const { response, calls } = await request("/releases/mobile/mobile-v1.0.0/boot.img", {
    upstream: () => new Response(body, { headers: { "Content-Length": "12", "Set-Cookie": "gh=1" } }),
  });
  assert.equal(pulled, 0, "nothing may be read before the visitor reads it");
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("Content-Length"), "12");
  assert.equal(response.headers.get("Content-Type"), "application/octet-stream");
  assert.equal(response.headers.get("X-Content-Type-Options"), "nosniff");
  assert.equal(response.headers.get("Set-Cookie"), null);
  assert.deepEqual(Object.keys(calls[0].init.headers).sort(), ["Accept-Encoding", "User-Agent"]);
  assert.equal((await response.arrayBuffer()).byteLength, 12);
});

test("a missing asset is a 404 and any other GitHub failure is a 502", async () => {
  const path = "/releases/mobile/mobile-v1.0.0/boot.img";
  assert.equal((await request(path, { upstream: () => new Response("no", { status: 404 }) })).response.status, 404);
  assert.equal((await request(path, { upstream: () => new Response("no", { status: 503 }) })).response.status, 502);
  assert.equal((await request(path)).response.status, 502);
});
