#![forbid(unsafe_code)]
//! Pure-Rust Android Framework Activity, View/TextView, and Toast JNI bridge.
//!
//! Registers static native methods on `JniEnv` for `android.app.Activity`,
//! `android.widget.TextView`, and `android.widget.Toast`, storing live view
//! state on the `JniEnv` heap and recording ordered `UiMutation` entries so
//! `osmund-apk-ui` can synchronise Dalvik UI updates into `ViewNode` trees.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use std::collections::BTreeMap;

use osmund_apk_dex::DexValue;

use crate::JniEnv;

/// Display duration for an Android `Toast` notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastDuration {
    Short,
    Long,
}

impl ToastDuration {
    /// Converts Android `Toast.LENGTH_SHORT` (0) / `Toast.LENGTH_LONG` (1) to `ToastDuration`.
    pub const fn from_android_int(value: i32) -> Self {
        if value == 0 {
            Self::Short
        } else {
            Self::Long
        }
    }

    /// Converts `ToastDuration` back to Android's integer constant (`0` or `1`).
    pub const fn as_android_int(self) -> i32 {
        match self {
            Self::Short => 0,
            Self::Long => 1,
        }
    }
}

/// Recorded Android `Toast` notification displayed via `Toast.show()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub text: String,
    pub duration: ToastDuration,
}

/// Ordered UI mutation emitted by Android Framework JNI calls for `osmund-apk-ui` sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiMutation {
    SetContentView {
        activity_handle: Option<u64>,
        layout_res_id: u32,
    },
    SetText {
        view_id: u32,
        view_handle: u64,
        text: String,
    },
    ShowToast {
        message: String,
        duration: ToastDuration,
    },
}

/// Pure-Rust Android Framework state owned by `JniEnv`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AndroidFrameworkState {
    active_layout_res_id: Option<u32>,
    activity_layouts: BTreeMap<u64, u32>,
    view_handles: BTreeMap<u32, u64>,
    handle_to_view_id: BTreeMap<u64, u32>,
    toasts: Vec<ToastMessage>,
    ui_mutations: Vec<UiMutation>,
}

impl AndroidFrameworkState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the most recently set Activity layout resource ID.
    pub fn active_layout_res_id(&self) -> Option<u32> {
        self.active_layout_res_id
    }

    /// Returns the layout resource ID set on a specific Activity object handle.
    pub fn activity_layout_res_id(&self, activity_handle: u64) -> Option<u32> {
        self.activity_layouts.get(&activity_handle).copied()
    }

    /// Returns the stable `JniEnv` object handle allocated for `view_id`, if any.
    pub fn view_handle(&self, view_id: u32) -> Option<u64> {
        self.view_handles.get(&view_id).copied()
    }

    /// Returns the Android view resource ID associated with a `JniEnv` object handle.
    pub fn view_id_for_handle(&self, handle: u64) -> Option<u32> {
        self.handle_to_view_id.get(&handle).copied()
    }

    /// Returns all Toast notifications displayed via `Toast.show()`.
    pub fn toasts(&self) -> &[ToastMessage] {
        &self.toasts
    }

    /// Returns all recorded UI mutations in execution order.
    pub fn ui_mutations(&self) -> &[UiMutation] {
        &self.ui_mutations
    }

    /// Drains pending UI mutations so `osmund-apk-ui` can incrementally sync `ViewNode`s.
    pub fn drain_ui_mutations(&mut self) -> Vec<UiMutation> {
        std::mem::take(&mut self.ui_mutations)
    }

    fn record_content_view(&mut self, activity_handle: Option<u64>, layout_res_id: u32) {
        self.active_layout_res_id = Some(layout_res_id);
        if let Some(h) = activity_handle {
            self.activity_layouts.insert(h, layout_res_id);
        }
        self.ui_mutations.push(UiMutation::SetContentView {
            activity_handle,
            layout_res_id,
        });
    }

    fn register_view_handle(&mut self, view_id: u32, handle: u64) {
        self.view_handles.insert(view_id, handle);
        self.handle_to_view_id.insert(handle, view_id);
    }

    fn record_text_mutation(&mut self, view_id: u32, view_handle: u64, text: String) {
        self.ui_mutations.push(UiMutation::SetText {
            view_id,
            view_handle,
            text,
        });
    }

    fn record_toast(&mut self, text: String, duration: ToastDuration) {
        self.toasts.push(ToastMessage {
            text: text.clone(),
            duration,
        });
        self.ui_mutations.push(UiMutation::ShowToast {
            message: text,
            duration,
        });
    }
}

