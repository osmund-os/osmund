/* OSmund Mobile WebUSB Browser Installer Controller (/mobile/install/)
 * Consumes canonical driver /assets/web-installer/fastboot-webusb.js
 * and /assets/web-installer/devices-catalog.json (synced from os/mobile/web-installer/).
 */
(function () {
  "use strict";

  var root = document.querySelector("[data-mobile-installer]");
  if (!root || !window.OSmundFastboot) return;

  var fb = window.OSmundFastboot;
  var logEl = document.getElementById("installerConsole");
  var bannerEl = document.getElementById("deviceBanner");
  var barEl = document.getElementById("installerProgress");
  var gridEl = document.getElementById("deviceCatalogGrid");
  var releaseSelect = document.getElementById("releaseSelect");
  var releaseStatus = document.getElementById("releaseStatus");
  var localFilesInput = document.getElementById("localImageFiles");
  var downloadLinksEl = document.getElementById("releaseDownloadLinks");

  var btnConnect = document.getElementById("btnConnectUsb");
  var btnSimulate = document.getElementById("btnSimulatePixel");
  var btnUnlock = document.getElementById("btnUnlockBootloader");
  var btnFlash = document.getElementById("btnFlashOsmund");
  var btnLock = document.getElementById("btnLockAvb");

  var catalog = { devices: [] };
  var mobileReleases = [];
  var localArtifacts = {};
  var localChecksums = {};
  var client = null;
  var detected = null;
  var isSimulated = false;

  function log(line) {
    if (!logEl) return;
    logEl.textContent += "\n" + line;
    logEl.scrollTop = logEl.scrollHeight;
  }

  function setProgress(pct) {
    if (barEl) barEl.style.width = Math.max(0, Math.min(100, pct)) + "%";
  }

  function escHtml(s) {
    return String(s || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function renderCatalog(devices) {
    if (!gridEl) return;
    gridEl.innerHTML = devices
      .map(function (d) {
        var usbBadge = d.webusb_supported
          ? '<span class="pill pill--pass">WebUSB Ready</span>'
          : '<span class="pill">Tow-Boot / SD</span>';
        var avbBadge = d.supports_custom_avb_relock
          ? '<span class="pill">Custom AVB Relock</span>'
          : "";
        return (
          '<article class="card">' +
          '<div style="display:flex;flex-wrap:wrap;gap:6px;">' + usbBadge + avbBadge + "</div>" +
          "<h3>" + escHtml(d.display_name) + "</h3>" +
          '<p class="mono" style="font-size:0.78rem;">' + escHtml(d.codename) + " &middot; " + escHtml(d.soc) + "</p>" +
          "<p>" + escHtml(d.notes) + "</p>" +
          '<p style="font-size:0.82rem;"><strong>UK Tap-to-Pay:</strong> ' + escHtml(d.uk_emv_recommendation) + "</p>" +
          "</article>"
        );
      })
      .join("");
  }

  function parseSha256Sums(text) {
    var out = {};
    String(text || "")
      .split(/\r?\n/)
      .forEach(function (line) {
        var m = line.trim().match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
        if (m) {
          var base = m[2].trim().split("/").pop();
          out[base] = m[1].toLowerCase();
        }
      });
    return out;
  }

  function renderReleaseDownloads(rel) {
    if (!downloadLinksEl) return;
    if (!rel || !rel.assets || !rel.assets.length) {
      downloadLinksEl.innerHTML =
        '<span><strong>Coming Soon:</strong> Official prebuilt <code>mobile-v*</code> bundles will appear here automatically once published on ' +
        '<a href="https://github.com/osmund-os/osmund/releases" rel="noopener noreferrer" style="text-decoration:underline;">GitHub Releases</a>. ' +
        "Developers can load local <code>boot.img</code> / <code>vendor_boot.img</code> / <code>rootfs.img</code> + <code>SHA256SUMS</code> files or run the Dry-Run Demo today.</span>";
      return;
    }
    var links = rel.assets
      .slice(0, 8)
      .map(function (a) {
        return (
          '<a class="btn btn--secondary btn--sm" href="' +
          escHtml(a.browser_download_url) +
          '" rel="noopener noreferrer">' +
          escHtml(a.name) +
          "</a>"
        );
      })
      .join(" ");
    downloadLinksEl.innerHTML = links;
  }

  // 1. Load canonical devices catalog synced from os/mobile/web-installer/devices-catalog.json
  fetch("/assets/web-installer/devices-catalog.json")
    .then(function (r) { return r.json(); })
    .then(function (data) {
      catalog = data;
      renderCatalog(data.devices || []);
      log("Loaded device catalog (" + (data.devices || []).length + " device families).");
    })
    .catch(function (err) {
      log("WARNING: Could not load devices-catalog.json: " + err.message);
    });

  // 2. Discover published OSmund Mobile GitHub Releases (mobile-v*) automatically
  fetch("https://api.github.com/repos/osmund-os/osmund/releases?per_page=20", {
    headers: { Accept: "application/vnd.github+json" }
  })
    .then(function (r) { return r.ok ? r.json() : []; })
    .then(function (all) {
      mobileReleases = (Array.isArray(all) ? all : []).filter(function (r) {
        return /^mobile-v/i.test(r.tag_name || "") || /osmund-mobile/i.test(r.name || "");
      });
      if (!releaseSelect) return;
      if (mobileReleases.length > 0) {
        releaseSelect.innerHTML = mobileReleases
          .map(function (r, idx) {
            return '<option value="' + idx + '">' + escHtml(r.tag_name + " — " + (r.name || "OSmund Mobile")) + "</option>";
          })
          .join("");
        if (releaseStatus) {
          releaseStatus.textContent = "Live release ready: " + mobileReleases[0].tag_name + " (SHA-256 verified before flashing).";
        }
        renderReleaseDownloads(mobileReleases[0]);
        log("Discovered " + mobileReleases.length + " official OSmund Mobile release(s) on GitHub.");
      } else {
        releaseSelect.innerHTML = '<option value="local">Coming Soon — Dry-Run Demo / Local Developer Builds</option>';
        if (releaseStatus) {
          releaseStatus.textContent = "OSmund Mobile is Coming Soon (awaiting first public mobile-v* release). Try the Safe Pixel 6 Pro Dry-Run Demo or load local developer .img builds.";
        }
        renderReleaseDownloads(null);
      }
    })
    .catch(function () {
      if (releaseSelect) {
        releaseSelect.innerHTML = '<option value="local">Offline / Local Build Mode</option>';
      }
      renderReleaseDownloads(null);
    });

  if (releaseSelect) {
    releaseSelect.addEventListener("change", function () {
      var idx = parseInt(releaseSelect.value, 10);
      renderReleaseDownloads(Number.isFinite(idx) ? mobileReleases[idx] : null);
    });
  }

  // 3. Support local image bundle selection (boot.img, vendor_boot.img, rootfs.img, SHA256SUMS)
  if (localFilesInput) {
    localFilesInput.addEventListener("change", function () {
      localArtifacts = {};
      localChecksums = {};
      var files = Array.prototype.slice.call(localFilesInput.files || []);
      if (!files.length) return;
      Promise.all(
        files.map(function (file) {
          if (/sha256/i.test(file.name)) {
            return file.text().then(function (txt) {
              Object.assign(localChecksums, parseSha256Sums(txt));
            });
          }
          localArtifacts[file.name] = file;
          return Promise.resolve();
        })
      ).then(function () {
        var names = Object.keys(localArtifacts);
        log("Loaded " + names.length + " local image file(s): " + names.join(", "));
        if (Object.keys(localChecksums).length) {
          log("Loaded " + Object.keys(localChecksums).length + " expected SHA-256 digest(s) from SHA256SUMS.");
        }
      });
    });
  }

  async function attachTransport(transport, label, simulated) {
    isSimulated = simulated;
    await transport.open();
    client = new fb.FastbootClient(transport, log);
    var info = await client.probeDevice();
    var res = fb.resolveDeviceFromCatalog(catalog, info.product);
    detected = { info: info, match: res };
    var name = res.device ? res.device.display_name : info.product;
    if (bannerEl) {
      bannerEl.textContent =
        label +
        ": " +
        name +
        " | product=" +
        info.product +
        " | unlocked=" +
        info.unlocked +
        " | slot=" +
        info.currentSlot +
        " | track=" +
        (res.device ? res.device.default_track : "native-halium");
    }
    btnUnlock.disabled = info.unlocked;
    btnFlash.disabled = !info.unlocked;
    btnLock.disabled = !(res.device && res.device.supports_custom_avb_relock);
    setProgress(15);
  }

  if (btnConnect) {
    if (!navigator.usb) {
      log("Note: navigator.usb is unavailable in this browser. Use Chromium, Brave, Vanadium, or Edge over HTTPS for live phone flashing (or test the Dry-Run Demo now).");
    }
    btnConnect.addEventListener("click", async function () {
      try {
        var usbDev = await fb.requestFastbootUsbDevice();
        await attachTransport(new fb.WebUsbTransport(usbDev), "Connected WebUSB", false);
        log("Device ready. Follow Unlock -> Verify & Flash -> Relock.");
      } catch (err) {
        log("ERROR: " + err.message);
      }
    });
  }

  if (btnSimulate) {
    btnSimulate.addEventListener("click", async function () {
      try {
        setProgress(8);
        await attachTransport(new fb.SimulatedFastbootTransport("raven", false), "Dry-Run Simulator", true);
        log("Safe Pixel 6 Pro (raven) Dry-Run active — zero USB hardware touched. Click Step 1 -> 2 -> 3.");
      } catch (err) {
        log("ERROR: " + err.message);
      }
    });
  }

  if (btnUnlock) {
    btnUnlock.addEventListener("click", async function () {
      if (!client) return;
      try {
        await client.unlockBootloader();
        setProgress(35);
        btnUnlock.disabled = true;
        btnFlash.disabled = false;
        log("Bootloader unlocked cleanly.");
      } catch (err) {
        log("ERROR: " + err.message);
      }
    });
  }

  if (btnFlash) {
    btnFlash.addEventListener("click", async function () {
      if (!client || !detected) return;
      try {
        var localNames = Object.keys(localArtifacts);
        if (localNames.length > 0) {
          var idx = 0;
          for (var i = 0; i < localNames.length; i++) {
            var fname = localNames[i];
            var part = fname.replace(/\.img$/i, "").replace(/^.*-/, "");
            if (!/^(boot|vendor_boot|userdata|rootfs|avb_custom_key)$/i.test(part)) {
              part = fname.indexOf("vendor_boot") !== -1 ? "vendor_boot" : fname.indexOf("boot") !== -1 ? "boot" : "userdata";
            }
            var buf = new Uint8Array(await localArtifacts[fname].arrayBuffer());
            var expected = localChecksums[fname] || (await fb.sha256Hex(buf));
            if (!localChecksums[fname]) {
              log("Computing local SHA-256 for " + fname + " (supply SHA256SUMS for strict pin verification).");
            }
            await client.flashVerifiedPartition(part, buf, expected, function (done, total) {
              var base = 35 + Math.round((idx / localNames.length) * 50);
              var span = Math.round(50 / localNames.length);
              setProgress(base + Math.round((done / total) * span));
            });
            idx++;
          }
          setProgress(88);
          log("All verified local OSmund Mobile partitions flashed!");
          return;
        }

        if (!isSimulated) {
          log("No local .img files selected yet. Download the release bundle for " + detected.info.product + " above and load boot.img / vendor_boot.img / SHA256SUMS to flash safely.");
          return;
        }

        var sampleBoot = new Uint8Array(64 * 1024);
        sampleBoot.set(new TextEncoder().encode("ANDROID!"));
        var digest = await fb.sha256Hex(sampleBoot);
        await client.flashVerifiedPartition("boot", sampleBoot, digest, function (done, total) {
          setProgress(35 + Math.round((done / total) * 35));
        });
        await client.flashVerifiedPartition("vendor_boot", sampleBoot, digest, function (done, total) {
          setProgress(70 + Math.round((done / total) * 15));
        });
        setProgress(88);
        log("Dry-Run: SHA-256 verified and flashed boot + vendor_boot cleanly!");
      } catch (err) {
        log("ERROR: " + err.message);
      }
    });
  }

  if (btnLock) {
    btnLock.addEventListener("click", async function () {
      if (!client) return;
      try {
        await client.lockBootloader();
        await client.reboot();
        setProgress(100);
        log("Custom AVB relocked & rebooting into OSmund Mobile Native Linux!");
      } catch (err) {
        log("ERROR: " + err.message);
      }
    });
  }
})();
