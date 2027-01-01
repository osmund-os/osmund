#!/usr/bin/env node
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const gp = require("../shell/GesturePhysics.js");

// 1. Bottom-up fast swipe -> Home (Pixel 6 Pro logical 480x1040dp)
{
  const res = gp.classifyGesture({
    startX: 240,
    startY: 1030,
    endX: 240,
    endY: 850,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 140,
  });
  assert.equal(res.action, "home");
  assert.equal(res.committed, true);
}

// 2. Bottom-up slow hold -> Overview
{
  const res = gp.classifyGesture({
    startX: 240,
    startY: 1030,
    endX: 240,
    endY: 940,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 360,
  });
  assert.equal(res.action, "overview");
  assert.equal(res.committed, true);
}

// 3. Top-right pull -> Quick Privacy & NFC controls; Top-left -> Notifications
{
  const rightPull = gp.classifyGesture({
    startX: 400,
    startY: 8,
    endX: 395,
    endY: 160,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 180,
  });
  assert.equal(rightPull.action, "quick-privacy");

  const leftPull = gp.classifyGesture({
    startX: 80,
    startY: 8,
    endX: 85,
    endY: 160,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 180,
  });
  assert.equal(leftPull.action, "notifications");
}

// 4. Left & right edge inward swipe -> Back
{
  const leftBack = gp.classifyGesture({
    startX: 6,
    startY: 500,
    endX: 110,
    endY: 505,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 120,
  });
  assert.equal(leftBack.action, "back");

  const rightBack = gp.classifyGesture({
    startX: 474,
    startY: 500,
    endX: 370,
    endY: 495,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 120,
  });
  assert.equal(rightBack.action, "back");
}

// 5. LTPO VRR refresh-rate scaling across Pixel 6 Pro (10-120Hz), Fairphone 5 (60-90Hz), PinePhone (60Hz)
{
  const ravenPanel = { minHz: 10, maxHz: 120, vrrLtpo: true };
  assert.equal(gp.selectRefreshRateHz(ravenPanel, { screenOff: true }), 0);
  assert.equal(gp.selectRefreshRateHz(ravenPanel, { touchActive: false }), 10);
  assert.equal(gp.selectRefreshRateHz(ravenPanel, { touchActive: true }), 120);
  assert.equal(gp.selectRefreshRateHz(ravenPanel, { videoFps: 24 }), 30);
  assert.equal(gp.selectRefreshRateHz(ravenPanel, { videoFps: 60 }), 60);

  const fp5Panel = { minHz: 60, maxHz: 90, vrrLtpo: false };
  assert.equal(gp.selectRefreshRateHz(fp5Panel, { touchActive: false }), 60);
  assert.equal(gp.selectRefreshRateHz(fp5Panel, { touchActive: true }), 90);

  const pinePanel = { minHz: 60, maxHz: 60, vrrLtpo: false };
  assert.equal(gp.selectRefreshRateHz(pinePanel, { touchActive: true }), 60);
}

// 6. Convergent layout switching (Portrait monocle -> Landscape split -> Tablet / External USB-C Desktop tiling)
{
  assert.equal(gp.layoutModeForViewport(480, 1040, false).mode, "portrait-monocle");
  assert.equal(gp.layoutModeForViewport(1040, 480, false).mode, "landscape-split");
  assert.equal(gp.layoutModeForViewport(1024, 768, false).mode, "desktop-tiling");
  assert.equal(gp.layoutModeForViewport(480, 1040, true).mode, "desktop-tiling");
}