/// Registers built-in Android Framework native methods (`Activity`, `TextView`, `Toast`)
/// on the given `JniEnv`.
pub fn register_android_framework_natives(env: &mut JniEnv) {
    env.register_native(
        "Landroid/app/Activity;",
        "setContentView",
        android_activity_set_content_view,
    );
    env.register_native(
        "Landroid/app/Activity;",
        "findViewById",
        android_activity_find_view_by_id,
    );
    env.register_native(
        "Landroid/widget/TextView;",
        "setText",
        android_text_view_set_text,
    );
    env.register_native(
        "Landroid/widget/TextView;",
        "getText",
        android_text_view_get_text,
    );
    env.register_native("Landroid/widget/Toast;", "makeText", android_toast_make_text);
    env.register_native("Landroid/widget/Toast;", "show", android_toast_show);
}

fn resolve_char_sequence(env: &JniEnv, value: &DexValue) -> Result<String, String> {
    match value {
        DexValue::String(s) => Ok(s.clone()),
        DexValue::ObjectRef(h) => Ok(env.get_string_utf(*h)?.to_string()),
        DexValue::Null => Ok(String::new()),
        other => Err(format!(
            "expected CharSequence/String value, got {other:?}"
        )),
    }
}

fn android_activity_set_content_view(
    env: &mut JniEnv,
    args: &[DexValue],
) -> Result<DexValue, String> {
    let (activity_handle, raw_layout_id) = match args {
        [this_val, layout_val, ..] => {
            let handle = match this_val {
                DexValue::ObjectRef(h) => Some(*h),
                _ => None,
            };
            (handle, layout_val.as_int()?)
        }
        [layout_val] => (None, layout_val.as_int()?),
        [] => return Err("Activity.setContentView requires a layout resource ID".into()),
    };

    let layout_res_id = raw_layout_id as u32;
    if let Some(h) = activity_handle {
        if env.is_instance(h) {
            env.set_field(h, "contentViewLayoutId", DexValue::Int(raw_layout_id))?;
        }
    }
    env.framework_mut()
        .record_content_view(activity_handle, layout_res_id);
    Ok(DexValue::Void)
}

fn android_activity_find_view_by_id(
    env: &mut JniEnv,
    args: &[DexValue],
) -> Result<DexValue, String> {
    let raw_view_id = match args {
        [_this_val, view_id_val, ..] => view_id_val.as_int()?,
        [view_id_val] => view_id_val.as_int()?,
        [] => return Err("Activity.findViewById requires a view ID".into()),
    };

    let view_id = raw_view_id as u32;
    if view_id == 0 {
        return Ok(DexValue::Null);
    }

    if let Some(existing) = env.framework().view_handle(view_id) {
        return Ok(DexValue::ObjectRef(existing));
    }

    let handle = env.new_object("Landroid/view/View;");
    env.set_field(handle, "id", DexValue::Int(raw_view_id))?;
    env.set_field(handle, "text", DexValue::String(String::new()))?;
    env.framework_mut().register_view_handle(view_id, handle);
    Ok(DexValue::ObjectRef(handle))
}

fn android_text_view_set_text(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let handle = match args.first() {
        Some(DexValue::ObjectRef(h)) => *h,
        Some(DexValue::Null) => {
            return Err("NullPointerException: TextView.setText receiver is null".into());
        }
        _ => return Err("TextView.setText requires a TextView ObjectRef receiver".into()),
    };

    let text_arg = args
        .get(1)
        .ok_or_else(|| "TextView.setText requires a CharSequence argument".to_string())?;
    let text = resolve_char_sequence(env, text_arg)?;

    env.set_field(handle, "text", DexValue::String(text.clone()))?;

    let view_id = env
        .framework()
        .view_id_for_handle(handle)
        .or_else(|| {
            env.get_field(handle, "id")
                .ok()
                .and_then(|v| v.as_int().ok())
                .map(|id| id as u32)
        })
        .unwrap_or(0);

    env.framework_mut()
        .record_text_mutation(view_id, handle, text);
    Ok(DexValue::Void)
}

fn android_text_view_get_text(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let handle = match args.first() {
        Some(DexValue::ObjectRef(h)) => *h,
        Some(DexValue::Null) => {
            return Err("NullPointerException: TextView.getText receiver is null".into());
        }
        _ => return Err("TextView.getText requires a TextView ObjectRef receiver".into()),
    };

    if !env.is_instance(handle) {
        return Err(format!("JNI handle {handle} is not a View instance"));
    }

    match env.get_field(handle, "text") {
        Ok(DexValue::String(s)) => Ok(DexValue::String(s.clone())),
        Ok(DexValue::ObjectRef(str_h)) => {
            Ok(DexValue::String(env.get_string_utf(*str_h)?.to_string()))
        }
        Ok(DexValue::Null) | Err(_) => Ok(DexValue::String(String::new())),
        Ok(other) => Err(format!(
            "TextView.text field has unexpected value {other:?}"
        )),
    }
}

