//! Stateful MorphGlass session behind `osmund-linux morphglass serve`.
//!
//! The window-gestures daemon starts one of these and keeps it running, because fused clusters
//! have to be remembered between drags. It reads one command per line on stdin and answers each
//! with one line of JSON on stdout. It never talks to the compositor or the shell itself: the
//! daemon owns both and applies the returned `windows` and `overlay`.
//!
//! ```text
//! config <path>
//! sync   <ws> <safe> <windows|-> <minimized-ids|->
//! drag   <ws> <id> <start> <rect> <safe>
//! drop   <ws> <id> <start> <rect> <safe>
//! resize <ws> <id> <old> <new> <safe>
//! minimize <id> <ws|->          (- = minimised, a number = restored to that workspace)
//! overlay <ws>
//! ```
//! Rectangles are `x,y,w,h`, windows `id:x,y,w,h;id:x,y,w,h`. Each workspace has its own engine,
//! so a window never fuses with one that is not on screen with it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::Path;

use osmund_core::morphglass::{
    DividerAxis, FusionOutcome, MorphGlassConfig, MorphGlassEngine, MorphWindow, MIN_MORPH_WINDOW_H,
    MIN_MORPH_WINDOW_W,
};
use osmund_core::ScreenRect;

use crate::morphglass::{load_config, parse_rect, parse_window_id, parse_windows_spec};

/// A clustered window found this far from where it was left has been moved by something else
/// (a snap shortcut, the app itself) and is no longer part of its cluster.
const MOVED_AWAY_PX: i32 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub outcome: &'static str,
    /// Windows whose geometry the caller must apply.
    pub windows: Vec<(u64, ScreenRect)>,
    /// Members of the affected cluster (for a group minimise or restore).
    pub members: Vec<u64>,
    /// True while a bridge at full strength is showing: a drop now fuses.
    pub ready: bool,
    /// Overlay state, or `None` when there is nothing to draw.
    pub overlay: Option<String>,
}

impl Reply {
    pub fn to_json(&self) -> String {
        let windows: Vec<String> = self
            .windows
            .iter()
            .map(|(id, r)| format!("[\"0x{id:x}\",{},{},{},{}]", r.x, r.y, r.w, r.h))
            .collect();
        let members: Vec<String> = self.members.iter().map(|id| format!("\"0x{id:x}\"")).collect();
        format!(
            "{{\"outcome\":\"{}\",\"ready\":{},\"windows\":[{}],\"members\":[{}],\"overlay\":{}}}",
            self.outcome,
            self.ready,
            windows.join(","),
            members.join(","),
            self.overlay.as_deref().unwrap_or("null")
        )
    }
}

#[derive(Debug, Default)]
pub struct MorphGlassSession {
    config: MorphGlassConfig,
    workspaces: BTreeMap<i64, MorphGlassEngine>,
}

impl MorphGlassSession {
    pub fn new(config: MorphGlassConfig) -> Self {
        Self { config, workspaces: BTreeMap::new() }
    }

    pub fn set_config(&mut self, config: MorphGlassConfig) {
        self.config = config;
        for engine in self.workspaces.values_mut() {
            engine.set_config(config);
        }
    }

    fn engine(&mut self, ws: i64) -> &mut MorphGlassEngine {
        let config = self.config;
        self.workspaces.entry(ws).or_insert_with(|| MorphGlassEngine::new(config))
    }

    fn reply(&self, ws: i64, outcome: &'static str, windows: Vec<(u64, ScreenRect)>) -> Reply {
        let engine = self.workspaces.get(&ws);
        let bridge = engine.and_then(MorphGlassEngine::active_bridge);
        let visible = engine.filter(|e| bridge.is_some() || e.clusters().any(|c| !c.minimized));
        Reply {
            outcome,
            windows,
            members: Vec::new(),
            ready: bridge.is_some_and(|b| b.strength >= 1.0),
            overlay: visible.map(MorphGlassEngine::to_overlay_json),
        }
    }

