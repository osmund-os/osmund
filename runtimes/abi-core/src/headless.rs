#![forbid(unsafe_code)]
//! Headless GPUI / compositor visual verification, `BgraImage` readback, semantic accessibility
//! tree snapshots, and reduced-motion animation specs shared across `osmund-shell`, `osmund-wm`,
//! Flea, `mac-aot`, and `win-aot`.

use crate::damage::DamageRegion;
use crate::{FramePresentation, PresentationBackend, SurfaceMaterial, SurfaceSpec};
use osmund_core::{push_json_string, redact_pii, sha256_hex};

/// Tight or stride-aligned BGRA8 premultiplied pixel buffer returned by headless readback
/// (matches GPUI `BgraImage` / Wayland `WL_SHM_FORMAT_ARGB8888` / DXGI `B8G8R8A8_UNORM`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BgraImage {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: u32,
    pub pixels: Vec<u8>,
}

/// Visual regression diff metrics between two identically-sized `BgraImage` frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDiffReport {
    pub total_pixels: u64,
    pub differing_pixels: u64,
    pub max_channel_delta: u8,
}

impl ImageDiffReport {
    #[inline(always)]
    pub const fn is_exact_match(self) -> bool {
        self.differing_pixels == 0 && self.max_channel_delta == 0
    }

    #[inline(always)]
    pub const fn within_pixel_budget(self, max_differing_pixels: u64) -> bool {
        self.differing_pixels <= max_differing_pixels
    }
}

impl BgraImage {
    /// Creates a tightly-packed solid BGRA8 image using overflow-checked allocation sizing.
    pub fn new_solid(width: u32, height: u32, bgra: [u8; 4]) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let stride = width.checked_mul(4)?;
        let total_bytes = (stride as usize).checked_mul(height as usize)?;
        let mut pixels = Vec::with_capacity(total_bytes);
        for _ in 0..(total_bytes / 4) {
            pixels.extend_from_slice(&bgra);
        }
        Some(Self {
            width,
            height,
            stride_bytes: stride,
            pixels,
        })
    }

    /// Wraps an existing tightly-packed BGRA8 buffer after verifying exact byte length.
    pub fn from_tight_bgra(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let stride = width.checked_mul(4)?;
        let expected = (stride as usize).checked_mul(height as usize)?;
        if pixels.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            stride_bytes: stride,
            pixels,
        })
    }

    /// Wraps a stride-padded BGRA8 buffer after verifying stride and buffer bounds.
    pub fn from_strided_bgra(
        width: u32,
        height: u32,
        stride_bytes: u32,
        pixels: Vec<u8>,
    ) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let row_bytes = width.checked_mul(4)?;
        if stride_bytes < row_bytes {
            return None;
        }
        let needed = (stride_bytes as usize).checked_mul(height as usize)?;
        if pixels.len() < needed {
            return None;
        }
        Some(Self {
            width,
            height,
            stride_bytes,
            pixels,
        })
    }

    /// Reads one `[B, G, R, A]` pixel with bounds checking.
    #[inline]
    pub fn pixel_at(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = (y as usize)
            .checked_mul(self.stride_bytes as usize)?
            .checked_add((x as usize).checked_mul(4)?)?;
        let slice = self.pixels.get(offset..offset + 4)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }

    /// Writes one `[B, G, R, A]` pixel with bounds checking.
    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, bgra: [u8; 4]) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let Some(offset) = (y as usize)
            .checked_mul(self.stride_bytes as usize)
            .and_then(|o| o.checked_add((x as usize).saturating_mul(4)))
        else {
            return false;
        };
        if let Some(dst) = self.pixels.get_mut(offset..offset + 4) {
            dst.copy_from_slice(&bgra);
            true
        } else {
            false
        }
    }

    /// Deterministic SHA-256 hex digest over dimensions + visible BGRA pixel rows
    /// (independent of row stride padding).
    pub fn sha256_hex(&self) -> String {
        let row_bytes = (self.width as usize) * 4;
        let mut buf = Vec::with_capacity(8 + row_bytes * (self.height as usize));
        buf.extend_from_slice(&self.width.to_le_bytes());
        buf.extend_from_slice(&self.height.to_le_bytes());
        for y in 0..self.height as usize {
            let start = y * (self.stride_bytes as usize);
            buf.extend_from_slice(&self.pixels[start..start + row_bytes]);
        }
        sha256_hex(&buf)
    }

    /// Compares two same-sized BGRA frames pixel-by-pixel with per-channel tolerance.
    /// Returns `None` if image dimensions differ.
    pub fn diff_against(&self, other: &Self, channel_tolerance: u8) -> Option<ImageDiffReport> {
        if self.width != other.width || self.height != other.height {
            return None;
        }
        let row_bytes = (self.width as usize) * 4;
        let mut differing = 0u64;
        let mut max_delta = 0u8;

        for y in 0..self.height as usize {
            let a_row = &self.pixels[y * (self.stride_bytes as usize)..][..row_bytes];
            let b_row = &other.pixels[y * (other.stride_bytes as usize)..][..row_bytes];
            let (a_px, _) = a_row.as_chunks::<4>();
            let (b_px, _) = b_row.as_chunks::<4>();
            for (pa, pb) in a_px.iter().zip(b_px.iter()) {
                let d0 = pa[0].abs_diff(pb[0]);
                let d1 = pa[1].abs_diff(pb[1]);
                let d2 = pa[2].abs_diff(pb[2]);
                let d3 = pa[3].abs_diff(pb[3]);
                let px_max = d0.max(d1).max(d2).max(d3);
                if px_max > max_delta {
                    max_delta = px_max;
                }
                if px_max > channel_tolerance {
                    differing += 1;
                }
            }
        }
        Some(ImageDiffReport {
            total_pixels: u64::from(self.width) * u64::from(self.height),
            differing_pixels: differing,
            max_channel_delta: max_delta,
        })
    }
}

