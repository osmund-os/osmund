#![forbid(unsafe_code)]
//! Native UIKit, CoreAnimation (`CALayer`), and SwiftUI declarative view runtime
//! bridged statically to `osmund-abi-core` across Mobile, Linux, and Windows.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

pub mod objc_bridge;

use osmund_abi_core::{
    request_validated_file_dialog, AppPackageKind, BgraImage, DamageRect, DamageRegion,
    FileDialogRequest, FileDialogResponse, FileFilter, FleaDialogBackend, FramePresentation,
    InputEvent, PointerButton, PresentationBackend, SandboxBackend, SandboxProfile,
    SurfaceBackend, SurfaceSpec, TouchPhase, VulkanSurfaceBridge,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CgRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl CgRect {
    pub const fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x
            && py >= self.y
            && px < self.x + self.width as i32
            && py < self.y + self.height as i32
    }
}

/// CoreAnimation layer properties attached to every `UiView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaLayer {
    pub frame: CgRect,
    pub background: RgbaColor,
    pub corner_radius_px: u16,
    /// Opacity in `[0, 255]`.
    pub opacity_u8: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiViewKind {
    Container { vertical: bool, spacing_px: u32 },
    Label { text: String, text_color: RgbaColor },
    Button {
        title: String,
        action_name: String,
        highlighted: bool,
    },
}

/// UIKit view node backed by a CoreAnimation `CaLayer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiView {
    pub id: u32,
    pub layer: CaLayer,
    pub kind: UiViewKind,
    pub padding_px: u32,
    pub preferred_height: u32,
    pub preferred_width: u32,
    pub subviews: Vec<UiView>,
}

/// Declarative SwiftUI view tree lowered directly into UIKit/CoreAnimation `UiView` nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwiftUiNode {
    VStack {
        spacing_px: u32,
        children: Vec<SwiftUiNode>,
    },
    HStack {
        spacing_px: u32,
        children: Vec<SwiftUiNode>,
    },
    Text(String),
    Button {
        title: String,
        action_name: String,
    },
}

impl SwiftUiNode {
    /// Lowers a declarative SwiftUI tree into a UIKit/CoreAnimation `UiView` hierarchy.
    pub fn lower_to_uikit(&self, next_id: &mut u32) -> UiView {
        let id = *next_id;
        *next_id += 1;
        match self {
            SwiftUiNode::VStack {
                spacing_px,
                children,
            } => UiView {
                id,
                layer: CaLayer {
                    frame: CgRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    background: RgbaColor::new(1, 33, 105, 255),
                    corner_radius_px: 0,
                    opacity_u8: 255,
                },
                kind: UiViewKind::Container {
                    vertical: true,
                    spacing_px: *spacing_px,
                },
                padding_px: 16,
                preferred_height: 0,
                preferred_width: 0,
                subviews: children.iter().map(|c| c.lower_to_uikit(next_id)).collect(),
            },
            SwiftUiNode::HStack {
                spacing_px,
                children,
            } => UiView {
                id,
                layer: CaLayer {
                    frame: CgRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    background: RgbaColor::new(10, 28, 72, 255),
                    corner_radius_px: 8,
                    opacity_u8: 255,
                },
                kind: UiViewKind::Container {
                    vertical: false,
                    spacing_px: *spacing_px,
                },
                padding_px: 8,
                preferred_height: 56,
                preferred_width: 0,
                subviews: children.iter().map(|c| c.lower_to_uikit(next_id)).collect(),
            },
            SwiftUiNode::Text(text) => UiView {
                id,
                layer: CaLayer {
                    frame: CgRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    background: RgbaColor::new(12, 30, 66, 255),
                    corner_radius_px: 6,
                    opacity_u8: 255,
                },
                kind: UiViewKind::Label {
                    text: text.clone(),
                    text_color: RgbaColor::new(245, 247, 250, 255),
                },
                padding_px: 8,
                preferred_height: 40,
                preferred_width: 180,
                subviews: Vec::new(),
            },
            SwiftUiNode::Button { title, action_name } => UiView {
                id,
                layer: CaLayer {
                    frame: CgRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    background: RgbaColor::new(200, 16, 46, 255),
                    corner_radius_px: 12,
                    opacity_u8: 255,
                },
                kind: UiViewKind::Button {
                    title: title.clone(),
                    action_name: action_name.clone(),
                    highlighted: false,
                },
                padding_px: 10,
                preferred_height: 48,
                preferred_width: 180,
                subviews: Vec::new(),
            },
        }
    }
}

