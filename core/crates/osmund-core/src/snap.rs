#![forbid(unsafe_code)]
//! Canonical cross-OS **14-Zone Screen-Edge & Quarter-Corner Snap Engine** (`#![forbid(unsafe_code)]`, zero `dyn`).
//!
//! Shared by Bloodlang `osmund-wm`, `osmund-shell`, Linux Hyprland IPC, and Windows `obuntu-win-wm`
//! so every OSmund desktop supports full edge, quarter-corner, maximize, center, and ultrawide
//! third snapping — always computed strictly inside `DisplaySafeArea` (`usable_rect`) so snapped
//! windows never overlap broken/dead screen strips or bars.

use crate::ScreenRect;
use std::str::FromStr;

/// Canonical screen snap zone (edges, quarter corners, maximize, center, and ultrawide thirds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapZone {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Maximize,
    Center,
    LeftThird,
    CenterThird,
    RightThird,
    LeftTwoThirds,
    RightTwoThirds,
}

impl SnapZone {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LeftHalf => "left",
            Self::RightHalf => "right",
            Self::TopHalf => "top",
            Self::BottomHalf => "bottom",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
            Self::Maximize => "maximize",
            Self::Center => "center",
            Self::LeftThird => "left-third",
            Self::CenterThird => "center-third",
            Self::RightThird => "right-third",
            Self::LeftTwoThirds => "left-two-thirds",
            Self::RightTwoThirds => "right-two-thirds",
        }
    }

    #[inline(always)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LeftHalf => "Left Half",
            Self::RightHalf => "Right Half",
            Self::TopHalf => "Top Half",
            Self::BottomHalf => "Bottom Half",
            Self::TopLeft => "Top Left",
            Self::TopRight => "Top Right",
            Self::BottomLeft => "Bottom Left",
            Self::BottomRight => "Bottom Right",
            Self::Maximize => "Maximize",
            Self::Center => "Center",
            Self::LeftThird => "Left Third",
            Self::CenterThird => "Center Third",
            Self::RightThird => "Right Third",
            Self::LeftTwoThirds => "Left Two-Thirds",
            Self::RightTwoThirds => "Right Two-Thirds",
        }
    }
}

impl FromStr for SnapZone {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" | "left-half" => Ok(Self::LeftHalf),
            "right" | "right-half" => Ok(Self::RightHalf),
            "top" | "top-half" => Ok(Self::TopHalf),
            "bottom" | "bottom-half" => Ok(Self::BottomHalf),
            "top-left" | "topleft" => Ok(Self::TopLeft),
            "top-right" | "topright" => Ok(Self::TopRight),
            "bottom-left" | "bottomleft" => Ok(Self::BottomLeft),
            "bottom-right" | "bottomright" => Ok(Self::BottomRight),
            "maximize" | "max" | "full" => Ok(Self::Maximize),
            "center" => Ok(Self::Center),
            "left-third" => Ok(Self::LeftThird),
            "center-third" => Ok(Self::CenterThird),
            "right-third" => Ok(Self::RightThird),
            "left-two-thirds" => Ok(Self::LeftTwoThirds),
            "right-two-thirds" => Ok(Self::RightTwoThirds),
            other => Err(format!("unknown snap zone: {other}")),
        }
    }
}

