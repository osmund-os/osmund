/* OSmund interactive behaviours — zero dependencies, zero telemetry */
(function () {
  "use strict";

  var THEME_KEY = "osmund-theme";
  var root = document.documentElement;

  function getTheme() {
    return root.getAttribute("data-theme") === "light" ? "light" : "dark";
  }

  function applyTheme(theme, persist) {
    var next = theme === "light" ? "light" : "dark";
    root.setAttribute("data-theme", next);
    if (persist) {
      try {
        localStorage.setItem(THEME_KEY, next);
      } catch (_) {}
    }

    document.querySelectorAll("[data-theme-toggle]").forEach(function (btn) {
      var label = btn.querySelector("[data-theme-label]");
      if (label) {
        label.textContent = next === "dark" ? "Admiralty Dark" : "White Cliffs";
      }
      btn.setAttribute(
        "aria-label",
        next === "dark"
          ? "Switch to White Cliffs of Dover Light theme"
          : "Switch to OSmund Admiralty Dark theme"
      );
      btn.setAttribute("aria-pressed", String(next === "light"));
    });

    document.querySelectorAll("[data-set-theme]").forEach(function (btn) {
      btn.setAttribute(
        "aria-pressed",
        String(btn.getAttribute("data-set-theme") === next)
      );
    });

    var previewStatus = document.querySelector("[data-preview-theme-name]");
    if (previewStatus) {
      previewStatus.textContent =
        next === "dark" ? "osmund-liquid-glass (Dark)" : "osmund-liquid-glass-light";
    }
  }

  applyTheme(getTheme(), false);

  document.querySelectorAll("[data-theme-toggle]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      applyTheme(getTheme() === "dark" ? "light" : "dark", true);
    });
  });

  document.querySelectorAll("[data-set-theme]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      applyTheme(btn.getAttribute("data-set-theme"), true);
    });
  });

  if (window.matchMedia) {
    var mq = window.matchMedia("(prefers-color-scheme: light)");
    if (mq.addEventListener) {
      mq.addEventListener("change", function (e) {
        try {
          if (!localStorage.getItem(THEME_KEY)) {
            applyTheme(e.matches ? "light" : "dark", false);
          }
        } catch (_) {}
      });
    }
  }

  // Mobile navigation drawer
  var menuBtn = document.querySelector("[data-mobile-menu-toggle]");
  var drawer = document.getElementById("mobile-nav-drawer");
  if (menuBtn && drawer) {
    menuBtn.addEventListener("click", function () {
      var expanded = menuBtn.getAttribute("aria-expanded") === "true";
      menuBtn.setAttribute("aria-expanded", String(!expanded));
      drawer.classList.toggle("is-open", !expanded);
    });
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape" && drawer.classList.contains("is-open")) {
        menuBtn.setAttribute("aria-expanded", "false");
        drawer.classList.remove("is-open");
        menuBtn.focus();
      }
    });
  }

  // Live Zero-Bloat Declarative Layout Previewer
  var LAYOUT_SPECS = {
    osmund: "bar=top(24px) · dock=bottom-pill · launcher=spotlight · gaps=6px · 38ms hot-reload",
    "windows-11": "bar=bottom(48px centered Start) · dock=hidden · snap=freedom · 1:1 Windows 11 · 41ms",
    omarchy: "bar=top(24px) · dock=hidden · layout=dwindle · titlebars=none · keyboard-first · 34ms",
    ubuntu: "bar=top(24px) · dock=left-rail · launcher=start-left · familiar Ubuntu feel · 39ms",
    macos: "bar=top(24px) · dock=bottom-pill · buttons=left-dots · Spotlight · 37ms"
  };

  document.querySelectorAll("[data-layout-switcher]").forEach(function (wrap) {
    var frame = document.querySelector("[data-layout-frame]");
    var readout = document.querySelector("[data-layout-readout]");
    var buttons = wrap.querySelectorAll("[data-set-layout]");
    if (!frame || !buttons.length) return;

    buttons.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var id = btn.getAttribute("data-set-layout") || "osmund";
        frame.setAttribute("data-layout", id);
        buttons.forEach(function (b) {
          b.setAttribute("aria-pressed", String(b === btn));
        });
        if (readout && LAYOUT_SPECS[id]) {
          readout.textContent =
            "$ osmund layout set " + id + "\n" +
            "Config    ~/.config/osmund/current/layout.json (0 extra packages)\n" +
            "Profile   " + LAYOUT_SPECS[id] + "\n" +
            "Engine    Pure-Bloodlang osmund-shell + osmund-wm (Apple Liquid Glass)\n" +
            "AI / Sec  0% idle local AI · 2.5s MCP grace · CE+ v3.3.1 PASS";
        }
      });
    });
  });

  // Accessible tab groups (Hero 5-Platform Stage + Download Hub)
  document.querySelectorAll("[data-tabs]").forEach(function (group) {
    var tabs = Array.prototype.slice.call(group.querySelectorAll('[role="tab"]'));
    var panels = tabs
      .map(function (t) {
        return document.getElementById(t.getAttribute("aria-controls"));
      })
      .filter(Boolean);

    function activate(tab, focusTab) {
      tabs.forEach(function (t, i) {
        var selected = t === tab;
        t.setAttribute("aria-selected", String(selected));
        t.setAttribute("tabindex", selected ? "0" : "-1");
        if (panels[i]) {
          panels[i].hidden = !selected;
        }
      });
      if (focusTab) tab.focus();
    }

    tabs.forEach(function (tab, idx) {
      tab.addEventListener("click", function () { activate(tab, false); });
      tab.addEventListener("keydown", function (e) {
        if (e.key === "ArrowRight") { e.preventDefault(); activate(tabs[(idx + 1) % tabs.length], true); }
        else if (e.key === "ArrowLeft") { e.preventDefault(); activate(tabs[(idx - 1 + tabs.length) % tabs.length], true); }
        else if (e.key === "Home") { e.preventDefault(); activate(tabs[0], true); }
        else if (e.key === "End") { e.preventDefault(); activate(tabs[tabs.length - 1], true); }
      });
    });

    var hashId = window.location.hash ? window.location.hash.slice(1) : "";
    if (hashId) {
      var match = tabs.find(function (t) {
        var aliases = (t.getAttribute("data-hash") || "").split(",");
        return aliases.indexOf(hashId) !== -1 || t.getAttribute("aria-controls") === hashId;
      });
      if (match) activate(match, false);
    } else if (group.hasAttribute("data-autodetect-os")) {
      var ua = (navigator.userAgent || "").toLowerCase();
      var targetHash = "";
      var label = "";
      if (ua.indexOf("android") !== -1) { targetHash = "mobile-install"; label = "Android Phone detected — OSmund Mobile is Coming Soon (preview roadmap & WebUSB dry-run)."; }
      else if (ua.indexOf("windows") !== -1) { targetHash = "windows-installer"; label = "Windows detected — Explorer-free Windows 11 installer selected."; }
      else if (ua.indexOf("linux") !== -1) { targetHash = "ubuntu-iso"; label = "Linux detected — Ubuntu 26.04 LTS ISO & signed APT selected."; }
      var banner = document.querySelector("[data-os-detect-msg]");
      if (banner && label) banner.textContent = label;
      if (targetHash) {
        var autoTab = tabs.find(function (t) { return (t.getAttribute("data-hash") || "").indexOf(targetHash) !== -1; });
        if (autoTab) activate(autoTab, false);
      }
    }
  });

  // Live GitHub Releases badge enrichment on /download/ (graceful static fallback)
  var relBox = document.querySelector("[data-live-releases]");
  if (relBox && window.fetch) {
    fetch("https://api.github.com/repos/osmund-os/osmund/releases?per_page=15", {
      headers: { Accept: "application/vnd.github+json" }
    })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (list) {
        if (!Array.isArray(list)) return;
        var map = {
          linux: list.find(function (r) { return /^v\d/.test(r.tag_name || ""); }),
          windows: list.find(function (r) { return /^windows-v/.test(r.tag_name || ""); }),
          mobile: list.find(function (r) { return /^mobile-v/.test(r.tag_name || ""); })
        };
        Object.keys(map).forEach(function (k) {
          var el = relBox.querySelector('[data-release-tag="' + k + '"]');
          if (el && map[k]) {
            el.textContent = map[k].tag_name;
            if (el.tagName === "A") el.href = map[k].html_url;
          }
        });
      })
      .catch(function () {});
  }

  // Copy-to-clipboard buttons
  document.querySelectorAll("[data-copy-target]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var target = document.getElementById(btn.getAttribute("data-copy-target"));
      if (!target) return;
      var text = target.textContent.trim();
      var done = function () {
        var orig = btn.textContent;
        btn.textContent = "Copied";
        setTimeout(function () { btn.textContent = orig; }, 1600);
      };
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(done).catch(done);
      } else {
        done();
      }
    });
  });

  // Interactive 2.5s Pre-Takeover Grace Simulator on /ai/
  var sim = document.querySelector("[data-grace-simulator]");
  if (sim) {
    var hud = sim.querySelector("[data-grace-hud]");
    var statusEl = sim.querySelector("[data-grace-status]");
    var timerEl = sim.querySelector("[data-grace-timer]");
    var barEl = sim.querySelector("[data-grace-bar]");
    var startBtn = sim.querySelector("[data-grace-start]");
    var stopBtn = sim.querySelector("[data-grace-stop]");
    var rafId = null, active = false, startedAt = 0, lastEscAt = 0, GRACE_MS = 2500;

    function abortSim(reason) {
      if (!active) return;
      active = false;
      if (rafId) cancelAnimationFrame(rafId);
      hud.setAttribute("data-state", "aborted");
      statusEl.textContent = "ABORTED — " + reason + " (TakeoverGate disarmed)";
      timerEl.textContent = "0.0s";
      barEl.style.width = "0%";
      startBtn.disabled = false;
    }

    function tick(now) {
      if (!active) return;
      var elapsed = now - startedAt;
      var remaining = Math.max(0, GRACE_MS - elapsed);
      timerEl.textContent = (remaining / 1000).toFixed(1) + "s";
      barEl.style.width = Math.min(100, (elapsed / GRACE_MS) * 100).toFixed(1) + "%";
      if (remaining <= 0) {
        active = false;
        hud.setAttribute("data-state", "armed");
        statusEl.textContent = "ARMED — Agent may act for 30s burst (move mouse or press Esc×2 anytime)";
        startBtn.disabled = false;
        return;
      }
      rafId = requestAnimationFrame(tick);
    }

    startBtn.addEventListener("click", function () {
      active = true;
      startedAt = performance.now();
      hud.setAttribute("data-state", "countdown");
      statusEl.textContent = "PRE-TAKEOVER GRACE — Move cursor inside HUD, press Esc×2, or click Stop";
      startBtn.disabled = true;
      rafId = requestAnimationFrame(tick);
    });

    stopBtn.addEventListener("click", function () {
      if (active || hud.getAttribute("data-state") === "armed") {
        active = true;
        abortSim("CancelReason::HudStopClicked");
      } else {
        hud.setAttribute("data-state", "idle");
        statusEl.textContent = "IDLE — Local AI sleeping at 0% GPU/CPU";
        timerEl.textContent = "2.5s";
        barEl.style.width = "0%";
      }
    });

    hud.addEventListener("mousemove", function () {
      if (active && performance.now() - startedAt > 260) {
        abortSim("CancelReason::MouseMoved (mouse-yank override)");
      }
    });

    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape") {
        var now = performance.now();
        if (now - lastEscAt < 650 && (active || hud.getAttribute("data-state") === "armed")) {
          active = true;
          abortSim("CancelReason::EscapeDoublePress (Esc×2 kill switch)");
        }
        lastEscAt = now;
      }
    });
  }
})();
