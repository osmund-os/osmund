#![forbid(unsafe_code)]
//! Windows MorphGlass controller & config persistence (`#![forbid(unsafe_code)]`, zero `dyn`).
//!
//! Wraps the canonical cross-OS [`osmund_core::morphglass::MorphGlassEngine`] for Windows
//! (`obuntu-win-wm`, `obuntu-win-shell`, and `osmund-win` CLI) so:
//! - `~/.config/osmund/morphglass.json` (mirrored to `~/.config/obuntu/morphglass.json`) is the
//!   single source of truth across OSes.
//! - Live Win32 drag (`preview_drag`), drop (`commit_drop`), shared-edge resize (`resize_divider`),
//!   atomic cluster move (`move_cluster`), and whole-cluster minimize (`toggle_cluster_minimize`)
//!   stay 100% deterministic, clamped to `DisplaySafeArea`, and unit-tested on Linux and Windows.

use crate::layout::{LayoutMode, Rect};
use crate::obuntu_config::{obuntu_config_dir, osmund_config_dir};
pub use osmund_core::morphglass::{
    ClusterDivider, DividerAxis, DockEdge, FusionOutcome, MetaballBridge, MorphCluster,
    MorphGlassConfig, MorphGlassEngine, MorphGlassWmAdapter, MorphWindow, MORPHGLASS_CONFIG_SCHEMA,
};
use osmund_core::ScreenRect;
use std::path::Path;

/// Converts an `obuntu-win-core` Win32 [`Rect`] into a canonical [`ScreenRect`].
#[inline]
pub fn rect_to_screen(r: Rect) -> ScreenRect {
    ScreenRect::new(r.x, r.y, r.width.max(1) as u32, r.height.max(1) as u32)
}

/// Converts a canonical [`ScreenRect`] back into an `obuntu-win-core` Win32 [`Rect`].
#[inline]
pub fn screen_to_rect(r: ScreenRect) -> Rect {
    Rect::new(r.x, r.y, r.w.min(i32::MAX as u32) as i32, r.h.min(i32::MAX as u32) as i32)
}

