#![forbid(unsafe_code)]
//! Canonical cross-OS **MorphGlass** liquid window-fusion engine (`#![forbid(unsafe_code)]`, zero `dyn`).
//!
//! MorphGlass is available both as:
//! - A dedicated window layout mode (`WindowLayoutMode::MorphGlass`), and
//! - An interactive capability enabled on `WindowLayoutMode::Freedom` (`morphglass_enabled = true`).
//!
//! When a user drags a window near another window or existing cluster, their translucent Liquid Glass
//! rims magnetically stretch a smooth metaball bridge across the gap (`MetaballBridge`). Dropping
//! within `fuse_distance_px` fuses them into a single unified `MorphCluster` sharing one continuous
//! outer Liquid Glass shell and inner hairline dividers, with atomic cluster move, shared-edge
//! proportional resize, whole-cluster minimize/restore, and clean tear-away breakaway.

use crate::{push_json_string, ScreenRect};
use std::collections::BTreeMap;

/// Schema version for `~/.config/osmund/morphglass.json`.
pub const MORPHGLASS_CONFIG_SCHEMA: &str = "osmund.morphglass/v1";

/// Minimum window dimensions enforced during shared-edge cluster resizing.
pub const MIN_MORPH_WINDOW_W: u16 = 240;
pub const MIN_MORPH_WINDOW_H: u16 = 160;

/// Persistent user/layout configuration for MorphGlass (`~/.config/osmund/morphglass.json`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphGlassConfig {
    pub enabled: bool,
    /// Proximity in px where magnetic metaball liquid bridging begins (`12..=96`).
    pub snap_distance_px: u16,
    /// Proximity in px on drop that commits fusion into a unified cluster (`4..=64`).
    pub fuse_distance_px: u16,
    /// Drag-away distance in px required to detach a window from its cluster (`16..=160`).
    pub breakaway_distance_px: u16,
    /// Outer Liquid Glass rim padding around windows and fused clusters (`2..=24`).
    pub shell_padding_px: u16,
    /// Inner hairline divider gap between fused tiles (`1..=8`).
    pub inner_divider_px: u16,
    /// Outer corner radius of the unified MorphGlass shell (`8..=32`).
    pub corner_radius_px: u16,
    /// Smooth-minimum liquid bridge viscosity (`0.10..=1.00`).
    pub metaball_tension: f32,
    /// Collapse and restore all fused windows together as one dock stack.
    pub group_minimize: bool,
    /// Dragging a shared divider resizes adjacent fused windows proportionally.
    pub shared_edge_resize: bool,
}

impl Default for MorphGlassConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            snap_distance_px: 36,
            fuse_distance_px: 16,
            breakaway_distance_px: 48,
            shell_padding_px: 8,
            inner_divider_px: 2,
            corner_radius_px: 18,
            metaball_tension: 0.62,
            group_minimize: true,
            shared_edge_resize: true,
        }
    }
}

impl MorphGlassConfig {
    /// Clamps every parameter to safe, halo-free, non-lockout bounds.
    #[inline]
    pub fn clamped(mut self) -> Self {
        self.snap_distance_px = self.snap_distance_px.clamp(12, 96);
        self.fuse_distance_px = self.fuse_distance_px.clamp(4, self.snap_distance_px.min(64));
        self.breakaway_distance_px = self.breakaway_distance_px.clamp(16, 160);
        self.shell_padding_px = self.shell_padding_px.clamp(2, 24);
        self.inner_divider_px = self.inner_divider_px.clamp(1, 8);
        self.corner_radius_px = self.corner_radius_px.clamp(8, 32);
        self.metaball_tension = if self.metaball_tension.is_finite() {
            self.metaball_tension.clamp(0.10, 1.00)
        } else {
            0.62
        };
        self
    }

    /// Serializes to deterministic canonical JSON for `~/.config/osmund/morphglass.json`.
    pub fn to_json(&self) -> String {
        let c = self.clamped();
        let mut out = String::with_capacity(280);
        out.push_str("{\"schema\":");
        push_json_string(&mut out, MORPHGLASS_CONFIG_SCHEMA);
        out.push_str(",\"enabled\":");
        out.push_str(if c.enabled { "true" } else { "false" });
        out.push_str(",\"snap_distance_px\":");
        out.push_str(&c.snap_distance_px.to_string());
        out.push_str(",\"fuse_distance_px\":");
        out.push_str(&c.fuse_distance_px.to_string());
        out.push_str(",\"breakaway_distance_px\":");
        out.push_str(&c.breakaway_distance_px.to_string());
        out.push_str(",\"shell_padding_px\":");
        out.push_str(&c.shell_padding_px.to_string());
        out.push_str(",\"inner_divider_px\":");
        out.push_str(&c.inner_divider_px.to_string());
        out.push_str(",\"corner_radius_px\":");
        out.push_str(&c.corner_radius_px.to_string());
        out.push_str(",\"metaball_tension\":");
        out.push_str(&format!("{:.2}", c.metaball_tension));
        out.push_str(",\"group_minimize\":");
        out.push_str(if c.group_minimize { "true" } else { "false" });
        out.push_str(",\"shared_edge_resize\":");
        out.push_str(if c.shared_edge_resize { "true" } else { "false" });
        out.push('}');
        out
    }