/// Zero-dep semantic accessibility role aligned with `gpui_semantic` and `UiDescribe.qml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticRole {
    Window,
    Region,
    Button,
    Toggle,
    TextField,
    Menu,
    MenuItem,
    Dialog,
    Status,
    Alert,
    List,
    ListItem,
    Tab,
    Slider,
    Text,
    Image,
}

impl SemanticRole {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Region => "region",
            Self::Button => "button",
            Self::Toggle => "toggle",
            Self::TextField => "text_field",
            Self::Menu => "menu",
            Self::MenuItem => "menu_item",
            Self::Dialog => "dialog",
            Self::Status => "status",
            Self::Alert => "alert",
            Self::List => "list",
            Self::ListItem => "list_item",
            Self::Tab => "tab",
            Self::Slider => "slider",
            Self::Text => "text",
            Self::Image => "image",
        }
    }
}

/// Bounding rectangle of a semantic UI element in logical surface pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SemanticBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// PII-redacted semantic accessibility node captured in a headless `SceneSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticNodeSnapshot {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub role: SemanticRole,
    pub label: String,
    pub value: Option<String>,
    pub bounds: SemanticBounds,
    pub focused: bool,
    pub enabled: bool,
    pub selected: bool,
}

impl SemanticNodeSnapshot {
    /// Creates a semantic node snapshot with mandatory `osmund_core::redact_pii` sanitization.
    pub fn new_redacted(
        id: u64,
        parent_id: Option<u64>,
        role: SemanticRole,
        label: &str,
        value: Option<&str>,
        bounds: SemanticBounds,
    ) -> Self {
        Self {
            id,
            parent_id,
            role,
            label: redact_pii(label),
            value: value.map(redact_pii),
            bounds,
            focused: false,
            enabled: true,
            selected: false,
        }
    }
}

/// Canonical animation easing curve aligned with `gpui_motion` and `Theme.qml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionEasing {
    Linear,
    OutCubic,
    InOutCubic,
    Spring,
}

/// Reduced-motion-aware animation timing contract shared across GPUI, QML, and compositors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MotionSpec {
    pub duration_ms: u16,
    pub easing: MotionEasing,
    pub respects_reduce_motion: bool,
}

impl MotionSpec {
    #[inline(always)]
    pub const fn effective_duration_ms(self, reduce_motion: bool) -> u16 {
        if reduce_motion && self.respects_reduce_motion {
            0
        } else {
            self.duration_ms
        }
    }
}

/// Canonical OSmund motion tokens matching `Theme.qml` (`fast`, `normal`, `slow`, `pulse`).
pub const MOTION_FAST: MotionSpec = MotionSpec {
    duration_ms: 110,
    easing: MotionEasing::OutCubic,
    respects_reduce_motion: true,
};
pub const MOTION_NORMAL: MotionSpec = MotionSpec {
    duration_ms: 180,
    easing: MotionEasing::OutCubic,
    respects_reduce_motion: true,
};
pub const MOTION_SLOW: MotionSpec = MotionSpec {
    duration_ms: 280,
    easing: MotionEasing::OutCubic,
    respects_reduce_motion: true,
};
pub const MOTION_PULSE: MotionSpec = MotionSpec {
    duration_ms: 1400,
    easing: MotionEasing::InOutCubic,
    respects_reduce_motion: true,
};

