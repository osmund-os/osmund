#![forbid(unsafe_code)]
//! Pure-Rust JNI 1.6 runtime environment, object/string/array heap, exception state,
//! and static native method dispatch bridging `osmund-apk-dex` to Android system APIs.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

pub mod framework;

use std::collections::BTreeMap;

use osmund_apk_dex::{DexNativeBridge, DexValue};

pub use framework::{AndroidFrameworkState, ToastDuration, ToastMessage, UiMutation};

/// Static native function signature registered via `JniEnv::register_native`.
pub type JniNativeFn = fn(&mut JniEnv, &[DexValue]) -> Result<DexValue, String>;

/// Heap-allocated JNI object representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JniObject {
    Instance {
        class_desc: String,
        fields: BTreeMap<String, DexValue>,
    },
    String(String),
    IntArray(Vec<i32>),
}

/// Pure-Rust JNI 1.6 environment implementing `DexNativeBridge`.
pub struct JniEnv {
    next_handle: u64,
    heap: BTreeMap<u64, JniObject>,
    natives: BTreeMap<(String, String), JniNativeFn>,
    pending_exception: Option<(String, String)>,
    log_buffer: Vec<(String, String)>,
    framework: AndroidFrameworkState,
}

impl Default for JniEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl JniEnv {
    pub fn new() -> Self {
        let mut env = Self {
            next_handle: 1,
            heap: BTreeMap::new(),
            natives: BTreeMap::new(),
            pending_exception: None,
            log_buffer: Vec::new(),
            framework: AndroidFrameworkState::new(),
        };
        env.register_builtin_android_natives();
        env
    }

    fn register_builtin_android_natives(&mut self) {
        self.register_native("Landroid/util/Log;", "i", android_log_i);
        self.register_native("Landroid/os/Build;", "sdkInt", android_build_sdk_int);
        self.register_native("Ljava/lang/Math;", "abs", java_math_abs);
        self.register_native("Ljava/lang/Math;", "max", java_math_max);
        self.register_native("Ljava/lang/String;", "length", java_string_length);
        self.register_native("Ljava/lang/StringBuilder;", "append", java_sb_append);
        self.register_native("Ljava/lang/StringBuilder;", "toString", java_sb_to_string);
        self.register_native("Ljava/lang/System;", "currentTimeMillis", java_system_millis);
        framework::register_android_framework_natives(self);
    }

    pub fn register_native(
        &mut self,
        class_desc: impl Into<String>,
        method_name: impl Into<String>,
        func: JniNativeFn,
    ) {
        self.natives
            .insert((class_desc.into(), method_name.into()), func);
    }

    pub fn new_object(&mut self, class_desc: impl Into<String>) -> u64 {
        let id = self.next_handle;
        self.next_handle += 1;
        self.heap.insert(
            id,
            JniObject::Instance {
                class_desc: class_desc.into(),
                fields: BTreeMap::new(),
            },
        );
        id
    }

    pub fn new_string_utf(&mut self, value: impl Into<String>) -> u64 {
        let id = self.next_handle;
        self.next_handle += 1;
        self.heap.insert(id, JniObject::String(value.into()));
        id
    }

    pub fn get_string_utf(&self, handle: u64) -> Result<&str, String> {
        match self.heap.get(&handle) {
            Some(JniObject::String(s)) => Ok(s.as_str()),
            _ => Err(format!("JNI handle {handle} is not a String")),
        }
    }

    pub fn new_int_array(&mut self, len: usize) -> u64 {
        let id = self.next_handle;
        self.next_handle += 1;
        self.heap.insert(id, JniObject::IntArray(vec![0; len]));
        id
    }

    pub fn set_int_array_region(
        &mut self,
        handle: u64,
        start: usize,
        src: &[i32],
    ) -> Result<(), String> {
        let Some(JniObject::IntArray(arr)) = self.heap.get_mut(&handle) else {
            return Err(format!("JNI handle {handle} is not an IntArray"));
        };
        let end = start
            .checked_add(src.len())
            .ok_or_else(|| "IntArray index overflow".to_string())?;
        if end > arr.len() {
            return Err("ArrayIndexOutOfBoundsException".into());
        }
        arr[start..end].copy_from_slice(src);
        Ok(())
    }