    /// Parses `~/.config/osmund/morphglass.json` safely with defaults for omitted fields.
    pub fn from_json(input: &str) -> Result<Self, String> {
        let pairs = parse_flat_config_json(input)?;
        let mut cfg = Self::default();
        for (k, v) in pairs {
            match (k.as_str(), v) {
                ("schema", ConfigJsonVal::Str) => {}
                ("enabled", ConfigJsonVal::Bool(b)) => cfg.enabled = b,
                ("snap_distance_px", ConfigJsonVal::Num(n)) => {
                    cfg.snap_distance_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("fuse_distance_px", ConfigJsonVal::Num(n)) => {
                    cfg.fuse_distance_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("breakaway_distance_px", ConfigJsonVal::Num(n)) => {
                    cfg.breakaway_distance_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("shell_padding_px", ConfigJsonVal::Num(n)) => {
                    cfg.shell_padding_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("inner_divider_px", ConfigJsonVal::Num(n)) => {
                    cfg.inner_divider_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("corner_radius_px", ConfigJsonVal::Num(n)) => {
                    cfg.corner_radius_px = n.clamp(0.0, 65535.0) as u16;
                }
                ("metaball_tension", ConfigJsonVal::Num(n)) => cfg.metaball_tension = n as f32,
                ("group_minimize", ConfigJsonVal::Bool(b)) => cfg.group_minimize = b,
                ("shared_edge_resize", ConfigJsonVal::Bool(b)) => cfg.shared_edge_resize = b,
                (other, _) => return Err(format!("invalid morphglass config field or type: {other}")),
            }
        }
        Ok(cfg.clamped())
    }
}

/// Which edge of the target window/cluster a dragged window is magnetically docking against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockEdge {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// Orientation of an interactive hairline divider inside a fused `MorphCluster`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DividerAxis {
    Vertical,
    Horizontal,
}

impl DividerAxis {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }
}

/// A draggable shared divider between two adjacent fused windows inside a `MorphCluster`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClusterDivider {
    pub axis: DividerAxis,
    pub rect: ScreenRect,
    pub first_id: u64,
    pub second_id: u64,
}

/// Live magnetic liquid-surface-tension bridge rendered while dragging near a snap target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetaballBridge {
    pub from_id: u64,
    pub to_id: u64,
    pub edge: DockEdge,
    /// Smooth-step liquid bridge tension in `[0.0, 1.0]` (`1.0` = ready to fuse on release).
    pub strength: f32,
    /// Bounding rectangle of the glowing metaball neck between the two glass rims.
    pub bridge_rect: ScreenRect,
    /// Waist thickness of the liquid neck in px.
    pub control_neck_px: u16,
    /// Candidate snapped rectangle if the user releases now.
    pub snapped_rect: ScreenRect,
}

/// A managed window participating in MorphGlass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MorphWindow {
    pub id: u64,
    pub rect: ScreenRect,
    pub cluster_id: Option<u64>,
    pub min_w: u16,
    pub min_h: u16,
    pub minimized: bool,
}

impl MorphWindow {
    pub const fn new(id: u64, rect: ScreenRect) -> Self {
        Self {
            id,
            rect,
            cluster_id: None,
            min_w: MIN_MORPH_WINDOW_W,
            min_h: MIN_MORPH_WINDOW_H,
            minimized: false,
        }
    }
}

/// A unified MorphGlass container holding two or more fused windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorphCluster {
    pub id: u64,
    pub members: Vec<u64>,
    pub bounds: ScreenRect,
    pub dividers: Vec<ClusterDivider>,
    pub minimized: bool,
}

/// Outcome of committing a window drop in `MorphGlassEngine::commit_drop`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FusionOutcome {
    /// Window remained independent (moved to `rect`).
    Free { id: u64, rect: ScreenRect },
    /// Window fused with another window or joined an existing `MorphCluster`.
    Fused {
        cluster_id: u64,
        members: Vec<u64>,
        bounds: ScreenRect,
    },
    /// Window broke away from its previous cluster cleanly back into a free floating window.
    Detached {
        id: u64,
        former_cluster_id: u64,
        rect: ScreenRect,
    },
}

/// Zero-`dyn` compositor/WM adapter trait implemented by `osmund-wm`, Linux Hyprland IPC,
/// Windows `obuntu-win-wm`, and `osmund-shell`.
pub trait MorphGlassWmAdapter {
    type Error;

    fn apply_window_rect(&mut self, window_id: u64, rect: ScreenRect) -> Result<(), Self::Error>;
    fn set_window_minimized(&mut self, window_id: u64, minimized: bool) -> Result<(), Self::Error>;
    fn publish_overlay_json(&mut self, overlay_json: &str) -> Result<(), Self::Error>;
}

/// Deterministic, zero-`unsafe`, zero-`dyn` MorphGlass cluster & metaball fusion engine.
#[derive(Debug, Clone)]
pub struct MorphGlassEngine {
    config: MorphGlassConfig,
    next_cluster_id: u64,
    windows: BTreeMap<u64, MorphWindow>,
    clusters: BTreeMap<u64, MorphCluster>,
    active_bridge: Option<MetaballBridge>,
}

impl Default for MorphGlassEngine {
    fn default() -> Self {
        Self::new(MorphGlassConfig::default())
    }
}

impl MorphGlassEngine {
    pub fn new(config: MorphGlassConfig) -> Self {
        Self {
            config: config.clamped(),
            next_cluster_id: 1,
            windows: BTreeMap::new(),
            clusters: BTreeMap::new(),
            active_bridge: None,
        }
    }

