// OSmund Mobile Touch Gesture Physics & Adaptive LTPO VRR Controller
// Pure ES/QML-compatible helper — unit-tested directly with Node.js (`os/mobile/tests/test-gesture-physics.mjs`).

const EDGE_THRESHOLD_DP = 24;
const SWIPE_COMMIT_DP = 56;
const QUICK_FLING_VELOCITY_DP_S = 650;
const HOLD_OVERVIEW_MS = 280;
const MIN_HEALTHY_WIDTH_DP = 240;
const MIN_HEALTHY_HEIGHT_DP = 320;

/**
 * Computes the largest unobstructed healthy viewport rectangle from a shared
 * `~/.config/osmund/display-safe-areas.json` DisplaySafeArea object
 * (`{ enabled, insets: { top, bottom, left, right }, dead_zones: [{ x, y, width, height, mask_black }] }`).
 * Guarantees at least 240x320dp usable area so broken-screen masks can never brick touch control.
 */
function computeHealthyViewport(screenWidthDp, screenHeightDp, safeArea) {
    const w = Math.max(MIN_HEALTHY_WIDTH_DP, Number(screenWidthDp || 480));
    const h = Math.max(MIN_HEALTHY_HEIGHT_DP, Number(screenHeightDp || 1040));

    if (!safeArea || safeArea.enabled === false) {
        return {
            x: 0,
            y: 0,
            width: w,
            height: h,
            insets: { top: 0, bottom: 0, left: 0, right: 0 },
            clamped: false,
        };
    }

    const rawInsets = safeArea.insets || safeArea;
    let left = Math.max(0, Math.round(Number(rawInsets.left || 0)));
    let rightInset = Math.max(0, Math.round(Number(rawInsets.right || 0)));
    let top = Math.max(0, Math.round(Number(rawInsets.top || 0)));
    let bottomInset = Math.max(0, Math.round(Number(rawInsets.bottom || 0)));
    let clamped = false;

    const maxH = Math.max(0, w - MIN_HEALTHY_WIDTH_DP);
    if (left + rightInset > maxH) {
        clamped = true;
        const sum = Math.max(1, left + rightInset);
        left = Math.floor((left * maxH) / sum);
        rightInset = maxH - left;
    }

    const maxV = Math.max(0, h - MIN_HEALTHY_HEIGHT_DP);
    if (top + bottomInset > maxV) {
        clamped = true;
        const sum = Math.max(1, top + bottomInset);
        top = Math.floor((top * maxV) / sum);
        bottomInset = maxV - top;
    }

    let rx0 = left;
    let ry0 = top;
    let rx1 = w - rightInset;
    let ry1 = h - bottomInset;

    const autoCollapse = safeArea.auto_collapse_dead_zones !== false;
    const deadZones = Array.isArray(safeArea.dead_zones) ? safeArea.dead_zones : [];
    if (autoCollapse) {
        for (let i = 0; i < deadZones.length; i++) {
            const dz = deadZones[i];
            if (!dz) continue;
            const dzW = Math.max(0, Number(dz.width !== undefined ? dz.width : dz.w || 0));
            const dzH = Math.max(0, Number(dz.height !== undefined ? dz.height : dz.h || 0));
            if (dzW <= 0 || dzH <= 0) continue;
            const dzX0 = Math.max(0, Number(dz.x || 0));
            const dzY0 = Math.max(0, Number(dz.y || 0));
            const dzX1 = Math.min(w, dzX0 + dzW);
            const dzY1 = Math.min(h, dzY0 + dzH);

            if (dzX1 <= rx0 || dzX0 >= rx1 || dzY1 <= ry0 || dzY0 >= ry1) continue;

            const candidates = [
                [rx0, ry0, Math.min(dzX0, rx1), ry1],
                [Math.max(dzX1, rx0), ry0, rx1, ry1],
                [rx0, ry0, rx1, Math.min(dzY0, ry1)],
                [rx0, Math.max(dzY1, ry0), rx1, ry1],
            ];
            let best = null;
            for (let c = 0; c < candidates.length; c++) {
                const cand = candidates[c];
                const cw = cand[2] - cand[0];
                const ch = cand[3] - cand[1];
                if (cw >= MIN_HEALTHY_WIDTH_DP && ch >= MIN_HEALTHY_HEIGHT_DP) {
                    const area = cw * ch;
                    if (!best || area > best.area) {
                        best = { x0: cand[0], y0: cand[1], x1: cand[2], y1: cand[3], area: area };
                    }
                }
            }
            if (best) {
                rx0 = best.x0;
                ry0 = best.y0;
                rx1 = best.x1;
                ry1 = best.y1;
            } else {
                clamped = true;
            }
        }
    }

    return {
        x: rx0,
        y: ry0,
        width: Math.max(MIN_HEALTHY_WIDTH_DP, rx1 - rx0),
        height: Math.max(MIN_HEALTHY_HEIGHT_DP, ry1 - ry0),
        insets: {
            top: ry0,
            bottom: Math.max(0, h - ry1),
            left: rx0,
            right: Math.max(0, w - rx1),
        },
        clamped: clamped,
    };
}

