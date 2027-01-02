#![forbid(unsafe_code)]
//! A screen that is broken in part: what the user marked as broken, and the good part everything lives in.
//!
//! One file for every device, `~/.config/osmund/display-safe-areas.json`:
//! - `displays` is the source: for each output what is broken (`dead_zones`, `insets`), the switch (`enabled`), and
//!   the screen size it was marked on, so it still fits after a change of scale or resolution.
//! - `monitors` is written from it: the margins of the good part. Programs that only know margins (Hyprland through
//!   `osmund-display-safe-area`, `osmund-wm`, the Windows window manager, older shells) read that and need no change.
//!
//! A file with only `monitors` is still read. Fields this code doesn't know are kept when it writes.

use crate::json::Json;
use crate::safe_area::{
    is_valid_display_name, EdgeInsets, ScreenRect, MIN_USABLE_HEIGHT, MIN_USABLE_WIDTH,
};

/// The smallest part that is still worth using. Below it the whole screen is used instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartLimits {
    pub min_w: u32,
    pub min_h: u32,
}

impl PartLimits {
    pub const DESKTOP: Self = Self {
        min_w: MIN_USABLE_WIDTH,
        min_h: MIN_USABLE_HEIGHT,
    };
    pub const PHONE: Self = Self {
        min_w: 320,
        min_h: 400,
    };

    /// For a screen that may be either: a phone, or a monitor that was turned.
    pub const fn for_screen(w: u32, h: u32) -> Self {
        if h > w {
            Self::PHONE
        } else {
            Self::DESKTOP
        }
    }
}

/// Smaller than this each way is a spot; thinner than `LINE` right across the screen is a line.
const SPOT: u32 = 48;
const LINE: u32 = 40;
/// More marks than this are merged, outwards, so that all of them stay covered: see `merged`.
pub const MAX_ZONES: usize = 256;
const MAX_PX: f64 = 32_767.0;
const FALLBACK_OUTPUTS: [&str; 3] = ["primary", "default", "*"];

/// A broken rectangle in logical pixels, from the top left of its own screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DamagedZone {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// How much of the screen is given up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DamageChoice {
    /// Only what is marked. The screen keeps its size, and things are laid out clear of the marks.
    #[default]
    Clear,
    /// Everything beside the largest rectangle with nothing broken in it. Spots still stay inside.
    Beside,
}

/// What is broken on one output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayDamage {
    pub output: String,
    pub enabled: bool,
    pub insets: EdgeInsets,
    pub zones: Vec<DamagedZone>,
    pub choice: DamageChoice,
    /// Swipes on the black part are for getting around, instead of nothing.
    pub touch_works: bool,
    pub mask_black: bool,
    /// Logical size of the screen when this was marked. Unknown in older files.
    pub marked_on: Option<(u32, u32)>,
}

impl DisplayDamage {
    pub fn new(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            enabled: true,
            insets: EdgeInsets::default(),
            zones: Vec::new(),
            choice: DamageChoice::Clear,
            touch_works: false,
            mask_black: true,
            marked_on: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.insets.is_zero() && self.zones.is_empty()
    }

    fn merged_zones(&self, w: u32, h: u32) -> Vec<DamagedZone> {
        let (w, h) = self.marked_on.unwrap_or((w, h));
        let areas = self
            .zones
            .iter()
            .map(|z| Area {
                x0: z.x.min(w),
                y0: z.y.min(h),
                x1: z.x.saturating_add(z.w).min(w),
                y1: z.y.saturating_add(z.h).min(h),
            })
            .filter(|z| z.x1 > z.x0 && z.y1 > z.y0)
            .collect();
        merged(areas, w, h)
            .into_iter()
            .map(|a| DamagedZone {
                x: a.x0,
                y: a.y0,
                w: a.w(),
                h: a.h(),
            })
            .collect()
    }

    /// The part of a `w` by `h` screen to live in, and what is broken inside it.
    ///
    /// Only what is marked should be lost. So a piece is cut off when that gives up less than a tenth of the screen
    /// that still works (a strip along an edge, a dead half), and otherwise stays inside, in `kept`, to be drawn black
    /// and kept clear of. With `DamageChoice::Beside` all but spots are cut off, whatever that costs.
    /// When too little is left, or the screen was turned since it was marked, it is the whole screen with
    /// `clamped` set: a screen nobody can use is worse than one with a broken part.
    pub fn good_part(&self, w: u32, h: u32, limits: PartLimits) -> GoodPart {
        let whole = GoodPart {
            rect: ScreenRect::new(0, 0, w, h),
            insets: EdgeInsets::default(),
            kept: Vec::new(),
            clamped: false,
        };
        if !self.enabled || self.is_empty() || w == 0 || h == 0 {
            return whole;
        }
        let too_little = GoodPart {
            clamped: true,
            ..whole
        };
        // Which way it was turned is not known here, so neither is where the broken part went
        if self.marked_on.is_some_and(|(mw, mh)| mw != mh && w != h && (mw > mh) != (w > h)) {
            return too_little;
        }
        let (mw, mh) = self.marked_on.unwrap_or((w, h));
        // Outwards, so that rounding never uncovers what is broken
        let low = |v: u32, from: u32, to: u32| scaled(v, from, to, 0);
        let high = |v: u32, from: u32, to: u32| scaled(v, from, to, from.saturating_sub(1)).min(to);
        let i = self.insets;
        let base = Area {
            x0: high(i.left.into(), mw, w),
            y0: high(i.top.into(), mh, h),
            x1: w - high(i.right.into(), mw, w),
            y1: h - high(i.bottom.into(), mh, h),
        };
        if !base.fits(limits) {
            return too_little;
        }
        let zones: Vec<Area> = self
            .zones
            .iter()
            .map(|z| Area {
                x0: low(z.x, mw, w),
                y0: low(z.y, mh, h),
                x1: high(z.x.saturating_add(z.w), mw, w),
                y1: high(z.y.saturating_add(z.h), mh, h),
            })
            .filter(|z| z.x1 > z.x0 && z.y1 > z.y0)
            .collect();
        let zones = merged(zones, w, h);
        let Some((best, kept)) = go_round(base, &zones, (w, h), self.choice, limits) else {
            return too_little;
        };
        let edge = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        GoodPart {
            rect: best.rect(),
            insets: EdgeInsets::new(
                edge(best.y0),
                edge(h - best.y1),
                edge(best.x0),
                edge(w - best.x1),
            ),
            kept,
            clamped: false,
        }
    }
}