    #[inline]
    pub const fn config(&self) -> MorphGlassConfig {
        self.config
    }

    pub fn set_config(&mut self, config: MorphGlassConfig) {
        self.config = config.clamped();
        if !self.config.enabled {
            self.active_bridge = None;
        }
    }

    pub fn register_window(&mut self, window: MorphWindow) {
        self.windows.insert(window.id, window);
    }

    pub fn unregister_window(&mut self, id: u64) {
        if let Some(w) = self.windows.remove(&id) {
            if let Some(cid) = w.cluster_id {
                self.remove_member_from_cluster(cid, id);
            }
        }
        if self
            .active_bridge
            .is_some_and(|b| b.from_id == id || b.to_id == id)
        {
            self.active_bridge = None;
        }
    }

    pub fn window(&self, id: u64) -> Option<&MorphWindow> {
        self.windows.get(&id)
    }

    pub fn window_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.windows.keys().copied()
    }

    pub fn cluster(&self, cluster_id: u64) -> Option<&MorphCluster> {
        self.clusters.get(&cluster_id)
    }

    pub fn clusters(&self) -> impl Iterator<Item = &MorphCluster> {
        self.clusters.values()
    }

    pub fn active_bridge(&self) -> Option<MetaballBridge> {
        self.active_bridge
    }

    /// Evaluates magnetic metaball proximity while the user is dragging `dragged_id`.
    /// Returns `Some(MetaballBridge)` when within `snap_distance_px` of another visible window.
    pub fn preview_drag(
        &mut self,
        dragged_id: u64,
        candidate_rect: ScreenRect,
        safe_bounds: ScreenRect,
    ) -> Option<MetaballBridge> {
        if !self.config.enabled {
            self.active_bridge = None;
            return None;
        }
        let dragged = self.windows.get(&dragged_id).copied()?;
        let clamped_cand = clamp_rect_to_safe(candidate_rect, safe_bounds);
        let snap_px = i32::from(self.config.snap_distance_px);
        let fuse_px = i32::from(self.config.fuse_distance_px);
        let gap = i32::from(self.config.inner_divider_px);

        let mut best: Option<(i32, MetaballBridge)> = None;

        for (&other_id, other) in &self.windows {
            if other_id == dragged_id || other.minimized {
                continue;
            }
            if dragged.cluster_id.is_some() && dragged.cluster_id == other.cluster_id {
                continue;
            }

            if let Some((dist, bridge)) = compute_bridge_candidate(
                dragged_id,
                clamped_cand,
                other_id,
                other.rect,
                snap_px,
                fuse_px,
                gap,
                self.config.metaball_tension,
                safe_bounds,
            ) {
                if best.as_ref().is_none_or(|(best_d, _)| dist < *best_d) {
                    best = Some((dist, bridge));
                }
            }
        }

        self.active_bridge = best.map(|(_, b)| b);
        self.active_bridge
    }

    /// Commits a window drop: fuses into a unified `MorphCluster` if within `fuse_distance_px`,
    /// detaches if dragged past `breakaway_distance_px` from its current cluster, or leaves free.
    pub fn commit_drop(
        &mut self,
        dragged_id: u64,
        dropped_rect: ScreenRect,
        safe_bounds: ScreenRect,
    ) -> Option<FusionOutcome> {
        let existing = self.windows.get(&dragged_id).copied()?;
        let clamped_drop = clamp_rect_to_safe(dropped_rect, safe_bounds);
        self.active_bridge = None;

        if !self.config.enabled {
            if let Some(w) = self.windows.get_mut(&dragged_id) {
                w.rect = clamped_drop;
            }
            return Some(FusionOutcome::Free {
                id: dragged_id,
                rect: clamped_drop,
            });
        }

        if let Some(cid) = existing.cluster_id {
            if let Some(cluster) = self.clusters.get(&cid) {
                let dist_from_cluster = rect_gap_distance(clamped_drop, cluster.bounds);
                if dist_from_cluster >= i32::from(self.config.breakaway_distance_px) {
                    self.remove_member_from_cluster(cid, dragged_id);
                    if let Some(w) = self.windows.get_mut(&dragged_id) {
                        w.rect = clamped_drop;
                        w.cluster_id = None;
                    }
                    return Some(FusionOutcome::Detached {
                        id: dragged_id,
                        former_cluster_id: cid,
                        rect: clamped_drop,
                    });
                }
            }
        }

        let fuse_px = i32::from(self.config.fuse_distance_px);
        let gap = i32::from(self.config.inner_divider_px);
        let mut best: Option<(i32, MetaballBridge)> = None;

        for (&other_id, other) in &self.windows {
            if other_id == dragged_id || other.minimized {
                continue;
            }
            if existing.cluster_id.is_some() && existing.cluster_id == other.cluster_id {
                continue;
            }
            if let Some((dist, bridge)) = compute_bridge_candidate(
                dragged_id,
                clamped_drop,
                other_id,
                other.rect,
                fuse_px,
                fuse_px,
                gap,
                self.config.metaball_tension,
                safe_bounds,
            ) {
                if dist <= fuse_px && best.as_ref().is_none_or(|(bd, _)| dist < *bd) {
                    best = Some((dist, bridge));
                }
            }
        }

        if let Some((_, bridge)) = best {
            if let Some(old_cid) = existing.cluster_id {
                self.remove_member_from_cluster(old_cid, dragged_id);
            }
            let target_cluster_id = self.windows.get(&bridge.to_id).and_then(|w| w.cluster_id);

            let cid = match target_cluster_id {
                Some(existing_cid) => existing_cid,
                None => {
                    let new_id = self.next_cluster_id;
                    self.next_cluster_id += 1;
                    self.clusters.insert(
                        new_id,
                        MorphCluster {
                            id: new_id,
                            members: vec![bridge.to_id],
                            bounds: self.windows[&bridge.to_id].rect,
                            dividers: Vec::new(),
                            minimized: false,
                        },
                    );
                    if let Some(tw) = self.windows.get_mut(&bridge.to_id) {
                        tw.cluster_id = Some(new_id);
                    }
                    new_id
                }
            };

            if let Some(dw) = self.windows.get_mut(&dragged_id) {
                dw.rect = bridge.snapped_rect;
                dw.cluster_id = Some(cid);
            }
            if let Some(cluster) = self.clusters.get_mut(&cid) {
                if !cluster.members.contains(&dragged_id) {
                    cluster.members.push(dragged_id);
                }
            }
            self.recompute_cluster(cid);
            let cluster = self.clusters.get(&cid)?;
            return Some(FusionOutcome::Fused {
                cluster_id: cid,
                members: cluster.members.clone(),
                bounds: cluster.bounds,
            });
        }

        if let Some(w) = self.windows.get_mut(&dragged_id) {
            w.rect = clamped_drop;
        }
        Some(FusionOutcome::Free {
            id: dragged_id,
            rect: clamped_drop,
        })
    }

    /// Fuses registered, loose windows where they stand (e.g. a cluster that changed workspace).
    pub fn fuse_windows(&mut self, ids: &[u64]) -> Option<u64> {
        let loose = |id: &u64| self.windows.get(id).is_some_and(|w| w.cluster_id.is_none());
        if ids.len() < 2 || !ids.iter().all(loose) {
            return None;
        }
        let cid = self.next_cluster_id;
        self.next_cluster_id += 1;
        for id in ids {
            if let Some(w) = self.windows.get_mut(id) {
                w.cluster_id = Some(cid);
            }
        }
        self.clusters.insert(
            cid,
            MorphCluster {
                id: cid,
                members: ids.to_vec(),
                bounds: self.windows[&ids[0]].rect,
                dividers: Vec::new(),
                minimized: false,
            },
        );
        self.recompute_cluster(cid);
        Some(cid)
    }

    /// Moves all windows in a fused cluster together atomically, clamped inside `safe_bounds`.
    pub fn move_cluster(
        &mut self,
        cluster_id: u64,
        dx: i32,
        dy: i32,
        safe_bounds: ScreenRect,
    ) -> Option<ScreenRect> {
        let cluster = self.clusters.get(&cluster_id)?;
        let b = cluster.bounds;
        let max_x = safe_bounds.x + (safe_bounds.w.saturating_sub(b.w) as i32);
        let max_y = safe_bounds.y + (safe_bounds.h.saturating_sub(b.h) as i32);
        let target_x = (b.x + dx).clamp(safe_bounds.x, max_x.max(safe_bounds.x));
        let target_y = (b.y + dy).clamp(safe_bounds.y, max_y.max(safe_bounds.y));
        let actual_dx = target_x - b.x;
        let actual_dy = target_y - b.y;
        let members = cluster.members.clone();

        for wid in members {
            if let Some(w) = self.windows.get_mut(&wid) {
                w.rect.x += actual_dx;
                w.rect.y += actual_dy;
            }
        }
        self.recompute_cluster(cluster_id);
        self.clusters.get(&cluster_id).map(|c| c.bounds)
    }

    /// Proportionally resizes the two adjacent windows sharing `divider_index` inside a cluster.
    pub fn resize_divider(
        &mut self,
        cluster_id: u64,
        divider_index: usize,
        delta_px: i32,
    ) -> bool {
        if !self.config.shared_edge_resize {
            return false;
        }
        let Some(divider) = self
            .clusters
            .get(&cluster_id)
            .and_then(|c| c.dividers.get(divider_index))
            .copied()
        else {
            return false;
        };
        let (Some(a), Some(b)) = (
            self.windows.get(&divider.first_id).copied(),
            self.windows.get(&divider.second_id).copied(),
        ) else {
            return false;
        };

        match divider.axis {
            DividerAxis::Vertical => {
                let min_delta = i32::from(a.min_w) - (a.rect.w as i32);
                let max_delta = (b.rect.w as i32) - i32::from(b.min_w);
                if min_delta > max_delta {
                    return false;
                }
                let d = delta_px.clamp(min_delta, max_delta);
                if let Some(wa) = self.windows.get_mut(&a.id) {
                    wa.rect.w = ((wa.rect.w as i32) + d).max(1) as u32;
                }
                if let Some(wb) = self.windows.get_mut(&b.id) {
                    wb.rect.x += d;
                    wb.rect.w = ((wb.rect.w as i32) - d).max(1) as u32;
                }
            }
            DividerAxis::Horizontal => {
                let min_delta = i32::from(a.min_h) - (a.rect.h as i32);
                let max_delta = (b.rect.h as i32) - i32::from(b.min_h);
                if min_delta > max_delta {
                    return false;
                }
                let d = delta_px.clamp(min_delta, max_delta);
                if let Some(wa) = self.windows.get_mut(&a.id) {
                    wa.rect.h = ((wa.rect.h as i32) + d).max(1) as u32;
                }
                if let Some(wb) = self.windows.get_mut(&b.id) {
                    wb.rect.y += d;
                    wb.rect.h = ((wb.rect.h as i32) - d).max(1) as u32;
                }
            }
        }
        self.recompute_cluster(cluster_id);
        true
    }

    /// Collapses or restores all windows in a fused cluster together as one dock stack.
    pub fn toggle_cluster_minimize(&mut self, cluster_id: u64) -> Option<bool> {
        if !self.config.group_minimize {
            return None;
        }
        let next_state = !self.clusters.get(&cluster_id)?.minimized;
        let members = self.clusters.get(&cluster_id)?.members.clone();
        if let Some(c) = self.clusters.get_mut(&cluster_id) {
            c.minimized = next_state;
        }
        for wid in members {
            if let Some(w) = self.windows.get_mut(&wid) {
                w.minimized = next_state;
            }
        }
        Some(next_state)
    }

    /// Synchronizes all cluster window geometries and overlay state through a static-dispatch WM adapter.
    pub fn sync_to_wm<A: MorphGlassWmAdapter>(&self, adapter: &mut A) -> Result<(), A::Error> {
        for w in self.windows.values() {
            adapter.apply_window_rect(w.id, w.rect)?;
            adapter.set_window_minimized(w.id, w.minimized)?;
        }
        let json = self.to_overlay_json();
        adapter.publish_overlay_json(&json)
    }

    /// Emits a compact JSON snapshot consumed by `MorphGlassOverlay.qml`, `osmund-wm`, and `osmund-shell`.
    pub fn to_overlay_json(&self) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\"enabled\":");
        out.push_str(if self.config.enabled { "true" } else { "false" });
        out.push_str(",\"shell_padding_px\":");
        out.push_str(&self.config.shell_padding_px.to_string());
        out.push_str(",\"corner_radius_px\":");
        out.push_str(&self.config.corner_radius_px.to_string());
        out.push_str(",\"bridge\":");
        match self.active_bridge {
            None => out.push_str("null"),
            Some(b) => {
                out.push_str("{\"from_id\":");
                out.push_str(&b.from_id.to_string());
                out.push_str(",\"to_id\":");
                out.push_str(&b.to_id.to_string());
                out.push_str(",\"edge\":");
                push_json_string(&mut out, b.edge.as_str());
                out.push_str(",\"strength\":");
                out.push_str(&format!("{:.3}", b.strength));
                out.push_str(",\"control_neck_px\":");
                out.push_str(&b.control_neck_px.to_string());
                out.push_str(",\"rect\":");
                push_rect_json(&mut out, b.bridge_rect);
                out.push_str(",\"snapped_rect\":");
                push_rect_json(&mut out, b.snapped_rect);
                out.push('}');
            }
        }
        out.push_str(",\"clusters\":[");
        for (idx, c) in self.clusters.values().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"id\":");
            out.push_str(&c.id.to_string());
            out.push_str(",\"minimized\":");
            out.push_str(if c.minimized { "true" } else { "false" });
            out.push_str(",\"bounds\":");
            push_rect_json(&mut out, c.bounds);
            out.push_str(",\"members\":[");
            for (mi, mid) in c.members.iter().enumerate() {
                if mi > 0 {
                    out.push(',');
                }
                out.push_str(&mid.to_string());
            }
            out.push_str("],\"dividers\":[");
            for (di, d) in c.dividers.iter().enumerate() {
                if di > 0 {
                    out.push(',');
                }
                out.push_str("{\"axis\":");
                push_json_string(&mut out, d.axis.as_str());
                out.push_str(",\"first_id\":");
                out.push_str(&d.first_id.to_string());
                out.push_str(",\"second_id\":");
                out.push_str(&d.second_id.to_string());
                out.push_str(",\"rect\":");
                push_rect_json(&mut out, d.rect);
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        out
    }

    fn remove_member_from_cluster(&mut self, cluster_id: u64, member_id: u64) {
        let mut dissolve_sole: Option<u64> = None;
        if let Some(c) = self.clusters.get_mut(&cluster_id) {
            c.members.retain(|&m| m != member_id);
            if c.members.len() <= 1 {
                dissolve_sole = c.members.first().copied();
            }
        }
        if let Some(sole_id) = dissolve_sole {
            self.clusters.remove(&cluster_id);
            if let Some(w) = self.windows.get_mut(&sole_id) {
                w.cluster_id = None;
            }
        } else if self
            .clusters
            .get(&cluster_id)
            .is_some_and(|c| c.members.is_empty())
        {
            self.clusters.remove(&cluster_id);
        } else {
            self.recompute_cluster(cluster_id);
        }
    }

    fn recompute_cluster(&mut self, cluster_id: u64) {
        let Some(members) = self.clusters.get(&cluster_id).map(|c| c.members.clone()) else {
            return;
        };
        if members.is_empty() {
            self.clusters.remove(&cluster_id);
            return;
        }
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_r = i32::MIN;
        let mut max_b = i32::MIN;
        let rects: Vec<(u64, ScreenRect)> = members
            .iter()
            .filter_map(|&id| self.windows.get(&id).map(|w| (id, w.rect)))
            .collect();
        for &(_, r) in &rects {
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y);
            max_r = max_r.max(r.x + (r.w as i32));
            max_b = max_b.max(r.y + (r.h as i32));
        }
        let tol = i32::from(self.config.inner_divider_px) + 4;
        let div_w = u32::from(self.config.inner_divider_px).max(2);
        let mut dividers = Vec::new();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (id_a, a) = rects[i];
                let (id_b, b) = rects[j];
                let a_r = a.x + (a.w as i32);
                let b_r = b.x + (b.w as i32);
                let a_b = a.y + (a.h as i32);
                let b_b = b.y + (b.h as i32);

                let y_ov_start = a.y.max(b.y);
                let y_ov_end = a_b.min(b_b);
                if y_ov_end - y_ov_start >= 40 {
                    let span = (y_ov_end - y_ov_start) as u32;
                    if (b.x - a_r).abs() <= tol {
                        dividers.push(ClusterDivider {
                            axis: DividerAxis::Vertical,
                            rect: ScreenRect::new(a_r, y_ov_start, div_w, span),
                            first_id: id_a,
                            second_id: id_b,
                        });
                    } else if (a.x - b_r).abs() <= tol {
                        dividers.push(ClusterDivider {
                            axis: DividerAxis::Vertical,
                            rect: ScreenRect::new(b_r, y_ov_start, div_w, span),
                            first_id: id_b,
                            second_id: id_a,
                        });
                    }
                }

                let x_ov_start = a.x.max(b.x);
                let x_ov_end = a_r.min(b_r);
                if x_ov_end - x_ov_start >= 40 {
                    let span = (x_ov_end - x_ov_start) as u32;
                    if (b.y - a_b).abs() <= tol {
                        dividers.push(ClusterDivider {
                            axis: DividerAxis::Horizontal,
                            rect: ScreenRect::new(x_ov_start, a_b, span, div_w),
                            first_id: id_a,
                            second_id: id_b,
                        });
                    } else if (a.y - b_b).abs() <= tol {
                        dividers.push(ClusterDivider {
                            axis: DividerAxis::Horizontal,
                            rect: ScreenRect::new(x_ov_start, b_b, span, div_w),
                            first_id: id_b,
                            second_id: id_a,
                        });
                    }
                }
            }
        }
        if let Some(c) = self.clusters.get_mut(&cluster_id) {
            c.bounds = ScreenRect::new(
                min_x,
                min_y,
                (max_r - min_x).max(0) as u32,
                (max_b - min_y).max(0) as u32,
            );
            c.dividers = dividers;
        }
    }
}

