#![forbid(unsafe_code)]
//! End-to-end real compiled APK integration test:
//! On-disk `.apk` -> ZIP/AXML/ARSC/ELF64 W^X -> multi-DEX `DexClassLoader` -> JNI ->
//! `AndroidActivitySurface` on `OsmundApkHost` -> touch/keyboard/EditText/CheckBox/Button ->
//! Flea storage jail + Flea file picker -> BGRA8 readback + BMP visual export.

use std::collections::BTreeMap;
use std::fs;

use osmund_abi_core::{
    FileDialogResponse, GuestArch, HeadlessReadbackBackend, InputBackend, InputEvent, KeyState,
    SurfaceSpec, TouchEvent, TouchPhase,
};
use osmund_apk_dex::{build_dex_v039, DexClassLoader, DexFile, DexValue, DexVm};
use osmund_apk_host::{encode_bgra_as_bmp, AppStorageJail, OsmundApkHost};
use osmund_apk_jni::JniEnv;
use osmund_apk_pkg::{
    build_minimal_elf64_so, build_stored_zip, build_synthetic_arsc, encode_axml_tree,
    encode_synthetic_axml_manifest, extract_all_dex, inspect_apk, parse_axml_tree, AxmlAttrValue,
    AxmlNode, Elf64SharedLib, ResourceTable, ZipArchive,
};
use osmund_apk_ui::{
    inflate_axml_layout, ActivityLifecycleState, AndroidActivitySurface, AndroidDocumentIntent,
    AndroidUiAction, ViewKind,
};