impl UiView {
    pub fn layout_subviews(&mut self, frame: CgRect) {
        self.layer.frame = frame;
        if let UiViewKind::Container {
            vertical,
            spacing_px,
        } = self.kind
        {
            let pad = self.padding_px as i32;
            let inner_x = frame.x + pad;
            let inner_y = frame.y + pad;
            let inner_w = frame.width.saturating_sub(self.padding_px * 2);
            let inner_h = frame.height.saturating_sub(self.padding_px * 2);
            let mut cx = inner_x;
            let mut cy = inner_y;
            for sub in &mut self.subviews {
                if vertical {
                    let h = if sub.preferred_height > 0 {
                        sub.preferred_height
                    } else {
                        48
                    };
                    sub.layout_subviews(CgRect {
                        x: inner_x,
                        y: cy,
                        width: inner_w,
                        height: h,
                    });
                    cy += (h + spacing_px) as i32;
                } else {
                    let w = if sub.preferred_width > 0 {
                        sub.preferred_width
                    } else {
                        120
                    };
                    sub.layout_subviews(CgRect {
                        x: cx,
                        y: inner_y,
                        width: w,
                        height: inner_h,
                    });
                    cx += (w + spacing_px) as i32;
                }
            }
        }
    }
}

/// Events emitted by the UIKit responder chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiKitAction {
    ButtonTapped { view_id: u32, action_name: String },
    KeyPressed { scancode: u32 },
    CloseRequested,
}

/// Live UIKit `UIWindow` backed by `osmund-abi-core` (Wayland/Win32/Vulkan + Flea + Sandbox).
pub struct UiWindowSession {
    pub bundle_id: String,
    pub spec: SurfaceSpec,
    pub surface_handle: u64,
    pub vk_surface_handle: u64,
    pub sandbox_id: u64,
    pub root_view: UiView,
    frame_counter: u64,
    last_pointer: (i32, i32),
}

impl UiWindowSession {
    pub fn open<S, V, B>(
        bundle_id: impl Into<String>,
        storage_root: impl Into<String>,
        spec: SurfaceSpec,
        mut root_view: UiView,
        surface_backend: &S,
        vk_bridge: &V,
        sandbox_backend: &B,
    ) -> Result<Self, String>
    where
        S: SurfaceBackend,
        V: VulkanSurfaceBridge,
        B: SandboxBackend,
    {
        let bundle_id = bundle_id.into();
        let profile =
            SandboxProfile::strict_for_package(bundle_id.clone(), AppPackageKind::IosIpa, storage_root);
        profile.validate()?;
        let sandbox_id = sandbox_backend.apply_profile(&profile)?;
        let surface_handle = surface_backend.create_surface(&bundle_id, spec)?;
        let vk_surface_handle = vk_bridge.create_vulkan_surface_handle(surface_handle, spec)?;
        root_view.layout_subviews(CgRect {
            x: 0,
            y: 0,
            width: spec.width,
            height: spec.height,
        });
        Ok(Self {
            bundle_id,
            spec,
            surface_handle,
            vk_surface_handle,
            sandbox_id,
            root_view,
            frame_counter: 0,
            last_pointer: (0, 0),
        })
    }

