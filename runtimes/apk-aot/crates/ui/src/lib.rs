#![forbid(unsafe_code)]
//! Native Android View / Surface / Vulkan UI runtime bridged statically to `osmund-abi-core`.
//!
//! Provides a real layout engine (`LinearLayout`, `TextView`, `Button`, `SurfaceView`),
//! BGRA8 framebuffer rasterizer with built-in 5x7 bitmap glyphs, touch/pointer/keyboard
//! hit-testing, and Flea file-dialog hooks for `ACTION_OPEN_DOCUMENT` / `ACTION_CREATE_DOCUMENT`.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use osmund_abi_core::{
    request_validated_file_dialog, AppPackageKind, BgraImage, DamageRect, DamageRegion,
    FileDialogRequest, FileDialogResponse, FileFilter, FleaDialogBackend, FramePresentation,
    InputEvent, PointerButton, PresentationBackend, SandboxBackend, SandboxProfile,
    SurfaceBackend, SurfaceSpec, TouchPhase, VulkanSurfaceBridge,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgraColor {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl BgraColor {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { b, g, r, a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x
            && py >= self.y
            && px < self.x + self.width as i32
            && py < self.y + self.height as i32
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewKind {
    LinearLayout { orientation: Orientation, gap_px: u32 },
    TextView { text: String },
    Button { label: String, pressed: bool },
    SurfaceView { vk_surface_handle: Option<u64> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewNode {
    pub id: u32,
    pub tag: String,
    pub kind: ViewKind,
    pub bg_color: BgraColor,
    pub fg_color: BgraColor,
    pub padding_px: u32,
    pub preferred_width: u32,
    pub preferred_height: u32,
    pub bounds: Rect,
    pub children: Vec<ViewNode>,
}

impl ViewNode {
    pub fn linear_layout(id: u32, orientation: Orientation, bg_color: BgraColor) -> Self {
        Self {
            id,
            tag: "LinearLayout".into(),
            kind: ViewKind::LinearLayout {
                orientation,
                gap_px: 12,
            },
            bg_color,
            fg_color: BgraColor::rgba(240, 244, 248, 255),
            padding_px: 16,
            preferred_width: 0,
            preferred_height: 0,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            children: Vec::new(),
        }
    }

    pub fn text_view(id: u32, text: impl Into<String>, height: u32) -> Self {
        Self {
            id,
            tag: "TextView".into(),
            kind: ViewKind::TextView { text: text.into() },
            bg_color: BgraColor::rgba(12, 30, 66, 255),
            fg_color: BgraColor::rgba(245, 247, 250, 255),
            padding_px: 8,
            preferred_width: 240,
            preferred_height: height,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            children: Vec::new(),
        }
    }

    pub fn button(id: u32, tag: impl Into<String>, label: impl Into<String>, height: u32) -> Self {
        Self {
            id,
            tag: tag.into(),
            kind: ViewKind::Button {
                label: label.into(),
                pressed: false,
            },
            bg_color: BgraColor::rgba(200, 16, 46, 255),
            fg_color: BgraColor::rgba(255, 255, 255, 255),
            padding_px: 10,
            preferred_width: 200,
            preferred_height: height,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            children: Vec::new(),
        }
    }

    pub fn surface_view(id: u32, height: u32, vk_surface_handle: Option<u64>) -> Self {
        Self {
            id,
            tag: "SurfaceView".into(),
            kind: ViewKind::SurfaceView { vk_surface_handle },
            bg_color: BgraColor::rgba(8, 18, 36, 255),
            fg_color: BgraColor::rgba(255, 255, 255, 255),
            padding_px: 0,
            preferred_width: 320,
            preferred_height: height,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            children: Vec::new(),
        }
    }

    /// Recursively measures and lays out this node and all children within `bounds`.
    pub fn layout(&mut self, bounds: Rect) {
        self.bounds = bounds;
        if let ViewKind::LinearLayout {
            orientation,
            gap_px,
        } = self.kind
        {
            let pad = self.padding_px as i32;
            let inner_x = bounds.x + pad;
            let inner_y = bounds.y + pad;
            let inner_w = bounds.width.saturating_sub(self.padding_px * 2);
            let inner_h = bounds.height.saturating_sub(self.padding_px * 2);
            let mut cursor_x = inner_x;
            let mut cursor_y = inner_y;

            for child in &mut self.children {
                match orientation {
                    Orientation::Vertical => {
                        let ch = if child.preferred_height > 0 {
                            child.preferred_height
                        } else {
                            48
                        };
                        child.layout(Rect {
                            x: inner_x,
                            y: cursor_y,
                            width: inner_w,
                            height: ch,
                        });
                        cursor_y += (ch + gap_px) as i32;
                    }
                    Orientation::Horizontal => {
                        let cw = if child.preferred_width > 0 {
                            child.preferred_width
                        } else {
                            120
                        };
                        child.layout(Rect {
                            x: cursor_x,
                            y: inner_y,
                            width: cw,
                            height: inner_h,
                        });
                        cursor_x += (cw + gap_px) as i32;
                    }
                }
            }
        }
    }
}

/// UI interaction events emitted by the Android View hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidUiAction {
    ButtonClicked { view_id: u32, tag: String },
    KeyPressed { scancode: u32 },
    CloseRequested,
}

/// Android document intents bridged directly to OSmund Flea file dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidDocumentIntent {
    OpenDocument {
        title: String,
        mime_extensions: Vec<String>,
    },
    CreateDocument {
        title: String,
        suggested_name: String,
    },
}

/// Live Android Activity surface & ViewTree runtime bound to `osmund-abi-core`.
pub struct AndroidActivitySurface {
    pub app_id: String,
    pub spec: SurfaceSpec,
    pub surface_handle: u64,
    pub vk_surface_handle: Option<u64>,
    pub sandbox_id: u64,
    pub root: ViewNode,
    frame_counter: u64,
    last_pointer: (i32, i32),
}

impl AndroidActivitySurface {
    pub fn open<S, V, B>(
        app_id: impl Into<String>,
        storage_root: impl Into<String>,
        spec: SurfaceSpec,
        root: ViewNode,
        surface_backend: &S,
        vk_bridge: &V,
        sandbox_backend: &B,
    ) -> Result<Self, String>
    where
        S: SurfaceBackend,
        V: VulkanSurfaceBridge,
        B: SandboxBackend,
    {
        let app_id = app_id.into();
        let profile =
            SandboxProfile::strict_for_package(app_id.clone(), AppPackageKind::AndroidApk, storage_root);
        profile.validate()?;
        let sandbox_id = sandbox_backend.apply_profile(&profile)?;
        let surface_handle = surface_backend.create_surface(&app_id, spec)?;
        let vk_surface_handle =
            Some(vk_bridge.create_vulkan_surface_handle(surface_handle, spec)?);

        let mut activity = Self {
            app_id,
            spec,
            surface_handle,
            vk_surface_handle,
            sandbox_id,
            root,
            frame_counter: 0,
            last_pointer: (0, 0),
        };
        activity.root.layout(Rect {
            x: 0,
            y: 0,
            width: spec.width,
            height: spec.height,
        });
        Ok(activity)
    }

    /// Dispatches a unified `osmund-abi-core::InputEvent` (touch, pointer, key, resize).
    pub fn dispatch_input(&mut self, event: InputEvent) -> Option<AndroidUiAction> {
        match event {
            InputEvent::PointerMove { x_px, y_px } => {
                self.last_pointer = (x_px, y_px);
                None
            }
            InputEvent::PointerButton {
                button: PointerButton::Left,
                pressed,
            } => {
                let (x, y) = self.last_pointer;
                hit_test_button(&mut self.root, x, y, pressed)
            }
            InputEvent::Touch(t) => {
                let x = t.x_milli / 1000;
                let y = t.y_milli / 1000;
                self.last_pointer = (x, y);
                match t.phase {
                    TouchPhase::Began => hit_test_button(&mut self.root, x, y, true),
                    TouchPhase::Ended => hit_test_button(&mut self.root, x, y, false),
                    TouchPhase::Moved | TouchPhase::Cancelled => None,
                }
            }
            InputEvent::Key { scancode, .. } => Some(AndroidUiAction::KeyPressed { scancode }),
            InputEvent::Resize { width, height } if width > 0 && height > 0 => {
                self.spec.width = width;
                self.spec.height = height;
                self.root.layout(Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                });
                None
            }
            InputEvent::CloseRequested => Some(AndroidUiAction::CloseRequested),
            _ => None,
        }
    }

    /// Rasterizes the full Android View hierarchy to a BGRA8 image and presents via `PresentationBackend`.
    pub fn render_and_present<P: PresentationBackend>(
        &mut self,
        presenter: &mut P,
    ) -> Result<BgraImage, String> {
        let w = self.spec.width;
        let h = self.spec.height;
        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        rasterize_view(&self.root, &mut pixels, w, h);

        self.frame_counter += 1;
        let frame = FramePresentation {
            frame_id: self.frame_counter,
            pts_nanos: self.frame_counter * 16_666_667,
            vsync_interval_nanos: 16_666_667,
            dirty_rects: 1,
        };
        let mut damage = DamageRegion::empty();
        damage.push(DamageRect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        });
        presenter.present_damaged(self.surface_handle, frame, damage)?;
        BgraImage::from_tight_bgra(w, h, pixels)
            .ok_or_else(|| "invalid BGRA framebuffer dimensions".to_string())
    }

    /// Routes an Android `ACTION_OPEN_DOCUMENT` / `ACTION_CREATE_DOCUMENT` intent to OSmund Flea.
    pub fn run_document_intent<F: FleaDialogBackend>(
        &self,
        flea: &F,
        intent: AndroidDocumentIntent,
        sandbox_root: Option<String>,
    ) -> Result<FileDialogResponse, String> {
        let mut req = match intent {
            AndroidDocumentIntent::OpenDocument {
                title,
                mime_extensions,
            } => {
                let mut r = FileDialogRequest::open_file(title);
                if !mime_extensions.is_empty() {
                    r.filters
                        .push(FileFilter::new("Android Document", mime_extensions));
                }
                r
            }
            AndroidDocumentIntent::CreateDocument {
                title,
                suggested_name,
            } => FileDialogRequest::save_file(title, suggested_name),
        };
        req.sandbox_root = sandbox_root;
        request_validated_file_dialog(flea, &req)
    }
}

fn hit_test_button(
    node: &mut ViewNode,
    x: i32,
    y: i32,
    pressed: bool,
) -> Option<AndroidUiAction> {
    for child in node.children.iter_mut().rev() {
        if let Some(action) = hit_test_button(child, x, y, pressed) {
            return Some(action);
        }
    }
    if node.bounds.contains(x, y) {
        if let ViewKind::Button {
            pressed: ref mut state,
            ..
        } = node.kind
        {
            let was_pressed = *state;
            *state = pressed;
            if was_pressed && !pressed {
                return Some(AndroidUiAction::ButtonClicked {
                    view_id: node.id,
                    tag: node.tag.clone(),
                });
            }
        }
    }
    None
}

fn rasterize_view(node: &ViewNode, pixels: &mut [u8], fb_w: u32, fb_h: u32) {
    let mut fill = node.bg_color;
    if let ViewKind::Button { pressed: true, .. } = node.kind {
        fill.r = fill.r.saturating_sub(35);
        fill.g = fill.g.saturating_sub(35);
        fill.b = fill.b.saturating_sub(35);
    }
    fill_rect(pixels, fb_w, fb_h, node.bounds, fill);

    match &node.kind {
        ViewKind::TextView { text } => {
            draw_text_5x7(
                pixels,
                fb_w,
                fb_h,
                node.bounds.x + node.padding_px as i32,
                node.bounds.y + node.padding_px as i32,
                text,
                node.fg_color,
            );
        }
        ViewKind::Button { label, .. } => {
            draw_text_5x7(
                pixels,
                fb_w,
                fb_h,
                node.bounds.x + node.padding_px as i32,
                node.bounds.y + node.padding_px as i32,
                label,
                node.fg_color,
            );
        }
        ViewKind::LinearLayout { .. } | ViewKind::SurfaceView { .. } => {}
    }

    for child in &node.children {
        rasterize_view(child, pixels, fb_w, fb_h);
    }
}

fn fill_rect(pixels: &mut [u8], fb_w: u32, fb_h: u32, rect: Rect, color: BgraColor) {
    let x0 = rect.x.max(0) as u32;
    let y0 = rect.y.max(0) as u32;
    let x1 = ((rect.x as i64 + rect.width as i64).clamp(0, fb_w as i64)) as u32;
    let y1 = ((rect.y as i64 + rect.height as i64).clamp(0, fb_h as i64)) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * fb_w + x) * 4) as usize;
            pixels[idx] = color.b;
            pixels[idx + 1] = color.g;
            pixels[idx + 2] = color.r;
            pixels[idx + 3] = color.a;
        }
    }
}