fn push_rect_json(out: &mut String, r: ScreenRect) {
    out.push_str("{\"x\":");
    out.push_str(&r.x.to_string());
    out.push_str(",\"y\":");
    out.push_str(&r.y.to_string());
    out.push_str(",\"w\":");
    out.push_str(&r.w.to_string());
    out.push_str(",\"h\":");
    out.push_str(&r.h.to_string());
    out.push('}');
}

fn clamp_rect_to_safe(r: ScreenRect, safe: ScreenRect) -> ScreenRect {
    let w = r.w.clamp(1, safe.w.max(1));
    let h = r.h.clamp(1, safe.h.max(1));
    let max_x = safe.x + (safe.w.saturating_sub(w) as i32);
    let max_y = safe.y + (safe.h.saturating_sub(h) as i32);
    ScreenRect::new(
        r.x.clamp(safe.x, max_x.max(safe.x)),
        r.y.clamp(safe.y, max_y.max(safe.y)),
        w,
        h,
    )
}

fn rect_gap_distance(a: ScreenRect, b: ScreenRect) -> i32 {
    let a_r = a.x + (a.w as i32);
    let b_r = b.x + (b.w as i32);
    let a_b = a.y + (a.h as i32);
    let b_b = b.y + (b.h as i32);
    let dx = if a_r < b.x {
        b.x - a_r
    } else if b_r < a.x {
        a.x - b_r
    } else {
        0
    };
    let dy = if a_b < b.y {
        b.y - a_b
    } else if b_b < a.y {
        a.y - b_b
    } else {
        0
    };
    dx.max(dy)
}

