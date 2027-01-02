//! Calls to Android services, over the public NDK binder library (libbinder_ndk).
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_void, CStr};
use core::ptr::null_mut;

#[repr(C)]
pub struct Binder([u8; 0]);
#[repr(C)]
pub struct Class([u8; 0]);
#[repr(C)]
pub struct RawParcel([u8; 0]);
#[repr(C)]
struct Status([u8; 0]);

pub type OnTransact = extern "C" fn(*mut Binder, u32, *const RawParcel, *mut RawParcel) -> i32;
type Bytes = extern "C" fn(*mut c_void, i32, *mut *mut i8) -> bool;
type Ints = extern "C" fn(*mut c_void, i32, *mut *mut i32) -> bool;

extern "C" {
    fn AIBinder_Class_define(
        name: *const c_char,
        create: extern "C" fn(*mut c_void) -> *mut c_void,
        destroy: extern "C" fn(*mut c_void),
        transact: OnTransact,
    ) -> *mut Class;
    fn AIBinder_new(class: *const Class, args: *mut c_void) -> *mut Binder;
    fn AIBinder_associateClass(b: *mut Binder, class: *const Class) -> bool;
    fn AIBinder_markVintfStability(b: *mut Binder);
    fn AIBinder_decStrong(b: *mut Binder);
    fn AIBinder_prepareTransaction(b: *mut Binder, input: *mut *mut RawParcel) -> i32;
    fn AIBinder_transact(
        b: *mut Binder,
        code: u32,
        input: *mut *mut RawParcel,
        out: *mut *mut RawParcel,
        flags: u32,
    ) -> i32;
    fn AParcel_delete(p: *mut RawParcel);
    fn AParcel_getDataPosition(p: *const RawParcel) -> i32;
    fn AParcel_setDataPosition(p: *const RawParcel, at: i32) -> i32;
    fn AParcel_readStatusHeader(p: *const RawParcel, status: *mut *mut Status) -> i32;
    fn AParcel_writeStatusHeader(p: *mut RawParcel, status: *const Status) -> i32;
    fn AParcel_readInt32(p: *const RawParcel, v: *mut i32) -> i32;
    fn AParcel_readInt64(p: *const RawParcel, v: *mut i64) -> i32;
    fn AParcel_readByteArray(p: *const RawParcel, data: *mut c_void, allocate: Bytes) -> i32;
    fn AParcel_readInt32Array(p: *const RawParcel, data: *mut c_void, allocate: Ints) -> i32;
    fn AParcel_readStrongBinder(p: *const RawParcel, b: *mut *mut Binder) -> i32;
    fn AParcel_writeInt32(p: *mut RawParcel, v: i32) -> i32;
    fn AParcel_writeInt64(p: *mut RawParcel, v: i64) -> i32;
    fn AParcel_writeFloat(p: *mut RawParcel, v: f32) -> i32;
    fn AParcel_writeBool(p: *mut RawParcel, v: bool) -> i32;
    fn AParcel_writeString(p: *mut RawParcel, s: *const c_char, length: i32) -> i32;
    fn AParcel_writeByteArray(p: *mut RawParcel, data: *const i8, length: i32) -> i32;
    fn AParcel_writeInt32Array(p: *mut RawParcel, data: *const i32, length: i32) -> i32;
    fn AParcel_writeStrongBinder(p: *mut RawParcel, b: *mut Binder) -> i32;
    fn AServiceManager_waitForService(name: *const c_char) -> *mut Binder;
    fn AStatus_newOk() -> *mut Status;
    fn AStatus_isOk(s: *const Status) -> bool;
    fn AStatus_getDescription(s: *const Status) -> *const c_char;
    fn AStatus_deleteDescription(s: *const c_char);
    fn AStatus_delete(s: *mut Status);
    pub fn ABinderProcess_setThreadPoolMaxThreadCount(n: u32) -> bool;
    pub fn ABinderProcess_startThreadPool();
}

extern "C" fn no_create(args: *mut c_void) -> *mut c_void {
    args
}
extern "C" fn no_destroy(_: *mut c_void) {}
extern "C" fn no_calls(_: *mut Binder, _: u32, _: *const RawParcel, _: *mut RawParcel) -> i32 {
    -74 // STATUS_UNKNOWN_TRANSACTION
}