/// One broken rectangle inside the good part. Pieces of several rectangles have one of these for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptZone {
    pub kind: KeptKind,
    /// The same number for all rectangles of one piece.
    pub piece: u16,
    pub rect: ScreenRect,
    /// The box round the whole piece.
    pub round: ScreenRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeptKind {
    Spot,
    Line,
    Upright,
    /// Any larger shape.
    Patch,
}

impl KeptKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Line => "line",
            Self::Upright => "upright",
            Self::Patch => "patch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodPart {
    pub rect: ScreenRect,
    pub insets: EdgeInsets,
    pub kept: Vec<KeptZone>,
    /// Too little was left, so this is the whole screen.
    pub clamped: bool,
}

fn scaled(v: u32, from: u32, to: u32, round: u32) -> u32 {
    if from == to || from == 0 {
        return v;
    }
    let n = (u64::from(v) * u64::from(to) + u64::from(round)) / u64::from(from);
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Area {
    fn w(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    fn h(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    fn size(self) -> u64 {
        u64::from(self.w()) * u64::from(self.h())
    }

    fn fits(self, limits: PartLimits) -> bool {
        self.w() >= limits.min_w && self.h() >= limits.min_h
    }

    fn overlaps(self, o: Self) -> bool {
        self.x1 > o.x0 && self.x0 < o.x1 && self.y1 > o.y0 && self.y0 < o.y1
    }

    fn touches(self, o: Self) -> bool {
        self.x1 >= o.x0 && self.x0 <= o.x1 && self.y1 >= o.y0 && self.y0 <= o.y1
    }

    fn within(self, o: Self) -> Self {
        Self {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    fn rect(self) -> ScreenRect {
        let at = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
        ScreenRect::new(at(self.x0), at(self.y0), self.w(), self.h())
    }
}

/// At most `MAX_ZONES` rectangles that cover everything in `zones`. A few stay exactly as they are; many are put on a
/// grid, a coarser one until they fit, and a cell with anything broken in it counts as broken.
fn merged(zones: Vec<Area>, w: u32, h: u32) -> Vec<Area> {
    if zones.len() <= MAX_ZONES {
        return zones;
    }
    let mut cell = 8;
    loop {
        let (across, down) = (w.div_ceil(cell) as usize, h.div_ceil(cell) as usize);
        // Each zone is noted at its corners only, and summed up once: the time doesn't grow with their size
        let mut marks = vec![0i32; (across + 1) * (down + 1)];
        for z in &zones {
            let (x0, y0) = ((z.x0 / cell) as usize, (z.y0 / cell) as usize);
            let (x1, y1) = (z.x1.div_ceil(cell) as usize, z.y1.div_ceil(cell) as usize);
            for (x, y, n) in [(x0, y0, 1), (x1, y0, -1), (x0, y1, -1), (x1, y1, 1)] {
                marks[y * (across + 1) + x] += n;
            }
        }
        for y in 0..=down {
            for x in 0..=across {
                let at = y * (across + 1) + x;
                let left = if x > 0 { marks[at - 1] } else { 0 };
                let above = if y > 0 { marks[at - across - 1] } else { 0 };
                let both = if x > 0 && y > 0 { marks[at - across - 2] } else { 0 };
                marks[at] += left + above - both;
            }
        }
        let mut out: Vec<Area> = Vec::new();
        let mut row_before: Vec<(usize, usize)> = Vec::new();
        for y in 0..down {
            let row = &marks[y * (across + 1)..][..across];
            let mut runs = Vec::new();
            let mut x = 0;
            while x < across {
                let from = x;
                while x < across && row[x] > 0 {
                    x += 1;
                }
                if x > from {
                    runs.push((from, x));
                }
                x += 1;
            }
            let bottom = ((y as u32 + 1) * cell).min(h);
            if !runs.is_empty() && runs == row_before {
                let n = out.len();
                for z in &mut out[n - runs.len()..] {
                    z.y1 = bottom;
                }
            } else {
                out.extend(runs.iter().map(|&(a, b)| Area {
                    x0: a as u32 * cell,
                    y0: y as u32 * cell,
                    x1: (b as u32 * cell).min(w),
                    y1: bottom,
                }));
            }
            row_before = runs;
        }
        if out.len() <= MAX_ZONES {
            return out;
        }
        cell *= 2;
    }
}

/// Zones that touch are one piece: the box round it, and the zones in it.
fn pieces(zones: &[Area]) -> Vec<(Area, Vec<Area>)> {
    let mut all: Vec<(Area, Vec<Area>)> = Vec::new();
    for &z in zones {
        let (mut round, mut parts) = (z, vec![z]);
        let mut apart = Vec::with_capacity(all.len() + 1);
        for (other, theirs) in all {
            if theirs.iter().any(|o| o.touches(z)) {
                round = Area {
                    x0: round.x0.min(other.x0),
                    y0: round.y0.min(other.y0),
                    x1: round.x1.max(other.x1),
                    y1: round.y1.max(other.y1),
                };
                parts.extend(theirs);
            } else {
                apart.push((other, theirs));
            }
        }
        apart.push((round, parts));
        all = apart;
    }
    all
}

struct Piece {
    kind: KeptKind,
    round: Area,
    parts: Vec<Area>,
}

fn go_round(
    base: Area,
    zones: &[Area],
    (w, h): (u32, u32),
    choice: DamageChoice,
    limits: PartLimits,
) -> Option<(Area, Vec<KeptZone>)> {
    let across = |long: u32, screen: u32| u64::from(long) * 10 >= u64::from(screen) * 9;
    let mut all: Vec<Piece> = pieces(zones)
        .into_iter()
        .map(|(round, parts)| Piece {
            kind: if across(round.w(), w) && round.h() <= LINE {
                KeptKind::Line
            } else if across(round.h(), h) && round.w() <= LINE {
                KeptKind::Upright
            } else if round.w() <= SPOT && round.h() <= SPOT {
                KeptKind::Spot
            } else {
                KeptKind::Patch
            },
            round,
            parts,
        })
        .collect();
    // So that the order they were painted in makes no difference
    all.sort_by_key(|p| (p.round.y0, p.round.x0, p.round.y1, p.round.x1));

    let must_go = |p: &Piece| choice == DamageChoice::Beside && p.kind != KeptKind::Spot;
    let mut gone: Vec<Area> = all
        .iter()
        .filter(|p| must_go(p))
        .flat_map(|p| p.parts.iter().copied())
        .collect();
    let mut best = largest_clear(base, &gone, limits)?;
    // Working screen given up by living in `part` instead of in `from`
    let broken = without_overlaps(zones);
    let working = |part: Area| {
        part.size() - broken.iter().map(|z| z.within(part).size()).sum::<u64>()
    };
    if choice == DamageChoice::Clear {
        // Is anything left worth using? A part with no patch in it, or one that is for a quarter broken at most, with
        // nothing right across it: leave out the smallest patches until there is a part
        let mut large: Vec<&Piece> = all.iter().filter(|p| p.kind == KeptKind::Patch).collect();
        large.sort_by_key(|p| std::cmp::Reverse(p.round.size()));
        let (n, part) = (0..=large.len()).rev().find_map(|n| {
            let zones: Vec<Area> = large[..n].iter().flat_map(|p| p.parts.iter().copied()).collect();
            largest_clear(base, &zones, limits).map(|part| (n, part))
        })?;
        let splits = |p: &&Piece| {
            let z = p.round.within(part);
            z.size() > 0 && (across(z.w(), part.w()) || across(z.h(), part.h()))
        };
        if large[n..].iter().any(splits)
            || (n < large.len() && (part.size() - working(part)) * 4 > part.size())
        {
            return None;
        }
    }

    let from = working(best);
    let loss = |part: Area| from.saturating_sub(working(part));
    let mut order: Vec<(u64, usize)> = all
        .iter()
        .enumerate()
        .filter(|(_, p)| !must_go(p))
        .filter_map(|(i, p)| largest_clear(best, &p.parts, limits).map(|part| (loss(part), i)))
        .collect();
    order.sort_unstable();
    let mut cut = vec![false; all.len()];
    // A piece can become cheap once its neighbour has gone, like a spot just above a dead half: look again then
    for _ in 0..4 {
        let before = gone.len();
        for &(_, i) in &order {
            if cut[i] {
                continue;
            }
            let more: Vec<Area> = gone.iter().chain(&all[i].parts).copied().collect();
            if let Some(part) = largest_clear(base, &more, limits) {
                if loss(part) * 10 < base.size() {
                    (best, gone, cut[i]) = (part, more, true);
                }
            }
        }
        if gone.len() == before {
            break;
        }
    }

    let kept = all
        .iter()
        .zip(cut)
        .filter(|(p, cut)| !cut && !must_go(p))
        .filter(|(p, _)| p.parts.iter().any(|z| z.overlaps(best)))
        .zip(0u16..)
        .flat_map(|((p, _), piece)| {
            p.parts
                .iter()
                .filter(|z| z.overlaps(best))
                .map(move |z| KeptZone {
                    kind: p.kind,
                    piece,
                    rect: z.rect(),
                    round: p.round.rect(),
                })
        })
        .collect();
    Some((best, kept))
}

/// The same ground as rectangles that don't overlap, so that areas can be added up.
fn without_overlaps(zones: &[Area]) -> Vec<Area> {
    let mut ys: Vec<u32> = zones.iter().flat_map(|z| [z.y0, z.y1]).collect();
    ys.sort_unstable();
    ys.dedup();
    let mut out: Vec<Area> = Vec::with_capacity(zones.len());
    let mut row: Vec<(u32, u32)> = Vec::new();
    for band in ys.windows(2) {
        row.clear();
        row.extend(
            zones
                .iter()
                .filter(|z| z.y0 <= band[0] && z.y1 >= band[1])
                .map(|z| (z.x0, z.x1)),
        );
        row.sort_unstable();
        let mut upto = 0;
        for &(x0, x1) in &row {
            if x1 > upto {
                out.push(Area {
                    x0: x0.max(upto),
                    y0: band[0],
                    x1,
                    y1: band[1],
                });
                upto = x1;
            }
        }
    }
    out
}

/// The largest rectangle in `base` with none of the zones in it, or none when none is big enough to use.
fn largest_clear(base: Area, zones: &[Area], limits: PartLimits) -> Option<Area> {
    let edges = |from: u32, to: u32, pick: fn(&Area) -> [u32; 2]| {
        let mut all: Vec<u32> = zones
            .iter()
            .flat_map(pick)
            .filter(|v| *v > from && *v < to)
            .chain([from, to])
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let xs = edges(base.x0, base.x1, |z| [z.x0, z.x1]);
    let ys = edges(base.y0, base.y1, |z| [z.y0, z.y1]);
    // For each column: where the clear run that reaches this row began
    let mut since = vec![base.y0; xs.len().saturating_sub(1)];
    let mut best: Option<Area> = None;
    for row in ys.windows(2) {
        let bottom = row[1];
        for z in zones.iter().filter(|z| z.y0 < bottom && z.y1 > row[0]) {
            for (c, s) in since.iter_mut().enumerate() {
                if z.x0 < xs[c + 1] && z.x1 > xs[c] {
                    *s = bottom;
                }
            }
        }
        // Every rectangle that ends at this row and can't grow sideways
        let mut open: Vec<(u32, u32)> = Vec::new();
        for (c, &x) in xs.iter().enumerate() {
            let now = since.get(c).copied().unwrap_or(bottom);
            let mut from = x;
            while let Some(&(left, top)) = open.last().filter(|o| o.1 < now) {
                open.pop();
                from = left;
                let r = Area {
                    x0: left,
                    y0: top,
                    x1: x,
                    y1: bottom,
                };
                if r.fits(limits) && best.is_none_or(|b| r.size() > b.size()) {
                    best = Some(r);
                }
            }
            if now < bottom && open.last().is_none_or(|o| o.1 > now) {
                open.push((from, now));
            }
        }
    }
    best
}

/// `display-safe-areas.json`, with everything other programs keep in it.
#[derive(Debug, Clone)]
pub struct ScreenDamageFile {
    root: Json,
    displays: Vec<DisplayDamage>,
}

impl Default for ScreenDamageFile {
    fn default() -> Self {
        Self {
            root: Json::Obj(Vec::new()),
            displays: Vec::new(),
        }
    }
}

impl ScreenDamageFile {
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let root = Json::parse(raw.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("display-safe-areas.json: {e}"))?;
        if !matches!(root, Json::Obj(_)) {
            return Err("display-safe-areas.json must be a JSON object".into());
        }
        let mut displays: Vec<DisplayDamage> = Vec::new();
        let listed = root.get("displays").map_or(&[][..], Json::items);
        for entry in listed {
            if let Some(name) = entry.get("output").and_then(Json::as_str) {
                // Only there for a trial: nothing is kept for this screen yet, and older margins still count
                let only_trying = entry.get("only_trying").and_then(Json::as_bool) == Some(true);
                if is_output(name)
                    && !only_trying
                    && !displays.iter().any(|d| d.output == name)
                {
                    displays.push(read_display(name, entry));
                }
            }
        }
        // Older files, and outputs only an older program has written
        for (name, entry) in root.get("monitors").map_or(&[][..], Json::fields) {
            if is_output(name) && !displays.iter().any(|d| d.output == *name) {
                displays.push(read_display(name, entry));
            }
        }
        Ok(Self { root, displays })
    }

    pub fn displays(&self) -> &[DisplayDamage] {
        &self.displays
    }

    /// What is marked on `output`, or under a name that stands for every screen.
    pub fn for_output(&self, output: &str) -> Option<&DisplayDamage> {
        let find = |name: &str| self.displays.iter().find(|d| d.output == name);
        find(output)
            .or_else(|| {
                self.displays
                    .iter()
                    .find(|d| d.output.eq_ignore_ascii_case(output))
            })
            .or_else(|| FALLBACK_OUTPUTS.iter().find_map(|name| find(name)))
    }

    /// The good part of `output`, which is now `w` by `h`.
    pub fn good_part(&self, output: &str, w: u32, h: u32, limits: PartLimits) -> GoodPart {
        self.for_output(output)
            .cloned()
            .unwrap_or_else(|| DisplayDamage::new(output))
            .good_part(w, h, limits)
    }

    /// Keeps what is marked on one output, and the margins that follow from it on a screen of `w` by `h`.
    pub fn set(
        &mut self,
        mut damage: DisplayDamage,
        w: u32,
        h: u32,
        limits: PartLimits,
    ) -> Result<GoodPart, String> {
        if !is_output(&damage.output) {
            return Err(format!("invalid display name: {}", damage.output));
        }
        if damage.zones.len() > MAX_ZONES {
            damage.zones = damage.merged_zones(w, h);
        }
        damage.marked_on = damage.marked_on.or(Some((w, h)));
        let part = damage.good_part(w, h, limits);
        self.root.set("version", Json::num(2));

        let mut listed = self
            .root
            .get("displays")
            .map_or(&[][..], Json::items)
            .to_vec();
        let is_this = |e: &Json| e.get("output").and_then(Json::as_str) == Some(&damage.output);
        match listed.iter_mut().find(|e| is_this(e)) {
            Some(entry) => write_display(entry, &damage),
            None => {
                let mut entry = Json::Obj(Vec::new());
                write_display(&mut entry, &damage);
                listed.push(entry);
            }
        }
        self.root.set("displays", Json::Arr(listed));

        let mut monitors = match self.root.get("monitors") {
            Some(m @ Json::Obj(_)) => m.clone(),
            _ => Json::Obj(Vec::new()),
        };
        if part.insets.is_zero() {
            monitors.remove(&damage.output);
        } else {
            let mut margins = Json::Obj(Vec::new());
            for (edge, px) in [
                ("top", part.insets.top),
                ("bottom", part.insets.bottom),
                ("left", part.insets.left),
                ("right", part.insets.right),
            ] {
                margins.set(edge, Json::num(px.into()));
            }
            margins.set("blackout_mask", Json::Bool(damage.mask_black));
            monitors.set(&damage.output, margins);
        }
        self.root.set("monitors", monitors);

        match self
            .displays
            .iter_mut()
            .find(|d| d.output == damage.output)
        {
            Some(d) => *d = damage,
            None => self.displays.push(damage),
        }
        Ok(part)
    }

    /// Forgets what is marked on one output, or on all of them.
    pub fn reset(&mut self, output: Option<&str>) {
        let goes = |name: &str| output.is_none_or(|o| o.eq_ignore_ascii_case(name));
        self.displays.retain(|d| !goes(&d.output));
        if let Some(Json::Arr(listed)) = self.root.get("displays").cloned().as_mut() {
            listed.retain(|e| !e.get("output").and_then(Json::as_str).is_some_and(goes));
            self.root.set("displays", Json::Arr(std::mem::take(listed)));
        }
        if let Some(Json::Obj(mut monitors)) = self.root.get("monitors").cloned() {
            monitors.retain(|(name, _)| !goes(name));
            self.root.set("monitors", Json::Obj(monitors));
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(512);
        self.root.write(&mut out);
        out.push('\n');
        out
    }
}

/// Windows calls its screens `\\.\DISPLAY1`. A name is only ever looked up, never used as a path.
fn is_output(name: &str) -> bool {
    name == "*" || is_valid_display_name(name.strip_prefix(r"\\.\").unwrap_or(name))
}

fn pixels(v: Option<&Json>) -> u32 {
    // A float-to-int cast saturates, and the range is checked before it
    v.and_then(Json::as_f64)
        .filter(|n| *n >= 0.0)
        .map_or(0, |n| n.round().min(MAX_PX) as u32)
}

fn read_display(output: &str, entry: &Json) -> DisplayDamage {
    let margins = match entry.get("insets") {
        Some(nested @ Json::Obj(_)) => nested,
        _ => entry,
    };
    let edge = |name: &str| u16::try_from(pixels(margins.get(name))).unwrap_or(u16::MAX);
    let flag = |name: &str| entry.get(name).and_then(Json::as_bool);
    let zones = entry
        .get("dead_zones")
        .map_or(&[][..], Json::items)
        .iter()
        .map(|z| DamagedZone {
            x: pixels(z.get("x")),
            y: pixels(z.get("y")),
            w: pixels(z.get("width").or_else(|| z.get("w"))),
            h: pixels(z.get("height").or_else(|| z.get("h"))),
        })
        // Also drops the `{"edge": "left", "px": 150}` form, which repeats the margins
        .filter(|z| z.w > 0 && z.h > 0)
        .collect();
    let size = entry.get("marked_on");
    let (mw, mh) = (
        pixels(size.and_then(|s| s.get("width"))),
        pixels(size.and_then(|s| s.get("height"))),
    );
    DisplayDamage {
        output: output.to_string(),
        enabled: flag("enabled").unwrap_or(true),
        insets: EdgeInsets::new(edge("top"), edge("bottom"), edge("left"), edge("right")),
        zones,
        choice: if entry
            .get("choice")
            .or_else(|| entry.get("line_choice"))
            .and_then(Json::as_str)
            == Some("beside") {
            DamageChoice::Beside
        } else {
            DamageChoice::Clear
        },
        touch_works: flag("touch_works").unwrap_or(false),
        mask_black: flag("mask_oled_black")
            .or_else(|| flag("blackout_mask"))
            .unwrap_or(true),
        marked_on: (mw > 0 && mh > 0).then_some((mw, mh)),
    }
}

fn write_display(entry: &mut Json, d: &DisplayDamage) {
    let object = |fields: &[(&str, u32)]| {
        Json::Obj(
            fields
                .iter()
                .map(|(k, v)| ((*k).to_string(), Json::num(*v)))
                .collect(),
        )
    };
    entry.set("output", Json::Str(d.output.clone()));
    entry.set("enabled", Json::Bool(d.enabled));
    entry.set("mask_oled_black", Json::Bool(d.mask_black));
    let choice = match d.choice {
        DamageChoice::Clear => "clear",
        DamageChoice::Beside => "beside",
    };
    entry.set("choice", Json::Str(choice.into()));
    entry.remove("line_choice"); // its name when it was only about lines
    entry.set("touch_works", Json::Bool(d.touch_works));
    if let Some((w, h)) = d.marked_on {
        entry.set("marked_on", object(&[("width", w), ("height", h)]));
    }
    entry.set(
        "insets",
        object(&[
            ("top", d.insets.top.into()),
            ("bottom", d.insets.bottom.into()),
            ("left", d.insets.left.into()),
            ("right", d.insets.right.into()),
        ]),
    );
    let zones = d
        .zones
        .iter()
        .map(|z| object(&[("x", z.x), ("y", z.y), ("width", z.w), ("height", z.h)]))
        .collect();
    entry.set("dead_zones", Json::Arr(zones));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn damage(zones: &[[u32; 4]]) -> DisplayDamage {
        DisplayDamage {
            zones: zones
                .iter()
                .map(|&[x, y, w, h]| DamagedZone { x, y, w, h })
                .collect(),
            ..DisplayDamage::new("eDP-1")
        }
    }

    /// The same cases every implementation has to pass, in Rust, QML and Bloodlang.
    #[test]
    fn shared_cases() {
        let cases = Json::parse(include_str!("../tests/screen-damage-cases.json")).unwrap();
        assert!(cases.items().len() >= 20);
        for case in cases.items() {
            let name = case.get("name").and_then(Json::as_str).unwrap();
            let four = |j: &Json| -> [u32; 4] {
                let v: Vec<u32> = j.items().iter().map(|n| pixels(Some(n))).collect();
                v.try_into().unwrap()
            };
            let zones: Vec<[u32; 4]> = case.get("zones").unwrap().items().iter().map(four).collect();
            let mut d = damage(&zones);
            if case.get("beside").and_then(Json::as_bool) == Some(true) {
                d.choice = DamageChoice::Beside;
            }
            let (w, h, limits) = match case.get("screen") {
                Some(s) => (pixels(s.items().first()), pixels(s.items().get(1)), PartLimits::DESKTOP),
                None => (480, 1040, PartLimits::PHONE),
            };
            let got = d.good_part(w, h, limits);
            let want = four(case.get("want").unwrap());
            let r = got.rect;
            let got_rect = [r.x as u32, r.y as u32, r.w, r.h];
            assert_eq!(got_rect, want, "{name}");
            let clamped = case.get("clamped").and_then(Json::as_bool) == Some(true);
            assert_eq!(got.clamped, clamped, "{name}");
            let mut seen = None;
            let kinds: Vec<&str> = got
                .kept
                .iter()
                .filter(|k| seen.replace(k.piece) != Some(k.piece))
                .map(|k| k.kind.as_str())
                .collect();
            let kept: Vec<&str> = case.get("kept").unwrap().items().iter().filter_map(Json::as_str).collect();
            assert_eq!(kinds, kept, "{name}");
        }
    }

    /// Against trying every rectangle on a small grid, for marks in many places.
    #[test]
    fn nothing_larger_was_missed() {
        let limits = PartLimits { min_w: 100, min_h: 100 };
        let mut seed = 7u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % below
        };
        for _ in 0..200 {
            // 50 px steps, each zone at least 100 wide, so none is a spot or a line
            let zones: Vec<Area> = (0..1 + next(5))
                .map(|_| {
                    let (x0, y0) = (next(14) * 50, next(8) * 50);
                    Area { x0, y0, x1: (x0 + 100 + next(4) * 50).min(800), y1: (y0 + 100 + next(4) * 50).min(500) }
                })
                .collect();
            let base = Area { x0: 0, y0: 0, x1: 800, y1: 500 };
            let mut most = 0;
            for x0 in 0..16 { for x1 in x0 + 2..=16 { for y0 in 0..10 { for y1 in y0 + 2..=10 {
                let r = Area { x0: x0 * 50, y0: y0 * 50, x1: x1 * 50, y1: y1 * 50 };
                if !zones.iter().any(|z| z.overlaps(r)) { most = most.max(r.size()); }
            }}}}
            let got = largest_clear(base, &zones, limits);
            assert_eq!(got.map_or(0, Area::size), most, "{zones:?}");
            assert!(got.is_none_or(|g| !zones.iter().any(|z| z.overlaps(g))));
        }
    }

    #[test]
    fn a_patch_keeps_its_own_shape() {
        let d = damage(&[[500, 300, 60, 40], [540, 340, 60, 40], [900, 700, 9, 9]]);
        let kept = d.good_part(1920, 1080, PartLimits::DESKTOP).kept;
        let rects: Vec<_> = kept.iter().map(|k| (k.piece, k.rect.x, k.rect.y)).collect();
        assert_eq!(rects.len(), 3);
        assert!(rects.contains(&(0, 500, 300)) && rects.contains(&(0, 540, 340)) && rects.contains(&(1, 900, 700)));
        assert!(kept.iter().filter(|k| k.piece == 0).all(|k| k.round == ScreenRect::new(500, 300, 100, 80)));
    }

    /// Painting the same thing twice, or in another order, changes nothing; and no more than a tenth is given up.
    #[test]
    fn order_and_overlap_do_not_matter() {
        let zones = [[0, 0, 80, 1080], [500, 300, 300, 200], [700, 400, 200, 200], [1500, 1060, 30, 20]];
        let first = damage(&zones).good_part(1920, 1080, PartLimits::DESKTOP);
        let mut again = zones.to_vec();
        again.reverse();
        again.push([500, 300, 300, 200]);
        let second = damage(&again).good_part(1920, 1080, PartLimits::DESKTOP);
        assert_eq!(first.rect, second.rect);
        assert_eq!(first.rect, ScreenRect::new(80, 0, 1840, 1060));
        assert_eq!(without_overlaps(&[Area { x0: 0, y0: 0, x1: 10, y1: 10 }, Area { x0: 5, y0: 5, x1: 15, y1: 15 }]).iter().map(|a| a.size()).sum::<u64>(), 175);
    }

    #[test]
    fn marks_follow_a_change_of_scale_and_never_shrink() {
        let mut d = damage(&[[0, 0, 301, 960]]);
        d.marked_on = Some((1536, 960));
        let part = d.good_part(1920, 1200, PartLimits::DESKTOP);
        assert_eq!(part.insets, EdgeInsets::new(0, 0, 377, 0)); // 376.25, rounded outwards
        // Turned on its side: the whole screen, and it says so
        let turned = d.good_part(960, 1536, PartLimits::DESKTOP);
        assert!(turned.clamped && turned.insets.is_zero());
    }

    #[test]
    fn too_large_margins_give_the_whole_screen_back() {
        let mut d = DisplayDamage::new("eDP-1");
        d.insets = EdgeInsets::new(900, 900, 0, 0);
        let part = d.good_part(1920, 1080, PartLimits::DESKTOP);
        assert!(part.clamped);
        assert_eq!(part.rect, ScreenRect::new(0, 0, 1920, 1080));
    }

    #[test]
    fn several_screens_and_older_readers() {
        let mut file = ScreenDamageFile::default();
        let part = file.set(damage(&[[0, 0, 150, 600], [100, 500, 60, 460]]), 1536, 960, PartLimits::DESKTOP).unwrap();
        assert_eq!(part.insets, EdgeInsets::new(0, 0, 160, 0));
        let mut second = damage(&[[0, 1000, 2560, 440]]);
        second.output = "DP-2".into();
        file.set(second, 2560, 1440, PartLimits::DESKTOP).unwrap();

        let raw = file.to_json();
        let again = ScreenDamageFile::from_json(&raw).unwrap();
        assert_eq!(again.displays(), file.displays());
        assert!(again.for_output("HDMI-A-1").is_none());
        // What reads only margins gets the same part
        let old = crate::DisplaySafeAreaConfig::from_json(&raw).unwrap();
        assert_eq!(old.usable_rect("eDP-1", ScreenRect::new(0, 0, 1536, 960)), part.rect);
        assert_eq!(old.for_monitor("DP-2").insets, EdgeInsets::new(0, 440, 0, 0));
    }

    #[test]
    fn switching_off_keeps_the_marks_and_drops_the_margins() {
        let mut file = ScreenDamageFile::default();
        let mut d = damage(&[[0, 0, 150, 960]]);
        file.set(d.clone(), 1536, 960, PartLimits::DESKTOP).unwrap();
        d.enabled = false;
        file.set(d, 1536, 960, PartLimits::DESKTOP).unwrap();
        let raw = file.to_json();
        let again = ScreenDamageFile::from_json(&raw).unwrap();
        assert_eq!(again.for_output("eDP-1").unwrap().zones.len(), 1);
        assert!(again.good_part("eDP-1", 1536, 960, PartLimits::DESKTOP).insets.is_zero());
        assert!(crate::DisplaySafeAreaConfig::from_json(&raw).unwrap().monitors.is_empty());
    }

    #[test]
    fn reads_the_older_forms() {
        let linux = r#"{"version":1,"monitors":{"eDP-1":{"display":"eDP-1","top":0,"bottom":0,"left":150,"right":0,
            "dead_zones":[{"edge":"left","px":150}]}}}"#;
        let windows = r#"{"schema":"osmund.display-safe-areas/v1","monitors":{"primary":{"top":0,"bottom":0,"left":150,
            "right":0,"blackout_mask":true,"dead_zones":[{"x":0,"y":0,"w":150,"h":1080}]}}}"#;
        for raw in [linux, windows] {
            let part = ScreenDamageFile::from_json(raw).unwrap().good_part("eDP-1", 1920, 1080, PartLimits::DESKTOP);
            assert_eq!(part.rect, ScreenRect::new(150, 0, 1770, 1080), "{raw}");
        }
        let phone = r#"{"schema_version":"1.0.0","displays":[{"output":"DSI-1","enabled":true,"insets":{},
            "dead_zones":[{"x":0,"y":520,"width":480,"height":520}],"line_choice":"beside","touch_works":true}]}"#;
        let file = ScreenDamageFile::from_json(phone).unwrap();
        let d = file.for_output("DSI-1").unwrap();
        assert!(d.touch_works && d.choice == DamageChoice::Beside);
        assert_eq!(d.good_part(480, 1040, PartLimits::PHONE).rect, ScreenRect::new(0, 0, 480, 520));
    }

    #[test]
    fn keeps_what_others_wrote_and_resets_one_or_all() {
        let raw = r#"{"schema_version":"1.0.0","theirs":{"a":[1.50]},"displays":[{"output":"eDP-1","note":"x"}]}"#;
        let mut file = ScreenDamageFile::from_json(raw).unwrap();
        file.set(damage(&[[0, 0, 150, 960]]), 1536, 960, PartLimits::DESKTOP).unwrap();
        let out = file.to_json();
        assert!(out.contains(r#""theirs":{"a":[1.50]}"#) && out.contains(r#""note":"x""#));
        file.reset(Some("DP-9"));
        assert_eq!(file.displays().len(), 1);
        file.reset(Some("edp-1"));
        assert!(file.displays().is_empty());
        let empty = ScreenDamageFile::from_json(&file.to_json()).unwrap();
        assert!(empty.displays().is_empty());
        assert!(file.set(DisplayDamage::new("../x"), 800, 600, PartLimits::DESKTOP).is_err());
    }

    /// Every mark stays covered however many there are, and no more than `MAX_ZONES` rectangles come out.
    #[test]
    fn very_many_marks_are_merged_outwards() {
        let screen = (1920, 1080);
        for (count, size) in [(257u32, 3u32), (2_000, 9), (20_000, 2)] {
            let mut seed = count;
            let mut next = |below: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 8) % below
            };
            // In the left third, so that there is a good part
            let marks: Vec<[u32; 4]> = (0..count).map(|_| [next(600), next(1070), size, size]).collect();
            let d = damage(&marks);
            let out = merged(d.zones.iter().map(|z| Area { x0: z.x, y0: z.y, x1: z.x + z.w, y1: z.y + z.h }).collect(), screen.0, screen.1);
            assert!(!out.is_empty() && out.len() <= MAX_ZONES, "{count}: {}", out.len());
            // Corners and middle of each mark
            for m in &marks {
                for (x, y) in [(m[0], m[1]), (m[0] + size - 1, m[1] + size - 1), (m[0] + size / 2, m[1])] {
                    assert!(out.iter().any(|o| x >= o.x0 && x < o.x1 && y >= o.y0 && y < o.y1), "{count}: {x},{y}");
                }
            }
            let part = d.good_part(screen.0, screen.1, PartLimits::DESKTOP);
            assert!(part.kept.len() <= MAX_ZONES && part.rect.w >= 320);
            let mut file = ScreenDamageFile::default();
            file.set(d, screen.0, screen.1, PartLimits::DESKTOP).unwrap();
            assert!(file.displays()[0].zones.len() <= MAX_ZONES);
        }
    }

    #[test]
    fn a_trial_alone_keeps_older_margins() {
        let raw = r#"{"displays":[{"output":"eDP-1","only_trying":true,"trying":{"until":9,"dead_zones":[]}}],
            "monitors":{"eDP-1":{"left":150}}}"#;
        let file = ScreenDamageFile::from_json(raw).unwrap();
        assert_eq!(file.good_part("eDP-1", 1536, 960, PartLimits::DESKTOP).insets.left, 150);
        assert!(file.to_json().contains("only_trying"));
        assert_eq!(PartLimits::for_screen(1080, 1920), PartLimits::PHONE);
        assert_eq!(PartLimits::for_screen(1920, 1080), PartLimits::DESKTOP);
    }

    #[test]
    fn windows_names_are_kept() {
        let raw = r#"{"monitors":{"\\\\.\\DISPLAY1":{"left":150},"\\\\.\\..\\x":{"left":9}}}"#;
        let mut file = ScreenDamageFile::from_json(raw).unwrap();
        assert_eq!(file.displays().len(), 1);
        let name = r"\\.\DISPLAY1";
        assert_eq!(file.good_part(name, 1920, 1080, PartLimits::DESKTOP).insets.left, 150);
        let mut d = damage(&[[0, 0, 200, 1080]]);
        d.output = name.into();
        file.set(d, 1920, 1080, PartLimits::DESKTOP).unwrap();
        let again = ScreenDamageFile::from_json(&file.to_json()).unwrap();
        assert_eq!(again.for_output(name).unwrap().zones.len(), 1);
    }

    #[test]
    fn hostile_numbers_and_many_marks_are_harmless() {
        let raw = r#"{"displays":[{"output":"a","insets":{"left":-5,"right":1e300},"dead_zones":[
            {"x":1e300,"y":0,"width":1e300,"height":5},{"x":-1,"y":"2","width":null,"height":5},7]}],"monitors":[]}"#;
        let file = ScreenDamageFile::from_json(raw).unwrap();
        assert!(file.good_part("a", 1920, 1080, PartLimits::DESKTOP).clamped);
        assert!(!file.good_part("a", 0, 0, PartLimits::DESKTOP).clamped);
    }
}