#[allow(clippy::too_many_arguments)]
fn compute_bridge_candidate(
    from_id: u64,
    cand: ScreenRect,
    to_id: u64,
    target: ScreenRect,
    max_snap_px: i32,
    fuse_px: i32,
    gap: i32,
    tension: f32,
    safe_bounds: ScreenRect,
) -> Option<(i32, MetaballBridge)> {
    let c_r = cand.x + (cand.w as i32);
    let c_b = cand.y + (cand.h as i32);
    let t_r = target.x + (target.w as i32);
    let t_b = target.y + (target.h as i32);

    let y_ov_start = cand.y.max(target.y);
    let y_ov_end = c_b.min(t_b);
    let y_overlap = y_ov_end - y_ov_start;

    let x_ov_start = cand.x.max(target.x);
    let x_ov_end = c_r.min(t_r);
    let x_overlap = x_ov_end - x_ov_start;

    let mut best: Option<(i32, DockEdge, ScreenRect, ScreenRect)> = None;

    if y_overlap >= 48 {
        let dist_right = (cand.x - t_r).abs();
        if dist_right <= max_snap_px {
            let bx = t_r.min(cand.x);
            let bw = (cand.x - t_r).abs().max(gap) as u32;
            let bridge_rect = ScreenRect::new(bx, y_ov_start, bw, y_overlap as u32);
            let snapped = clamp_rect_to_safe(
                ScreenRect::new(t_r + gap, cand.y, cand.w, cand.h),
                safe_bounds,
            );
            best = Some((dist_right, DockEdge::Right, bridge_rect, snapped));
        }
        let dist_left = (target.x - c_r).abs();
        if dist_left <= max_snap_px && best.as_ref().is_none_or(|(d, _, _, _)| dist_left < *d) {
            let bx = c_r.min(target.x);
            let bw = (target.x - c_r).abs().max(gap) as u32;
            let bridge_rect = ScreenRect::new(bx, y_ov_start, bw, y_overlap as u32);
            let snapped = clamp_rect_to_safe(
                ScreenRect::new(target.x - gap - (cand.w as i32), cand.y, cand.w, cand.h),
                safe_bounds,
            );
            best = Some((dist_left, DockEdge::Left, bridge_rect, snapped));
        }
    }

    if x_overlap >= 48 {
        let dist_bottom = (cand.y - t_b).abs();
        if dist_bottom <= max_snap_px && best.as_ref().is_none_or(|(d, _, _, _)| dist_bottom < *d) {
            let by = t_b.min(cand.y);
            let bh = (cand.y - t_b).abs().max(gap) as u32;
            let bridge_rect = ScreenRect::new(x_ov_start, by, x_overlap as u32, bh);
            let snapped = clamp_rect_to_safe(
                ScreenRect::new(target.x, t_b + gap, target.w, cand.h),
                safe_bounds,
            );
            best = Some((dist_bottom, DockEdge::Bottom, bridge_rect, snapped));
        }
        let dist_top = (target.y - c_b).abs();
        if dist_top <= max_snap_px && best.as_ref().is_none_or(|(d, _, _, _)| dist_top < *d) {
            let by = c_b.min(target.y);
            let bh = (target.y - c_b).abs().max(gap) as u32;
            let bridge_rect = ScreenRect::new(x_ov_start, by, x_overlap as u32, bh);
            let snapped = clamp_rect_to_safe(
                ScreenRect::new(target.x, target.y - gap - (cand.h as i32), target.w, cand.h),
                safe_bounds,
            );
            best = Some((dist_top, DockEdge::Top, bridge_rect, snapped));
        }
    }

    let (dist, edge, bridge_rect, snapped_rect) = best?;
    let t = if dist <= fuse_px {
        1.0_f32
    } else {
        let span = (max_snap_px - fuse_px).max(1) as f32;
        let lin = (1.0 - ((dist - fuse_px) as f32 / span)).clamp(0.0, 1.0);
        lin * lin * (3.0 - 2.0 * lin)
    };
    let span_len = match edge {
        DockEdge::Left | DockEdge::Right => bridge_rect.h,
        DockEdge::Top | DockEdge::Bottom => bridge_rect.w,
    };
    let control_neck_px = ((span_len as f32) * (0.28 + 0.52 * t * tension))
        .round()
        .clamp(12.0, span_len.max(12) as f32) as u16;

    Some((
        dist,
        MetaballBridge {
            from_id,
            to_id,
            edge,
            strength: t,
            bridge_rect,
            control_neck_px,
            snapped_rect,
        },
    ))
}