/// What went wrong, in words for the log.
pub type Result<T> = core::result::Result<T, String>;

fn ok(what: &str, status: i32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(alloc::format!("{what}: binder error {status}"))
    }
}

/// A service, or an object one of them gave us. Lives as long as this program, or until `release`.
#[derive(Clone, Copy)]
pub struct Service(*mut Binder);

impl Service {
    fn of(binder: *mut Binder, interface: &CStr) -> Result<Service> {
        let class =
            unsafe { AIBinder_Class_define(interface.as_ptr(), no_create, no_destroy, no_calls) };
        if binder.is_null() || !unsafe { AIBinder_associateClass(binder, class) } {
            return Err(alloc::format!("{interface:?} is not there"));
        }
        Ok(Service(binder))
    }

    /// Waits until the service is there.
    pub fn find(interface: &CStr) -> Result<Service> {
        let mut name = Vec::from(interface.to_bytes());
        name.extend_from_slice(b"/default\0");
        Service::of(
            unsafe { AServiceManager_waitForService(name.as_ptr().cast()) },
            interface,
        )
    }

    /// One of our own objects, which the other side will call.
    pub fn ours(interface: &CStr, transact: OnTransact) -> Service {
        unsafe {
            let class = AIBinder_Class_define(interface.as_ptr(), no_create, no_destroy, transact);
            let b = AIBinder_new(class, null_mut());
            AIBinder_markVintfStability(b);
            Service(b)
        }
    }

    pub fn call(&self, what: &str, code: u32, fill: impl FnOnce(&mut Writer)) -> Result<Reader> {
        let mut input = null_mut();
        ok(what, unsafe {
            AIBinder_prepareTransaction(self.0, &mut input)
        })?;
        let mut w = Writer {
            p: input,
            status: 0,
        };
        fill(&mut w);
        let filled = w.status;
        if filled != 0 {
            unsafe { AParcel_delete(input) };
            return Err(alloc::format!("{what}: could not be written ({filled})"));
        }
        let mut out = null_mut();
        ok(what, unsafe {
            AIBinder_transact(self.0, code, &mut input, &mut out, 0)
        })?;
        let r = Reader { p: out, ours: true };
        let mut status = null_mut();
        ok(what, unsafe { AParcel_readStatusHeader(out, &mut status) })?;
        unsafe {
            let good = AStatus_isOk(status);
            let mut words = String::new();
            if !good {
                let d = AStatus_getDescription(status);
                words = String::from_utf8_lossy(crate::c::bytes(d)).into_owned();
                AStatus_deleteDescription(d);
            }
            AStatus_delete(status);
            if good {
                Ok(r)
            } else {
                Err(alloc::format!("{what}: {words}"))
            }
        }
    }

    /// Asks without waiting for an answer.
    pub fn tell(&self, code: u32) {
        const FLAG_ONEWAY: u32 = 1;
        let (mut input, mut out) = (null_mut(), null_mut());
        unsafe {
            if AIBinder_prepareTransaction(self.0, &mut input) == 0 {
                AIBinder_transact(self.0, code, &mut input, &mut out, FLAG_ONEWAY);
                AParcel_delete(out);
            }
        }
    }

    pub fn release(self) {
        unsafe { AIBinder_decStrong(self.0) }
    }
}

/// Fills a call. The first failure is kept, and the call is then not made.
pub struct Writer {
    p: *mut RawParcel,
    status: i32,
}

impl Writer {
    fn did(&mut self, status: i32) -> &mut Self {
        if self.status == 0 {
            self.status = status;
        }
        self
    }
    pub fn int(&mut self, v: i32) -> &mut Self {
        let s = unsafe { AParcel_writeInt32(self.p, v) };
        self.did(s)
    }
    pub fn long(&mut self, v: i64) -> &mut Self {
        let s = unsafe { AParcel_writeInt64(self.p, v) };
        self.did(s)
    }
    pub fn float(&mut self, v: f32) -> &mut Self {
        let s = unsafe { AParcel_writeFloat(self.p, v) };
        self.did(s)
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        let s = unsafe { AParcel_writeBool(self.p, v) };
        self.did(s)
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        let s = unsafe { AParcel_writeByteArray(self.p, v.as_ptr().cast(), v.len() as i32) };
        self.did(s)
    }
    pub fn ints(&mut self, v: &[i32]) -> &mut Self {
        let s = unsafe { AParcel_writeInt32Array(self.p, v.as_ptr(), v.len() as i32) };
        self.did(s)
    }
    pub fn object(&mut self, v: Service) -> &mut Self {
        let s = unsafe { AParcel_writeStrongBinder(self.p, v.0) };
        self.did(s)
    }
    /// An AIDL parcelable: "not null", its size in bytes with the size itself, then its fields.
    pub fn parcelable(&mut self, fields: impl FnOnce(&mut Writer)) -> &mut Self {
        self.int(1);
        let start = unsafe { AParcel_getDataPosition(self.p) };
        self.int(0);
        fields(self);
        unsafe {
            let end = AParcel_getDataPosition(self.p);
            let s = AParcel_setDataPosition(self.p, start);
            self.did(s).int(end - start);
            let s = AParcel_setDataPosition(self.p, end);
            self.did(s)
        }
    }
}

