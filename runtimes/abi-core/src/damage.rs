#![forbid(unsafe_code)]
//! Stack-allocated 8-rect partial damage tracking and Dual-Kawase backdrop blur contracts
//! aligned with `osmund-shell`, `osmund-wm`, Flea / GPUI (`d410a986`), and `osmund_core::GlassSpec`.

use osmund_core::GlassSpec;

/// Fixed stack capacity for partial-damage rect batches (zero heap allocations per frame).
pub const MAX_DAMAGE_RECTS: usize = 8;

/// Axis-aligned pixel rectangle for partial-damage presentation & blur expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DamageRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl DamageRect {
    #[inline(always)]
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline(always)]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[inline(always)]
    pub const fn right(self) -> i64 {
        (self.x as i64) + (self.width as i64)
    }

    #[inline(always)]
    pub const fn bottom(self) -> i64 {
        (self.y as i64) + (self.height as i64)
    }

    #[inline(always)]
    pub const fn intersects_or_touches(self, other: Self) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        (self.x as i64) <= other.right()
            && (other.x as i64) <= self.right()
            && (self.y as i64) <= other.bottom()
            && (other.y as i64) <= self.bottom()
    }

    #[inline(always)]
    pub const fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let min_x = if self.x < other.x { self.x } else { other.x };
        let min_y = if self.y < other.y { self.y } else { other.y };
        let max_r = if self.right() > other.right() {
            self.right()
        } else {
            other.right()
        };
        let max_b = if self.bottom() > other.bottom() {
            self.bottom()
        } else {
            other.bottom()
        };
        let w = max_r - (min_x as i64);
        let h = max_b - (min_y as i64);
        Self {
            x: min_x,
            y: min_y,
            width: if w <= 0 {
                0
            } else if w > u32::MAX as i64 {
                u32::MAX
            } else {
                w as u32
            },
            height: if h <= 0 {
                0
            } else if h > u32::MAX as i64 {
                u32::MAX
            } else {
                h as u32
            },
        }
    }

    /// Expands the rectangle outward on all sides by `halo_px` and clamps to `[0..surface_w, 0..surface_h]`.
    #[inline]
    pub const fn expand_and_clamp(self, halo_px: u16, surface_w: u32, surface_h: u32) -> Self {
        if self.is_empty() || surface_w == 0 || surface_h == 0 {
            return Self::new(0, 0, 0, 0);
        }
        let pad = halo_px as i64;
        let x0 = (self.x as i64) - pad;
        let y0 = (self.y as i64) - pad;
        let x1 = self.right() + pad;
        let y1 = self.bottom() + pad;

        let cx0 = if x0 < 0 { 0 } else if x0 > surface_w as i64 { surface_w as i64 } else { x0 };
        let cy0 = if y0 < 0 { 0 } else if y0 > surface_h as i64 { surface_h as i64 } else { y0 };
        let cx1 = if x1 < 0 { 0 } else if x1 > surface_w as i64 { surface_w as i64 } else { x1 };
        let cy1 = if y1 < 0 { 0 } else if y1 > surface_h as i64 { surface_h as i64 } else { y1 };

        if cx1 <= cx0 || cy1 <= cy0 {
            Self::new(0, 0, 0, 0)
        } else {
            Self::new(cx0 as i32, cy0 as i32, (cx1 - cx0) as u32, (cy1 - cy0) as u32)
        }
    }
}

/// Zero-allocation stack-resident partial damage list (up to 8 rectangles).
///
/// Matches the 8-rect Dual-Kawase partial damage budget used by GPUI/Flea, `osmund-shell`,
/// and `osmund-wm`. Overlapping rectangles coalesce in place; exceeding 8 disjoint rects
/// collapses safely into their bounding union with `full_damage = true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DamageRegion {
    rects: [DamageRect; MAX_DAMAGE_RECTS],
    len: u8,
    full_damage: bool,
}

impl DamageRegion {
    #[inline(always)]
    pub const fn empty() -> Self {
        Self {
            rects: [DamageRect::new(0, 0, 0, 0); MAX_DAMAGE_RECTS],
            len: 0,
            full_damage: false,
        }
    }

