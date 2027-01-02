//! The few functions of Android's own C libraries that we use. They are public and stable (NDK).

use crate::java::{Env, Object};
use std::ffi::{c_char, c_int, c_long, c_void, CString};
use std::ptr::null_mut;
use std::sync::mpsc::Sender;

#[repr(C)]
struct Listener {
    context: *mut c_void,
    arrived: extern "C" fn(*mut c_void, *mut c_void),
}

extern "C" {
    fn __android_log_write(level: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    fn clock_gettime(which: c_int, to: *mut [c_long; 2]) -> c_int;

    fn AImageReader_newWithUsage(w: i32, h: i32, format: i32, usage: u64, most: i32, out: *mut *mut c_void) -> i32;
    fn AImageReader_delete(r: *mut c_void);
    fn AImageReader_getWindow(r: *mut c_void, out: *mut *mut c_void) -> i32;
    fn AImageReader_setImageListener(r: *mut c_void, l: *mut Listener) -> i32;
    fn AImageReader_acquireLatestImage(r: *mut c_void, out: *mut *mut c_void) -> i32;
    fn AImage_delete(i: *mut c_void);
    fn AImage_getPlaneData(i: *const c_void, plane: c_int, data: *mut *mut u8, size: *mut c_int) -> i32;
    fn AImage_getPlaneRowStride(i: *const c_void, plane: c_int, out: *mut i32) -> i32;
    fn ANativeWindow_toSurface(env: Env, window: *mut c_void) -> Object;
}

pub fn log(text: &str) {
    let text = CString::new(text.replace('\0', " ")).unwrap_or_default();
    // SAFETY: two texts that end in zero.
    unsafe { __android_log_write(4, c"osmund".as_ptr(), text.as_ptr()) };
}

/// Milliseconds since the start, as Android counts them for touches.
pub fn now() -> i64 {
    let mut t = [0; 2];
    // SAFETY: room for both numbers.
    unsafe { clock_gettime(1, &mut t) };
    t[0] as i64 * 1000 + t[1] as i64 / 1_000_000
}

extern "C" fn arrived<T: From<Arrived>>(to: *mut c_void, _reader: *mut c_void) {
    // SAFETY: made in Screen::new, and only freed after the reader is gone.
    let to = unsafe { &*to.cast::<Sender<T>>() };
    let _ = to.send(Arrived.into());
}

/// "There is a new picture."
pub struct Arrived;

/// Where an app's display is drawn.
pub struct Screen {
    reader: *mut c_void,
    surface: Object,
    told: *mut c_void,
    free: unsafe fn(*mut c_void),
    pub width: u32,
    pub height: u32,
}

impl Screen {
    pub fn new<T: From<Arrived> + Send + 'static>(env: Env, width: u32, height: u32, to: Sender<T>) -> Result<Self, String> {
        unsafe fn free<T>(p: *mut c_void) {
            drop(unsafe { Box::from_raw(p.cast::<Sender<T>>()) });
        }
        let (mut reader, mut window) = (null_mut(), null_mut());
        // SAFETY: by the published functions: 1 is red, green, blue, alpha, one byte each; 3 is "read by
        // the processor, often". The sender outlives the reader.
        unsafe {
            let r = AImageReader_newWithUsage(width as i32, height as i32, 1, 3, 4, &mut reader);
            if r != 0 || AImageReader_getWindow(reader, &mut window) != 0 {
                return Err(format!("no place to draw ({r})"));
            }
            let told: *mut c_void = Box::into_raw(Box::new(to)).cast();
            AImageReader_setImageListener(reader, &mut Listener { context: told, arrived: arrived::<T> });
            let surface = env.keep(ANativeWindow_toSurface(env, window));
            Ok(Self { reader, surface, told, free: free::<T>, width, height })
        }
    }

    pub fn surface(&self) -> Object {
        self.surface
    }

    /// Hands the newest picture to `f`, line by line.
    pub fn newest(&self, mut f: impl FnMut(usize, &[u8])) -> bool {
        let (mut image, mut data, mut size, mut stride) = (null_mut(), null_mut(), 0, 0);
        // SAFETY: the picture is ours until it is given back at the end. Lines are only read inside it.
        unsafe {
            if AImageReader_acquireLatestImage(self.reader, &mut image) != 0 || image.is_null() {
                return false;
            }
            let good = AImage_getPlaneData(image, 0, &mut data, &mut size) == 0
                && AImage_getPlaneRowStride(image, 0, &mut stride) == 0
                && !data.is_null();
            if good {
                let all = std::slice::from_raw_parts(data, size as usize);
                let line = self.width as usize * 4;
                for y in 0..self.height as usize {
                    if let Some(l) = all.get(y * stride as usize..).and_then(|l| l.get(..line)) {
                        f(y, l);
                    }
                }
            }
            AImage_delete(image);
            good
        }
    }

    pub fn end(self, env: Env) {
        env.unkeep(self.surface);
        // SAFETY: nobody uses them after this: the listener goes first.
        unsafe {
            AImageReader_setImageListener(self.reader, null_mut());
            AImageReader_delete(self.reader);
            (self.free)(self.told);
        }
    }
}