#[test]
fn full_on_disk_apk_executes_dex_jni_ui_input_flea_and_renders_bmp() {
    let tmp = std::env::temp_dir().join(format!("osmund-apk-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // 1. Construct a complete binary APK on disk
    let insns: [u16; 4] = [0x7012, 0x00DA, 0x0600, 0x000F]; // 7 * 6 = 42
    let dex1 = build_dex_v039("Luk/osmund/app/MainActivity;", &[], &[]);
    let dex2 = build_dex_v039(
        "Luk/osmund/app/Calc;",
        &[],
        &[("computeAnswer", "I", Some((1, 0, 0, &insns)))],
    );
    let manifest = encode_synthetic_axml_manifest(
        "uk.osmund.e2e",
        10,
        "1.0.0",
        "uk.osmund.app.MainActivity",
        &["android.permission.VIBRATE"],
    );
    let arsc = build_synthetic_arsc(
        &["OSMUND E2E", "TYPE HERE", "DARK MODE", "RUN"],
        &[0xFF01_2169, 0xFFC8_102E],
    );
    let layout = encode_axml_tree(&AxmlNode {
        tag: "LinearLayout".into(),
        attrs: vec![
            ("orientation".into(), AxmlAttrValue::String("vertical".into())),
            ("background".into(), AxmlAttrValue::Reference(0x7F02_0000)),
        ],
        children: vec![
            AxmlNode {
                tag: "TextView".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(10)),
                    ("text".into(), AxmlAttrValue::Reference(0x7F01_0000)),
                ],
                children: Vec::new(),
            },
            AxmlNode {
                tag: "EditText".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(11)),
                    ("hint".into(), AxmlAttrValue::Reference(0x7F01_0001)),
                ],
                children: Vec::new(),
            },
            AxmlNode {
                tag: "CheckBox".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(12)),
                    ("text".into(), AxmlAttrValue::Reference(0x7F01_0002)),
                ],
                children: Vec::new(),
            },
            AxmlNode {
                tag: "Button".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(13)),
                    ("tag".into(), AxmlAttrValue::String("run_btn".into())),
                    ("text".into(), AxmlAttrValue::Reference(0x7F01_0003)),
                    ("background".into(), AxmlAttrValue::Reference(0x7F02_0001)),
                ],
                children: Vec::new(),
            },
        ],
    });
    let elf_so = build_minimal_elf64_so(GuestArch::Aarch64);

    let apk_path = tmp.join("sample.apk");
    let apk_bytes = build_stored_zip(&[
        ("AndroidManifest.xml", &manifest),
        ("resources.arsc", &arsc),
        ("res/layout/activity_main.xml", &layout),
        ("classes.dex", &dex1),
        ("classes2.dex", &dex2),
        ("lib/arm64-v8a/libapp.so", &elf_so),
    ]);
    fs::write(&apk_path, &apk_bytes).unwrap();

    // 2. Load from disk & verify APK + ELF64 W^X + ARSC + AXML
    let loaded = fs::read(&apk_path).unwrap();
    let info = inspect_apk(&loaded).unwrap();
    assert_eq!(info.manifest.package_name, "uk.osmund.e2e");
    assert_eq!(info.dex_entries.len(), 2);

    let archive = ZipArchive::parse(&loaded).unwrap();
    let parsed_so =
        Elf64SharedLib::parse(&archive.read_entry("lib/arm64-v8a/libapp.so", 1024 * 1024).unwrap())
            .unwrap();
    assert_eq!(parsed_so.arch, GuestArch::Aarch64);

    let res_table =
        ResourceTable::parse(&archive.read_entry("resources.arsc", 1024 * 1024).unwrap()).unwrap();
    let layout_node =
        parse_axml_tree(&archive.read_entry("res/layout/activity_main.xml", 1024 * 1024).unwrap())
            .unwrap();
    let root_view = inflate_axml_layout(&layout_node, &res_table);

    // 3. Open per-app Flea storage jail + OsmundApkHost + Activity surface
    let jail = AppStorageJail::open(&tmp.join("data"), &info.manifest.package_name).unwrap();
    let sample_doc = jail.write_file("report.txt", b"osmund-android-data").unwrap();
    let mut host = OsmundApkHost::new();
    host.flea_picker
        .set_scripted_response(Some(FileDialogResponse::selected(vec![
            sample_doc.to_string_lossy().into_owned(),
        ])));

    let spec = SurfaceSpec {
        width: 360,
        height: 640,
        hidpi_scale_milli: 2000,
    };
    let mut activity = AndroidActivitySurface::open(
        info.manifest.package_name.clone(),
        jail.root_string(),
        spec,
        root_view,
        &host,
        &host,
        &host,
    )
    .unwrap();
    activity.transition_lifecycle(ActivityLifecycleState::Started);
    activity.transition_lifecycle(ActivityLifecycleState::Resumed);

    // 4. Render frame 1 & verify BMP export + headless readback
    let frame1 = activity.render_and_present(&mut host).unwrap();
    host.store_readback(activity.surface_handle, frame1.clone());
    assert_eq!(host.readback_bgra(activity.surface_handle).unwrap().width, 360);
    let bmp = encode_bgra_as_bmp(&frame1);
    assert_eq!(&bmp[0..2], b"BM");
    assert_eq!(bmp.len(), 54 + 360 * 640 * 4);

    // 5. Tap EditText (y = 16 + 40 + 12 = 68..112), type "OS42" + Enter
    let edit_focus = activity.dispatch_input_with_keyboard(
        InputEvent::Touch(TouchEvent {
            pointer_id: 0,
            phase: TouchPhase::Ended,
            x_milli: 100_000,
            y_milli: 80_000,
            pressure_milli: 0,
        }),
        &mut host.input_queue,
    );
    assert_eq!(edit_focus, Some(AndroidUiAction::EditTextFocused { view_id: 11 }));
    assert!(host.input_queue.is_keyboard_visible());

    host.input_queue.push_text_as_keys("OS42");
    host.input_queue.push(InputEvent::Key {
        scancode: 28, // Enter
        state: KeyState::Pressed,
    });
    let mut submitted = None;
    while let Some(ev) = host.input_queue.poll_event() {
        if let Some(AndroidUiAction::EditTextSubmitted { text, .. }) =
            activity.dispatch_input_with_keyboard(ev, &mut host.input_queue)
        {
            submitted = Some(text);
        }
    }
    assert_eq!(submitted.as_deref(), Some("OS42"));
    assert!(!host.input_queue.is_keyboard_visible());

    // 6. Tap CheckBox (y = 68 + 44 + 12 = 124..160)
    let cb = activity.dispatch_input(InputEvent::Touch(TouchEvent {
        pointer_id: 0,
        phase: TouchPhase::Ended,
        x_milli: 100_000,
        y_milli: 140_000,
        pressure_milli: 0,
    }));
    assert_eq!(
        cb,
        Some(AndroidUiAction::CheckBoxToggled {
            view_id: 12,
            checked: true,
        })
    );

    // 7. Tap Button (y = 124 + 36 + 12 = 172..220) -> execute multi-DEX + JNI + Flea picker
    activity.dispatch_input(InputEvent::Touch(TouchEvent {
        pointer_id: 0,
        phase: TouchPhase::Began,
        x_milli: 100_000,
        y_milli: 190_000,
        pressure_milli: 500,
    }));
    let clicked = activity.dispatch_input(InputEvent::Touch(TouchEvent {
        pointer_id: 0,
        phase: TouchPhase::Ended,
        x_milli: 100_000,
        y_milli: 190_000,
        pressure_milli: 0,
    }));
    assert_eq!(
        clicked,
        Some(AndroidUiAction::ButtonClicked {
            view_id: 13,
            tag: "run_btn".into(),
        })
    );

    let mut loader = DexClassLoader::new();
    for (_name, dex_bytes) in extract_all_dex(&loaded).unwrap() {
        loader.add_dex(DexFile::parse(&dex_bytes).unwrap());
    }
    let mut vm = DexVm::new();
    let mut jni = JniEnv::new();
    let answer = vm
        .execute_classloader(&loader, "Luk/osmund/app/Calc;", "computeAnswer", &[], &mut jni)
        .unwrap();
    assert_eq!(answer, DexValue::Int(42));

    // Update TextView with DEX output & persist in SharedPreferences
    if let Some(tv) = activity.root.find_view_by_id_mut(10) {
        if let ViewKind::TextView { text } = &mut tv.kind {
            *text = "RESULT 42".into();
        }
    }
    let mut prefs = BTreeMap::new();
    prefs.insert("last_answer".into(), "42".into());
    jail.save_shared_prefs("calc", &prefs).unwrap();
    assert_eq!(jail.load_shared_prefs("calc").unwrap().get("last_answer").map(String::as_str), Some("42"));

    // Run Flea OpenDocument intent validated inside the sandbox root
    let picked = activity
        .run_document_intent(
            &host,
            AndroidDocumentIntent::OpenDocument {
                title: "Open Report".into(),
                mime_extensions: vec!["txt".into()],
            },
            Some(jail.root_string()),
        )
        .unwrap();
    assert_eq!(
        picked.selected_paths,
        vec![sample_doc.to_string_lossy().into_owned()]
    );

    // 8. Render frame 2 and confirm visible pixel change after UI updates
    let frame2 = activity.render_and_present(&mut host).unwrap();
    assert_eq!(host.last_presented_frame_id(), 2);
    assert_ne!(frame1.pixels, frame2.pixels);

    let _ = fs::remove_dir_all(&tmp);
}
