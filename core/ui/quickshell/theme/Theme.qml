pragma Singleton

import Quickshell
import Quickshell.Io
import QtQuick

// OSmund design tokens: one source of truth for every shell surface.
// Colours hot-reload from ~/.config/osmund/current/shell.json (with ~/.config/obuntu fallback).
Singleton {
    id: t

    // Canonical fallback tokens match `osmund-admiralty` in `core/themes/manifest.json`.
    property var c: ({
        bg: "#040b1c",
        surface: "#06132e",
        fg: "#f8fafc",
        muted: "#94a3b8",
        accent: "#c8102e",
        accent2: "#012169",
        border: "#1e3e82",
        red: "#c8102e",
        green: "#22c55e",
        yellow: "#d97706",
        cyan: "#3b82f6"
    })
    property bool dark: true

    // OSmund Mobile runs this same shell with OSMUND_FORM=phone. The form only makes the shared tokens
    // below touch-sized and panels as wide as the screen; colours, fonts and shapes are the desktop's.
    readonly property bool phone: Quickshell.env("OSMUND_FORM") === "phone"
    readonly property int phonePanelW: (t.phone && Quickshell.screens.length ? Quickshell.screens[0].width : 480) - 16
    readonly property string brandDir: Quickshell.env("OSMUND_BRAND_DIR") || "/usr/share/osmund/brand"
    // Active theme ID + optional theme wallpaper (from shell.json) + user custom image (from appearance.json).
    // All 33 OSmund desktop themes and any user-selected image work natively on phone & tablet.
    property string themeId: "osmund-admiralty"
    property string themeWallpaper: ""
    property string customWallpaper: ""
    function _fileUrl(p) {
        if (!p) return "";
        return (p.startsWith("file://") || p.startsWith("http://") || p.startsWith("https://")) ? p : ("file://" + p);
    }
    readonly property string phoneWallpaper: t.customWallpaper !== "" ? t._fileUrl(t.customWallpaper)
        : t.themeWallpaper !== "" ? t._fileUrl(t.themeWallpaper)
        : t.styled ? ("file://" + t.brandDir + "/wallpapers/phone-" + t.phoneId + (t.dark ? "-dark.png" : "-light.png"))
        : ("file://" + t.brandDir + "/wallpapers/" + (t.dark ? "osmund-admiralty-phone.png" : "osmund-dover-chalk-phone.png"))
    // The two looks a phone starts with, from `core/themes/manifest.json` (a theme in shell.json still wins)
    readonly property var admiralty: ({
        bg: "#040b1c", surface: "#06132e", fg: "#f8fafc", muted: "#94a3b8", accent: "#c8102e", accent2: "#012169",
        border: "#1e3e82", red: "#c8102e", green: "#22c55e", yellow: "#d97706", cyan: "#3b82f6"
    })
    readonly property var doverChalk: ({
        bg: "#f7f5f0", surface: "#efece4", fg: "#0d1b2a", muted: "#4b5b6b", accent: "#c8102e", accent2: "#012169",
        border: "#d8d2c5", red: "#c8102e", green: "#2e5e4e", yellow: "#9a6b20", cyan: "#2b5f75"
    })
    property bool awake: true          // false while a phone's screen is dark: nothing blinks or counts then
    // Milliseconds until just after the next minute begins, at most 20 s, for clocks that show minutes
    function untilMinute() { return Math.min(20000, 60050 - Date.now() % 60000); }
    property var keys: null            // the on-screen keyboard's program (KeyLink), when the session has one
    // ---- Letters in text. Our engine counts a string's bytes, and will count as JavaScript does; an emoji has two or
    // more of either. These only trust a place that cuts the text cleanly, so they are right both ways.
    readonly property string flagLetters: "🇦🇧🇨🇩🇪🇫🇬🇭🇮🇯🇰🇱🇲🇳🇴🇵🇶🇷🇸🇹🇺🇻🇼🇽🇾🇿"
    readonly property string letterParts: "\ufe0f\u200d\u20e3\u0300\u0301\u0302\u0303\u0308\u030c\u0327🏻🏼🏽🏾🏿"
    function letterCut(text, at) {
        if (at <= 0 || at >= text.length) return true;
        const code = text.charCodeAt(at);
        return text.slice(0, at).length === at && !(code >= 0xdc00 && code <= 0xdfff);
    }
    function letterBack(text, at) { let n = at - 1; while (n > 0 && !t.letterCut(text, n)) n--; return Math.max(0, n); }
    function letterOn(text, at) { let n = at + 1; while (n < text.length && !t.letterCut(text, n)) n++; return Math.min(text.length, n); }
    // Where the letter that ends at `at` begins, with all that belongs to it: a flag, or the parts of a joined emoji
    function letterBefore(text, at) {
        let from = t.letterBack(text, at), last = text.slice(from, at);
        if (from === 0) return 0;
        if (t.flagLetters.indexOf(last) >= 0) {
            const more = t.letterBack(text, from);
            return t.flagLetters.indexOf(text.slice(more, from)) >= 0 ? more : from;
        }
        while (from > 0) {
            const prev = t.letterBack(text, from), it = text.slice(prev, from);
            if (t.letterParts.indexOf(last) < 0 && it !== "\u200d") break;
            from = prev;
            last = it;
        }
        return from;
    }
    // Where the letter that begins at `at` ends
    function letterAfter(text, at) {
        let to = t.letterOn(text, at);
        if (to >= text.length) return text.length;
        if (t.flagLetters.indexOf(text.slice(at, to)) >= 0) {
            const more = t.letterOn(text, to);
            return t.flagLetters.indexOf(text.slice(to, more)) >= 0 ? more : to;
        }
        while (to < text.length) {
            const more = t.letterOn(text, to), it = text.slice(to, more);
            if (t.letterParts.indexOf(it) < 0) break;
            to = it === "\u200d" ? t.letterOn(text, more) : more;
        }
        return to;
    }
    signal keysHeard()                 // it has news
    signal keysEdited(int erase, string text)   // it changes the box in a panel: letters away, then text in
    signal keysPressed(string key)
    signal keysEmoji()                 // the emoji, or the recent ones
    signal keysFound(string asked, var found)   // emoji that fit some words, or the skin tones of one
    signal keysClips()                 // the clipboard, or the recent copies, changed
    property var words: null           // picking text: letter widths, the clipboard, what a text is (PhoneWords)
    signal wordsMeasured()             // letters that were asked about have their width
    signal wordsLinked()               // texts that were asked about have their links
    property int keysUp: 0             // keyboards in our own pages: every key has to be clear of a broken part
    signal fieldTapped()               // a text box was tapped: the phone shows its keyboard
    function setLook(isDark) {
        t.dark = isDark;
        t.glass = null;
        t.c = t.readable(t.styled ? t.phonePalette(isDark) : isDark ? t.admiralty : t.doverChalk);
    }
    // The phone in the iOS or Android style brings its own colours and rounder corners
    readonly property bool styled: t.phone && !t.phoneOsmund
    onPhoneIdChanged: if (t.phone && !t._hasOsmundTheme) t.setLook(t.dark)

    // Glass surfaces: a theme's optional [glass] table (obuntu-theme-set cleans it and leaves it out in Power
    // saver or with Reduce transparency). null = solid surfaces, and every token below is then exactly
    // the plain colour, radius or border the surfaces always had.
    property var glass: null
    readonly property bool isGlass: !!t.glass
    readonly property color panelBg: t.isGlass ? t.alpha(c.bg, t.glass.panel_opacity) : c.bg     // panels, dialogs, menus
    readonly property color barBg: t.isGlass ? t.alpha(c.bg, t.glass.bar_opacity) : c.bg         // top bar, dock
    readonly property color windowBg: t.isGlass ? t.alpha(c.bg, t.glass.window_opacity) : c.bg   // OSmund's own windows
    // Something that opens over other text in the same window: the blur can't reach that text, so nearly solid
    readonly property color sheetBg: t.isGlass ? t.alpha(c.bg, 0.96) : c.bg
    // On glass, GlassRim draws the single crisp 1px optical specular rim — no double border
    readonly property color panelBorder: t.isGlass ? "transparent" : c.border
    function panelRadius(n) { return t.isGlass ? t.glass.radius : n; }
    function menuRadius(n) { return t.isGlass ? Math.round(t.glass.radius * 0.68) : n; }
    function glassLight(share) { return Qt.rgba(1, 1, 1, t.isGlass ? Math.min(1, t.glass.edge * share) : 0); }
    function glassWorst(colors, glass, isDark) {
        const q = Qt.color(String(colors.bg)), a = Math.min(glass.panel_opacity, glass.bar_opacity);
        const w = isDark ? Math.min(1, glass.blur_brightness) * (1 - a) : 0;
        return Qt.rgba(q.r * a + w, q.g * a + w, q.b * a + w, 1);
    }
    // shell.json -> the palette the shell uses. On glass, cards and hairlines are translucent too.
    function palette(parsed) {
        const g = parsed.glass, isDark = parsed.appearance !== "light";
        if (!g) return t.readable(parsed.colors);
        const out = Object.assign({}, t.readable(parsed.colors, t.glassWorst(parsed.colors, g, isDark)));
        out.surface = t.alpha(out.surface, g.card_opacity).toString();
        out.border = t.alpha(out.fg, isDark ? 0.11 : 0.12).toString();
        return out;
    }

    // Typography: UI text in Inter, glyph icons and code in JetBrains Mono (Nerd Font).
    // Your picks from Appearance > Fonts (obuntu-font) override them.
    property string font: "Inter"
    property string mono: "JetBrains Mono"
    readonly property int textXs: t.phone ? 12 : 10       // captions, key hints
    readonly property int textSm: t.phone ? 13 : 11       // secondary lines, chips, section labels
    readonly property int textMd: t.phone ? 14 : 12       // compact body (dense lists, tables)
    readonly property int text: t.phone ? 16 : 13         // body
    readonly property int textLg: t.phone ? 19 : 15       // panel titles
    readonly property int textXl: t.phone ? 24 : 20       // big numbers
    readonly property int textDisplay: t.phone ? 34 : 26  // hero numbers (battery, score)
    // Glyph (icon font) sizes
    readonly property int iconSm: t.phone ? 16 : 13
    readonly property int icon: t.phone ? 20 : 16
    readonly property int iconLg: t.phone ? 24 : 20

    // Spacing scale (4 px grid). `gap` / `pad` below are the common picks.
    readonly property int space1: 4
    readonly property int space2: 8
    readonly property int space3: 12
    readonly property int space4: 16
    readonly property int space5: 24

    // Shape & spacing
    readonly property int radiusXs: 4      // chips, tags, small bars
    readonly property int radiusSm: 6      // buttons' inner pieces, inputs, rows
    readonly property int radiusMd: 8      // rows, buttons, inputs
    readonly property int radius: t.styled ? t.phoneRadius : 10       // cards
    readonly property int radiusLg: t.styled ? t.phoneRadiusLg : 14     // panels, windows
    readonly property int gap: 8
    readonly property int pad: 14
    readonly property int rowH: t.phone ? 52 : 36
    readonly property int controlH: t.phone ? 48 : 32     // buttons, inputs
    readonly property int chipH: t.phone ? 34 : 24        // pills and tags
    // Panel widths: three only. Narrow = a calendar-sized popup, default = most panels, wide = lists with two columns or long rows.
    readonly property int panelNarrow: t.phone ? t.phonePanelW : 300
    readonly property int panelW: t.phone ? t.phonePanelW : 340
    readonly property int panelWide: t.phone ? t.phonePanelW : 400

    // Motion. Reduced motion (appearance.json "reduce_motion": true, set by
    // `obuntu-toggle animations` or OBUNTU_REDUCE_MOTION=1) makes every duration 0,
    // so anything bound to these snaps instead of animating. Loading spinners and
    // the listening indicator use `slow` / `pulse` and stop when it is on.
    property bool reduceMotion: false
    readonly property int fast: reduceMotion ? 0 : 110      // hover, press, colour changes
    readonly property int normal: reduceMotion ? 0 : 180    // toggles, open/close fades
    readonly property int slow: reduceMotion ? 0 : 280      // panel slide, larger moves
    readonly property int pulse: reduceMotion ? 0 : 1400    // one breathing cycle (live indicators)
    readonly property int easing: Easing.OutCubic           // the one curve for everything

    // Interactive states, one vocabulary for every control: hover and the keyboard
    // cursor share a fill, selected is the accent tint, pressed is a step deeper.
    readonly property real hoverAlpha: 0.08
    readonly property real selectedAlpha: 0.13
    readonly property real activeAlpha: 0.18
    readonly property real pressAlpha: 0.22
    readonly property real disabledOpacity: 0.45

    // Text colour for a filled colour (accent button, danger button, chip): white or
    // near-black, whichever reads better. Bright accents (acid green) get dark text.
    function onColor(fill) {
        const w = "#ffffff", k = "#040b1c";
        // iOS writes in white on its blue; still 3:1 for these large, bold words
        if (t.styled && t.phoneIos && contrast(w, fill) >= 3) return w;
        return contrast(w, fill) >= contrast(k, fill) ? w : k;
    }
    readonly property color onAccent: onColor(c.accent)
    readonly property color onRed: onColor(c.red)

    // Overlay backdrop dim: kept strictly below Hyprland's ignore_alpha = 0.32 on every theme
    // so full-screen layer blur never turns the desktop pitch black behind floating overlays.
    readonly property color scrim: Qt.rgba(0, 0, 0, t.isGlass ? 0.08 : t.dark ? 0.22 : 0.08)

    function alpha(col, a) {
        const q = Qt.color(col);
        return Qt.rgba(q.r, q.g, q.b, a);
    }

    // ---- Accessibility -------------------------------------------------
    // WCAG relative luminance / contrast ratio of two colours.
    function luminance(col) {
        const q = typeof col === "string" ? Qt.color(col) : col;
        const f = v => v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        return 0.2126 * f(q.r) + 0.7152 * f(q.g) + 0.0722 * f(q.b);
    }
    function contrast(a, b) {
        const la = luminance(a), lb = luminance(b);
        return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
    }
    // Some themes ship a muted grey under 4.5:1 on their background, which is
    // hard to read at the bar's 10-11px. Panels and cards sit on `surface`, so the
    // check is against the lower of bg and surface. Nudge muted toward fg just far
    // enough; themes that already pass keep their exact colour.
    // `behind` (optional) is one more background to check against.
    function readable(colors, behind) {
        if (!colors || !colors.muted || !colors.bg || !colors.fg) return colors;
        const worst = m => Math.min(contrast(m, colors.bg), colors.surface ? contrast(m, colors.surface) : 99, behind ? contrast(m, behind) : 99);
        if (worst(colors.muted) >= 4.5) return colors;
        const m = Qt.color(String(colors.muted)), f = Qt.color(String(colors.fg));
        let out = colors.muted;
        for (let k = 0.05; k <= 1.0001; k += 0.05) {
            const c = Qt.rgba(m.r + (f.r - m.r) * k, m.g + (f.g - m.g) * k, m.b + (f.b - m.b) * k, 1);
            out = c.toString();
            if (worst(c) >= 4.5) break;
        }
        const copy = Object.assign({}, colors);
        copy.muted = out;
        return copy;
    }
    // A status colour (red / yellow / green) as TEXT: bright yellow or green that works on a
    // dark card is unreadable on a light one. Shades the colour until
    // it reaches 4.5:1 on both bg and surface (shaded, so green stays green); colours that already pass stay as themed.
    // Use these for words and glyphs; keep Theme.c.* for dots, bars and fills.
    function textTone(col) {
        const bg = c.bg, sf = c.surface || c.bg;
        const gw = t.isGlass ? t.glassWorst(c, t.glass, t.dark) : bg;
        const worst = x => Math.min(contrast(x, bg), contrast(x, sf), contrast(x, gw));
        const m = Qt.color(String(col));
        if (worst(m) >= 4.5) return m;
        // shade toward black on a light theme, white on a dark one: the hue stays recognisable
        const e = luminance(bg) > 0.4 ? 0 : 1;
        let out = m;
        for (let k = 0.04; k <= 1.0001; k += 0.04) {
            out = Qt.rgba(m.r + (e - m.r) * k, m.g + (e - m.g) * k, m.b + (e - m.b) * k, 1);
            if (worst(out) >= 4.5) break;
        }
        return out;
    }
    readonly property color redText: textTone(c.red)
    readonly property color yellowText: textTone(c.yellow)
    readonly property color greenText: textTone(c.green)

    // Keyboard focus ring: the accent, unless it is too faint on this theme's
    // background (needs 3:1 for a non-text indicator), then the text colour.
    // Panels opened with the mouse focus their first control but keep the ring hidden
    // until a key is pressed (like CSS :focus-visible), so mouse users see no outline.
    // Panels just set `ringHidden = true` on open; it only sticks when the open came
    // from a click (a PointerSpy saw a press in the last 3 s and no key since), so a
    // panel opened from the keyboard (bar Enter, a key binding, IPC) shows the ring.
    // Any key a control handles (isActivate, keyed) or any later focus move shows it.
    property bool ringHidden: false
    property real lastKeyAt: 0
    property real lastPointerAt: 0
    property real ringHiddenAt: 0
    function keyed() { t.lastKeyAt = Date.now(); if (t.ringHidden) t.ringHidden = false; }
    function pointed() { t.lastPointerAt = Date.now(); }
    function pointerOpen() {
        const now = Date.now();
        return t.lastPointerAt > 0 && now - t.lastPointerAt < 3000 && t.lastPointerAt >= t.lastKeyAt;
    }
    onRingHiddenChanged: {
        if (!t.ringHidden) return;
        if (!t.pointerOpen()) { t.ringHidden = false; return; }
        t.ringHiddenAt = Date.now();
    }
    // A FocusRing's control got focus. The panel's own first auto-focus (right after
    // it opens) and focus moved by a click keep the ring hidden; anything later is
    // keyboard navigation (Tab, arrows) and shows it.
    function focusMoved() {
        if (!t.ringHidden) return;
        const now = Date.now();
        if (now - t.ringHiddenAt > 400 && now - t.lastPointerAt > 600) t.ringHidden = false;
    }
    readonly property color focusRing: contrast(c.accent, c.bg) >= 3 ? c.accent : c.fg
    readonly property int focusWidth: 2
    // Enter / Return / Space with no modifiers: "activate this control"
    // (Also notes the key press: every control's key handler calls this first, so
    // any key a control handles shows the focus ring.)
    function isActivate(ev) {
        t.keyed();
        return (ev.key === Qt.Key_Return || ev.key === Qt.Key_Enter || ev.key === Qt.Key_Space)
            && !ev.isAutoRepeat && !(ev.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier));
    }
    // Is `item` inside `ancestor`? (Item.isAncestorOf isn't callable from QML)
    function within(ancestor, item) {
        for (let p = item; p; p = p.parent) if (p === ancestor) return true;
        return false;
    }
    // First Tab stop inside `box` (or null). A control with `notFirst: true` is passed over: an Enter meant
    // for something else must not reach it the moment a panel opens. Tab still gets there.
    function firstFocusable(box) {
        let it = box ? box.nextItemInFocusChain(true) : null;
        const start = it;
        while (it && it.notFirst === true && within(box, it)) {
            it = it.nextItemInFocusChain(true);
            if (it === start) return null;
        }
        return it && within(box, it) ? it : null;
    }
    // Shift+F10 or the Menu key: open a control's context menu
    function isMenuKey(ev) {
        return ev.key === Qt.Key_Menu || (ev.key === Qt.Key_F10 && (ev.modifiers & Qt.ShiftModifier));
    }

    function _applyAppearance(raw) {
        try {
            const p = JSON.parse(raw);
            t.font = (p && p.ui_font) || "Inter";
            t.mono = (p && p.mono_font) || "JetBrains Mono";
            t.customWallpaper = (p && p.wallpaper) ? String(p.wallpaper) : "";
            t.reduceMotion = !!(p && p.reduce_motion) || Quickshell.env("OSMUND_REDUCE_MOTION") === "1" || Quickshell.env("OBUNTU_REDUCE_MOTION") === "1";
        } catch (e) {}
    }

    function _applyShellTheme(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (parsed && parsed.id) t.themeId = String(parsed.id);
            if (parsed && parsed.appearance) t.dark = parsed.appearance !== "light";
            t.themeWallpaper = (parsed && parsed.wallpaper) ? String(parsed.wallpaper) : "";
            if (parsed && parsed.colors) {
                t.glass = parsed.glass || null;
                t.c = t.palette(parsed);
            }
        } catch (e) {}
    }

    property bool _hasOsmundAppearance: false
    property bool _hasOsmundTheme: false
    property bool _hasOsmundLayout: false

    // Active declarative layout (~/.config/osmund/current/layout.json, ~/.config/obuntu fallback).
    // Canonical default matches `core/layouts/osmund.json` 1:1.
    readonly property var defaultLayout: ({
        id: "osmund",
        display_name: "OSmund",
        bar: "top",
        bar_height_px: 24,
        taskbar: "none",
        dock: "bottom-pill",
        launcher: "spotlight",
        window_layout: "freedom",
        titlebar_buttons: "right-icons",
        gaps_in_px: 6,
        gaps_out_px: 10,
        border_px: 1,
        flea_layout: "osmund"
    })
    property var layout: t.defaultLayout
    readonly property string barPosition: String((t.layout && t.layout.bar) || "top")
    readonly property int barHeightPx: Number((t.layout && t.layout.bar_height_px) || 24)
    readonly property string taskbarMode: String((t.layout && t.layout.taskbar) || "none")
    readonly property string dockMode: String((t.layout && t.layout.dock) || "bottom-pill")
    readonly property string launcherStyle: String((t.layout && t.layout.launcher) || "spotlight")
    readonly property string titlebarButtons: String((t.layout && t.layout.titlebar_buttons) || "right-icons")
    readonly property bool isBottomTaskbar: t.barPosition === "bottom"
    readonly property bool isLeftDock: t.dockMode === "left-rail"
    function _fleaLayoutForId(id) {
        const s = String(id || "").trim().toLowerCase();
        if (s === "macos" || s === "mac" || s === "apple" || s === "ios" || s === "finder") return "finder";
        if (s === "windows-11" || s === "win11" || s === "windows" || s === "explorer") return "explorer";
        if (s === "ubuntu" || s === "android" || s === "files") return "files";
        if (s === "omarchy" || s === "commander") return "commander";
        return "osmund";
    }
    // Active cross-platform Flea / Mobile Files layout mode: osmund | finder | explorer | files | commander.
    readonly property string fleaLayout: t.phone
        ? (t.phoneIos ? "finder" : t.phoneAndroid ? "files" : "osmund")
        : String((t.layout && t.layout.flea_layout) || t._fleaLayoutForId(t.layout && t.layout.id))

    function _applyLayout(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (parsed && typeof parsed === "object" && parsed.id) {
                t.layout = Object.assign({}, t.defaultLayout, parsed);
            }
        } catch (e) {}
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/obuntu/current/layout.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: if (!t._hasOsmundLayout) t._applyLayout(text())
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/current/layout.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { t._hasOsmundLayout = true; t._applyLayout(text()); }
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/obuntu/appearance.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: if (!t._hasOsmundAppearance) t._applyAppearance(text())
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/appearance.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { t._hasOsmundAppearance = true; t._applyAppearance(text()); }
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/obuntu/current/shell.json"
        printErrors: false   // transitional read fallback
        watchChanges: true
        onFileChanged: reload()
        onLoaded: if (!t._hasOsmundTheme) t._applyShellTheme(text())
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/current/shell.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { t._hasOsmundTheme = true; t._applyShellTheme(text()); }
    }

    // The look chosen in first-time setup, then the one picked since on this phone
    property bool _ownLook: false
    function saveLook(isDark) {
        t.setLook(isDark);
        t._ownLook = true;
        Quickshell.execDetached(["sh", "-c", "mkdir -p \"$1\" && printf '%s\\n' \"$2\" > \"$1/look\"", "_", Quickshell.env("HOME") + "/.config/osmund", isDark ? "dark" : "light"]);
        // Browsers and other apps follow it too
        if (t.phone) Quickshell.execDetached(["/usr/lib/osmund/look", isDark ? "dark" : "light"]);
    }
    FileView {
        path: t.phone ? "/etc/osmund/mobile/theme" : ""
        printErrors: false
        onLoaded: if (!t._ownLook && !t._hasOsmundTheme) t.setLook(text().trim() !== "light")
    }
    FileView {
        path: t.phone ? Quickshell.env("HOME") + "/.config/osmund/look" : ""
        printErrors: false
        onLoaded: if (!t._hasOsmundTheme) { t._ownLook = true; t.setLook(text().trim() !== "light"); }
    }

    // ---- Phone style ---------------------------------------------------
    // How the phone looks and is moved around in: OSmund's own way, or the way people know from iOS or
    // Android. One shell and one set of apps; only what is listed here changes. Kept in
    // ~/.config/osmund/mobile-layout.json, written by /usr/lib/osmund/mobile-layout, and followed live.
    // All shapes, icons and pictures are OSmund's own drawings.
    property string phoneId: "osmund"       // osmund | ios | android
    property string phoneNavPick: ""        // gestures | buttons, or empty for the style's own
    readonly property bool phoneOsmund: t.phoneId === "osmund"
    readonly property bool phoneIos: t.phoneId === "ios"
    readonly property bool phoneAndroid: t.phoneId === "android"

    readonly property bool phoneGestures: t.phoneNavPick === "" ? !t.phoneOsmund : t.phoneNavPick === "gestures"
    readonly property int phoneBarH: 44
    readonly property color phoneVeil: t.alpha(t.c.bg, 0.4)       // over the wallpaper, behind a page
    readonly property int phoneNavH: t.phoneGestures ? 28 : 52

    // Home
    readonly property int phoneColumns: t.phoneAndroid ? 5 : 4
    readonly property int phoneDockApps: t.phoneOsmund ? 0 : t.phoneColumns                   // the first apps of home
    readonly property int phoneUsualApps: t.phoneIos ? 12 : t.phoneAndroid ? 10 : 12          // until someone changes home
    readonly property int phoneMostApps: t.phoneIos ? 20 : t.phoneAndroid ? 25 : 12
    // App icons
    readonly property int phonePlate: t.phoneAndroid ? 62 : 72
    readonly property int phonePlateRadius: t.phoneAndroid ? 31 : t.phoneIos ? 19 : 20
    readonly property int phonePicture: t.phoneAndroid ? 38 : t.phoneIos ? 54 : 48
    readonly property int phoneCellH: t.phoneAndroid ? 100 : 112
    // Cards and panels
    readonly property int phoneRadius: t.phoneIos ? 16 : t.phoneAndroid ? 20 : 10
    readonly property int phoneRadiusLg: t.phoneIos ? 24 : t.phoneAndroid ? 28 : 14
    readonly property int phoneSwitchW: t.phoneOsmund ? 36 : 52
    readonly property int phoneSwitchH: t.phoneOsmund ? 20 : 31

    // Colours: the names of Theme.c. OSmund's own come from Theme.
    readonly property var phoneIosDark: ({
        bg: "#000000", surface: "#1c1c1e", fg: "#ffffff", muted: "#9a9aa1", accent: "#007aff", accent2: "#2c2c2e",
        border: "#38383a", red: "#ff453a", green: "#30d158", yellow: "#ffd60a", cyan: "#64d2ff"
    })
    readonly property var phoneIosLight: ({
        bg: "#f2f2f7", surface: "#ffffff", fg: "#000000", muted: "#66666b", accent: "#007aff", accent2: "#e5e5ea",
        border: "#d1d1d6", red: "#ff3b30", green: "#34c759", yellow: "#a05a00", cyan: "#0071a4"
    })
    readonly property var phoneAndroidDark: ({
        bg: "#111318", surface: "#1d2024", fg: "#e2e2e9", muted: "#c4c6d0", accent: "#aac7ff", accent2: "#284777",
        border: "#44474e", red: "#ffb4ab", green: "#8fd88f", yellow: "#f2c063", cyan: "#9ecaff"
    })
    readonly property var phoneAndroidLight: ({
        bg: "#f9f9ff", surface: "#ebedf4", fg: "#191c20", muted: "#44474e", accent: "#415f91", accent2: "#d6e3ff",
        border: "#c4c6d0", red: "#ba1a1a", green: "#2f6a35", yellow: "#7a5900", cyan: "#00639b"
    })
    function phonePalette(dark) { return t.phoneIos ? (dark ? t.phoneIosDark : t.phoneIosLight) : dark ? t.phoneAndroidDark : t.phoneAndroidLight; }

    // The plate behind one of OSmund's own app icons in the iOS style
    readonly property var phoneTints: ({
        dialer: "#1fb441", messages: "#1fb441", contacts: "#7d8089",
        camera: "#3c3e44", clock: "#0c0c0d", settings: "#64666e",
        terminal: "#111113", files: "#0a72e8", wifi: "#0a72e8", bluetooth: "#0a72e8",
        display: "#3a5bd9", sounds: "#e8305a", notifications: "#e8305a", battery: "#1fb441", ai: "#7a4fd6", buttons: "#64666e",
        calculator: "#c96a12", notes: "#b98900", calendar: "#d93a3a", photos: "#8a3fc4", weather: "#1c7fd6",
        privacy: "#1f5fd6", developer: "#111113", about: "#64666e",
        updates: "#1fb441", backup: "#0a72e8"
    })
    function phoneTint(app) { return t.phoneTints[app] || "#4a5bd0"; }

    function phoneRead(raw) {
        try {
            const p = JSON.parse(raw);
            if (["osmund", "ios", "android"].indexOf(p.layout) >= 0) t.phoneId = p.layout;
            t.phoneNavPick = p.nav === "gestures" || p.nav === "buttons" ? p.nav : "";
        } catch (e) {}
    }
    FileView {
        path: t.phone ? Quickshell.env("HOME") + "/.config/osmund/mobile-layout.json" : ""
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: t.phoneRead(text())
    }
}
