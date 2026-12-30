import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const require = createRequire(import.meta.url);
const ui = require("../src/assets/js/web-installer-ui.js");
const driver = require("../../os/mobile/web-installer/fastboot-webusb.js");

const TAG = "mobile-v0.1.0";
const release = (tag_name, extra = {}) => ({
  tag_name,
  draft: false,
  prerelease: false,
  published_at: "2027-01-01T00:00:00Z",
  ...extra,
});
const manifestFor = (devices) => ({ schema_version: "2.0.0", tag: TAG, devices });
const RAVEN = { display_name: "Google Pixel 6 Pro", hardware_tested: true, slot: "b", bootloaders: ["slider-1"], steps: [] };

function element() {
  const listeners = {};
  return {
    textContent: "",
    className: "",
    value: "",
    hidden: false,
    disabled: false,
    style: {},
    children: [],
    appendChild(child) { this.children.push(child); },
    addEventListener(type, fn) { listeners[type] = fn; },
    fire(type) { return listeners[type]({ preventDefault() {} }); },
  };
}

// Starts the page against a fake phone and returns its elements plus everything sent to the phone.
async function page({ product = "raven", unlocked = true, releases = [release(TAG)], manifest = manifestFor({ raven: RAVEN }), fb } = {}) {
  const elements = {};
  const doc = {
    getElementById: (id) => (elements[id] ??= element()),
    createElement: element,
  };
  const sent = [];
  class FastbootClient {
    async probeDevice() { return { product, unlocked, currentSlot: "a" }; }
    async preflight() {}
    async unlockBootloader() { sent.push("unlock"); }
    async installFromManifest(m, fetchAsset, options) {
      sent.push({ install: m, options, bytes: await fetchAsset("boot.img") });
    }
  }
  class WebUsbTransport { async open() {} async close() {} }
  const requests = [];
  const win = {
    navigator: { usb: {} },
    addEventListener() {},
    OSmundFastboot: fb || { FastbootClient, WebUsbTransport, requestFastbootUsbDevice: async () => ({}) },
    fetch: async (url) => {
      requests.push(url);
      if (url.startsWith("https://api.github.com/")) {
        return releases ? Response.json(releases) : new Response("", { status: 403 });
      }
      if (url.endsWith("devices-catalog.json")) return Response.json({ devices: [] });
      if (url === `/releases/mobile/${TAG}/manifest.json`) return Response.json(manifest);
      if (url === `/releases/mobile/${TAG}/boot.img`) return new Response(new Uint8Array([1, 2, 3]));
      return new Response("", { status: 404 });
    },
  };
  await ui.start(doc, win);
  const type = (text) => {
    elements.eraseConfirm.value = text;
    elements.eraseConfirm.fire("input");
  };
  return { el: elements, sent, requests, type };
}

test("picks the newest published mobile release", () => {
  const picked = ui.pickNewestRelease([
    release("windows-v9.0.0", { published_at: "2027-09-01T00:00:00Z" }),
    release("mobile-v0.1.0"),
    release("mobile-v0.2.0", { published_at: "2027-02-01T00:00:00Z" }),
    release("mobile-v0.3.0", { published_at: "2027-03-01T00:00:00Z", prerelease: true }),
    release("mobile-v0.4.0", { published_at: "2027-04-01T00:00:00Z", draft: true }),
    release("mobile-v0.5.0/../x", { published_at: "2027-05-01T00:00:00Z" }),
  ]);
  assert.equal(picked.tag_name, "mobile-v0.2.0");
  assert.equal(ui.pickNewestRelease([release("v1.0.0")]), null);
});

test("only an exact, hardware-tested product counts as tested", () => {
  const manifest = manifestFor({ raven: RAVEN, oriole: { ...RAVEN, hardware_tested: "true" } });
  assert.equal(ui.testedDevice(manifest, "raven"), RAVEN);
  for (const product of ["Raven", "oriole", "bluejay", "constructor", "__proto__", ""]) {
    assert.equal(ui.testedDevice(manifest, product), null, product);
  }
});

test("a tested phone can be installed only after ERASE is typed", async () => {
  const { el, sent, type } = await page();
  assert.equal(el.erasePanel.hidden, true);
  await el.btnConnectUsb.fire("click");
  assert.equal(el.erasePanel.hidden, false);
  assert.equal(el.btnInstallOsmund.hidden, false);
  assert.equal(el.btnUnlockBootloader.hidden, true);

  for (const wrong of ["", "erase", "ERAS", "yes"]) {
    type(wrong);
    assert.equal(el.btnInstallOsmund.disabled, true, wrong);
    await el.btnInstallOsmund.fire("click");
  }
  assert.deepEqual(sent, []);

  type("ERASE");
  assert.equal(el.btnInstallOsmund.disabled, false);
  await el.btnInstallOsmund.fire("click");
  assert.equal(sent.length, 1);
  assert.equal(sent[0].install.tag, TAG);
  assert.equal(sent[0].options.confirmErase, true);
  assert.deepEqual(sent[0].bytes, new Uint8Array([1, 2, 3]));
  assert.match(el.deviceBanner.textContent, /Leave its bootloader unlocked/);
});

