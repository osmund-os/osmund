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
  assert.equal(raven.device.supports_custom_avb_relock, false);
  // Same SoC, different phones: they must never be offered the Pixel 6 Pro's image
  assert.equal(fb.resolveDeviceFromCatalog(catalog, "oriole").matched, false);
  assert.equal(fb.resolveDeviceFromCatalog(catalog, "bluejay").matched, false);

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

// 4. Release manifest install: happy path, then every refusal must happen before any write
{
  const parts = { "boot.img": 4096, "vendor_boot.img": 8192, "userdata.000.simg": 2048, "userdata.001.simg": 1024 };
  const assets = {};
  const file = {};
  for (const [name, size] of Object.entries(parts)) {
    assets[name] = new Uint8Array(size).fill(name.length);
    file[name] = { name, size, sha256: await fb.sha256Hex(assets[name]) };
  }
  const makeManifest = () => structuredClone({
    schema_version: "2.0.0",
    tag: "mobile-v0.0.0",
    devices: {
      raven: {
        hardware_tested: true,
        slot: "b",
        bootloaders: ["simulated"],
        steps: [
          { partition: "boot_b", files: [file["boot.img"]] },
          { partition: "vendor_boot_b", files: [file["vendor_boot.img"]] },
          { partition: "userdata", files: [file["userdata.000.simg"], file["userdata.001.simg"]] },
        ],
      },
    },
  });
  const run = async ({ product = "raven", unlocked = true, vars = {}, edit = () => {}, fetchAsset = async (n) => assets[n], confirmErase = true } = {}) => {
    const transport = new fb.SimulatedFastbootTransport(product, unlocked, vars);
    const manifest = makeManifest();
    edit(manifest);
    let last = null;
    const client = new fb.FastbootClient(transport);
    const result = client.installFromManifest(manifest, fetchAsset, { confirmErase, onProgress: (d, t) => { last = [d, t]; } });
    return { transport, error: await result.then(() => null, (e) => e), last };
  };

  const ok = await run();
  assert.equal(ok.error, null);
  assert.deepEqual(ok.transport.flashedPartitions, ["boot_b", "vendor_boot_b", "userdata", "userdata"]);
  assert.deepEqual(ok.transport.commands.slice(-2), ["set_active:b", "reboot"]);
  assert.deepEqual(ok.last, [15360, 15360]);

  const refusals = {
    "no erase confirmation": [{ confirmErase: false }, /erased/],
    "sibling phone": [{ product: "oriole" }, /no hardware-tested image/],
    "inherited key": [{ product: "constructor" }, /no hardware-tested image/],
    "untested image": [{ edit: (m) => { m.devices.raven.hardware_tested = false; } }, /no hardware-tested image/],
    "locked bootloader": [{ unlocked: false }, /locked/],
    "low battery": [{ vars: { "battery-soc-ok": "no" } }, /battery/],
    "unknown bootloader": [{ vars: { "version-bootloader": "other" } }, /not been tested/],
    "Android on slot b": [{ vars: { "current-slot": "b" } }, /slot a/],
    "dead slot a": [{ vars: { "slot-unbootable:a": "yes" } }, /no way back/],
    "unfinished Android update": [{ vars: { "snapshot-update-status": "merging" } }, /still finishing/],
    "part too large": [{ vars: { "max-download-size": "0x400" } }, /larger/],
    "forbidden partition": [{ edit: (m) => { m.devices.raven.steps[0].partition = "bootloader"; } }, /may not write/],
    "unsuffixed partition": [{ edit: (m) => { m.devices.raven.steps[0].partition = "boot"; } }, /may not write/],
    "corrupt boot image": [{ fetchAsset: async (n) => (n === "vendor_boot.img" ? new Uint8Array(8192) : assets[n]) }, /SHA-256 mismatch/],
    "truncated boot image": [{ fetchAsset: async (n) => (n === "boot.img" ? assets[n].subarray(1) : assets[n]) }, /expected 4096 bytes/],
  };
  for (const [name, [options, pattern]] of Object.entries(refusals)) {
    const { transport, error } = await run(options);
    assert.match(String(error), pattern, name);
    assert.deepEqual(transport.flashedPartitions, [], name);
    assert.ok(!transport.commands.includes("set_active:b"), name);
  }

  // preflight works on a locked phone, reports the same problems, and only reads
  const locked = new fb.SimulatedFastbootTransport("raven", false);
  assert.equal((await new fb.FastbootClient(locked).preflight(makeManifest())).unlocked, false);
  assert.ok(locked.commands.every((c) => c.startsWith("getvar:")));
  const deadSlot = new fb.SimulatedFastbootTransport("raven", false, { "slot-unbootable:a": "yes" });
  await assert.rejects(new fb.FastbootClient(deadSlot).preflight(makeManifest()), /no way back/);
}

// 5. Real hardware can only be written through a manifest, and never relocked
{
  const client = new fb.FastbootClient(new fb.WebUsbTransport({}));
  const bytes = new Uint8Array(16);
  await assert.rejects(client.flashVerifiedPartition("boot", bytes, await fb.sha256Hex(bytes)), /release manifest/);
  await assert.rejects(client.lockBootloader(), /Relocking is disabled/);
}

// 6. Verify zero legacy obuntu.dev links in WebUSB installer UI & catalog
{
  const html = fs.readFileSync(path.join(__dirname, "../web-installer/index.html"), "utf8");
  assert.ok(html.includes("https://osmund.uk"));
  assert.ok(html.includes("https://github.com/osmund-os/osmund"));
  assert.ok(html.includes("#c8102e"));
  assert.ok(!html.toLowerCase().includes("obuntu"));
}

console.log("OK: WebUSB Fastboot protocol, SHA-256 verification, catalog detection & branding tests passed.");
