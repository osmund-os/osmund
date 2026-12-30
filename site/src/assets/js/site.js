/* Interactions for every page. No tracking. Only the light or dark choice is remembered. */
(function () {
  "use strict";

  var THEME_KEY = "osmund-theme";
  var root = document.documentElement;
  var all = function (sel, from) { return Array.prototype.slice.call((from || document).querySelectorAll(sel)); };

  /* Light and dark */
  function getTheme() { return root.getAttribute("data-theme") === "light" ? "light" : "dark"; }
  function applyTheme(theme, persist) {
    root.setAttribute("data-theme", theme);
    if (persist) { try { localStorage.setItem(THEME_KEY, theme); } catch (_) {} }
    all("[data-theme-toggle]").forEach(function (b) {
      b.setAttribute("aria-label", theme === "dark" ? "Switch to White Cliffs, the light theme" : "Switch to Admiralty, the dark theme");
    });
  }
  applyTheme(getTheme(), false);
  all("[data-theme-toggle]").forEach(function (b) {
    b.addEventListener("click", function () { applyTheme(getTheme() === "dark" ? "light" : "dark", true); });
  });
  matchMedia("(prefers-color-scheme: light)").addEventListener("change", function (e) {
    var saved = null;
    try { saved = localStorage.getItem(THEME_KEY); } catch (_) {}
    if (!saved) applyTheme(e.matches ? "light" : "dark", false);
  });

  /* Menu on small screens */
  var top = document.querySelector(".top"), menu = top.querySelector(".menu");
  function openMenu(on) {
    top.classList.toggle("open", on);
    menu.setAttribute("aria-expanded", String(on));
  }
  menu.addEventListener("click", function () { openMenu(!top.classList.contains("open")); });
  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && top.classList.contains("open")) { openMenu(false); menu.focus(); }
  });
  document.addEventListener("click", function (e) {
    if (!top.contains(e.target) || e.target.closest(".links a")) openMenu(false);
  });

  function press(group, on) {
    all("button", group).forEach(function (b) { b.setAttribute("aria-pressed", String(b === on)); });
  }

  /* Run something once, when its section arrives. With reduced motion it is simply already done. */
  function arrive(el, now, later) {
    if (!el || matchMedia("(prefers-reduced-motion: reduce)").matches || !("IntersectionObserver" in window)) return;
    now();
    new IntersectionObserver(function (es, io) {
      if (!es[0].isIntersecting) return;
      io.disconnect();
      later();
    }, { threshold: 0.45 }).observe(el);
  }

  /* The desktop on the home page: colour schemes, layouts and tiling windows */
  var SCHEMES = {
    "osmund-admiralty": ["#040b1c", "#f8fafc", "#c8102e", "#3b82f6", "#1e3e82"],
    "osmund-dover-chalk": ["#f7f5f0", "#0d1b2a", "#c8102e", "#2e5e4e", "#d8d2c5"],
    "obsidian": ["#0b0e14", "#edf2f7", "#3b6dff", "#c8f560", "#263145"],
    "rust-horizon": ["#0b0d13", "#f3efe9", "#f97316", "#60a5fa", "#2c3140"],
    "shibuya-rain": ["#0b0e1a", "#e8ecf8", "#f43f5e", "#2dd4bf", "#2b3454"],
    "acid-bauhaus": ["#0f1115", "#f3f4f6", "#3354f5", "#c8f560", "#2c323d"],
    "aurora-code": ["#0a1018", "#e8f2fa", "#2dd4bf", "#3b82f6", "#22364d"]
  };
  var stage = document.querySelector("[data-stage]");
  if (stage) {
    var schemes = document.querySelector("[data-schemes]");
    var pickScheme = function (b) {
      var id = b.dataset.scheme;
      press(schemes, b);
      ["bg", "fg", "a", "b", "line"].forEach(function (k, i) { stage.style.setProperty("--t-" + k, SCHEMES[id][i]); });
      var next = stage.querySelector('.wall[data-id="' + id + '"]');
      if (!next) {
        next = new Image();
        next.className = "wall"; next.alt = ""; next.dataset.id = id;
        next.src = "/assets/img/wallpapers/" + id + ".webp";
        stage.prepend(next);
      }
      next.decode().catch(function () {}).then(function () {
        if (b.getAttribute("aria-pressed") !== "true") return;
        all(".wall", stage).forEach(function (w) { w.classList.toggle("on", w === next); });
      });
    };
    all("button", schemes).forEach(function (b) {
      b.addEventListener("click", function () { pickScheme(b); });
    });
    if (getTheme() === "light") pickScheme(schemes.querySelector('[data-scheme="osmund-dover-chalk"]'));

    var layouts = document.querySelector("[data-layouts]");
    all("button", layouts).forEach(function (b) {
      b.addEventListener("click", function () { press(layouts, b); stage.dataset.layout = b.dataset.setLayout; });
    });

    var L = [[[0, 0, 100, 100]], [[0, 0, 49.4, 100], [50.6, 0, 49.4, 100]],
      [[0, 0, 49.4, 100], [50.6, 0, 49.4, 48.6], [50.6, 51.4, 49.4, 48.6]],
      [[0, 0, 49.4, 48.6], [50.6, 0, 49.4, 48.6], [50.6, 51.4, 49.4, 48.6], [0, 51.4, 49.4, 48.6]]];
    var wins = all(".win", stage), n = 3, touched = false;
    var more = document.querySelector("[data-win=open]"), less = document.querySelector("[data-win=close]");
    var tile = function () {
      wins.forEach(function (w, i) {
        var p = L[n - 1][i] || L[3][i];
        ["left", "top", "width", "height"].forEach(function (k, j) { w.style[k] = p[j] + "%"; });
        w.classList.toggle("on", i < n);
        w.classList.toggle("last", i === n - 1);
      });
      more.disabled = n === 4; less.disabled = n === 1;
    };
    more.addEventListener("click", function () { touched = true; n = Math.min(4, n + 1); tile(); });
    less.addEventListener("click", function () { touched = true; n = Math.max(1, n - 1); tile(); });
    tile();
    arrive(stage, function () { n = 1; tile(); }, function () {
      [2, 3].forEach(function (k, i) { setTimeout(function () { if (!touched) { n = k; tile(); } }, 450 + i * 750); });
    });
  }

  /* Memory ring: 1.2 GB is OSmund, the rest is yours. */
  var dial = document.querySelector("[data-dial]");
  if (dial) {
    var c = dial.querySelectorAll("circle"), mem = document.querySelector("[data-mem]");
    all("button", mem).forEach(function (b) {
      b.addEventListener("click", function () {
        var gb = Number(b.dataset.gb), os = 120 / gb, left = (gb - 1.2).toFixed(1) + " GB";
        press(mem, b);
        c[0].setAttribute("stroke-dasharray", (91 - os) + " 100");
        c[0].setAttribute("transform", "rotate(" + (-90 + (os + 4.5) * 3.6) + " 100 100)");
        c[1].setAttribute("stroke-dasharray", os + " " + (100 - os));
        dial.querySelector("strong").textContent = left;
        dial.querySelector("svg").setAttribute("aria-label", "OSmund 1.2 GB, " + left + " left of " + gb + " GB");
      });
    });
    arrive(dial, function () { c[0].setAttribute("stroke-dasharray", "0.01 100"); }, function () {
      mem.querySelector('[aria-pressed="true"]').click();
    });
  }

  /* Download tabs */
  all("[data-tabs]").forEach(function (group) {
    var tabs = all('[role="tab"]', group);
    var panels = tabs.map(function (t) { return document.getElementById(t.getAttribute("aria-controls")); });
    function activate(tab, focus) {
      tabs.forEach(function (t, i) {
        var on = t === tab;
        t.setAttribute("aria-selected", String(on));
        t.tabIndex = on ? 0 : -1;
        panels[i].hidden = !on;
      });
      if (focus) tab.focus();
    }
    function byHash(hash) {
      return hash && tabs.find(function (t) { return t.dataset.hash.split(",").indexOf(hash) !== -1; });
    }
    tabs.forEach(function (tab, i) {
      tab.addEventListener("click", function () { activate(tab, false); });
      tab.addEventListener("keydown", function (e) {
        var last = tabs.length - 1;
        var j = { ArrowRight: i === last ? 0 : i + 1, ArrowLeft: i ? i - 1 : last, Home: 0, End: last }[e.key];
        if (j === undefined) return;
        e.preventDefault();
        activate(tabs[j], true);
      });
    });
    function fromHash() {
      var hash = location.hash.slice(1), tab = byHash(hash), el = document.getElementById(hash);
      if (!tab) return false;
      activate(tab, false);
      if (el) el.scrollIntoView();
      return true;
    }
    window.addEventListener("hashchange", fromHash);
    if (!fromHash()) {
      var ua = navigator.userAgent;
      var guess = byHash(/Android/i.test(ua) ? "mobile" : /Windows/i.test(ua) ? "windows" : "linux");
      if (guess) activate(guess, false);
    }
  });

  /* Point the Windows button at the newest installer. If GitHub can't be reached, the link in the page still works. */
  var installer = document.querySelector("[data-windows-installer]");
  if (installer) {
    fetch("https://api.github.com/repos/osmund-os/osmund/releases?per_page=30", { headers: { Accept: "application/vnd.github+json" } })
      .then(function (r) { return r.ok ? r.json() : []; })
      .then(function (list) {
        var release = list.find(function (r) { return /^windows-v/.test(r.tag_name) && !r.draft && !r.prerelease; });
        var file = release && release.assets.find(function (a) { return /-x64\.exe$/.test(a.name); });
        if (!file) return;
        installer.href = file.browser_download_url;
        document.querySelector("[data-windows-version]").textContent = release.tag_name.replace("windows-v", "");
      })
      .catch(function () {});
  }

  /* Copy buttons */
  all("[data-copy-target]").forEach(function (b) {
    b.addEventListener("click", function () {
      navigator.clipboard.writeText(document.getElementById(b.dataset.copyTarget).textContent.trim()).then(function () {
        b.textContent = "Copied";
        setTimeout(function () { b.textContent = "Copy"; }, 1600);
      }, function () {});
    });
  });

  /* The 2.5 second takeover countdown on the AI page */
  var sim = document.querySelector("[data-grace-simulator]");
  if (sim) {
    var part = function (name) { return sim.querySelector("[data-grace-" + name + "]"); };
    var hud = part("hud"), startBtn = part("start"), GRACE_MS = 2500;
    var running = false, startedAt = 0, lastEsc = 0;
    var show = function (state, text, left) {
      hud.dataset.state = state;
      part("status").textContent = text;
      part("timer").textContent = (left / 1000).toFixed(1) + "s";
      part("bar").style.width = (state === "idle" || state === "aborted" ? 0 : 100 - left / GRACE_MS * 100) + "%";
      startBtn.disabled = state === "countdown";
    };
    var stop = function (why) { running = false; show("aborted", "Stopped: " + why + ". The AI never touched anything.", 0); };
    var tick = function (now) {
      if (!running) return;
      var left = Math.max(0, GRACE_MS - (now - startedAt));
      if (left) {
        show("countdown", "The AI wants to take over. Move your mouse over this box, press Escape twice, or press Stop.", left);
        requestAnimationFrame(tick);
      } else {
        running = false;
        show("armed", "The AI can use the computer now. Moving the mouse or pressing Escape twice still stops it.", 0);
      }
    };
    startBtn.addEventListener("click", function () { running = true; startedAt = performance.now(); requestAnimationFrame(tick); });
    part("stop").addEventListener("click", function () {
      if (running || hud.dataset.state === "armed") stop("you pressed Stop");
      else show("idle", "Nothing is running.", GRACE_MS);
    });
    hud.addEventListener("mousemove", function () {
      if (running && performance.now() - startedAt > 260 || hud.dataset.state === "armed") stop("you moved the mouse");
    });
    document.addEventListener("keydown", function (e) {
      if (e.key !== "Escape") return;
      var now = performance.now();
      if (now - lastEsc < 650 && (running || hud.dataset.state === "armed")) stop("you pressed Escape twice");
      lastEsc = now;
    });
  }
})();
