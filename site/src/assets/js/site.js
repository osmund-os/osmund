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

    var toggleBtns = document.querySelectorAll("[data-theme-toggle]");
    toggleBtns.forEach(function (btn) {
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
        next === "dark" ? "osmund-admiralty (Dark)" : "osmund-dover-chalk (Light)";
    }
  }

  // Sync labels with initial theme applied by <head> bootstrap script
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

  // Respect OS theme change only if user has not manually chosen a preference
  if (window.matchMedia) {
    var mq = window.matchMedia("(prefers-color-scheme: light)");
    var onSystemChange = function (e) {
      try {
        if (!localStorage.getItem(THEME_KEY)) {
          applyTheme(e.matches ? "light" : "dark", false);
        }
      } catch (_) {}
    };
    if (mq.addEventListener) {
      mq.addEventListener("change", onSystemChange);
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

  // Accessible tab groups (Hero OS Tabs + Download Unified OS Picker)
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
      if (focusTab) {
        tab.focus();
      }
    }

    tabs.forEach(function (tab, idx) {
      tab.addEventListener("click", function () {
        activate(tab, false);
      });
      tab.addEventListener("keydown", function (e) {
        if (e.key === "ArrowRight") {
          e.preventDefault();
          activate(tabs[(idx + 1) % tabs.length], true);
        } else if (e.key === "ArrowLeft") {
          e.preventDefault();
          activate(tabs[(idx - 1 + tabs.length) % tabs.length], true);
        } else if (e.key === "Home") {
          e.preventDefault();
          activate(tabs[0], true);
        } else if (e.key === "End") {
          e.preventDefault();
          activate(tabs[tabs.length - 1], true);
        }
      });
    });

    // Support URL hash selection on /download/#ubuntu-iso, #browser-demo, etc.
    if (window.location.hash) {
      var hashId = window.location.hash.slice(1);
      var match = tabs.find(function (t) {
        return t.getAttribute("data-hash") === hashId || t.getAttribute("aria-controls") === hashId;
      });
      if (match) {
        activate(match, false);
      }
    }
  });

  // Copy-to-clipboard buttons on code blocks
  document.querySelectorAll("[data-copy-target]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var target = document.getElementById(btn.getAttribute("data-copy-target"));
      if (!target) return;
      var text = target.textContent.trim();
      var done = function () {
        var orig = btn.textContent;
        btn.textContent = "Copied";
        setTimeout(function () {
          btn.textContent = orig;
        }, 1600);
      };
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(done).catch(done);
      } else {
        done();
      }
    });
  });

  // Interactive 2.5s Pre-Takeover Grace Countdown Simulator on /ai/
  var sim = document.querySelector("[data-grace-simulator]");
  if (sim) {
    var hud = sim.querySelector("[data-grace-hud]");
    var statusEl = sim.querySelector("[data-grace-status]");
    var timerEl = sim.querySelector("[data-grace-timer]");
    var barEl = sim.querySelector("[data-grace-bar]");
    var startBtn = sim.querySelector("[data-grace-start]");
    var stopBtn = sim.querySelector("[data-grace-stop]");

    var rafId = null;
    var active = false;
    var startedAt = 0;
    var lastEscAt = 0;
    var GRACE_MS = 2500;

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
      var pct = Math.min(100, (elapsed / GRACE_MS) * 100);
      timerEl.textContent = (remaining / 1000).toFixed(1) + "s";
      barEl.style.width = pct.toFixed(1) + "%";

      if (remaining <= 0) {
        active = false;
        hud.setAttribute("data-state", "armed");
        statusEl.textContent =
          "ARMED — Agent may act for 30s burst (move mouse or press Esc×2 anytime)";
        startBtn.disabled = false;
        return;
      }
      rafId = requestAnimationFrame(tick);
    }

    startBtn.addEventListener("click", function () {
      active = true;
      startedAt = performance.now();
      hud.setAttribute("data-state", "countdown");
      statusEl.textContent =
        "PRE-TAKEOVER GRACE — Move cursor inside HUD, press Esc×2, or click Stop";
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