// 7. Display Safe Area / Broken Screen Dead-Zone Masking + remapped edge gestures
{
  const brokenScreen = {
    output: "DSI-1",
    enabled: true,
    mask_oled_black: true,
    auto_collapse_dead_zones: true,
    insets: { top: 36, bottom: 180, left: 0, right: 0 },
    dead_zones: [
      { x: 0, y: 860, width: 480, height: 180, mask_black: true, label: "Cracked bottom" },
      { x: 420, y: 0, width: 60, height: 1040, mask_black: true, label: "Dead right strip" },
    ],
  };

  const hv = gp.computeHealthyViewport(480, 1040, brokenScreen);
  assert.equal(hv.x, 0);
  assert.equal(hv.y, 36);
  assert.equal(hv.width, 420);
  assert.equal(hv.height, 824);
  assert.equal(hv.clamped, false);

  // Ghost touch starting in shattered bottom dead zone MUST be rejected
  const ghost = gp.classifyGesture({
    startX: 200,
    startY: 980,
    endX: 200,
    endY: 750,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 120,
    safeArea: brokenScreen,
  });
  assert.equal(ghost.action, "blocked-dead-zone");
  assert.equal(ghost.committed, false);

  // Swipe up from the NEW healthy bottom edge (y=850, inside healthy 36..860) -> Home!
  const remappedHome = gp.classifyGesture({
    startX: 200,
    startY: 850,
    endX: 200,
    endY: 700,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 120,
    safeArea: brokenScreen,
  });
  assert.equal(remappedHome.action, "home");
  assert.equal(remappedHome.committed, true);

  // Swipe inward from the NEW healthy right edge (x=410, inside healthy 0..420) -> Back!
  const remappedBack = gp.classifyGesture({
    startX: 410,
    startY: 400,
    endX: 300,
    endY: 400,
    screenWidthDp: 480,
    screenHeightDp: 1040,
    durationMs: 120,
    safeArea: brokenScreen,
  });
  assert.equal(remappedBack.action, "back");
  assert.equal(remappedBack.committed, true);

  // Extreme insets clamp cleanly to >= 320x400dp
  const extreme = gp.computeHealthyViewport(480, 1040, {
    enabled: true,
    insets: { top: 900, bottom: 900, left: 400, right: 400 },
  });
  assert.equal(extreme.clamped, true);
  assert.ok(extreme.width >= gp.MIN_HEALTHY_WIDTH_DP);
  assert.ok(extreme.height >= gp.MIN_HEALTHY_HEIGHT_DP);
}

console.log("OK: GesturePhysics.js touch, edge gestures, safe-area dead-zone masking, LTPO VRR, and convergent layout tests passed.");

// 8. The largest good rectangle, spots and lines: the same cases as safe_area.rs
{
  const cases = require("./safe-area-cases.json");
  for (const c of cases) {
    const got = gp.computeHealthyViewport(480, 1040, { line_choice: c.beside ? "beside" : "clear", insets: {}, dead_zones: c.zones.map(([x, y, width, height]) => ({ x, y, width, height })) });
    assert.deepEqual([got.x, got.y, got.width, got.height], c.want, c.name);
    assert.deepEqual(got.kept.map(k => k.kind), c.kept, c.name);
    assert.equal(got.clamped, c.clamped === true, c.name);
  }
  // Against every rectangle there is, on a coarse screen
  let seed = 7;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  for (let t = 0; t < 60; t++) {
    const zones = Array.from({ length: 1 + rnd(6) }, () => ({ x: 40 * rnd(12), y: 80 * rnd(13), width: 80 + 40 * rnd(4), height: 80 + 80 * rnd(3) }));
    let most = 0;
    for (let x0 = 0; x0 < 480; x0 += 40) for (let x1 = x0 + 320; x1 <= 480; x1 += 40) for (let y0 = 0; y0 < 1040; y0 += 80) for (let y1 = y0 + 400; y1 <= 1040; y1 += 80)
      if (zones.every(z => z.x >= x1 || z.x + z.width <= x0 || z.y >= y1 || z.y + z.height <= y0)) most = Math.max(most, (x1 - x0) * (y1 - y0));
    const got = gp.computeHealthyViewport(480, 1040, { insets: {}, dead_zones: zones });
    assert.equal(got.clamped ? 0 : got.width * got.height, most, JSON.stringify(zones));
  }
}
console.log("OK: the largest good rectangle");
