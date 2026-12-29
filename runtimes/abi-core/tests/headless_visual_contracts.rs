#![forbid(unsafe_code)]

use osmund_abi_core::{
    present_and_verify_headless, BackdropBlurSpec, BgraImage, BlurAlgorithm, DamageRect,
    DamageRegion, FramePresentation, HeadlessReadbackBackend, MotionEasing, PresentationBackend,
    SceneSnapshot, SceneSnapshotBackend, SemanticBounds, SemanticNodeSnapshot, SemanticRole,
    SurfaceMaterial, SurfaceSpec, MAX_DAMAGE_RECTS, MOTION_FAST, MOTION_NORMAL, MOTION_PULSE,
    MOTION_SLOW,
};
use osmund_core::{OSMUND_LIQUID_GLASS_DARK, OSMUND_LIQUID_GLASS_LIGHT};

#[test]
fn eight_rect_partial_damage_coalesces_overlaps_and_expands_for_kawase_blur() {
    let mut region = DamageRegion::empty();
    assert!(region.is_empty());
    assert!(!region.is_full_damage());

    // Empty rects are ignored
    region.push(DamageRect::new(10, 10, 0, 50));
    assert!(region.is_empty());

    // Overlapping rects merge into their union
    region.push(DamageRect::new(10, 10, 40, 40));
    region.push(DamageRect::new(30, 30, 40, 40));
    assert_eq!(region.len(), 1);
    assert_eq!(region.as_slice()[0], DamageRect::new(10, 10, 60, 60));

    // Up to 8 disjoint rects stay distinct on stack
    let mut eight = DamageRegion::empty();
    for i in 0..MAX_DAMAGE_RECTS {
        let x = (i as i32) * 100;
        eight.push(DamageRect::new(x, 0, 20, 20));
    }
    assert_eq!(eight.len(), 8);
    assert!(!eight.is_full_damage());

    // A 9th disjoint rect collapses cleanly to bounding union with full_damage = true
    eight.push(DamageRect::new(900, 100, 20, 20));
    assert_eq!(eight.len(), 1);
    assert!(eight.is_full_damage());
    assert_eq!(eight.bounding_box(), Some(DamageRect::new(0, 0, 920, 120)));

    // Dual-Kawase blur halo expansion clamps cleanly to surface dimensions
    let dark_blur = BackdropBlurSpec::from_glass_spec(&OSMUND_LIQUID_GLASS_DARK);
    assert_eq!(dark_blur.algorithm, BlurAlgorithm::DualKawase);
    assert!(dark_blur.is_valid());
    let halo = dark_blur.damage_halo_px();
    assert_eq!(halo, 11 * 8); // offset_px=11, passes=4 -> 11 * 2^3 = 88px

    let mut small = DamageRegion::empty();
    small.push(DamageRect::new(10, 10, 40, 40));
    let expanded = small.expand_for_blur(halo, 1920, 1080);
    assert_eq!(expanded.len(), 1);
    assert_eq!(expanded.as_slice()[0], DamageRect::new(0, 0, 138, 138));
}

#[test]
fn liquid_glass_materials_map_to_canonical_dual_kawase_blur_specs() {
    assert_eq!(SurfaceMaterial::Solid.backdrop_blur(), None);

    let dark_mat = SurfaceMaterial::liquid_glass_from_spec(&OSMUND_LIQUID_GLASS_DARK, true);
    let dark_blur = dark_mat.backdrop_blur().expect("dark glass blur");
    assert_eq!(dark_blur.passes, 4);
    assert_eq!(dark_blur.offset_px, 11);
    assert_eq!(dark_blur.brightness_milli, 600);
    assert_eq!(dark_blur.contrast_milli, 1160);
    assert_eq!(dark_blur.vibrancy_milli, 780);

    let light_mat = SurfaceMaterial::liquid_glass_from_spec(&OSMUND_LIQUID_GLASS_LIGHT, false);
    let light_blur = light_mat.backdrop_blur().expect("light glass blur");
    assert_eq!(light_blur.passes, 4);
    assert_eq!(light_blur.offset_px, 11);
    assert_eq!(light_blur.brightness_milli, 1080);
    assert_eq!(light_blur.contrast_milli, 1080);
    assert_eq!(light_blur.vibrancy_milli, 550);
}

#[test]
fn bgra_image_readback_hash_is_stride_independent_and_diffs_accurately() {
    // Admiralty Dark #040B1C in BGRA = [0x1C, 0x0B, 0x04, 0xFF]
    let admiralty_bgra = [0x1C, 0x0B, 0x04, 0xFF];
    let tight = BgraImage::new_solid(4, 3, admiralty_bgra).expect("tight image");
    assert_eq!(tight.pixel_at(2, 1), Some(admiralty_bgra));
    assert_eq!(tight.pixel_at(4, 0), None);

    // Same 4x3 image with 32-byte aligned stride (16 bytes padding per row)
    let mut strided_buf = vec![0xAAu8; 32 * 3];
    for y in 0..3 {
        for x in 0..4 {
            let off = y * 32 + x * 4;
            strided_buf[off..off + 4].copy_from_slice(&admiralty_bgra);
        }
    }
    let strided = BgraImage::from_strided_bgra(4, 3, 32, strided_buf).expect("strided image");
    assert_eq!(tight.sha256_hex(), strided.sha256_hex());
    assert!(tight.diff_against(&strided, 0).unwrap().is_exact_match());

    // Mutate one pixel by +2 in scarlet channel
    let mut mutated = tight.clone();
    assert!(mutated.set_pixel(1, 1, [0x1C, 0x0B, 0x06, 0xFF]));
    assert_ne!(tight.sha256_hex(), mutated.sha256_hex());
    let strict = tight.diff_against(&mutated, 0).unwrap();
    assert_eq!(strict.differing_pixels, 1);
    assert_eq!(strict.max_channel_delta, 2);
    assert!(strict.within_pixel_budget(1));

    let tolerant = tight.diff_against(&mutated, 2).unwrap();
    assert_eq!(tolerant.differing_pixels, 0);

    // Dimension mismatch returns None
    let other_size = BgraImage::new_solid(2, 2, admiralty_bgra).unwrap();
    assert!(tight.diff_against(&other_size, 0).is_none());
}