    /// Brings one workspace up to date with the windows that are really there.
    pub fn sync(&mut self, ws: i64, safe: ScreenRect, windows: &[MorphWindow], minimized: &[u64]) -> Reply {
        let engine = self.engine(ws);
        let present: BTreeSet<u64> = windows.iter().map(|w| w.id).collect();
        for id in cluster_ids(engine) {
            let Some(cluster) = engine.cluster(id).cloned() else { continue };
            for m in cluster.members {
                // A group that was minimised together stays a group while it is away.
                let away = cluster.minimized && minimized.contains(&m);
                if !present.contains(&m) && !away {
                    engine.unregister_window(m);
                }
            }
        }
        for w in windows {
            match engine.window(w.id).copied() {
                Some(old) if old.cluster_id.is_some() => {
                    if moved_away(old.rect, w.rect) {
                        engine.unregister_window(w.id);
                        engine.register_window(*w);
                    }
                }
                _ => engine.register_window(*w),
            }
        }
        // Loose windows that have gone must not attract anything.
        let gone: Vec<u64> = engine_window_ids(engine, &present, minimized);
        for id in gone {
            engine.unregister_window(id);
        }
        let _ = safe;
        self.reply(ws, "synced", Vec::new())
    }

    /// One frame of a live drag: shows the bridge, and pulls a window out of its cluster as soon
    /// as it has been dragged `breakaway_distance_px`.
    pub fn drag(&mut self, ws: i64, id: u64, start: ScreenRect, rect: ScreenRect, safe: ScreenRect) -> Reply {
        let engine = self.engine(ws);
        let mut outcome = "dragging";
        if is_clustered(engine, id) {
            if drag_distance(start, rect) < i32::from(engine.config().breakaway_distance_px) {
                return self.reply(ws, outcome, Vec::new());
            }
            tear_out(engine, id, rect);
            outcome = "detached";
        }
        let _ = engine.preview_drag(id, rect, reach(safe));
        self.reply(ws, outcome, Vec::new())
    }

    /// The end of a drag: fuses, moves the whole cluster, or leaves the window where it is.
    pub fn drop(&mut self, ws: i64, id: u64, start: ScreenRect, rect: ScreenRect, safe: ScreenRect) -> Reply {
        let engine = self.engine(ws);
        if let Some(cid) = engine.window(id).and_then(|w| w.cluster_id) {
            if drag_distance(start, rect) < i32::from(engine.config().breakaway_distance_px) {
                let _ = engine.move_cluster(cid, rect.x - start.x, rect.y - start.y, safe);
                let windows = member_rects(engine, cid);
                return self.reply(ws, "moved", windows);
            }
            tear_out(engine, id, rect);
        }
        // `reach` lets a window that hangs off the screen still meet its neighbour's edge. The
        // cluster is then brought back inside, and made narrower if both do not fit.
        let Some(FusionOutcome::Fused { cluster_id, .. }) = engine.commit_drop(id, rect, reach(safe)) else {
            return self.reply(ws, "free", Vec::new());
        };
        if !fit_cluster(engine, cluster_id, safe) {
            tear_out(engine, id, rect);
            return self.reply(ws, "free", Vec::new());
        }
        let windows = member_rects(engine, cluster_id);
        self.reply(ws, "fused", windows)
    }

    /// A border resize of a clustered window. Every window on the shared edge follows it.
    pub fn resize(&mut self, ws: i64, id: u64, old: ScreenRect, new: ScreenRect, safe: ScreenRect) -> Reply {
        let engine = self.engine(ws);
        let Some(cid) = engine.window(id).and_then(|w| w.cluster_id) else {
            return self.reply(ws, "free", Vec::new());
        };
        set_rect(engine, id, old);
        let before = member_rects(engine, cid);
        let mut rects: BTreeMap<u64, ScreenRect> = before.iter().copied().collect();
        rects.insert(id, new);
        if engine.config().shared_edge_resize {
            let edges = [
                (DividerAxis::Vertical, true, right(new) - right(old)),
                (DividerAxis::Vertical, false, new.x - old.x),
                (DividerAxis::Horizontal, true, bottom(new) - bottom(old)),
                (DividerAxis::Horizontal, false, new.y - old.y),
            ];
            for (axis, resized_is_first, delta) in edges {
                if delta != 0 {
                    move_shared_edge(engine, cid, id, axis, resized_is_first, delta, &mut rects);
                }
            }
        }
        for (&wid, &r) in &rects {
            set_rect(engine, wid, r);
        }
        let _ = engine.move_cluster(cid, 0, 0, safe); // recomputes the outline and dividers
        let windows = member_rects(engine, cid);
        self.reply(ws, "resized", windows)
    }