fn android_toast_make_text(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let (text_val, duration_int) = match args {
        [_context, text_val, duration_val, ..] => (text_val, duration_val.as_int()?),
        [text_val, duration_val] => (text_val, duration_val.as_int()?),
        _ => {
            return Err(
                "Toast.makeText requires (context, text, duration) arguments".into(),
            );
        }
    };

    let text = resolve_char_sequence(env, text_val)?;
    let handle = env.new_object("Landroid/widget/Toast;");
    env.set_field(handle, "text", DexValue::String(text))?;
    env.set_field(handle, "duration", DexValue::Int(duration_int))?;
    env.set_field(handle, "shown", DexValue::Int(0))?;
    Ok(DexValue::ObjectRef(handle))
}

fn android_toast_show(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let handle = match args.first() {
        Some(DexValue::ObjectRef(h)) => *h,
        Some(DexValue::Null) => {
            return Err("NullPointerException: Toast.show receiver is null".into());
        }
        _ => return Err("Toast.show requires a Toast ObjectRef receiver".into()),
    };

    let text = match env.get_field(handle, "text")? {
        DexValue::String(s) => s.clone(),
        other => {
            return Err(format!(
                "Toast.show receiver has invalid text field {other:?}"
            ));
        }
    };
    let duration_int = env
        .get_field(handle, "duration")
        .ok()
        .and_then(|v| v.as_int().ok())
        .unwrap_or(0);
    let duration = ToastDuration::from_android_int(duration_int);

    env.set_field(handle, "shown", DexValue::Int(1))?;
    env.framework_mut().record_toast(text, duration);
    Ok(DexValue::Void)
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_apk_dex::{build_dex_v039, DexFile, DexNativeBridge, DexVm};

    fn encode_const_32(dst: u8, value: u32) -> [u16; 3] {
        [
            ((dst as u16) << 8) | 0x0014,
            (value & 0xFFFF) as u16,
            ((value >> 16) & 0xFFFF) as u16,
        ]
    }

    fn encode_const_4(dst: u8, imm4: i8) -> u16 {
        ((((imm4 as u8) & 0x0F) as u16) << 12) | (((dst & 0x0F) as u16) << 8) | 0x0012
    }

    fn encode_const_string(dst: u8, string_idx: u16) -> [u16; 2] {
        [((dst as u16) << 8) | 0x001A, string_idx]
    }

    fn encode_move_result_object(dst: u8) -> u16 {
        ((dst as u16) << 8) | 0x000C
    }

    fn encode_invoke(opcode: u8, method_idx: u16, args: &[u8]) -> [u16; 3] {
        assert!(args.len() <= 5);
        let arg_count = args.len() as u16;
        let g = args.get(4).copied().unwrap_or(0) as u16;
        let c = args.first().copied().unwrap_or(0) as u16;
        let d = args.get(1).copied().unwrap_or(0) as u16;
        let e = args.get(2).copied().unwrap_or(0) as u16;
        let f = args.get(3).copied().unwrap_or(0) as u16;
        let unit0 = (arg_count << 12) | (g << 8) | (opcode as u16);
        let regs_word = c | (d << 4) | (e << 8) | (f << 12);
        [unit0, method_idx, regs_word]
    }

    #[test]
    fn activity_find_view_by_id_returns_stable_handle_and_text_roundtrips() {
        let mut env = JniEnv::new();
        let activity = env.new_object("Luk/osmund/demo/MainActivity;");

        env.invoke_native(
            "Landroid/app/Activity;",
            "setContentView",
            &[DexValue::ObjectRef(activity), DexValue::Int(0x7F04_0001)],
        )
        .unwrap();
        assert_eq!(env.framework().active_layout_res_id(), Some(0x7F04_0001));
        assert_eq!(
            env.framework().activity_layout_res_id(activity),
            Some(0x7F04_0001)
        );

        let first = env
            .invoke_native(
                "Landroid/app/Activity;",
                "findViewById",
                &[DexValue::ObjectRef(activity), DexValue::Int(0x7F08_0010)],
            )
            .unwrap();
        let second = env
            .invoke_native(
                "Landroid/app/Activity;",
                "findViewById",
                &[DexValue::ObjectRef(activity), DexValue::Int(0x7F08_0010)],
            )
            .unwrap();
        assert_eq!(first, second);

        let view_handle = match first {
            DexValue::ObjectRef(h) => h,
            other => panic!("expected ObjectRef, got {other:?}"),
        };

        // Initial text is empty string.
        let initial = env
            .invoke_native(
                "Landroid/widget/TextView;",
                "getText",
                &[DexValue::ObjectRef(view_handle)],
            )
            .unwrap();
        assert_eq!(initial, DexValue::String(String::new()));

        // setText via JNI String handle updates heap and records mutation.
        let jstr = env.new_string_utf("Hello Osmund");
        env.invoke_native(
            "Landroid/widget/TextView;",
            "setText",
            &[DexValue::ObjectRef(view_handle), DexValue::ObjectRef(jstr)],
        )
        .unwrap();

        let read_back = env
            .invoke_native(
                "Landroid/widget/TextView;",
                "getText",
                &[DexValue::ObjectRef(view_handle)],
            )
            .unwrap();
        assert_eq!(read_back, DexValue::String("Hello Osmund".into()));
        assert_eq!(env.view_text(0x7F08_0010), Some("Hello Osmund"));

        // findViewById(0) returns Null.
        let no_id = env
            .invoke_native(
                "Landroid/app/Activity;",
                "findViewById",
                &[DexValue::ObjectRef(activity), DexValue::Int(0)],
            )
            .unwrap();
        assert_eq!(no_id, DexValue::Null);
    }

    #[test]
    fn toast_lifecycle_and_null_receiver_checks() {
        let mut env = JniEnv::new();
        let activity = env.new_object("Luk/osmund/demo/MainActivity;");

        // makeText alone must not record a shown toast until show() is invoked.
        let toast = env
            .invoke_native(
                "Landroid/widget/Toast;",
                "makeText",
                &[
                    DexValue::ObjectRef(activity),
                    DexValue::String("Saved".into()),
                    DexValue::Int(ToastDuration::Short.as_android_int()),
                ],
            )
            .unwrap();
        assert!(env.framework().toasts().is_empty());

        env.invoke_native("Landroid/widget/Toast;", "show", &[toast])
            .unwrap();
        assert_eq!(
            env.framework().toasts(),
            &[ToastMessage {
                text: "Saved".into(),
                duration: ToastDuration::Short,
            }]
        );

        // Null receivers fail closed with NullPointerException.
        assert!(env
            .invoke_native(
                "Landroid/widget/TextView;",
                "setText",
                &[DexValue::Null, DexValue::String("x".into())],
            )
            .unwrap_err()
            .contains("NullPointerException"));
        assert!(env
            .invoke_native("Landroid/widget/TextView;", "getText", &[DexValue::Null])
            .unwrap_err()
            .contains("NullPointerException"));
        assert!(env
            .invoke_native("Landroid/widget/Toast;", "show", &[DexValue::Null])
            .unwrap_err()
            .contains("NullPointerException"));
    }

    #[test]
    fn dex_v039_main_activity_on_create_drives_framework_jni_bridge() {
        const LAYOUT_MAIN: u32 = 0x7F04_0001;
        const VIEW_TITLE_ID: u32 = 0x7F08_002A;
        const UPDATED_TEXT: &str = "Osmund Pure-Rust Android UI";
        const TOAST_TEXT: &str = "MainActivity ready";

        let class_desc = "Luk/osmund/demo/MainActivity;";
        let extra_strings = [UPDATED_TEXT, TOAST_TEXT];
        let method_sigs: [(&str, &str); 7] = [
            ("onCreate", "VLL"),
            ("setContentView", "VI"),
            ("findViewById", "LI"),
            ("setText", "VL"),
            ("getText", "L"),
            ("makeText", "LLLI"),
            ("show", "V"),
        ];

        // Mirror build_dex_v039 string table sorting to resolve const-string indices.
        let mut all_strings: Vec<&str> = Vec::new();
        all_strings.push(class_desc);
        all_strings.extend_from_slice(&extra_strings);
        for &(name, shorty) in &method_sigs {
            all_strings.push(name);
            all_strings.push(shorty);
        }
        all_strings.sort();
        all_strings.dedup();

        let updated_text_idx = all_strings
            .iter()
            .position(|&s| s == UPDATED_TEXT)
            .unwrap() as u16;
        let toast_text_idx = all_strings
            .iter()
            .position(|&s| s == TOAST_TEXT)
            .unwrap() as u16;

        // Registers: v0..v3 locals, v4 = this (Activity ObjectRef), v5 = savedInstanceState (Null)
        // Method indices:
        //   0: MainActivity.onCreate
        //   1: Activity.setContentView
        //   2: Activity.findViewById
        //   3: TextView.setText
        //   4: TextView.getText
        //   5: Toast.makeText
        //   6: Toast.show
        let mut insns: Vec<u16> = Vec::new();
        // this.setContentView(LAYOUT_MAIN)
        insns.extend_from_slice(&encode_const_32(0, LAYOUT_MAIN));
        insns.extend_from_slice(&encode_invoke(0x6E, 1, &[4, 0]));
        // TextView v1 = this.findViewById(VIEW_TITLE_ID)
        insns.extend_from_slice(&encode_const_32(0, VIEW_TITLE_ID));
        insns.extend_from_slice(&encode_invoke(0x6E, 2, &[4, 0]));
        insns.push(encode_move_result_object(1));
        // v1.setText(UPDATED_TEXT)
        insns.extend_from_slice(&encode_const_string(2, updated_text_idx));
        insns.extend_from_slice(&encode_invoke(0x6E, 3, &[1, 2]));
        // String v0 = v1.getText()
        insns.extend_from_slice(&encode_invoke(0x6E, 4, &[1]));
        insns.push(encode_move_result_object(0));
        // Toast v3 = Toast.makeText(this, TOAST_TEXT, Toast.LENGTH_LONG)
        insns.extend_from_slice(&encode_const_string(2, toast_text_idx));
        insns.push(encode_const_4(3, 1));
        insns.extend_from_slice(&encode_invoke(0x71, 5, &[4, 2, 3]));
        insns.push(encode_move_result_object(3));
        // v3.show()
        insns.extend_from_slice(&encode_invoke(0x6E, 6, &[3]));
        // return v0 (the TextView.getText() result)
        insns.push(0x0011); // return-object v0

        let dex_bytes = build_dex_v039(
            class_desc,
            &extra_strings,
            &[
                ("onCreate", "VLL", Some((6, 2, 3, &insns))),
                ("setContentView", "VI", None),
                ("findViewById", "LI", None),
                ("setText", "VL", None),
                ("getText", "L", None),
                ("makeText", "LLLI", None),
                ("show", "V", None),
            ],
        );

        let mut dex = DexFile::parse(&dex_bytes).unwrap();
        assert_eq!(&dex.version, b"039");

        // Bind external framework method descriptors to the Android Framework classes.
        dex.methods[1].class_desc = "Landroid/app/Activity;".into();
        dex.methods[2].class_desc = "Landroid/app/Activity;".into();
        dex.methods[3].class_desc = "Landroid/widget/TextView;".into();
        dex.methods[4].class_desc = "Landroid/widget/TextView;".into();
        dex.methods[5].class_desc = "Landroid/widget/Toast;".into();
        dex.methods[6].class_desc = "Landroid/widget/Toast;".into();

        let mut vm = DexVm::new();
        let mut env = JniEnv::new();
        let activity = env.new_object(class_desc);

        let returned_text = vm
            .execute_method(
                &dex,
                class_desc,
                "onCreate",
                &[DexValue::ObjectRef(activity), DexValue::Null],
                &mut env,
            )
            .unwrap();

        assert_eq!(returned_text, DexValue::String(UPDATED_TEXT.into()));
        assert_eq!(env.framework().active_layout_res_id(), Some(LAYOUT_MAIN));
        assert_eq!(
            env.framework().activity_layout_res_id(activity),
            Some(LAYOUT_MAIN)
        );
        assert_eq!(env.view_text(VIEW_TITLE_ID), Some(UPDATED_TEXT));

        let view_handle = env
            .framework()
            .view_handle(VIEW_TITLE_ID)
            .expect("view handle must be allocated");
        assert_eq!(
            env.framework().toasts(),
            &[ToastMessage {
                text: TOAST_TEXT.into(),
                duration: ToastDuration::Long,
            }]
        );

        let mutations = env.framework_mut().drain_ui_mutations();
        assert_eq!(
            mutations,
            vec![
                UiMutation::SetContentView {
                    activity_handle: Some(activity),
                    layout_res_id: LAYOUT_MAIN,
                },
                UiMutation::SetText {
                    view_id: VIEW_TITLE_ID,
                    view_handle,
                    text: UPDATED_TEXT.into(),
                },
                UiMutation::ShowToast {
                    message: TOAST_TEXT.into(),
                    duration: ToastDuration::Long,
                },
            ]
        );
        assert!(env.framework().ui_mutations().is_empty());
    }
}
