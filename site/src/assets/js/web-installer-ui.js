/* OSmund Mobile browser installer page (/mobile/install/).
 * The USB driver and all flashing checks live in os/mobile/web-installer/fastboot-webusb.js.
 * This file finds the newest release, decides whether to offer Install, and asks for confirmation.
 */
(function () {
  "use strict";

  var RELEASES_API = "https://api.github.com/repos/osmund-os/osmund/releases?per_page=100";
  var TAG = /^mobile-v[0-9A-Za-z.\-]+$/;
  var ASSET = /^[0-9A-Za-z._\-]+$/;
  var CONFIRM_WORD = "ERASE";
  var FETCH_ATTEMPTS = 3;

  function pickNewestRelease(releases) {
    return (Array.isArray(releases) ? releases : [])
      .filter(function (r) {
        return r && r.draft === false && r.prerelease === false && TAG.test(r.tag_name || "");
      })
      .sort(function (a, b) {
        return Date.parse(b.published_at) - Date.parse(a.published_at);
      })[0] || null;
  }

  function assetUrl(tag, name) {
    if (!TAG.test(tag) || !ASSET.test(name)) throw new Error("Unexpected release file name: " + name);
    return "/releases/mobile/" + tag + "/" + name;
  }

  // Resolves to { tag, manifest }, or null when there is no published mobile release.
  async function loadNewestRelease(fetchFn) {
    var res = await fetchFn(RELEASES_API, { headers: { Accept: "application/vnd.github+json" } });
    if (!res.ok) throw new Error("GitHub answered " + res.status);
    var release = pickNewestRelease(await res.json());
    if (!release) return null;
    var tag = release.tag_name;
    var man = await fetchFn(assetUrl(tag, "manifest.json"), { cache: "no-store" });
    if (!man.ok) throw new Error("the manifest for " + tag + " answered " + man.status);
    var manifest = await man.json();
    if (!manifest || manifest.schema_version !== "2.0.0" || manifest.tag !== tag) {
      throw new Error("the manifest for " + tag + " is not one this page understands");
    }
    return { tag: tag, manifest: manifest };
  }

  // The manifest entry for exactly this fastboot product, only if it was tested on a real phone.
  function testedDevice(manifest, product) {
    var devices = (manifest && manifest.devices) || {};
    var entry = Object.prototype.hasOwnProperty.call(devices, product) ? devices[product] : null;
    return entry && entry.hardware_tested === true ? entry : null;
  }

  function makeFetchAsset(fetchFn, tag, log) {
    return async function (name) {
      var url = assetUrl(tag, name);
      for (var attempt = 1; ; attempt++) {
        try {
          log("Downloading " + name);
          var res = await fetchFn(url, { cache: "no-store" });
          if (!res.ok) throw new Error(name + ": download answered " + res.status);
          return new Uint8Array(await res.arrayBuffer());
        } catch (err) {
          if (attempt >= FETCH_ATTEMPTS) throw err;
          log("Download failed (" + err.message + "), trying again.");
        }
      }
    };
  }

  function start(doc, win) {
    var fb = win.OSmundFastboot;
    var $ = function (id) { return doc.getElementById(id); };
    var logEl = $("installerConsole");
    var banner = $("deviceBanner");
    var releaseStatus = $("releaseStatus");
    var grid = $("deviceCatalogGrid");
    var erasePanel = $("erasePanel");
    var eraseInput = $("eraseConfirm");
    var btnConnect = $("btnConnectUsb");
    var btnSimulate = $("btnSimulatePixel");
    var btnUnlock = $("btnUnlockBootloader");
    var btnInstall = $("btnInstallOsmund");

    var release = null; // { tag, manifest }
    var releaseState = "loading"; // loading | none | error | ready
    var catalog = [];
    var phone = null; // { client, transport, info, simulated, tag, manifest, fetchAsset }
    var busy = false;

    function log(line) {
      logEl.textContent += "\n" + line;
      logEl.scrollTop = logEl.scrollHeight;
    }
    function say(text) {
      banner.textContent = (phone && phone.simulated ? "SIMULATION: " : "") + text;
    }
    function setProgress(done, total) {
      $("installerProgress").style.width = (total ? Math.min(100, (done / total) * 100) : 0) + "%";
    }

    function entryForPhone() {
      if (!phone) return null;
      if (phone.simulated) return testedDevice(phone.manifest, phone.info.product);
      return release && testedDevice(release.manifest, phone.info.product);
    }

    function refresh() {
      var entry = entryForPhone();
      var confirmed = eraseInput.value.trim() === CONFIRM_WORD;
      var locked = !!phone && !phone.info.unlocked;
      erasePanel.hidden = !entry;
      btnUnlock.hidden = !entry || !locked;
      btnInstall.hidden = !entry || locked;
      btnUnlock.disabled = btnInstall.disabled = busy || !confirmed;
      btnConnect.disabled = btnSimulate.disabled = eraseInput.disabled = busy;
    }

    function describePhone() {
      if (!phone) return;
      var product = phone.info.product;
      var entry = entryForPhone();
      if (entry) {
        say(
          (entry.display_name || product) + " connected. " +
          (phone.info.unlocked
            ? "Read the warning below, then type " + CONFIRM_WORD + " to install."
            : "Its bootloader is locked. Unlocking it also erases the phone, so read the warning below first.")
        );
      } else if (releaseState === "loading") {
        say(product + " connected. Checking for a tested image.");
      } else if (releaseState === "error") {
        say(product + " connected, but we couldn't check for a tested image. Nothing can be installed. Reload the page to try again.");
      } else {
        say(product + " connected. There is no tested image for this phone yet, so there is nothing to install. Your phone has not been changed.");
      }
    }

    function renderCatalog() {
      if (!catalog.length) return;
      grid.textContent = "";
      catalog.forEach(function (d) {
        var tested = !!release && (d.fastboot_products || []).some(function (p) {
          return testedDevice(release.manifest, p);
        });
        var card = doc.createElement("article");
        card.className = "card";
        [
          ["span", tested ? "Tested image available" : "No tested image yet", tested ? "pill pill--pass" : "pill"],
          ["h3", d.display_name, ""],
          ["p", d.codename + " · " + d.soc, "mono"]
        ].forEach(function (part) {
          var el = doc.createElement(part[0]);
          el.textContent = part[1];
          el.className = part[2];
          card.appendChild(el);
        });
        grid.appendChild(card);
      });
    }

    async function disconnect() {
      var old = phone;
      phone = null;
      eraseInput.value = "";
      setProgress(0);
      if (old) await old.transport.close();
    }

    async function connect(transport, extra) {
      await transport.open();
      try {
        var client = new fb.FastbootClient(transport, log);
        var info = await client.probeDevice();
        phone = Object.assign({ client: client, transport: transport, info: info }, extra);
      } catch (err) {
        await transport.close();
        throw err;
      }
    }

    // Runs one action at a time and always leaves the buttons in the right state.
    async function run(action, onFail) {
      if (busy) return;
      busy = true;
      refresh();
      try {
        await action();
      } catch (err) {
        log("ERROR: " + err.message);
        say(err.message + (onFail ? " " + onFail : ""));
      } finally {
        busy = false;
        refresh();
      }
    }

    // Made-up release for the demo. It only ever reaches the in-memory simulator.
    async function connectSimulator() {
      var bytes = new Uint8Array(4 * 1024 * 1024);
      var sha256 = await fb.sha256Hex(bytes);
      var step = function (partition) {
        return { partition: partition, files: [{ name: "simulated-" + partition + ".img", size: bytes.length, sha256: sha256 }] };
      };
      await connect(new fb.SimulatedFastbootTransport("raven", false), {
        simulated: true,
        fetchAsset: async function () { return bytes; },
        manifest: {
          schema_version: "2.0.0",
          tag: "mobile-v0.0.0-simulated",
          devices: {
            raven: {
              display_name: "Pretend Pixel 6 Pro",
              hardware_tested: true,
              slot: "b",
              bootloaders: ["simulated"],
              steps: ["boot_b", "vendor_boot_b", "dtbo_b", "userdata"].map(step)
            }
          }
        }
      });
    }

    btnConnect.addEventListener("click", function () {
      return run(async function () {
        await disconnect();
        var device = await fb.requestFastbootUsbDevice();
        await connect(new fb.WebUsbTransport(device), { simulated: false });
        describePhone();
      });
    });

    btnSimulate.addEventListener("click", function () {
      return run(async function () {
        await disconnect();
        log("--- SIMULATION: no USB device is used and nothing is written ---");
        await connectSimulator();
        describePhone();
      });
    });

    btnUnlock.addEventListener("click", function () {
      if (eraseInput.value.trim() !== CONFIRM_WORD || !entryForPhone()) return;
      return run(async function () {
        // Unlocking wipes the phone, so first rule out anything that would refuse the install after it.
        var bootloader = await phone.client.getVar("version-bootloader");
        if ((entryForPhone().bootloaders || []).indexOf(bootloader) === -1) {
          throw new Error("Bootloader " + bootloader + " has not been tested with this release. Your phone has not been changed.");
        }
        if (phone.info.currentSlot !== "a") {
          throw new Error("Android must be running from slot a. Your phone has not been changed.");
        }
        say("Look at the phone and confirm the unlock there with the volume and power buttons.");
        await phone.client.unlockBootloader();
        eraseInput.value = "";
        if (phone.simulated) {
          phone.info = await phone.client.probeDevice();
          describePhone();
          return;
        }
        // A real phone wipes itself and restarts, so the USB connection has to be made again.
        await disconnect();
        say("Unlock accepted. When the phone is back in fastboot mode, press Connect Phone again.");
      });
    });

    btnInstall.addEventListener("click", function () {
      if (eraseInput.value.trim() !== CONFIRM_WORD || !entryForPhone()) return;
      return run(async function () {
        if (typeof phone.client.installFromManifest !== "function") {
          throw new Error("This page's installer is out of date. Reload the page and try again.");
        }
        var current = phone;
        say("Installing. Keep the cable plugged in and this tab open.");
        await current.client.installFromManifest(
          current.simulated ? current.manifest : release.manifest,
          current.simulated ? current.fetchAsset : makeFetchAsset(win.fetch.bind(win), release.tag, log),
          { onProgress: setProgress, confirmErase: true }
        );
        say(
          current.simulated
            ? "Finished. No phone was involved and nothing was installed."
            : "Installed. The phone is restarting. Leave its bootloader unlocked: locking it could stop the phone starting."
        );
        current.transport.close();
        phone = null;
        eraseInput.value = "";
      }, "The install stopped. Leave the bootloader unlocked.");
    });

    eraseInput.addEventListener("input", refresh);
    win.addEventListener("beforeunload", function (e) {
      if (busy && phone && !phone.simulated) e.preventDefault();
    });

    if (!win.navigator.usb) {
      log("This browser has no WebUSB. Use Chromium, Chrome, Brave or Edge to connect a phone. The simulation works in any browser.");
    }
    refresh();

    var catalogReady = win.fetch("/assets/web-installer/devices-catalog.json", { cache: "no-cache" })
      .then(function (r) { return r.json(); })
      .then(function (data) { catalog = data.devices || []; })
      .catch(function (err) { log("Could not load the device list: " + err.message); });

    var releaseReady = loadNewestRelease(win.fetch.bind(win))
      .then(function (found) {
        release = found;
        releaseState = found ? "ready" : "none";
        releaseStatus.textContent = found
          ? "Newest release: " + found.tag + ". Install is only offered for phones it was tested on."
          : "There is no OSmund Mobile release yet, so nothing can be installed on a real phone.";
      })
      .catch(function (err) {
        releaseState = "error";
        releaseStatus.textContent = "We couldn't check for a release (" + err.message + "). Reload the page to try again.";
      })
      .then(function () {
        if (!busy) describePhone();
        refresh();
      });

    return Promise.all([catalogReady, releaseReady]).then(renderCatalog);
  }

  if (typeof module !== "undefined" && module.exports) {
    module.exports = {
      pickNewestRelease: pickNewestRelease,
      loadNewestRelease: loadNewestRelease,
      testedDevice: testedDevice,
      makeFetchAsset: makeFetchAsset,
      start: start
    };
  } else if (document.querySelector("[data-mobile-installer]") && window.OSmundFastboot) {
    start(document, window);
  }
})();