/// Deterministic headless scene snapshot combining surface metadata, 8-rect damage,
/// optional BGRA readback hash, and PII-redacted semantic tree (`gpui_devtools` / `UiDescribe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneSnapshot {
    pub frame_id: u64,
    pub surface_handle: u64,
    pub spec: SurfaceSpec,
    pub material: SurfaceMaterial,
    pub damage: DamageRegion,
    pub bgra_sha256: Option<String>,
    pub nodes: Vec<SemanticNodeSnapshot>,
}

impl SceneSnapshot {
    /// Returns all semantic nodes matching `role`.
    pub fn nodes_with_role(&self, role: SemanticRole) -> impl Iterator<Item = &SemanticNodeSnapshot> {
        self.nodes.iter().filter(move |n| n.role == role)
    }

    /// Finds the first semantic node whose label contains `needle`.
    pub fn find_by_label(&self, needle: &str) -> Option<&SemanticNodeSnapshot> {
        self.nodes.iter().find(|n| n.label.contains(needle))
    }

    /// Serializes a deterministic, PII-redacted JSON snapshot for CI visual & accessibility diffing.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(256 + self.nodes.len() * 128);
        let material_str = match self.material {
            SurfaceMaterial::Solid => "solid",
            SurfaceMaterial::LiquidGlass { dark: true, .. } => "liquid-glass-dark",
            SurfaceMaterial::LiquidGlass { dark: false, .. } => "liquid-glass-light",
            SurfaceMaterial::MorphGlass { dark: true, .. } => "morph-glass-dark",
            SurfaceMaterial::MorphGlass { dark: false, .. } => "morph-glass-light",
        };
        out.push_str(&format!(
            "{{\"frame_id\":{},\"surface_handle\":{},\"width\":{},\"height\":{},\"hidpi_scale_milli\":{},\"material\":",
            self.frame_id,
            self.surface_handle,
            self.spec.width,
            self.spec.height,
            self.spec.hidpi_scale_milli
        ));
        push_json_string(&mut out, material_str);
        out.push_str(&format!(
            ",\"damage_rect_count\":{},\"full_damage\":{}",
            self.damage.len(),
            self.damage.is_full_damage()
        ));
        if let Some(hash) = &self.bgra_sha256 {
            out.push_str(",\"bgra_sha256\":");
            push_json_string(&mut out, hash);
        }
        out.push_str(",\"nodes\":[");
        for (idx, n) in self.nodes.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&format!("{{\"id\":{},\"role\":", n.id));
            push_json_string(&mut out, n.role.as_str());
            out.push_str(",\"label\":");
            push_json_string(&mut out, &redact_pii(&n.label));
            if let Some(val) = &n.value {
                out.push_str(",\"value\":");
                push_json_string(&mut out, &redact_pii(val));
            }
            out.push_str(&format!(
                ",\"bounds\":[{},{},{},{}],\"focused\":{},\"enabled\":{},\"selected\":{}}}",
                n.bounds.x,
                n.bounds.y,
                n.bounds.width,
                n.bounds.height,
                n.focused,
                n.enabled,
                n.selected
            ));
        }
        out.push_str("]}");
        out
    }
}

/// Zero-`dyn` headless framebuffer readback backend (`BgraImage` capture).
pub trait HeadlessReadbackBackend {
    fn readback_bgra(&self, surface_handle: u64) -> Result<BgraImage, String>;
}

/// Zero-`dyn` semantic scene snapshot backend (`scene_snapshot` / `gpui_devtools`).
pub trait SceneSnapshotBackend {
    fn capture_scene_snapshot(&self, surface_handle: u64) -> Result<SceneSnapshot, String>;
}

/// Outcome of a single headless presentation + readback + semantic snapshot verification cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessFrameVerification {
    pub image: BgraImage,
    pub snapshot: SceneSnapshot,
}

/// Zero-`dyn` helper that presents a damaged frame, reads back the BGRA8 framebuffer,
/// captures the semantic scene snapshot, and attaches the deterministic BGRA SHA-256 hash.
#[inline]
pub fn present_and_verify_headless<B>(
    backend: &mut B,
    surface_handle: u64,
    frame: FramePresentation,
    damage: DamageRegion,
) -> Result<HeadlessFrameVerification, String>
where
    B: PresentationBackend + HeadlessReadbackBackend + SceneSnapshotBackend,
{
    backend.present_damaged(surface_handle, frame, damage)?;
    let image = backend.readback_bgra(surface_handle)?;
    let mut snapshot = backend.capture_scene_snapshot(surface_handle)?;
    snapshot.frame_id = frame.frame_id;
    snapshot.damage = damage;
    snapshot.bgra_sha256 = Some(image.sha256_hex());
    Ok(HeadlessFrameVerification { image, snapshot })
}