    /// One member was minimised or restored: the rest of its group should follow.
    pub fn minimize(&mut self, id: u64, restored_to: Option<i64>) -> Reply {
        let minimized = restored_to.is_none();
        let found = self
            .workspaces
            .iter()
            .find_map(|(&ws, e)| Some((ws, e.window(id)?.cluster_id?)));
        let Some((ws, cid)) = found else {
            return self.reply(i64::MIN, "free", Vec::new());
        };
        let engine = self.engine(ws);
        let already = engine.cluster(cid).is_some_and(|c| c.minimized == minimized);
        if already || engine.toggle_cluster_minimize(cid).is_none() {
            return self.reply(ws, "unchanged", Vec::new());
        }
        let members = engine.cluster(cid).map(|c| c.members.clone()).unwrap_or_default();
        let ws = match restored_to {
            Some(target) if target != ws => {
                // It comes back on another workspace: the group goes along.
                let windows: Vec<MorphWindow> = members.iter().filter_map(|m| engine.window(*m).copied()).collect();
                for w in &windows {
                    engine.unregister_window(w.id);
                }
                let engine = self.engine(target);
                for w in windows {
                    engine.register_window(MorphWindow { cluster_id: None, ..w });
                }
                let _ = engine.fuse_windows(&members);
                target
            }
            _ => ws,
        };
        let mut reply = self.reply(ws, if minimized { "minimized" } else { "restored" }, Vec::new());
        reply.members = members;
        reply
    }

    /// Runs one protocol line.
    pub fn handle(&mut self, line: &str) -> Result<Reply, String> {
        let args: Vec<&str> = line.split_whitespace().collect();
        let ws = |s: &str| s.parse::<i64>().map_err(|_| format!("invalid workspace '{s}'"));
        match args.as_slice() {
            ["config", path] => {
                self.set_config(load_config(Path::new(path)));
                Ok(self.reply(i64::MIN, "configured", Vec::new()))
            }
            ["sync", w, safe, windows, minimized] => {
                let windows = parse_windows_spec(dash(windows))?;
                let minimized = dash(minimized)
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(parse_window_id)
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.sync(ws(w)?, parse_rect(safe)?, &windows, &minimized))
            }
            ["drag", w, id, start, rect, safe] => {
                Ok(self.drag(ws(w)?, parse_window_id(id)?, parse_rect(start)?, parse_rect(rect)?, parse_rect(safe)?))
            }
            ["drop", w, id, start, rect, safe] => {
                Ok(self.drop(ws(w)?, parse_window_id(id)?, parse_rect(start)?, parse_rect(rect)?, parse_rect(safe)?))
            }
            ["resize", w, id, old, new, safe] => {
                Ok(self.resize(ws(w)?, parse_window_id(id)?, parse_rect(old)?, parse_rect(new)?, parse_rect(safe)?))
            }
            ["minimize", id, "-"] => Ok(self.minimize(parse_window_id(id)?, None)),
            ["minimize", id, w] => Ok(self.minimize(parse_window_id(id)?, Some(ws(w)?))),
            ["overlay", w] => Ok(self.reply(ws(w)?, "overlay", Vec::new())),
            _ => Err(format!("unknown or incomplete command '{line}'")),
        }
    }
}