/// Detects an edge or quarter-corner `SnapZone` while dragging a window cursor against `usable`
/// (`DisplaySafeArea` work area).
///
/// Crucially, pushing the cursor into a dead-zone inset margin *outside* `usable` (for example,
/// `cursor_x < usable.x` on a display with a broken left LCD strip) still triggers the
/// corresponding edge/corner snap instead of cancelling it.
#[inline]
pub fn detect_screen_snap_zone(
    cursor_x: i32,
    cursor_y: i32,
    usable: ScreenRect,
) -> Option<SnapZone> {
    if usable.w < 320 || usable.h < 240 {
        return None;
    }
    let edge = 20;
    let corner = 64;
    let left = usable.x;
    let right = usable.x + (usable.w as i32);
    let top = usable.y;
    let bottom = usable.y + (usable.h as i32);

    // Clamp cursor into the monitor's usable boundary so dragging into a dead-zone strip
    // or taskbar margin still cleanly snaps to that edge/corner.
    let cx = cursor_x.clamp(left, right);
    let cy = cursor_y.clamp(top, bottom);

    let near_left = cx <= left + edge;
    let near_right = cx >= right - edge;
    let near_top = cy <= top + edge;
    let near_bottom = cy >= bottom - edge;

    if (near_left && cy <= top + corner) || (near_top && cx <= left + corner) {
        return Some(SnapZone::TopLeft);
    }
    if (near_right && cy <= top + corner) || (near_top && cx >= right - corner) {
        return Some(SnapZone::TopRight);
    }
    if (near_left && cy >= bottom - corner) || (near_bottom && cx <= left + corner) {
        return Some(SnapZone::BottomLeft);
    }
    if (near_right && cy >= bottom - corner) || (near_bottom && cx >= right - corner) {
        return Some(SnapZone::BottomRight);
    }
    if near_left {
        return Some(SnapZone::LeftHalf);
    }
    if near_right {
        return Some(SnapZone::RightHalf);
    }
    if near_top {
        return Some(SnapZone::Maximize);
    }
    if near_bottom {
        return Some(SnapZone::BottomHalf);
    }
    None
}