/// Loads `morphglass.json` from a specific directory, falling back to [`MorphGlassConfig::default`].
pub fn load_morphglass_config_from(dir: &Path) -> MorphGlassConfig {
    let path = dir.join("morphglass.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| MorphGlassConfig::from_json(&raw).ok())
        .unwrap_or_default()
        .clamped()
}

/// Loads the active MorphGlass config (`~/.config/osmund/morphglass.json` primary,
/// `~/.config/obuntu/morphglass.json` compat fallback).
pub fn load_morphglass_config() -> MorphGlassConfig {
    let primary = osmund_config_dir().join("morphglass.json");
    if primary.is_file() {
        return load_morphglass_config_from(&osmund_config_dir());
    }
    load_morphglass_config_from(&obuntu_config_dir())
}

/// Persists `morphglass.json` canonically to `~/.config/osmund/morphglass.json` and
/// mirrors to `~/.config/obuntu/morphglass.json` for backward compatibility.
pub fn save_morphglass_config(cfg: &MorphGlassConfig) -> Result<(), String> {
    let json = cfg.clamped().to_json();
    for dir in [osmund_config_dir(), obuntu_config_dir()] {
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        std::fs::write(dir.join("morphglass.json"), &json)
            .map_err(|e| format!("write morphglass.json: {e}"))?;
    }
    Ok(())
}

/// Returns `true` when MorphGlass magnetic fusion is active for the current Windows WM layout.
///
/// Active on `LayoutMode::Floating` (Freedom / MorphGlass free-canvas mode) when `cfg.enabled`
/// is true, or whenever the user explicitly selects `morphglass` mode.
#[inline]
pub fn is_morphglass_active(layout: LayoutMode, cfg: &MorphGlassConfig) -> bool {
    cfg.enabled && matches!(layout, LayoutMode::Floating)
}

/// Stateful Windows MorphGlass controller embedded inside `obuntu-win-wm`'s `WmRuntime`.
#[derive(Debug, Clone)]
pub struct WindowsMorphGlassController {
    engine: MorphGlassEngine,
    last_overlay_json: String,
}

impl Default for WindowsMorphGlassController {
    fn default() -> Self {
        Self::new(MorphGlassConfig::default())
    }
}

impl WindowsMorphGlassController {
    pub fn new(config: MorphGlassConfig) -> Self {
        let engine = MorphGlassEngine::new(config);
        Self {
            engine,
            last_overlay_json: String::new(),
        }
    }

    #[inline]
    pub fn engine(&self) -> &MorphGlassEngine {
        &self.engine
    }

    #[inline]
    pub fn engine_mut(&mut self) -> &mut MorphGlassEngine {
        &mut self.engine
    }

    #[inline]
    pub fn config(&self) -> MorphGlassConfig {
        self.engine.config()
    }

    pub fn reload_config(&mut self, config: MorphGlassConfig) -> String {
        self.engine.set_config(config);
        self.snapshot_overlay_json()
    }

    /// Synchronizes the visible top-level windows on the active workspace into the engine
    /// while preserving existing clusters and minimized cluster members.
    pub fn sync_visible_windows(&mut self, visible: &[(u64, ScreenRect)]) {
        for &(id, rect) in visible {
            if let Some(existing) = self.engine.window(id).copied() {
                let mut updated = existing;
                updated.rect = rect;
                updated.minimized = false;
                self.engine.register_window(updated);
            } else {
                self.engine.register_window(MorphWindow::new(id, rect));
            }
        }
    }

    /// Removes a closed/destroyed window from MorphGlass and returns updated overlay JSON if changed.
    pub fn unregister_window(&mut self, id: u64) -> Option<String> {
        let had = self.engine.window(id).is_some();
        self.engine.unregister_window(id);
        if had {
            self.changed_overlay_json()
        } else {
            None
        }
    }

    /// Handles a live window drag frame (`EVENT_OBJECT_LOCATIONCHANGE`):
    /// computes the magnetic metaball bridge and returns updated overlay JSON only if it changed.
    pub fn on_drag_move(
        &mut self,
        dragged_id: u64,
        candidate_rect: ScreenRect,
        safe_bounds: ScreenRect,
    ) -> Option<String> {
        let _ = self.engine.preview_drag(dragged_id, candidate_rect, safe_bounds);
        self.changed_overlay_json()
    }

    /// Handles a window drop (`EVENT_SYSTEM_MOVESIZEEND` for non-resize drags):
    /// - If `dragged_id` already belongs to a cluster and moved less than `breakaway_distance_px`
    ///   without fusing into another cluster, translates the entire cluster atomically clamped to
    ///   `safe_bounds` (`move_cluster`)!
    /// - Otherwise commits magnetic fusion or tear-away breakaway (`commit_drop`).
    ///
    /// Returns `(outcome_or_moved_members, overlay_json)`.
    pub fn on_drag_drop(
        &mut self,
        dragged_id: u64,
        start_rect: ScreenRect,
        dropped_rect: ScreenRect,
        safe_bounds: ScreenRect,
    ) -> (Option<FusionOutcome>, Vec<(u64, ScreenRect)>, String) {
        let existing = self.engine.window(dragged_id).copied();
        let dx = dropped_rect.x - start_rect.x;
        let dy = dropped_rect.y - start_rect.y;
        let drag_dist = dx.abs().max(dy.abs());

        // Atomic cluster move: if window is already in a cluster and wasn't torn past breakaway,
        // move all cluster siblings together clamped to DisplaySafeArea!
        if let Some(win) = existing {
            if let Some(cid) = win.cluster_id {
                let breakaway = i32::from(self.engine.config().breakaway_distance_px);
                if (dx != 0 || dy != 0)
                    && drag_dist < breakaway
                    && self.engine.move_cluster(cid, dx, dy, safe_bounds).is_some()
                {
                    let moved = self.cluster_member_rects(cid);
                    let json = self.snapshot_overlay_json();
                    return (None, moved, json);
                }
            }
        }

        let outcome = self.engine.commit_drop(dragged_id, dropped_rect, safe_bounds);
        let mut updates = Vec::new();
        if let Some(FusionOutcome::Fused { cluster_id, .. }) = &outcome {
            updates = self.cluster_member_rects(*cluster_id);
        }
        let json = self.snapshot_overlay_json();
        (outcome, updates, json)
    }

    /// Handles a border resize of a clustered window (`EVENT_SYSTEM_MOVESIZEEND` with `was_resize`):
    /// detects which shared [`ClusterDivider`] moved and resizes the adjacent fused window
    /// proportionally via [`MorphGlassEngine::resize_divider`].
    pub fn on_resize_shared_edge(
        &mut self,
        resized_id: u64,
        old_rect: ScreenRect,
        new_rect: ScreenRect,
    ) -> Option<(Vec<(u64, ScreenRect)>, String)> {
        let cid = self.engine.window(resized_id)?.cluster_id?;
        let dividers = self.engine.cluster(cid)?.dividers.clone();

        let dx_left = new_rect.x - old_rect.x;
        let dx_right = (new_rect.x + new_rect.w as i32) - (old_rect.x + old_rect.w as i32);
        let dy_top = new_rect.y - old_rect.y;
        let dy_bottom = (new_rect.y + new_rect.h as i32) - (old_rect.y + old_rect.h as i32);

        for (idx, div) in dividers.iter().enumerate() {
            let delta = match div.axis {
                DividerAxis::Vertical if div.first_id == resized_id && dx_right != 0 => {
                    Some(dx_right)
                }
                DividerAxis::Vertical if div.second_id == resized_id && dx_left != 0 => {
                    Some(dx_left)
                }
                DividerAxis::Horizontal if div.first_id == resized_id && dy_bottom != 0 => {
                    Some(dy_bottom)
                }
                DividerAxis::Horizontal if div.second_id == resized_id && dy_top != 0 => {
                    Some(dy_top)
                }
                _ => None,
            };
            if let Some(d) = delta {
                if self.engine.resize_divider(cid, idx, d) {
                    let updates = self.cluster_member_rects(cid);
                    let json = self.snapshot_overlay_json();
                    return Some((updates, json));
                }
            }
        }
        None
    }

    /// Collapses or restores all windows in `hwnd_id`'s cluster together when `group_minimize`
    /// is enabled. Returns `(member_ids, target_minimized, overlay_json)`.
    pub fn on_cluster_minimize_toggle(
        &mut self,
        hwnd_id: u64,
    ) -> Option<(Vec<u64>, bool, String)> {
        let cid = self.engine.window(hwnd_id)?.cluster_id?;
        let next_min = self.engine.toggle_cluster_minimize(cid)?;
        let members = self.engine.cluster(cid)?.members.clone();
        let json = self.snapshot_overlay_json();
        Some((members, next_min, json))
    }

    /// Synchronizes all managed windows and overlay state through a static-dispatch WM adapter.
    pub fn sync_to_wm<A: MorphGlassWmAdapter>(&self, adapter: &mut A) -> Result<(), A::Error> {
        self.engine.sync_to_wm(adapter)
    }

    pub fn has_active_visuals(&self) -> bool {
        self.engine.active_bridge().is_some() || self.engine.clusters().next().is_some()
    }

    pub fn snapshot_overlay_json(&mut self) -> String {
        let json = self.engine.to_overlay_json();
        self.last_overlay_json = json.clone();
        json
    }

    fn changed_overlay_json(&mut self) -> Option<String> {
        let json = self.engine.to_overlay_json();
        if json == self.last_overlay_json {
            None
        } else {
            self.last_overlay_json = json.clone();
            Some(json)
        }
    }

    fn cluster_member_rects(&self, cid: u64) -> Vec<(u64, ScreenRect)> {
        let Some(cluster) = self.engine.cluster(cid) else {
            return Vec::new();
        };
        cluster
            .members
            .iter()
            .filter_map(|&wid| self.engine.window(wid).map(|w| (wid, w.rect)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockWmAdapter {
        rects: Vec<(u64, ScreenRect)>,
        minimized: Vec<(u64, bool)>,
        overlays: Vec<String>,
    }

    impl MorphGlassWmAdapter for MockWmAdapter {
        type Error = ();
        fn apply_window_rect(&mut self, window_id: u64, rect: ScreenRect) -> Result<(), ()> {
            self.rects.push((window_id, rect));
            Ok(())
        }
        fn set_window_minimized(&mut self, window_id: u64, minimized: bool) -> Result<(), ()> {
            self.minimized.push((window_id, minimized));
            Ok(())
        }
        fn publish_overlay_json(&mut self, overlay_json: &str) -> Result<(), ()> {
            self.overlays.push(overlay_json.to_string());
            Ok(())
        }
    }

    #[test]
    fn morphglass_controller_full_lifecycle_fusion_resize_move_minimize_breakaway() {
        let safe = ScreenRect::new(160, 28, 1760, 1004);
        let mut ctrl = WindowsMorphGlassController::new(MorphGlassConfig::default());
        let a_rect = ScreenRect::new(200, 100, 500, 420);
        let b_start = ScreenRect::new(760, 100, 500, 420);
        ctrl.sync_visible_windows(&[(1, a_rect), (2, b_start)]);

        // 1. Live drag within snap_distance_px emits metaball bridge overlay JSON
        let b_near = ScreenRect::new(720, 100, 500, 420);
        let bridge_json = ctrl
            .on_drag_move(2, b_near, safe)
            .expect("metaball bridge should emit overlay JSON");
        assert!(bridge_json.contains("\"bridge\":{"));
        assert!(bridge_json.contains("\"from_id\":2"));

        // 2. Drop within fuse_distance_px fuses into a unified MorphCluster
        let b_drop = ScreenRect::new(708, 100, 500, 420);
        let (outcome, fused_rects, fused_json) = ctrl.on_drag_drop(2, b_start, b_drop, safe);
        let cid = match outcome {
            Some(FusionOutcome::Fused { cluster_id, members, .. }) => {
                assert_eq!(members, vec![1, 2]);
                cluster_id
            }
            other => panic!("expected Fused outcome, got {other:?}"),
        };
        assert_eq!(fused_rects.len(), 2);
        assert!(fused_json.contains("\"clusters\":[{\"id\":1"));

        // 3. Shared-edge resize propagates proportionally to adjacent window
        let a_before = ctrl.engine().window(1).unwrap().rect;
        let a_resized = ScreenRect::new(a_before.x, a_before.y, a_before.w + 60, a_before.h);
        let (resized_rects, _) = ctrl
            .on_resize_shared_edge(1, a_before, a_resized)
            .expect("shared edge resize should update both windows");
        let w1 = resized_rects.iter().find(|&&(id, _)| id == 1).unwrap().1;
        let w2 = resized_rects.iter().find(|&&(id, _)| id == 2).unwrap().1;
        assert_eq!(w1.w, a_before.w + 60);
        assert_eq!(w2.w, 500 - 60);

        // 4. Atomic cluster move stays clamped to DisplaySafeArea (left >= 160)
        let cur_a = ctrl.engine().window(1).unwrap().rect;
        let (_, moved_rects, _) = ctrl.on_drag_drop(
            1,
            cur_a,
            ScreenRect::new(cur_a.x - 20, cur_a.y + 15, cur_a.w, cur_a.h),
            safe,
        );
        assert_eq!(moved_rects.len(), 2);
        assert!(moved_rects.iter().all(|(_, r)| r.x >= safe.x));

        // 5. Group minimize collapses both windows together
        let (members, min_state, _) = ctrl
            .on_cluster_minimize_toggle(1)
            .expect("cluster minimize toggle");
        assert_eq!(members, vec![1, 2]);
        assert!(min_state);
        assert!(ctrl.engine().cluster(cid).unwrap().minimized);

        // Restore
        let (_, min_state2, _) = ctrl.on_cluster_minimize_toggle(2).unwrap();
        assert!(!min_state2);

        // 6. Static-dispatch MorphGlassWmAdapter sync
        let mut adapter = MockWmAdapter {
            rects: Vec::new(),
            minimized: Vec::new(),
            overlays: Vec::new(),
        };
        ctrl.sync_to_wm(&mut adapter).unwrap();
        assert_eq!(adapter.rects.len(), 2);
        assert_eq!(adapter.overlays.len(), 1);

        // 7. Tear-away breakaway past breakaway_distance_px detaches cleanly
        let b_now = ctrl.engine().window(2).unwrap().rect;
        let b_far = ScreenRect::new(b_now.x + b_now.w as i32 + 80, b_now.y, b_now.w, b_now.h);
        let (detach, _, _) = ctrl.on_drag_drop(2, b_now, b_far, safe);
        assert!(matches!(detach, Some(FusionOutcome::Detached { id: 2, .. })));
    }

    #[test]
    fn morphglass_config_json_roundtrip_and_layout_activation() {
        let tmp = std::env::temp_dir().join(format!("osmund-mg-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let cfg = MorphGlassConfig {
            enabled: true,
            snap_distance_px: 40,
            fuse_distance_px: 18,
            ..MorphGlassConfig::default()
        };
        std::fs::write(tmp.join("morphglass.json"), cfg.to_json()).unwrap();
        let loaded = load_morphglass_config_from(&tmp);
        assert_eq!(loaded, cfg);
        assert!(is_morphglass_active(LayoutMode::Floating, &loaded));
        assert!(!is_morphglass_active(LayoutMode::Dwindle, &loaded));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