    pub fn get_int_array_region(&self, handle: u64) -> Result<&[i32], String> {
        match self.heap.get(&handle) {
            Some(JniObject::IntArray(arr)) => Ok(arr.as_slice()),
            _ => Err(format!("JNI handle {handle} is not an IntArray")),
        }
    }

    pub fn set_field(
        &mut self,
        handle: u64,
        name: impl Into<String>,
        value: DexValue,
    ) -> Result<(), String> {
        let Some(JniObject::Instance { fields, .. }) = self.heap.get_mut(&handle) else {
            return Err(format!("JNI handle {handle} is not an Instance"));
        };
        fields.insert(name.into(), value);
        Ok(())
    }

    pub fn get_field(&self, handle: u64, name: &str) -> Result<&DexValue, String> {
        let Some(JniObject::Instance { fields, .. }) = self.heap.get(&handle) else {
            return Err(format!("JNI handle {handle} is not an Instance"));
        };
        fields
            .get(name)
            .ok_or_else(|| format!("field '{name}' not found on object {handle}"))
    }

    pub fn throw_new(&mut self, exc_class: impl Into<String>, message: impl Into<String>) {
        self.pending_exception = Some((exc_class.into(), message.into()));
    }

    pub fn exception_check(&self) -> bool {
        self.pending_exception.is_some()
    }

    pub fn exception_clear(&mut self) -> Option<(String, String)> {
        self.pending_exception.take()
    }

    pub fn log_entries(&self) -> &[(String, String)] {
        &self.log_buffer
    }

    pub fn is_instance(&self, handle: u64) -> bool {
        matches!(self.heap.get(&handle), Some(JniObject::Instance { .. }))
    }

    pub fn framework(&self) -> &AndroidFrameworkState {
        &self.framework
    }

    pub fn framework_mut(&mut self) -> &mut AndroidFrameworkState {
        &mut self.framework
    }

