//! Calls to Java, through the native interface (JNI) every Java machine has. Only what we use of it.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::null_mut;

pub type Object = *mut c_void;
type Method = *mut c_void;

#[derive(Clone, Copy)]
#[repr(C)]
pub union Value {
    z: u8,
    i: i32,
    j: i64,
    f: f32,
    l: Object,
}

impl From<bool> for Value {
    fn from(z: bool) -> Self {
        // The rest is zero, so that nothing of it is read unset
        let mut v = Value { j: 0 };
        v.z = z as u8;
        v
    }
}
impl From<i32> for Value {
    fn from(i: i32) -> Self {
        let mut v = Value { j: 0 };
        v.i = i;
        v
    }
}
impl From<i64> for Value {
    fn from(j: i64) -> Self {
        Value { j }
    }
}
impl From<f32> for Value {
    fn from(f: f32) -> Self {
        let mut v = Value { j: 0 };
        v.f = f;
        v
    }
}
impl From<Object> for Value {
    fn from(l: Object) -> Self {
        Value { l }
    }
}

/// The interface for one thread.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Env(pub *mut *const [*const c_void; 232]);

/// The machine itself, for starting threads.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Machine(*mut *const [*const c_void; 8]);
// SAFETY: the machine may be used from every thread.
unsafe impl Send for Machine {}

pub type Result<T> = std::result::Result<T, String>;