/// Answers commands until stdin closes.
pub fn serve(input: impl BufRead, mut output: impl Write, config: MorphGlassConfig) -> Result<(), String> {
    let mut session = MorphGlassSession::new(config);
    for line in input.lines() {
        let line = line.map_err(|e| format!("read: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match session.handle(&line) {
            Ok(reply) => reply.to_json(),
            Err(e) => format!("{{\"error\":{e:?}}}"),
        };
        writeln!(output, "{answer}").and_then(|()| output.flush()).map_err(|e| format!("write: {e}"))?;
    }
    Ok(())
}

fn dash(s: &str) -> &str {
    if s == "-" {
        ""
    } else {
        s
    }
}

fn right(r: ScreenRect) -> i32 {
    r.x + r.w as i32
}

fn bottom(r: ScreenRect) -> i32 {
    r.y + r.h as i32
}

fn drag_distance(a: ScreenRect, b: ScreenRect) -> i32 {
    (b.x - a.x).abs().max((b.y - a.y).abs())
}

fn moved_away(a: ScreenRect, b: ScreenRect) -> bool {
    [b.x - a.x, b.y - a.y, right(b) - right(a), bottom(b) - bottom(a)]
        .iter()
        .any(|d| d.abs() > MOVED_AWAY_PX)
}

/// The work area with room around it, so the engine does not pull a window that hangs over the
/// screen edge back before comparing it with its neighbours.
fn reach(safe: ScreenRect) -> ScreenRect {
    ScreenRect::new(safe.x - safe.w as i32, safe.y - safe.h as i32, safe.w * 3, safe.h * 3)
}

fn cluster_ids(engine: &MorphGlassEngine) -> Vec<u64> {
    engine.clusters().map(|c| c.id).collect()
}

fn engine_window_ids(engine: &MorphGlassEngine, present: &BTreeSet<u64>, minimized: &[u64]) -> Vec<u64> {
    engine
        .window_ids()
        .filter(|id| {
            let clustered = engine.window(*id).is_some_and(|w| w.cluster_id.is_some());
            !present.contains(id) && !(clustered && minimized.contains(id))
        })
        .collect()
}

fn is_clustered(engine: &MorphGlassEngine, id: u64) -> bool {
    engine.window(id).is_some_and(|w| w.cluster_id.is_some())
}

fn tear_out(engine: &mut MorphGlassEngine, id: u64, rect: ScreenRect) {
    engine.unregister_window(id);
    engine.register_window(MorphWindow::new(id, rect));
}

fn set_rect(engine: &mut MorphGlassEngine, id: u64, rect: ScreenRect) {
    if let Some(mut w) = engine.window(id).copied() {
        w.rect = rect;
        engine.register_window(w);
    }
}

fn member_rects(engine: &MorphGlassEngine, cid: u64) -> Vec<(u64, ScreenRect)> {
    engine
        .cluster(cid)
        .map(|c| c.members.iter().filter_map(|&m| engine.window(m).map(|w| (m, w.rect))).collect())
        .unwrap_or_default()
}

/// Moves a cluster inside the work area, scaling it down when it is too big. Returns false when a
/// window would get smaller than the minimum.
fn fit_cluster(engine: &mut MorphGlassEngine, cid: u64, safe: ScreenRect) -> bool {
    let Some(b) = engine.cluster(cid).map(|c| c.bounds) else { return false };
    let scale = |v: i32, from: i32, len: u32, to: i32, room: u32| {
        if len <= room {
            v
        } else {
            to + (i64::from(v - from) * i64::from(room) / i64::from(len)) as i32
        }
    };
    let mut fitted = Vec::new();
    for (id, r) in member_rects(engine, cid) {
        let x = scale(r.x, b.x, b.w, safe.x, safe.w);
        let y = scale(r.y, b.y, b.h, safe.y, safe.h);
        let w = scale(right(r), b.x, b.w, safe.x, safe.w) - x;
        let h = scale(bottom(r), b.y, b.h, safe.y, safe.h) - y;
        let shrunk = w < r.w as i32 || h < r.h as i32;
        if shrunk && (w < i32::from(MIN_MORPH_WINDOW_W) || h < i32::from(MIN_MORPH_WINDOW_H)) {
            return false;
        }
        fitted.push((id, ScreenRect::new(x, y, w.max(1) as u32, h.max(1) as u32)));
    }
    for (id, r) in fitted {
        set_rect(engine, id, r);
    }
    // First recompute the outline from the new sizes, then clamp that outline to the screen.
    let _ = engine.move_cluster(cid, 0, 0, reach(safe));
    engine.move_cluster(cid, 0, 0, safe).is_some()
}

/// Moves the edge `id` shares with its neighbours by `delta`, together with every other window on
/// the same line, and never past a window's minimum size.
fn move_shared_edge(
    engine: &MorphGlassEngine,
    cid: u64,
    id: u64,
    axis: DividerAxis,
    resized_is_first: bool,
    delta: i32,
    rects: &mut BTreeMap<u64, ScreenRect>,
) {
    let Some(cluster) = engine.cluster(cid) else { return };
    let mut first = BTreeSet::new();
    let mut second = BTreeSet::new();
    if resized_is_first { first.insert(id) } else { second.insert(id) };
    // Windows on both sides of the line, reached from one to the next through their dividers.
    loop {
        let before = first.len() + second.len();
        for d in cluster.dividers.iter().filter(|d| d.axis == axis) {
            if first.contains(&d.first_id) || second.contains(&d.second_id) {
                first.insert(d.first_id);
                second.insert(d.second_id);
            }
        }
        if first.len() + second.len() == before {
            break;
        }
    }
    if first.is_empty() || second.is_empty() {
        return; // an outer edge: only the resized window changes
    }
    let vertical = axis == DividerAxis::Vertical;
    let size = |w: &u64| {
        engine.window(*w).map_or(0, |w| if vertical { w.rect.w } else { w.rect.h } as i32)
    };
    let min = i32::from(if vertical { MIN_MORPH_WINDOW_W } else { MIN_MORPH_WINDOW_H });
    let shrink_first = first.iter().map(|w| (size(w) - min).max(0)).min().unwrap_or(0);
    let shrink_second = second.iter().map(|w| (size(w) - min).max(0)).min().unwrap_or(0);
    let delta = delta.clamp(-shrink_first, shrink_second);
    for (w, is_first) in first.iter().map(|w| (w, true)).chain(second.iter().map(|w| (w, false))) {
        let (Some(old), Some(r)) = (engine.window(*w).map(|w| w.rect), rects.get_mut(w)) else { continue };
        match (vertical, is_first) {
            (true, true) => r.w = (right(old) + delta - r.x).max(1) as u32,
            (false, true) => r.h = (bottom(old) + delta - r.y).max(1) as u32,
            (true, false) => {
                let end = right(*r);
                r.x = old.x + delta;
                r.w = (end - r.x).max(1) as u32;
            }
            (false, false) => {
                let end = bottom(*r);
                r.y = old.y + delta;
                r.h = (end - r.y).max(1) as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE: ScreenRect = ScreenRect { x: 0, y: 24, w: 1536, h: 888 };

    fn win(id: u64, x: i32, y: i32, w: u32, h: u32) -> MorphWindow {
        MorphWindow::new(id, ScreenRect::new(x, y, w, h))
    }

    fn rect_of(reply: &Reply, id: u64) -> ScreenRect {
        reply.windows.iter().find(|(i, _)| *i == id).expect("window in reply").1
    }

    /// Two 500 px windows fused side by side: 1 on the left, 2 on the right.
    fn fused() -> MorphGlassSession {
        let mut s = MorphGlassSession::new(MorphGlassConfig::default());
        let start = ScreenRect::new(900, 100, 500, 400);
        s.sync(1, SAFE, &[win(1, 100, 100, 500, 400), win(2, 900, 100, 500, 400)], &[]);
        let r = s.drop(1, 2, start, ScreenRect::new(608, 100, 500, 400), SAFE);
        assert_eq!(r.outcome, "fused");
        assert_eq!(rect_of(&r, 2), ScreenRect::new(602, 100, 500, 400));
        s
    }

    #[test]
    fn bridge_appears_near_a_window_and_says_when_a_drop_fuses() {
        let mut s = MorphGlassSession::new(MorphGlassConfig::default());
        let start = ScreenRect::new(900, 100, 500, 400);
        assert!(s.sync(1, SAFE, &[win(1, 100, 100, 500, 400), win(2, 900, 100, 500, 400)], &[]).overlay.is_none());
        let far = s.drag(1, 2, start, ScreenRect::new(800, 100, 500, 400), SAFE);
        assert!(far.overlay.is_none() && !far.ready);
        let near = s.drag(1, 2, start, ScreenRect::new(628, 100, 500, 400), SAFE);
        assert!(near.overlay.is_some() && !near.ready);
        assert!(s.drag(1, 2, start, ScreenRect::new(610, 100, 500, 400), SAFE).ready);
    }

    #[test]
    fn a_short_drag_moves_the_whole_cluster_and_a_long_one_pulls_the_window_out() {
        let mut s = fused();
        let start = ScreenRect::new(602, 100, 500, 400);
        let moved = s.drop(1, 2, start, ScreenRect::new(632, 120, 500, 400), SAFE);
        assert_eq!(moved.outcome, "moved");
        assert_eq!(rect_of(&moved, 1), ScreenRect::new(130, 120, 500, 400));
        assert_eq!(rect_of(&moved, 2), ScreenRect::new(632, 120, 500, 400));

        let start = ScreenRect::new(632, 120, 500, 400);
        let away = ScreenRect::new(900, 300, 500, 400);
        let torn = s.drag(1, 2, start, away, SAFE);
        assert_eq!(torn.outcome, "detached");
        assert!(torn.overlay.is_none(), "a cluster of one is no cluster");
        assert_eq!(s.drop(1, 2, start, away, SAFE).outcome, "free");
    }

    #[test]
    fn windows_too_wide_to_sit_side_by_side_are_shrunk_to_fit() {
        let mut s = MorphGlassSession::new(MorphGlassConfig::default());
        // Freedom opens windows at 76% of the screen
        s.sync(1, SAFE, &[win(1, 100, 100, 1167, 700), win(2, 184, 130, 1167, 700)], &[]);
        let start = ScreenRect::new(184, 130, 1167, 700);
        let r = s.drop(1, 2, start, ScreenRect::new(1270, 130, 1167, 700), SAFE);
        assert_eq!(r.outcome, "fused");
        let (a, b) = (rect_of(&r, 1), rect_of(&r, 2));
        assert!(a.x >= SAFE.x && right(b) <= right(SAFE), "{a:?} {b:?}");
        assert!((0..=4).contains(&(b.x - right(a))), "{a:?} {b:?}");
        assert!(a.w > 700 && b.w > 700);
    }

    #[test]
    fn a_shared_edge_moves_every_window_on_it_and_respects_the_minimum() {
        let mut s = fused();
        // 3 goes under 2, against 1 as well: 1 | 2 over 3
        let list = [win(1, 100, 100, 500, 400), win(2, 602, 100, 500, 200), win(3, 602, 700, 500, 198)];
        let r = s.resize(1, 2, ScreenRect::new(602, 100, 500, 400), ScreenRect::new(602, 100, 500, 200), SAFE);
        assert_eq!(r.outcome, "resized");
        s.sync(1, SAFE, &list, &[]);
        let r = s.drop(1, 3, list[2].rect, ScreenRect::new(602, 305, 500, 198), SAFE);
        assert_eq!((r.outcome, r.windows.len()), ("fused", 3));

        let old = rect_of(&r, 2);
        let grown = ScreenRect::new(old.x - 60, old.y, old.w + 60, old.h);
        let r = s.resize(1, 2, old, grown, SAFE);
        assert_eq!(rect_of(&r, 1).w, 440);
        assert_eq!((rect_of(&r, 2).x, rect_of(&r, 3).x), (542, 542));

        let old = rect_of(&r, 2);
        let too_far = ScreenRect::new(old.x - 400, old.y, old.w + 400, old.h);
        assert_eq!(rect_of(&s.resize(1, 2, old, too_far, SAFE), 1).w, u32::from(MIN_MORPH_WINDOW_W));
    }

    #[test]
    fn minimising_one_member_takes_the_group_along_and_it_survives_a_sync() {
        let mut s = fused();
        let r = s.minimize(1, None);
        assert_eq!((r.outcome, r.members.clone()), ("minimized", vec![1, 2]));
        assert!(r.overlay.is_none());
        assert_eq!(s.minimize(2, None).outcome, "unchanged");
        s.sync(1, SAFE, &[], &[1, 2]);
        assert_eq!(s.minimize(2, Some(1)).members, vec![1, 2]);
        // and once more, now restored on workspace 3
        s.minimize(1, None);
        let r = s.minimize(1, Some(3));
        assert_eq!((r.outcome, r.members.clone()), ("restored", vec![1, 2]));
        assert!(r.overlay.is_some());
        s.sync(3, SAFE, &[win(1, 100, 100, 500, 400), win(2, 602, 100, 500, 400)], &[]);
        assert!(s.handle("overlay 3").unwrap().overlay.is_some());
        assert!(s.handle("overlay 1").unwrap().overlay.is_none());
        assert_eq!(s.minimize(9, None).outcome, "free");
    }

    #[test]
    fn clusters_end_when_a_member_closes_moves_away_or_is_on_another_workspace() {
        let mut s = fused();
        assert!(s.sync(1, SAFE, &[win(1, 100, 100, 500, 400)], &[]).overlay.is_none());

        let mut s = fused();
        let snapped = [win(1, 0, 24, 768, 888), win(2, 602, 100, 500, 400)];
        assert!(s.sync(1, SAFE, &snapped, &[]).overlay.is_none());

        let mut s = fused();
        s.sync(2, SAFE, &[win(3, 1110, 100, 300, 400)], &[]);
        let near = ScreenRect::new(1106, 100, 300, 400);
        assert_eq!(s.drop(2, 3, near, near, SAFE).outcome, "free");
        assert!(s.handle("overlay 1").unwrap().overlay.is_some());
        assert!(s.handle("overlay 2").unwrap().overlay.is_none());
    }

    #[test]
    fn protocol_answers_every_line_and_survives_bad_input() {
        let input = "sync 1 0,24,1536,888 0xa:100,100,500,400;0xb:900,100,500,400 -\nnonsense \"x\"\n\
                     drop 1 0xb 900,100,500,400 606,100,500,400 0,24,1536,888\n";
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, MorphGlassConfig::default()).unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("{\"error\":\""));
        assert!(lines[2].contains("[\"0xb\",602,100,500,400]"), "{}", lines[2]);
    }
}