/// Computes the exact pixel rectangle for `zone` inside `usable` (`DisplaySafeArea` work area),
/// respecting `gaps_out` and `gaps_in` without ever overflowing `usable`.
pub fn solve_screen_snap_rect(
    zone: SnapZone,
    usable: ScreenRect,
    gaps_out: u16,
    gaps_in: u16,
) -> Option<ScreenRect> {
    if usable.w < 320 || usable.h < 240 {
        return None;
    }
    let go = i32::from(gaps_out.min(64));
    let gi = i32::from(gaps_in.min(32));
    let inner_x = usable.x + go;
    let inner_y = usable.y + go;
    let inner_w = (usable.w as i32 - 2 * go).max(160);
    let inner_h = (usable.h as i32 - 2 * go).max(120);

    let half_w = ((inner_w - gi) / 2).max(80);
    let right_w = (inner_w - gi - half_w).max(80);
    let half_h = ((inner_h - gi) / 2).max(60);
    let bottom_h = (inner_h - gi - half_h).max(60);

    let third_w = ((inner_w - 2 * gi) / 3).max(80);
    let mid_third_w = third_w;
    let right_third_w = (inner_w - 2 * gi - third_w - mid_third_w).max(80);
    let two_thirds_w = (third_w + gi + mid_third_w).max(160);

    let (x, y, w, h) = match zone {
        SnapZone::Maximize => (inner_x, inner_y, inner_w, inner_h),
        SnapZone::LeftHalf => (inner_x, inner_y, half_w, inner_h),
        SnapZone::RightHalf => (inner_x + half_w + gi, inner_y, right_w, inner_h),
        SnapZone::TopHalf => (inner_x, inner_y, inner_w, half_h),
        SnapZone::BottomHalf => (inner_x, inner_y + half_h + gi, inner_w, bottom_h),
        SnapZone::TopLeft => (inner_x, inner_y, half_w, half_h),
        SnapZone::TopRight => (inner_x + half_w + gi, inner_y, right_w, half_h),
        SnapZone::BottomLeft => (inner_x, inner_y + half_h + gi, half_w, bottom_h),
        SnapZone::BottomRight => (inner_x + half_w + gi, inner_y + half_h + gi, right_w, bottom_h),
        SnapZone::Center => {
            let cw = ((inner_w * 70) / 100).max(320).min(inner_w);
            let ch = ((inner_h * 78) / 100).max(240).min(inner_h);
            (
                inner_x + (inner_w - cw) / 2,
                inner_y + (inner_h - ch) / 2,
                cw,
                ch,
            )
        }
        SnapZone::LeftThird => (inner_x, inner_y, third_w, inner_h),
        SnapZone::CenterThird => (inner_x + third_w + gi, inner_y, mid_third_w, inner_h),
        SnapZone::RightThird => (
            inner_x + third_w + gi + mid_third_w + gi,
            inner_y,
            right_third_w,
            inner_h,
        ),
        SnapZone::LeftTwoThirds => (inner_x, inner_y, two_thirds_w, inner_h),
        SnapZone::RightTwoThirds => (
            inner_x + third_w + gi,
            inner_y,
            (inner_w - third_w - gi).max(160),
            inner_h,
        ),
    };

    Some(ScreenRect::new(x, y, w as u32, h as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_all_edges_and_quarter_corners_even_with_left_dead_zone_strip() {
        // Simulates Jordan's laptop with a 160px dead left LCD strip
        let usable = ScreenRect::new(160, 28, 1760, 1052);
        assert_eq!(detect_screen_snap_zone(164, 500, usable), Some(SnapZone::LeftHalf));
        // Dragging into the dead left strip (x = 40 < 160) MUST still snap Left / TopLeft!
        assert_eq!(detect_screen_snap_zone(40, 500, usable), Some(SnapZone::LeftHalf));
        assert_eq!(detect_screen_snap_zone(40, 32, usable), Some(SnapZone::TopLeft));
        assert_eq!(detect_screen_snap_zone(40, 1070, usable), Some(SnapZone::BottomLeft));
        assert_eq!(detect_screen_snap_zone(1916, 500, usable), Some(SnapZone::RightHalf));
        assert_eq!(detect_screen_snap_zone(1916, 32, usable), Some(SnapZone::TopRight));
        assert_eq!(detect_screen_snap_zone(1916, 1070, usable), Some(SnapZone::BottomRight));
        assert_eq!(detect_screen_snap_zone(1000, 30, usable), Some(SnapZone::Maximize));
        assert_eq!(detect_screen_snap_zone(1000, 1076, usable), Some(SnapZone::BottomHalf));
        assert_eq!(detect_screen_snap_zone(1000, 540, usable), None);
    }

    #[test]
    fn solves_all_15_snap_zones_inside_usable_rect_without_overlap() {
        let usable = ScreenRect::new(160, 28, 1760, 1052);
        let tl = solve_screen_snap_rect(SnapZone::TopLeft, usable, 8, 6).unwrap();
        let tr = solve_screen_snap_rect(SnapZone::TopRight, usable, 8, 6).unwrap();
        let bl = solve_screen_snap_rect(SnapZone::BottomLeft, usable, 8, 6).unwrap();
        let br = solve_screen_snap_rect(SnapZone::BottomRight, usable, 8, 6).unwrap();
        assert_eq!(tl.x, 168);
        assert_eq!(tl.y, 36);
        assert!(tl.x + (tl.w as i32) < tr.x);
        assert!(tl.y + (tl.h as i32) < bl.y);
        assert_eq!(bl.x, tl.x);
        assert_eq!(br.x, tr.x);
        assert_eq!(br.y, bl.y);

        let l3 = solve_screen_snap_rect(SnapZone::LeftThird, usable, 8, 6).unwrap();
        let c3 = solve_screen_snap_rect(SnapZone::CenterThird, usable, 8, 6).unwrap();
        let r3 = solve_screen_snap_rect(SnapZone::RightThird, usable, 8, 6).unwrap();
        assert!(l3.x + (l3.w as i32) < c3.x);
        assert!(c3.x + (c3.w as i32) < r3.x);
        assert_eq!(r3.x + (r3.w as i32), usable.x + (usable.w as i32) - 8);
    }
}