    pub fn send_input(&mut self, event: InputEvent) -> Option<UiKitAction> {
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
                dispatch_hit_test(&mut self.root_view, x, y, pressed)
            }
            InputEvent::Touch(t) => {
                let x = t.x_milli / 1000;
                let y = t.y_milli / 1000;
                self.last_pointer = (x, y);
                match t.phase {
                    TouchPhase::Began => dispatch_hit_test(&mut self.root_view, x, y, true),
                    TouchPhase::Ended => dispatch_hit_test(&mut self.root_view, x, y, false),
                    TouchPhase::Moved | TouchPhase::Cancelled => None,
                }
            }
            InputEvent::Key { scancode, .. } => Some(UiKitAction::KeyPressed { scancode }),
            InputEvent::Resize { width, height } if width > 0 && height > 0 => {
                self.spec.width = width;
                self.spec.height = height;
                self.root_view.layout_subviews(CgRect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                });
                None
            }
            InputEvent::CloseRequested => Some(UiKitAction::CloseRequested),
            _ => None,
        }
    }

    /// Composites the CoreAnimation `CALayer` tree into a BGRA8 image and presents via `abi-core`.
    pub fn composite_and_present<P: PresentationBackend>(
        &mut self,
        presenter: &mut P,
    ) -> Result<BgraImage, String> {
        let w = self.spec.width;
        let h = self.spec.height;
        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        composite_layer(&self.root_view, &mut pixels, w, h);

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
            .ok_or_else(|| "invalid UIWindow BGRA framebuffer".to_string())
    }

    /// Presents a `UIDocumentPickerViewController` backed by OSmund Flea.
    pub fn present_document_picker<F: FleaDialogBackend>(
        &self,
        flea: &F,
        title: impl Into<String>,
        allowed_extensions: Vec<String>,
        sandbox_root: Option<String>,
    ) -> Result<FileDialogResponse, String> {
        let mut req = FileDialogRequest::open_file(title);
        if !allowed_extensions.is_empty() {
            req.filters
                .push(FileFilter::new("iOS Document", allowed_extensions));
        }
        req.sandbox_root = sandbox_root;
        request_validated_file_dialog(flea, &req)
    }
}

fn dispatch_hit_test(view: &mut UiView, x: i32, y: i32, pressed: bool) -> Option<UiKitAction> {
    for sub in view.subviews.iter_mut().rev() {
        if let Some(action) = dispatch_hit_test(sub, x, y, pressed) {
            return Some(action);
        }
    }
    if view.layer.frame.contains(x, y) {
        if let UiViewKind::Button {
            action_name,
            highlighted,
            ..
        } = &mut view.kind
        {
            let was = *highlighted;
            *highlighted = pressed;
            if was && !pressed {
                return Some(UiKitAction::ButtonTapped {
                    view_id: view.id,
                    action_name: action_name.clone(),
                });
            }
        }
    }
    None
}