    pub fn view_text(&self, view_id: u32) -> Option<&str> {
        let handle = self.framework.view_handle(view_id)?;
        match self.get_field(handle, "text") {
            Ok(DexValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }
}

impl DexNativeBridge for JniEnv {
    fn invoke_native(
        &mut self,
        class_desc: &str,
        method_name: &str,
        args: &[DexValue],
    ) -> Result<DexValue, String> {
        let key = (class_desc.to_string(), method_name.to_string());
        let Some(&func) = self.natives.get(&key) else {
            return Err(format!("UnsatisfiedLinkError: {class_desc}->{method_name}"));
        };
        func(self, args)
    }
}

fn android_log_i(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let tag = match args.first() {
        Some(DexValue::String(s)) => s.clone(),
        Some(DexValue::ObjectRef(h)) => env.get_string_utf(*h)?.to_string(),
        _ => "Android".into(),
    };
    let msg = match args.get(1) {
        Some(DexValue::String(s)) => s.clone(),
        Some(DexValue::ObjectRef(h)) => env.get_string_utf(*h)?.to_string(),
        Some(DexValue::Int(v)) => v.to_string(),
        _ => String::new(),
    };
    let len = msg.len() as i32;
    env.log_buffer.push((tag, msg));
    Ok(DexValue::Int(len))
}

fn java_math_abs(_env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let v = args
        .first()
        .ok_or("Math.abs requires 1 argument")?
        .as_int()?;
    Ok(DexValue::Int(v.wrapping_abs()))
}

fn java_math_max(_env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let a = args
        .first()
        .ok_or("Math.max requires 2 arguments")?
        .as_int()?;
    let b = args
        .get(1)
        .ok_or("Math.max requires 2 arguments")?
        .as_int()?;
    Ok(DexValue::Int(a.max(b)))
}

fn java_string_length(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    match args.first() {
        Some(DexValue::String(s)) => Ok(DexValue::Int(s.chars().count() as i32)),
        Some(DexValue::ObjectRef(h)) => {
            Ok(DexValue::Int(env.get_string_utf(*h)?.chars().count() as i32))
        }
        _ => Err("String.length requires a String receiver".into()),
    }
}

fn android_build_sdk_int(_env: &mut JniEnv, _args: &[DexValue]) -> Result<DexValue, String> {
    Ok(DexValue::Int(35))
}

fn java_system_millis(_env: &mut JniEnv, _args: &[DexValue]) -> Result<DexValue, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Ok(DexValue::Long(ms))
}

fn java_sb_append(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let Some(DexValue::ObjectRef(handle)) = args.first() else {
        return Err("StringBuilder.append requires an ObjectRef receiver".into());
    };
    let suffix = match args.get(1) {
        Some(DexValue::String(s)) => s.clone(),
        Some(DexValue::Int(v)) => v.to_string(),
        Some(DexValue::Long(v)) => v.to_string(),
        Some(DexValue::ObjectRef(h)) => env.get_string_utf(*h)?.to_string(),
        _ => String::new(),
    };
    let mut current = match env.get_field(*handle, "buf") {
        Ok(DexValue::String(s)) => s.clone(),
        _ => String::new(),
    };
    current.push_str(&suffix);
    env.set_field(*handle, "buf", DexValue::String(current))?;
    Ok(DexValue::ObjectRef(*handle))
}

fn java_sb_to_string(env: &mut JniEnv, args: &[DexValue]) -> Result<DexValue, String> {
    let Some(DexValue::ObjectRef(handle)) = args.first() else {
        return Err("StringBuilder.toString requires an ObjectRef receiver".into());
    };
    let s = match env.get_field(*handle, "buf") {
        Ok(DexValue::String(s)) => s.clone(),
        _ => String::new(),
    };
    Ok(DexValue::String(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jni_heap_arrays_exceptions_and_builtins_work() {
        let mut env = JniEnv::new();
        let s = env.new_string_utf("OSmund APK");
        assert_eq!(env.get_string_utf(s).unwrap(), "OSmund APK");

        let len = env
            .invoke_native("Ljava/lang/String;", "length", &[DexValue::ObjectRef(s)])
            .unwrap();
        assert_eq!(len, DexValue::Int(10));

        let logged = env
            .invoke_native(
                "Landroid/util/Log;",
                "i",
                &[
                    DexValue::String("Demo".into()),
                    DexValue::ObjectRef(s),
                ],
            )
            .unwrap();
        assert_eq!(logged, DexValue::Int(10));
        assert_eq!(env.log_entries().len(), 1);

        let arr = env.new_int_array(4);
        env.set_int_array_region(arr, 1, &[7, 9]).unwrap();
        assert_eq!(env.get_int_array_region(arr).unwrap(), &[0, 7, 9, 0]);

        env.throw_new("Ljava/lang/IllegalStateException;", "test");
        assert!(env.exception_check());
        let (cls, msg) = env.exception_clear().unwrap();
        assert_eq!(cls, "Ljava/lang/IllegalStateException;");
        assert_eq!(msg, "test");

        let sb = env.new_object("Ljava/lang/StringBuilder;");
        env.invoke_native(
            "Ljava/lang/StringBuilder;",
            "append",
            &[DexValue::ObjectRef(sb), DexValue::String("API ".into())],
        )
        .unwrap();
        let sdk = env
            .invoke_native("Landroid/os/Build;", "sdkInt", &[])
            .unwrap();
        env.invoke_native(
            "Ljava/lang/StringBuilder;",
            "append",
            &[DexValue::ObjectRef(sb), sdk],
        )
        .unwrap();
        let built = env
            .invoke_native(
                "Ljava/lang/StringBuilder;",
                "toString",
                &[DexValue::ObjectRef(sb)],
            )
            .unwrap();
        assert_eq!(built, DexValue::String("API 35".into()));
    }
}