    #[inline(always)]
    pub const fn full(width: u32, height: u32) -> Self {
        let mut out = Self::empty();
        if width > 0 && height > 0 {
            out.rects[0] = DamageRect::new(0, 0, width, height);
            out.len = 1;
            out.full_damage = true;
        }
        out
    }

    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline(always)]
    pub const fn is_full_damage(&self) -> bool {
        self.full_damage
    }

    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[DamageRect] {
        &self.rects[..self.len as usize]
    }

    /// Adds a damaged rectangle, coalescing overlaps or collapsing to bounding union past 8 rects.
    pub fn push(&mut self, rect: DamageRect) {
        if rect.is_empty() {
            return;
        }
        // Coalesce with any intersecting/touching rect in place.
        let mut merged = rect;
        let mut i = 0usize;
        while i < self.len as usize {
            if self.rects[i].intersects_or_touches(merged) {
                merged = self.rects[i].union(merged);
                // Swap-remove element i and re-check against remaining rects.
                let last = (self.len as usize) - 1;
                self.rects[i] = self.rects[last];
                self.len -= 1;
                i = 0;
            } else {
                i += 1;
            }
        }
        if (self.len as usize) < MAX_DAMAGE_RECTS {
            self.rects[self.len as usize] = merged;
            self.len += 1;
        } else {
            // Exceeded 8 disjoint rects: collapse into a single bounding rect to stay zero-alloc.
            let mut bounds = merged;
            for r in &self.rects[..self.len as usize] {
                bounds = bounds.union(*r);
            }
            self.rects[0] = bounds;
            self.len = 1;
            self.full_damage = true;
        }
    }

    /// Returns the minimal bounding box enclosing all damaged rectangles.
    pub fn bounding_box(&self) -> Option<DamageRect> {
        let slice = self.as_slice();
        if slice.is_empty() {
            return None;
        }
        let mut acc = slice[0];
        for r in &slice[1..] {
            acc = acc.union(*r);
        }
        Some(acc)
    }

    /// Expands every damage rect by `halo_px` (clamped to the surface bounds) for seam-free
    /// Dual-Kawase partial-damage backdrop blur rendering.
    pub fn expand_for_blur(&self, halo_px: u16, surface_w: u32, surface_h: u32) -> Self {
        let mut out = Self::empty();
        out.full_damage = self.full_damage;
        for r in self.as_slice() {
            out.push(r.expand_and_clamp(halo_px, surface_w, surface_h));
        }
        out
    }
}

impl Default for DamageRegion {
    fn default() -> Self {
        Self::empty()
    }
}

/// Canonical backdrop blur kernel family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlurAlgorithm {
    DualKawase,
}

/// Integer-precision Dual-Kawase backdrop blur parameters (`Copy + Eq + Hash`),
/// directly convertible from `osmund_core::GlassSpec`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BackdropBlurSpec {
    pub algorithm: BlurAlgorithm,
    pub passes: u8,
    pub offset_px: u16,
    pub brightness_milli: u16,
    pub contrast_milli: u16,
    pub vibrancy_milli: u16,
}

impl BackdropBlurSpec {
    /// Converts an `osmund_core::GlassSpec` into a `Copy + Eq` GPU blur shader contract.
    #[inline]
    pub fn from_glass_spec(glass: &GlassSpec) -> Self {
        let to_milli = |v: f64| -> u16 { (v.clamp(0.0, 2.0) * 1000.0).round() as u16 };
        Self {
            algorithm: BlurAlgorithm::DualKawase,
            passes: glass.blur_passes,
            offset_px: glass.blur_size,
            brightness_milli: to_milli(glass.blur_brightness),
            contrast_milli: to_milli(glass.blur_contrast),
            vibrancy_milli: to_milli(glass.blur_vibrancy),
        }
    }

    #[inline(always)]
    pub const fn is_valid(self) -> bool {
        matches!(self.passes, 1..=8)
            && matches!(self.offset_px, 1..=24)
            && matches!(self.brightness_milli, 1..=2000)
            && matches!(self.contrast_milli, 1..=2000)
            && self.vibrancy_milli <= 2000
    }

    /// Conservative sample-footprint halo (in pixels) needed when expanding partial damage
    /// rectangles for multi-pass Dual-Kawase downsample + upsample passes.
    #[inline(always)]
    pub const fn damage_halo_px(self) -> u16 {
        if self.passes == 0 {
            return 0;
        }
        let shift = if self.passes > 6 { 5 } else { (self.passes - 1) as u32 };
        let scale = 1u32 << shift;
        let halo = (self.offset_px as u32).saturating_mul(scale);
        if halo > u16::MAX as u32 {
            u16::MAX
        } else {
            halo as u16
        }
    }
}