#[test]
fn headless_gpui_verification_pipeline_enforces_pii_redaction_and_motion_specs() {
    struct MockHeadlessShell {
        presented_damage: DamageRegion,
        frame_count: u64,
        fb: BgraImage,
    }

    impl PresentationBackend for MockHeadlessShell {
        fn present_frame(&mut self, _handle: u64, _frame: FramePresentation) -> Result<(), String> {
            self.frame_count += 1;
            Ok(())
        }

        fn present_damaged(
            &mut self,
            _handle: u64,
            _frame: FramePresentation,
            damage: DamageRegion,
        ) -> Result<(), String> {
            self.presented_damage = damage;
            self.frame_count += 1;
            Ok(())
        }
    }

    impl HeadlessReadbackBackend for MockHeadlessShell {
        fn readback_bgra(&self, _surface_handle: u64) -> Result<BgraImage, String> {
            Ok(self.fb.clone())
        }
    }

    impl SceneSnapshotBackend for MockHeadlessShell {
        fn capture_scene_snapshot(&self, surface_handle: u64) -> Result<SceneSnapshot, String> {
            Ok(SceneSnapshot {
                frame_id: 0,
                surface_handle,
                spec: SurfaceSpec {
                    width: self.fb.width,
                    height: self.fb.height,
                    hidpi_scale_milli: 2000,
                },
                material: SurfaceMaterial::liquid_glass_from_spec(&OSMUND_LIQUID_GLASS_DARK, true),
                damage: DamageRegion::empty(),
                bgra_sha256: None,
                nodes: vec![
                    SemanticNodeSnapshot::new_redacted(
                        1,
                        None,
                        SemanticRole::Window,
                        "OSmund QuickPanel",
                        None,
                        SemanticBounds {
                            x: 0,
                            y: 0,
                            width: 340,
                            height: 600,
                        },
                    ),
                    SemanticNodeSnapshot::new_redacted(
                        2,
                        Some(1),
                        SemanticRole::Status,
                        "Signed in as alice@osmund.uk with ghp_secret1234567890",
                        Some("/home/alice/.config/osmund"),
                        SemanticBounds {
                            x: 16,
                            y: 16,
                            width: 308,
                            height: 36,
                        },
                    ),
                ],
            })
        }
    }

    let mut shell = MockHeadlessShell {
        presented_damage: DamageRegion::empty(),
        frame_count: 0,
        fb: BgraImage::new_solid(16, 16, [0x1C, 0x0B, 0x04, 0xFF]).unwrap(),
    };
    let mut damage = DamageRegion::empty();
    damage.push(DamageRect::new(0, 0, 16, 8));

    let verified = present_and_verify_headless(
        &mut shell,
        7,
        FramePresentation {
            frame_id: 42,
            pts_nanos: 16_666_666,
            vsync_interval_nanos: 16_666_666,
            dirty_rects: damage.len() as u16,
        },
        damage,
    )
    .expect("headless verification");

    assert_eq!(shell.frame_count, 1);
    assert_eq!(shell.presented_damage, damage);
    assert_eq!(verified.snapshot.frame_id, 42);
    assert_eq!(
        verified.snapshot.bgra_sha256.as_deref(),
        Some(verified.image.sha256_hex().as_str())
    );
    assert_eq!(verified.snapshot.nodes_with_role(SemanticRole::Status).count(), 1);
    assert!(verified.snapshot.find_by_label("OSmund QuickPanel").is_some());

    let json = verified.snapshot.to_json();
    assert!(json.contains("\"material\":\"liquid-glass-dark\""));
    assert!(json.contains("\"bgra_sha256\":\""));
    assert!(!json.contains("alice@osmund.uk"));
    assert!(!json.contains("ghp_secret1234567890"));
    assert!(json.contains("<REDACTED_EMAIL>"));
    assert!(json.contains("<REDACTED_SECRET>"));
    assert!(json.contains("<REDACTED_USER>"));

    // Motion specs honor reduce_motion identically to Theme.qml
    assert_eq!(MOTION_FAST.effective_duration_ms(false), 110);
    assert_eq!(MOTION_FAST.effective_duration_ms(true), 0);
    assert_eq!(MOTION_NORMAL.effective_duration_ms(false), 180);
    assert_eq!(MOTION_SLOW.effective_duration_ms(false), 280);
    assert_eq!(MOTION_PULSE.effective_duration_ms(false), 1400);
    assert_eq!(MOTION_PULSE.easing, MotionEasing::InOutCubic);

    // Compact zero-bloat type layout checks
    assert_eq!(std::mem::size_of::<DamageRect>(), 16);
    assert_eq!(std::mem::size_of::<SemanticRole>(), 1);
}