fn composite_layer(view: &UiView, pixels: &mut [u8], fb_w: u32, fb_h: u32) {
    let mut color = view.layer.background;
    if let UiViewKind::Button {
        highlighted: true, ..
    } = view.kind
    {
        color.r = color.r.saturating_sub(30);
        color.g = color.g.saturating_sub(30);
        color.b = color.b.saturating_sub(30);
    }
    let alpha = ((color.a as u32) * (view.layer.opacity_u8 as u32) / 255) as u8;
    let rect = view.layer.frame;
    let x0 = rect.x.max(0) as u32;
    let y0 = rect.y.max(0) as u32;
    let x1 = ((rect.x as i64 + rect.width as i64).clamp(0, fb_w as i64)) as u32;
    let y1 = ((rect.y as i64 + rect.height as i64).clamp(0, fb_h as i64)) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * fb_w + x) * 4) as usize;
            if alpha == 255 {
                pixels[idx] = color.b;
                pixels[idx + 1] = color.g;
                pixels[idx + 2] = color.r;
                pixels[idx + 3] = 255;
            } else if alpha > 0 {
                let inv = 255 - alpha as u32;
                let a = alpha as u32;
                pixels[idx] = ((color.b as u32 * a + pixels[idx] as u32 * inv) / 255) as u8;
                pixels[idx + 1] = ((color.g as u32 * a + pixels[idx + 1] as u32 * inv) / 255) as u8;
                pixels[idx + 2] = ((color.r as u32 * a + pixels[idx + 2] as u32 * inv) / 255) as u8;
                pixels[idx + 3] = 255;
            }
        }
    }
    for sub in &view.subviews {
        composite_layer(sub, pixels, fb_w, fb_h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_abi_core::{TouchEvent, WindowSystemKind};
    use std::cell::Cell;

    struct MockIosHost {
        next_id: Cell<u64>,
        presented: u64,
    }
    impl MockIosHost {
        fn new() -> Self {
            Self {
                next_id: Cell::new(1),
                presented: 0,
            }
        }
    }
    impl SurfaceBackend for MockIosHost {
        fn backend_name(&self) -> &'static str {
            "osmund-ios-wayland-vulkan"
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
    impl VulkanSurfaceBridge for MockIosHost {
        fn window_system(&self) -> WindowSystemKind {
            WindowSystemKind::MobileWayland
        }
        fn create_vulkan_surface_handle(&self, window_handle: u64, _spec: SurfaceSpec) -> Result<u64, String> {
            Ok(window_handle + 2000)
        }
        fn destroy_vulkan_surface_handle(&self, _vk_surface_handle: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl SandboxBackend for MockIosHost {
        fn backend_name(&self) -> &'static str {
            "osmund-bwrap-ios"
        }
        fn apply_profile(&self, profile: &SandboxProfile) -> Result<u64, String> {
            profile.validate()?;
            Ok(99)
        }
        fn release_sandbox(&self, _sandbox_id: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl PresentationBackend for MockIosHost {
        fn present_frame(&mut self, _handle: u64, frame: FramePresentation) -> Result<(), String> {
            self.presented = frame.frame_id;
            Ok(())
        }
    }
    impl FleaDialogBackend for MockIosHost {
        fn backend_name(&self) -> &'static str {
            "osmund-flea-ios"
        }
        fn run_file_dialog(&self, _request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
            Ok(FileDialogResponse::selected(vec![
                "/var/lib/osmund/apps/uk.osmund.ios/photo.png".into(),
            ]))
        }
    }

    #[test]
    fn lowers_swiftui_composites_calayer_handles_touch_and_runs_flea_picker() {
        let swiftui = SwiftUiNode::VStack {
            spacing_px: 12,
            children: vec![
                SwiftUiNode::Text("OSmund iOS".into()),
                SwiftUiNode::Button {
                    title: "Pick Photo".into(),
                    action_name: "pick_photo".into(),
                },
            ],
        };
        let mut next_id = 1;
        let root_view = swiftui.lower_to_uikit(&mut next_id);

        let mut host = MockIosHost::new();
        let spec = SurfaceSpec {
            width: 390,
            height: 844,
            hidpi_scale_milli: 3000,
        };
        let mut window = UiWindowSession::open(
            "uk.osmund.ios",
            "/var/lib/osmund/apps/uk.osmund.ios",
            spec,
            root_view,
            &host,
            &host,
            &host,
        )
        .unwrap();

        let img = window.composite_and_present(&mut host).unwrap();
        assert_eq!(host.presented, 1);
        assert_eq!(img.pixel_at(2, 2), Some([105, 33, 1, 255]));
        assert_eq!(img.pixel_at(100, 80), Some([46, 16, 200, 255]));

        assert_eq!(
            window.send_input(InputEvent::Touch(TouchEvent {
                pointer_id: 0,
                phase: TouchPhase::Began,
                x_milli: 100_000,
                y_milli: 80_000,
                pressure_milli: 600,
            })),
            None
        );
        assert_eq!(
            window.send_input(InputEvent::Touch(TouchEvent {
                pointer_id: 0,
                phase: TouchPhase::Ended,
                x_milli: 100_000,
                y_milli: 80_000,
                pressure_milli: 0,
            })),
            Some(UiKitAction::ButtonTapped {
                view_id: 3,
                action_name: "pick_photo".into(),
            })
        );

        let picked = window
            .present_document_picker(
                &host,
                "Choose Image",
                vec!["png".into(), "jpg".into()],
                Some("/var/lib/osmund/apps/uk.osmund.ios".into()),
            )
            .unwrap();
        assert_eq!(
            picked.selected_paths,
            vec!["/var/lib/osmund/apps/uk.osmund.ios/photo.png"]
        );
    }
}