macro_rules! call {
    ($env:expr, $n:expr, ($($t:ty),*) -> $r:ty, $($a:expr),*) => {{
        // SAFETY: the number belongs to a function of this shape, by the published interface.
        unsafe {
            let f: extern "C" fn(Env, $($t),*) -> $r = std::mem::transmute((**$env.0)[$n]);
            f($env, $($a),*)
        }
    }};
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

impl Machine {
    /// Makes this thread known to Java, for as long as it lives.
    pub fn here(self) -> Env {
        let mut env = Env(null_mut());
        // SAFETY: as above; 7 is "attach this thread, and do not wait for it at the end".
        unsafe {
            let f: extern "C" fn(Machine, *mut Env, *mut c_void) -> i32 = std::mem::transmute((**self.0)[7]);
            f(self, &mut env, null_mut());
        }
        env
    }
}

impl Env {
    pub fn machine(self) -> Machine {
        let mut m = Machine(null_mut());
        call!(self, 219, (*mut Machine) -> i32, &mut m);
        m
    }

    /// What Java threw, if it did, in words.
    fn thrown(self, what: &str) -> Result<()> {
        let e = call!(self, 15, () -> Object,);
        if e.is_null() {
            return Ok(());
        }
        call!(self, 17, () -> (),);
        let text = self.get(e, "toString", "()Ljava/lang/String;", &[]).map(|s| self.text(s)).unwrap_or_default();
        self.drop(e);
        Err(format!("{what}: {text}"))
    }

    pub fn class(self, name: &str) -> Result<Object> {
        let n = c(name);
        let k = call!(self, 6, (*const c_char) -> Object, n.as_ptr());
        self.thrown(name)?;
        Ok(k)
    }

    fn method(self, class: Object, name: &str, shape: &str, fixed: bool) -> Result<Method> {
        let (n, s) = (c(name), c(shape));
        let which = if fixed { 113 } else { 33 };
        let m = call!(self, which, (Object, *const c_char, *const c_char) -> Method, class, n.as_ptr(), s.as_ptr());
        self.thrown(name)?;
        Ok(m)
    }

    fn on(self, o: Object, name: &str, shape: &str) -> Result<Method> {
        if o.is_null() {
            return Err(format!("{name}: nothing to call it on"));
        }
        let k = call!(self, 31, (Object) -> Object, o);
        let m = self.method(k, name, shape, false);
        self.drop(k);
        m
    }

    /// Calls a method that gives an object.
    pub fn get(self, o: Object, name: &str, shape: &str, a: &[Value]) -> Result<Object> {
        let m = self.on(o, name, shape)?;
        let r = call!(self, 36, (Object, Method, *const Value) -> Object, o, m, a.as_ptr());
        self.thrown(name)?;
        Ok(r)
    }
    pub fn int(self, o: Object, name: &str, shape: &str, a: &[Value]) -> Result<i32> {
        let m = self.on(o, name, shape)?;
        let r = call!(self, 51, (Object, Method, *const Value) -> i32, o, m, a.as_ptr());
        self.thrown(name)?;
        Ok(r)
    }
    pub fn yes(self, o: Object, name: &str, shape: &str, a: &[Value]) -> Result<bool> {
        let m = self.on(o, name, shape)?;
        let r = call!(self, 39, (Object, Method, *const Value) -> u8, o, m, a.as_ptr());
        self.thrown(name)?;
        Ok(r != 0)
    }
    pub fn act(self, o: Object, name: &str, shape: &str, a: &[Value]) -> Result<()> {
        let m = self.on(o, name, shape)?;
        call!(self, 63, (Object, Method, *const Value) -> (), o, m, a.as_ptr());
        self.thrown(name)
    }
    /// The same for methods that belong to a class.
    pub fn of(self, class: &str, name: &str, shape: &str, a: &[Value]) -> Result<Object> {
        let k = self.class(class)?;
        let m = self.method(k, name, shape, true)?;
        let r = if shape.ends_with(")V") {
            call!(self, 143, (Object, Method, *const Value) -> (), k, m, a.as_ptr());
            null_mut()
        } else {
            call!(self, 116, (Object, Method, *const Value) -> Object, k, m, a.as_ptr())
        };
        self.thrown(name)?;
        self.drop(k);
        Ok(r)
    }
    pub fn new(self, class: &str, shape: &str, a: &[Value]) -> Result<Object> {
        let k = self.class(class)?;
        let m = self.method(k, "<init>", shape, false)?;
        let r = call!(self, 30, (Object, Method, *const Value) -> Object, k, m, a.as_ptr());
        self.thrown(class)?;
        self.drop(k);
        Ok(r)
    }

    pub fn set(self, o: Object, name: &str, v: impl Into<Value>, shape: &str) -> Result<()> {
        let k = call!(self, 31, (Object) -> Object, o);
        let (n, s) = (c(name), c(shape));
        let f = call!(self, 94, (Object, *const c_char, *const c_char) -> Method, k, n.as_ptr(), s.as_ptr());
        self.drop(k);
        self.thrown(name)?;
        let v = v.into();
        // SAFETY: the shape says which part of the value was set.
        unsafe {
            match shape {
                "I" => call!(self, 109, (Object, Method, i32) -> (), o, f, v.i),
                "F" => call!(self, 111, (Object, Method, f32) -> (), o, f, v.f),
                _ => call!(self, 104, (Object, Method, Object) -> (), o, f, v.l),
            }
        }
        self.thrown(name)
    }

    pub fn string(self, s: &str) -> Object {
        // Java's text has no zero and writes rare characters another way: both are left out
        let s: String = s.chars().filter(|c| *c != '\0' && (*c as u32) < 0x1_0000).collect();
        call!(self, 167, (*const c_char) -> Object, c(&s).as_ptr())
    }
    pub fn text(self, s: Object) -> String {
        if s.is_null() {
            return String::new();
        }
        let p = call!(self, 169, (Object, *mut u8) -> *const c_char, s, null_mut());
        if p.is_null() {
            return String::new();
        }
        // SAFETY: a text that ends in zero, ours until it is given back on the next line.
        let out = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        call!(self, 170, (Object, *const c_char) -> (), s, p);
        out
    }

    pub fn list(self, class: &str, all: &[Object]) -> Result<Object> {
        let k = self.class(class)?;
        let l = call!(self, 172, (i32, Object, Object) -> Object, all.len() as i32, k, null_mut());
        for (i, o) in all.iter().enumerate() {
            call!(self, 174, (Object, i32, Object) -> (), l, i as i32, *o);
        }
        self.drop(k);
        self.thrown(class)?;
        Ok(l)
    }

    /// Keeps an object beyond this call, and for other threads.
    pub fn keep(self, o: Object) -> Object {
        call!(self, 21, (Object) -> Object, o)
    }
    pub fn unkeep(self, o: Object) {
        call!(self, 22, (Object) -> (), o)
    }
    pub fn drop(self, o: Object) {
        call!(self, 23, (Object) -> (), o)
    }
    /// Runs `f`, and lets go of everything Java gave us in it.
    pub fn short<T>(self, f: impl FnOnce() -> T) -> T {
        call!(self, 19, (i32) -> i32, 64);
        let r = f();
        call!(self, 20, (Object) -> Object, null_mut());
        r
    }
}
