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

console.log("OK: GesturePhysics.js touch, edge gestures, LTPO VRR, and convergent layout tests passed.");