fn draw_text_5x7(
    pixels: &mut [u8],
    fb_w: u32,
    fb_h: u32,
    start_x: i32,
    start_y: i32,
    text: &str,
    color: BgraColor,
) {
    let mut pen_x = start_x;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 != 0 {
                    let px = pen_x + rx;
                    let py = start_y + ry as i32;
                    if px >= 0 && py >= 0 && (px as u32) < fb_w && (py as u32) < fb_h {
                        let idx = (((py as u32) * fb_w + (px as u32)) * 4) as usize;
                        pixels[idx] = color.b;
                        pixels[idx + 1] = color.g;
                        pixels[idx + 2] = color.r;
                        pixels[idx + 3] = color.a;
                    }
                }
            }
        }
        pen_x += 6;
    }
}

const fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        ' ' => [0x00; 7],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_abi_core::{TouchEvent, WindowSystemKind};
    use std::cell::Cell;

    struct TestHost {
        next_id: Cell<u64>,
        presented: u64,
    }
    impl TestHost {
        fn new() -> Self {
            Self {
                next_id: Cell::new(1),
                presented: 0,
            }
        }
    }
    impl SurfaceBackend for TestHost {
        fn backend_name(&self) -> &'static str {
            "test-wayland-vulkan"
        }
        fn create_surface(&self, _title: &str, _spec: SurfaceSpec) -> Result<u64, String> {
            let h = self.next_id.get();
            self.next_id.set(h + 1);
            Ok(h)
        }
        fn destroy_surface(&self, _handle: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl VulkanSurfaceBridge for TestHost {
        fn window_system(&self) -> WindowSystemKind {
            WindowSystemKind::MobileWayland
        }
        fn create_vulkan_surface_handle(&self, window_handle: u64, _spec: SurfaceSpec) -> Result<u64, String> {
            Ok(window_handle + 1000)
        }
        fn destroy_vulkan_surface_handle(&self, _vk_surface_handle: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl SandboxBackend for TestHost {
        fn backend_name(&self) -> &'static str {
            "test-bwrap"
        }
        fn apply_profile(&self, profile: &SandboxProfile) -> Result<u64, String> {
            profile.validate()?;
            Ok(77)
        }
        fn release_sandbox(&self, _sandbox_id: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl PresentationBackend for TestHost {
        fn present_frame(&mut self, _handle: u64, frame: FramePresentation) -> Result<(), String> {
            self.presented = frame.frame_id;
            Ok(())
        }
    }
    impl FleaDialogBackend for TestHost {
        fn backend_name(&self) -> &'static str {
            "osmund-flea-test"
        }
        fn run_file_dialog(&self, _request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
            Ok(FileDialogResponse::selected(vec![
                "/var/lib/osmund/apps/uk.osmund.apk/doc.pdf".into(),
            ]))
        }
    }

    #[test]
    fn renders_android_views_handles_touch_and_runs_flea_document_intent() {
        let mut host = TestHost::new();
        let mut root = ViewNode::linear_layout(1, Orientation::Vertical, BgraColor::rgba(1, 33, 105, 255));
        root.children.push(ViewNode::text_view(2, "OSMUND APK", 40));
        root.children.push(ViewNode::button(3, "open_btn", "OPEN", 48));

        let spec = SurfaceSpec {
            width: 360,
            height: 640,
            hidpi_scale_milli: 2000,
        };
        let mut activity = AndroidActivitySurface::open(
            "uk.osmund.apk",
            "/var/lib/osmund/apps/uk.osmund.apk",
            spec,
            root,
            &host,
            &host,
            &host,
        )
        .unwrap();

        let img = activity.render_and_present(&mut host).unwrap();
        assert_eq!(host.presented, 1);
        assert_eq!(img.width, 360);
        assert_eq!(img.height, 640);
        // Verify rendered background (Admiralty Navy BGRA) and button accent (Scarlet BGRA)
        assert_eq!(img.pixel_at(2, 2), Some([105, 33, 1, 255]));
        assert_eq!(img.pixel_at(100, 80), Some([46, 16, 200, 255]));

        // Button is at y = 16 (pad) + 40 (text) + 12 (gap) = 68..116
        let began = activity.dispatch_input(InputEvent::Touch(TouchEvent {
            pointer_id: 0,
            phase: TouchPhase::Began,
            x_milli: 100_000,
            y_milli: 80_000,
            pressure_milli: 500,
        }));
        assert_eq!(began, None);
        let ended = activity.dispatch_input(InputEvent::Touch(TouchEvent {
            pointer_id: 0,
            phase: TouchPhase::Ended,
            x_milli: 100_000,
            y_milli: 80_000,
            pressure_milli: 0,
        }));
        assert_eq!(
            ended,
            Some(AndroidUiAction::ButtonClicked {
                view_id: 3,
                tag: "open_btn".into(),
            })
        );

        let resp = activity
            .run_document_intent(
                &host,
                AndroidDocumentIntent::OpenDocument {
                    title: "Select File".into(),
                    mime_extensions: vec!["pdf".into()],
                },
                Some("/var/lib/osmund/apps/uk.osmund.apk".into()),
            )
            .unwrap();
        assert_eq!(
            resp.selected_paths,
            vec!["/var/lib/osmund/apps/uk.osmund.apk/doc.pdf"]
        );
    }
}
