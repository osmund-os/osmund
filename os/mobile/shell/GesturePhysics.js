// OSmund Mobile Touch Gesture Physics & Adaptive LTPO VRR Controller
// Pure ES/QML-compatible helper — unit-tested directly with Node.js (`os/mobile/tests/test-gesture-physics.mjs`).

const EDGE_THRESHOLD_DP = 24;
const SWIPE_COMMIT_DP = 56;
const QUICK_FLING_VELOCITY_DP_S = 650;
const HOLD_OVERVIEW_MS = 280;

/**
 * Classifies a touch gesture from start/end coordinates (in density-independent pixels)
 * and duration (milliseconds) across any phone screen dimension.
 */
function classifyGesture(opts) {
    const startX = Number(opts.startX || 0);
    const startY = Number(opts.startY || 0);
    const endX = Number(opts.endX || 0);
    const endY = Number(opts.endY || 0);
    const screenWidthDp = Math.max(240, Number(opts.screenWidthDp || 480));
    const screenHeightDp = Math.max(480, Number(opts.screenHeightDp || 1040));
    const durationMs = Math.max(1, Number(opts.durationMs || 150));

    const dx = endX - startX;
    const dy = endY - startY;
    const absDx = Math.abs(dx);
    const absDy = Math.abs(dy);
    const velocityX = (absDx / durationMs) * 1000;
    const velocityY = (absDy / durationMs) * 1000;

    // 1. Bottom edge upward swipe -> Home or Overview (hold)
    if (startY >= screenHeightDp - EDGE_THRESHOLD_DP && dy <= -SWIPE_COMMIT_DP && absDy > absDx) {
        if (durationMs >= HOLD_OVERVIEW_MS && velocityY < QUICK_FLING_VELOCITY_DP_S) {
            return { action: "overview", committed: true, velocityDpS: Math.round(velocityY) };
        }
        return { action: "home", committed: true, velocityDpS: Math.round(velocityY) };
    }

    // 2. Top edge downward pull -> Left = Notifications, Right = Privacy & Quick Toggles
    if (startY <= EDGE_THRESHOLD_DP && dy >= SWIPE_COMMIT_DP && absDy > absDx) {
        const rightHalf = startX >= screenWidthDp * 0.5;
        return {
            action: rightHalf ? "quick-privacy" : "notifications",
            committed: true,
            velocityDpS: Math.round(velocityY),
        };
    }

    // 3. Left or Right edge inward horizontal swipe -> Back navigation
    const fromLeftEdge = startX <= EDGE_THRESHOLD_DP && dx >= SWIPE_COMMIT_DP;
    const fromRightEdge = startX >= screenWidthDp - EDGE_THRESHOLD_DP && dx <= -SWIPE_COMMIT_DP;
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
        classifyGesture,
        selectRefreshRateHz,
        layoutModeForViewport,
    };
}