// ---- minimal zero-dependency flat JSON object parser for MorphGlassConfig ----

enum ConfigJsonVal {
    Str,
    Bool(bool),
    Num(f64),
}

fn parse_flat_config_json(raw: &str) -> Result<Vec<(String, ConfigJsonVal)>, String> {
    let b = raw.as_bytes();
    let mut i = 0usize;
    let skip_ws = |idx: &mut usize| {
        while *idx < b.len() && b[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    let parse_str = |idx: &mut usize| -> Result<String, String> {
        if *idx >= b.len() || b[*idx] != b'"' {
            return Err("expected '\"' in morphglass JSON".into());
        }
        *idx += 1;
        let mut out = String::new();
        while *idx < b.len() {
            let ch = b[*idx];
            *idx += 1;
            if ch == b'"' {
                return Ok(out);
            }
            if ch == b'\\' && *idx < b.len() {
                let esc = b[*idx];
                *idx += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    _ => return Err("unsupported escape in morphglass JSON".into()),
                }
            } else {
                out.push(ch as char);
            }
        }
        Err("unterminated string in morphglass JSON".into())
    };

    skip_ws(&mut i);
    if i >= b.len() || b[i] != b'{' {
        return Err("morphglass JSON must be an object".into());
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        skip_ws(&mut i);
        if i < b.len() && b[i] == b'}' {
            break;
        }
        let key = parse_str(&mut i)?;
        skip_ws(&mut i);
        if i >= b.len() || b[i] != b':' {
            return Err(format!("expected ':' after key '{key}'"));
        }
        i += 1;
        skip_ws(&mut i);
        if i >= b.len() {
            return Err("unexpected EOF in morphglass JSON".into());
        }
        let val = if b[i] == b'"' {
            let _ = parse_str(&mut i)?;
            ConfigJsonVal::Str
        } else if b[i..].starts_with(b"true") {
            i += 4;
            ConfigJsonVal::Bool(true)
        } else if b[i..].starts_with(b"false") {
            i += 5;
            ConfigJsonVal::Bool(false)
        } else {
            let start = i;
            if b[i] == b'-' {
                i += 1;
            }
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let num_s = std::str::from_utf8(&b[start..i])
                .map_err(|_| "invalid number in morphglass JSON".to_string())?;
            let n = num_s
                .parse::<f64>()
                .map_err(|_| format!("invalid number '{num_s}' for key '{key}'"))?;
            ConfigJsonVal::Num(n)
        };
        out.push((key, val));
        skip_ws(&mut i);
        if i < b.len() && b[i] == b',' {
            i += 1;
            continue;
        }
        if i < b.len() && b[i] == b'}' {
            break;
        }
        return Err("expected ',' or '}' in morphglass JSON".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MockWm {
        rects: BTreeMap<u64, ScreenRect>,
        minimized: BTreeMap<u64, bool>,
        last_overlay: String,
    }

    impl MorphGlassWmAdapter for MockWm {
        type Error = ();

        fn apply_window_rect(&mut self, window_id: u64, rect: ScreenRect) -> Result<(), ()> {
            self.rects.insert(window_id, rect);
            Ok(())
        }

        fn set_window_minimized(&mut self, window_id: u64, minimized: bool) -> Result<(), ()> {
            self.minimized.insert(window_id, minimized);
            Ok(())
        }

        fn publish_overlay_json(&mut self, overlay_json: &str) -> Result<(), ()> {
            self.last_overlay = overlay_json.to_string();
            Ok(())
        }
    }

    #[test]
    fn morphglass_config_round_trips_and_clamps() {
        let raw = r#"{"enabled":true,"snap_distance_px":999,"fuse_distance_px":1,"breakaway_distance_px":48,"shell_padding_px":8,"inner_divider_px":2,"corner_radius_px":18,"metaball_tension":0.62,"group_minimize":true,"shared_edge_resize":true}"#;
        let parsed = MorphGlassConfig::from_json(raw).expect("valid morphglass json");
        assert_eq!(parsed.snap_distance_px, 96);
        assert_eq!(parsed.fuse_distance_px, 4);
        let round = MorphGlassConfig::from_json(&parsed.to_json()).expect("roundtrip");
        assert_eq!(round, parsed);
    }

    #[test]
    fn three_window_bento_fusion_shared_resize_minimize_and_breakaway() {
        let safe = ScreenRect::new(160, 28, 1760, 1052);
        let mut engine = MorphGlassEngine::default();
        engine.register_window(MorphWindow::new(1, ScreenRect::new(200, 100, 640, 600)));
        engine.register_window(MorphWindow::new(2, ScreenRect::new(1000, 100, 420, 300)));
        engine.register_window(MorphWindow::new(3, ScreenRect::new(1000, 500, 420, 298)));

        let bridge = engine
            .preview_drag(2, ScreenRect::new(866, 100, 420, 300), safe)
            .expect("magnetic metaball bridge should appear");
        assert_eq!(bridge.edge, DockEdge::Right);
        assert!(bridge.strength > 0.0 && bridge.strength < 1.0);

        let outcome1 = engine
            .commit_drop(2, ScreenRect::new(850, 100, 420, 300), safe)
            .expect("drop outcome");
        let cid = match outcome1 {
            FusionOutcome::Fused {
                cluster_id,
                members,
                ..
            } => {
                assert_eq!(members, vec![1, 2]);
                cluster_id
            }
            other => panic!("expected Fused, got {other:?}"),
        };

        let outcome2 = engine
            .commit_drop(3, ScreenRect::new(842, 410, 420, 298), safe)
            .expect("second drop outcome");
        match outcome2 {
            FusionOutcome::Fused {
                cluster_id,
                members,
                ..
            } => {
                assert_eq!(cluster_id, cid);
                assert_eq!(members, vec![1, 2, 3]);
            }
            other => panic!("expected 3-window Fused cluster, got {other:?}"),
        }
        assert!(engine.cluster(cid).unwrap().dividers.len() >= 2);

        let before_w1 = engine.window(1).unwrap().rect.w;
        assert!(engine.resize_divider(cid, 0, 40));
        assert_eq!(engine.window(1).unwrap().rect.w, before_w1 + 40);

        let moved = engine.move_cluster(cid, -500, 0, safe).unwrap();
        assert_eq!(moved.x, 160);

        assert_eq!(engine.toggle_cluster_minimize(cid), Some(true));
        assert!(engine.window(1).unwrap().minimized);
        assert!(engine.window(2).unwrap().minimized);
        assert!(engine.window(3).unwrap().minimized);
        assert_eq!(engine.toggle_cluster_minimize(cid), Some(false));
        assert!(!engine.window(3).unwrap().minimized);

        let mut wm = MockWm::default();
        engine.sync_to_wm(&mut wm).unwrap();
        assert!(wm.last_overlay.contains("\"clusters\":[{\"id\":1"));
        assert_eq!(wm.rects.len(), 3);

        let detached = engine
            .commit_drop(3, ScreenRect::new(1400, 700, 420, 298), safe)
            .unwrap();
        assert!(matches!(
            detached,
            FusionOutcome::Detached {
                id: 3,
                former_cluster_id,
                ..
            } if former_cluster_id == cid
        ));
        assert_eq!(engine.cluster(cid).unwrap().members, vec![1, 2]);
    }
}