/**
 * Returns true if logical touch coordinate (px, py) lies inside a masked edge or dead zone.
 */
function isPointInDeadZone(px, py, screenWidthDp, screenHeightDp, safeArea) {
    if (!safeArea || safeArea.enabled === false) return false;
    const hv = computeHealthyViewport(screenWidthDp, screenHeightDp, safeArea);
    if (px < hv.x || px >= hv.x + hv.width || py < hv.y || py >= hv.y + hv.height) {
        return true;
    }
    const deadZones = Array.isArray(safeArea.dead_zones) ? safeArea.dead_zones : [];
    for (let i = 0; i < deadZones.length; i++) {
        const dz = deadZones[i];
        if (!dz) continue;
        const x = Number(dz.x || 0);
        const y = Number(dz.y || 0);
        const w = Number(dz.width !== undefined ? dz.width : dz.w || 0);
        const h = Number(dz.height !== undefined ? dz.height : dz.h || 0);
        if (w > 0 && h > 0 && px >= x && px < x + w && py >= y && py < y + h) {
            return true;
        }
    }
    return false;
}

/**
 * Classifies a touch gesture from start/end coordinates (in density-independent pixels)
 * and duration (milliseconds) across any phone screen dimension.
 * When `opts.safeArea` is supplied, phantom touches inside dead zones are rejected and
 * edge gestures remap automatically to the healthy screen boundaries!
 */
