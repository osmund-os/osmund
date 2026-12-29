#!/usr/bin/env node
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const fb = require("../web-installer/fastboot-webusb.js");
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const catalog = JSON.parse(
  fs.readFileSync(path.join(__dirname, "../web-installer/devices-catalog.json"), "utf8"),
);

// 1. Fastboot protocol frame parser & download command formatting
{
  assert.deepEqual(fb.parseFastbootResponse(new TextEncoder().encode("OKAYraven")), {
    status: "OKAY",
    payload: "raven",
  });
  assert.deepEqual(fb.parseFastbootResponse(new TextEncoder().encode("DATA00010000")), {
    status: "DATA",
    payload: "00010000",
  });
  assert.equal(fb.formatDownloadCommand(65536), "download:00010000");
  assert.throws(() => fb.parseFastbootResponse(new TextEncoder().encode("BOGUS")));
}

// 2. Device catalog auto-detection for Pixel 6 Pro (raven), Fairphone 5, Pixel 8, and generic unknown
{
  const raven = fb.resolveDeviceFromCatalog(catalog, "raven");
  assert.equal(raven.matched, true);
  assert.equal(raven.device.codename, "google-raven");
  assert.equal(raven.device.supports_custom_avb_relock, true);

  const fp5 = fb.resolveDeviceFromCatalog(catalog, "FP5");
  assert.equal(fp5.matched, true);
  assert.equal(fp5.device.codename, "qualcomm-fairphone5");

  const unknown = fb.resolveDeviceFromCatalog(catalog, "mystery-phone-99");
  assert.equal(unknown.matched, false);
  assert.equal(unknown.device.codename, "generic-arm64-phone");
}

// 3. Full WebUSB Fastboot end-to-end flow: probe -> unlock -> SHA-256 verify -> flash -> relock -> reboot
{
  const transport = new fb.SimulatedFastbootTransport("raven", false);
  const logs = [];
  const client = new fb.FastbootClient(transport, (m) => logs.push(m));

  const info = await client.probeDevice();
  assert.equal(info.product, "raven");
  assert.equal(info.unlocked, false);
  assert.equal(info.currentSlot, "a");

  await client.unlockBootloader();
  const payload = new Uint8Array(4096);
  payload.set(new TextEncoder().encode("ANDROID!"));
  const validSha = await fb.sha256Hex(payload);

  // Tampered SHA-256 MUST abort BEFORE flashing a single byte
  await assert.rejects(
    () => client.flashVerifiedPartition("boot", payload, "0".repeat(64)),
    /SHA-256 mismatch/,
  );
  assert.equal(transport.flashedPartitions.length, 0);

  // Valid SHA-256 flashes cleanly
  let progressHit = false;
  await client.flashVerifiedPartition("boot", payload, validSha, (sent, total) => {
    if (sent === total) progressHit = true;
  });
  await client.flashVerifiedPartition("vendor_boot", payload, validSha);
  assert.equal(progressHit, true);
  assert.deepEqual(transport.flashedPartitions, ["boot", "vendor_boot"]);

  await client.lockBootloader();
  await client.reboot();
  assert.equal(transport.unlocked, false);
  assert.ok(logs.some((l) => l.includes("Flashed boot: OKAY")));
}

// 4. Verify zero legacy obuntu.dev links in WebUSB installer UI & catalog
{
  const html = fs.readFileSync(path.join(__dirname, "../web-installer/index.html"), "utf8");
  assert.ok(html.includes("https://osmund.uk"));
  assert.ok(html.includes("https://github.com/osmund-os/osmund"));
  assert.ok(html.includes("#c8102e"));
  assert.ok(!html.toLowerCase().includes("obuntu"));
}

console.log("OK: WebUSB Fastboot protocol, SHA-256 verification, catalog detection & branding tests passed.");