/// Reads an answer, or a call to one of our objects.
pub struct Reader {
    p: *const RawParcel,
    ours: bool,
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.ours {
            unsafe { AParcel_delete(self.p.cast_mut()) }
        }
    }
}

extern "C" fn room_for_bytes(data: *mut c_void, length: i32, out: *mut *mut i8) -> bool {
    room::<i8>(data, length, out)
}
extern "C" fn room_for_ints(data: *mut c_void, length: i32, out: *mut *mut i32) -> bool {
    room::<i32>(data, length, out)
}
fn room<T: Default + Clone>(data: *mut c_void, length: i32, out: *mut *mut T) -> bool {
    if length > 4096 {
        return false;
    }
    let v = unsafe { &mut *data.cast::<Vec<T>>() };
    v.resize(length.max(0) as usize, T::default());
    unsafe {
        *out = if length > 0 {
            v.as_mut_ptr()
        } else {
            null_mut()
        }
    };
    true
}

impl Reader {
    pub fn from_call(p: *const RawParcel) -> Reader {
        Reader { p, ours: false }
    }
    pub fn int(&self) -> Result<i32> {
        let mut v = 0;
        ok("read", unsafe { AParcel_readInt32(self.p, &mut v) }).map(|_| v)
    }
    pub fn long(&self) -> Result<i64> {
        let mut v = 0;
        ok("read", unsafe { AParcel_readInt64(self.p, &mut v) }).map(|_| v)
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut v: Vec<i8> = Vec::new();
        ok("read", unsafe {
            AParcel_readByteArray(self.p, (&raw mut v).cast(), room_for_bytes)
        })?;
        Ok(v.into_iter().map(|b| b as u8).collect())
    }
    pub fn ints(&self) -> Result<Vec<i32>> {
        let mut v: Vec<i32> = Vec::new();
        ok("read", unsafe {
            AParcel_readInt32Array(self.p, (&raw mut v).cast(), room_for_ints)
        })
        .map(|_| v)
    }
    pub fn object(&self, interface: &CStr) -> Result<Service> {
        let mut b = null_mut();
        ok("read", unsafe { AParcel_readStrongBinder(self.p, &mut b) })?;
        Service::of(b, interface)
    }
    /// Runs `fields` on a parcelable, then goes to its end: a newer service may have added more fields.
    pub fn parcelable<T>(&self, fields: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
        if self.int()? == 0 {
            return Err(String::from("read: an empty parcelable"));
        }
        let start = unsafe { AParcel_getDataPosition(self.p) };
        let size = self.int()?;
        if size < 4 {
            return Err(String::from("read: a broken parcelable"));
        }
        let v = fields(self)?;
        ok("read", unsafe {
            AParcel_setDataPosition(self.p, start + size)
        })
        .map(|_| v)
    }
}

/// Answers a call to one of our objects: all is well, and perhaps a value.
pub fn answer_ok(out: *mut RawParcel) {
    unsafe {
        let s = AStatus_newOk();
        AParcel_writeStatusHeader(out, s);
        AStatus_delete(s);
    }
}
pub fn answer_int(out: *mut RawParcel, v: i32) {
    answer_ok(out);
    unsafe { AParcel_writeInt32(out, v) };
}
pub fn answer_text(out: *mut RawParcel, v: &str) {
    answer_ok(out);
    unsafe { AParcel_writeString(out, v.as_ptr().cast(), v.len() as i32) };
}