test("a locked phone needs ERASE before unlocking, then a fresh connection", async () => {
  const { el, sent, type } = await page({ unlocked: false });
  await el.btnConnectUsb.fire("click");
  assert.equal(el.btnInstallOsmund.hidden, true);
  await el.btnUnlockBootloader.fire("click");
  assert.deepEqual(sent, []);
  type("ERASE");
  await el.btnUnlockBootloader.fire("click");
  assert.deepEqual(sent, ["unlock"]);
  assert.equal(el.eraseConfirm.value, "");
  assert.equal(el.erasePanel.hidden, true);
});

test("a locked phone that can't take the install is never unlocked", async () => {
  const file = { name: "boot.img", size: 3, sha256: "0".repeat(64) };
  const manifest = manifestFor({ raven: { ...RAVEN, steps: [{ partition: "boot_b", files: [file] }] } });
  const good = { "version-bootloader": "slider-1" };
  const unlockWith = async (vars) => {
    let phone;
    // The real driver talking to a simulated phone that the page believes is real hardware.
    class WebUsbTransport extends driver.SimulatedFastbootTransport {
      constructor() {
        super("raven", false, { ...good, ...vars });
        this.isHardware = true;
        phone = this;
      }
    }
    const { el, type } = await page({ manifest, fb: { ...driver, WebUsbTransport, requestFastbootUsbDevice: async () => ({}) } });
    await el.btnConnectUsb.fire("click");
    type("ERASE");
    await el.btnUnlockBootloader.fire("click");
    return { unlocked: phone.commands.includes("flashing unlock"), banner: el.deviceBanner.textContent };
  };

  assert.equal((await unlockWith({})).unlocked, true);
  for (const vars of [
    { "version-bootloader": "slider-2" },
    { "battery-soc-ok": "no" },
    { "current-slot": "b" },
    { "slot-unbootable:a": "yes" },
    { "snapshot-update-status": "merging" },
    { "max-download-size": "0x2" },
  ]) {
    const { unlocked, banner } = await unlockWith(vars);
    assert.equal(unlocked, false, JSON.stringify(vars));
    assert.match(banner, /Your phone has not been changed\.$/, JSON.stringify(vars));
  }
});

test("no install or unlock without a tested image for the connected phone", async () => {
  const cases = {
    "other phone": { product: "oriole" },
    untested: { manifest: manifestFor({ raven: { ...RAVEN, hardware_tested: false } }) },
    "no release": { releases: [] },
    "only a prerelease": { releases: [release(TAG, { prerelease: true })] },
  };
  for (const [name, options] of Object.entries(cases)) {
    for (const unlocked of [true, false]) {
      const { el, sent, type } = await page({ ...options, unlocked });
      await el.btnConnectUsb.fire("click");
      type("ERASE");
      await el.btnInstallOsmund.fire("click");
      await el.btnUnlockBootloader.fire("click");
      assert.equal(el.btnInstallOsmund.hidden, true, name);
      assert.equal(el.btnUnlockBootloader.hidden, true, name);
      assert.match(el.deviceBanner.textContent, /no tested image for this phone yet/, name);
      assert.deepEqual(sent, [], name);
    }
  }
});

test("a failed check or a mismatched manifest is reported as a failure, not as 'no image'", async () => {
  for (const options of [
    { releases: null },
    { manifest: { ...manifestFor({ raven: RAVEN }), tag: "mobile-v9.9.9" } },
    { manifest: { ...manifestFor({ raven: RAVEN }), schema_version: "1.0.0" } },
  ]) {
    const { el } = await page(options);
    await el.btnConnectUsb.fire("click");
    assert.equal(el.btnInstallOsmund.hidden, true);
    assert.match(el.deviceBanner.textContent, /couldn't check/);
  }
});

test("asset downloads retry, then give up, and refuse unexpected names", async () => {
  let calls = 0;
  const flaky = async () => (++calls < 3 ? new Response("", { status: 502 }) : new Response(new Uint8Array([7])));
  assert.deepEqual(await ui.makeFetchAsset(flaky, TAG, () => {})("a.img"), new Uint8Array([7]));
  calls = -10;
  await assert.rejects(ui.makeFetchAsset(flaky, TAG, () => {})("a.img"), /502/);
  await assert.rejects(ui.makeFetchAsset(flaky, TAG, () => {})("../a.img"), /Unexpected/);
});

test("the simulation runs the real driver end to end without a phone or a release", async () => {
  const { el, requests, type } = await page({ fb: driver, releases: [] });
  await el.btnSimulatePixel.fire("click");
  assert.match(el.deviceBanner.textContent, /^SIMULATION: /);
  type("ERASE");
  await el.btnUnlockBootloader.fire("click");
  assert.equal(el.btnInstallOsmund.hidden, false);
  assert.equal(el.btnInstallOsmund.disabled, true, "ERASE has to be typed again");
  type("ERASE");
  await el.btnInstallOsmund.fire("click");
  assert.match(el.deviceBanner.textContent, /^SIMULATION: Finished/);
  assert.match(el.installerConsole.textContent, /flash:boot_b[\s\S]*flash:userdata[\s\S]*set_active:b/);
  assert.equal(requests.some((url) => url.startsWith("/releases/")), false);
});