function classifyGesture(opts) {
    const startX = Number(opts.startX || 0);
    const startY = Number(opts.startY || 0);
    const endX = Number(opts.endX || 0);
    const endY = Number(opts.endY || 0);
    const screenWidthDp = Math.max(240, Number(opts.screenWidthDp || 480));
    const screenHeightDp = Math.max(480, Number(opts.screenHeightDp || 1040));
    const durationMs = Math.max(1, Number(opts.durationMs || 150));

    if (opts.safeArea && isPointInDeadZone(startX, startY, screenWidthDp, screenHeightDp, opts.safeArea)) {
        return { action: "blocked-dead-zone", committed: false, velocityDpS: 0 };
    }

    const hv = opts.safeArea
        ? computeHealthyViewport(screenWidthDp, screenHeightDp, opts.safeArea)
        : { x: 0, y: 0, width: screenWidthDp, height: screenHeightDp };

    const dx = endX - startX;
    const dy = endY - startY;
    const absDx = Math.abs(dx);
    const absDy = Math.abs(dy);
    const velocityX = (absDx / durationMs) * 1000;
    const velocityY = (absDy / durationMs) * 1000;

    // 1. Healthy bottom edge upward swipe -> Home or Overview (hold)
    if (startY >= hv.y + hv.height - EDGE_THRESHOLD_DP && dy <= -SWIPE_COMMIT_DP && absDy > absDx) {
        if (durationMs >= HOLD_OVERVIEW_MS && velocityY < QUICK_FLING_VELOCITY_DP_S) {
            return { action: "overview", committed: true, velocityDpS: Math.round(velocityY) };
        }
        return { action: "home", committed: true, velocityDpS: Math.round(velocityY) };
    }

    // 2. Healthy top edge downward pull -> Left = Notifications, Right = Privacy & Quick Toggles
    if (startY <= hv.y + EDGE_THRESHOLD_DP && dy >= SWIPE_COMMIT_DP && absDy > absDx) {
        const rightHalf = startX >= hv.x + hv.width * 0.5;
        return {
            action: rightHalf ? "quick-privacy" : "notifications",
            committed: true,
            velocityDpS: Math.round(velocityY),
        };
    }

    // 3. Healthy left or right edge inward horizontal swipe -> Back navigation
    const fromLeftEdge = startX <= hv.x + EDGE_THRESHOLD_DP && dx >= SWIPE_COMMIT_DP;
    const fromRightEdge = startX >= hv.x + hv.width - EDGE_THRESHOLD_DP && dx <= -SWIPE_COMMIT_DP;
    if ((fromLeftEdge || fromRightEdge) && absDx > absDy) {
        return { action: "back", committed: true, velocityDpS: Math.round(velocityX) };
    }

    return { action: "none", committed: false, velocityDpS: Math.round(Math.max(velocityX, velocityY)) };
}

/**
 * Selects the optimal display refresh rate (Hz) for any phone panel (LTPO 1-120Hz,
 * 10-120Hz Pixel 6 Pro, 60-90Hz Fairphone 5, or fixed 60Hz PinePhone Pro).
 */
function selectRefreshRateHz(panel, state) {
    const minHz = Math.max(1, Number(panel.minHz || 60));
    const maxHz = Math.max(minHz, Number(panel.maxHz || 60));
    const supportsLtpo = Boolean(panel.vrrLtpo);

    if (state.screenOff) {
        return 0;
    }
    if (state.touchActive || Number(state.flingVelocityDpS || 0) >= 120) {
        return maxHz;
    }
    if (state.videoFps && Number(state.videoFps) > 0) {
        const fps = Number(state.videoFps);
        if (fps <= 30 && minHz <= 30 && supportsLtpo) return 30;
        if (fps <= 60 && maxHz >= 60) return 60;
        return Math.min(maxHz, Math.max(minHz, Math.round(fps)));
    }
    // Static UI / reading -> drop to minimum panel rate to maximize OLED battery life
    return supportsLtpo ? minHz : Math.min(60, maxHz);
}

/**
 * Computes convergent layout mode from logical screen dimensions (portrait vs landscape/desktop).
 */
function layoutModeForViewport(logicalWidthDp, logicalHeightDp, externalDisplayConnected) {
    if (externalDisplayConnected || (logicalWidthDp >= 900 && logicalHeightDp >= 600)) {
        return { mode: "desktop-tiling", columns: 2, showDock: true, gapPx: 8 };
    }
    if (logicalWidthDp > logicalHeightDp && logicalWidthDp >= 640) {
        return { mode: "landscape-split", columns: 2, showDock: false, gapPx: 4 };
    }
    return { mode: "portrait-monocle", columns: 1, showDock: false, gapPx: 0 };
}

if (typeof module !== "undefined" && module.exports) {
    module.exports = {
        EDGE_THRESHOLD_DP,
        SWIPE_COMMIT_DP,
        QUICK_FLING_VELOCITY_DP_S,
        HOLD_OVERVIEW_MS,
        MIN_HEALTHY_WIDTH_DP,
        MIN_HEALTHY_HEIGHT_DP,
        computeHealthyViewport,
        isPointInDeadZone,
        classifyGesture,
        selectRefreshRateHz,
        layoutModeForViewport,
    };
}
