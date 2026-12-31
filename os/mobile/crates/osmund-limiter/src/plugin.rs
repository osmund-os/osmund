//! The C face of the limiter (LADSPA), as PipeWire's filter chain loads it: the only file in this crate that
//! may use unsafe.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::ptr::{null, null_mut};

use crate::Limiter;

#[repr(C)]
struct Hint {
    kind: c_int,
    low: f32,
    high: f32,
}

type Handle = *mut c_void;

#[repr(C)]
struct Descriptor {
    id: c_ulong,
    label: *const c_char,
    properties: c_int,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    port_count: c_ulong,
    port_kinds: *const c_int,
    port_names: *const *const c_char,
    port_hints: *const Hint,
    data: *mut c_void,
    instantiate: Option<extern "C" fn(*const Descriptor, c_ulong) -> Handle>,
    connect_port: Option<unsafe extern "C" fn(Handle, c_ulong, *mut f32)>,
    activate: Option<unsafe extern "C" fn(Handle)>,
    run: Option<unsafe extern "C" fn(Handle, c_ulong)>,
    run_adding: *const c_void,
    set_run_adding_gain: *const c_void,
    deactivate: *const c_void,
    cleanup: Option<unsafe extern "C" fn(Handle)>,
}

struct Shared<T>(T);
// SAFETY: these hold constants only, and pointers to constants.
unsafe impl<T> Sync for Shared<T> {}

const PORTS: usize = 7;
const SOUND_IN: c_int = 1 | 8;
const SOUND_OUT: c_int = 2 | 8;
const SETTING: c_int = 1 | 4;
const READING: c_int = 2 | 4;

static KINDS: [c_int; PORTS] = [
    SOUND_IN, SOUND_IN, SOUND_OUT, SOUND_OUT, SETTING, SETTING, READING,
];
static NAMES: Shared<[*const c_char; PORTS]> = Shared([
    c"In L".as_ptr(),
    c"In R".as_ptr(),
    c"Out L".as_ptr(),
    c"Out R".as_ptr(),
    c"Make-up (dB)".as_ptr(),
    c"Ceiling (dB)".as_ptr(),
    c"latency".as_ptr(),
]);
const PLAIN: Hint = Hint {
    kind: 0,
    low: 0.0,
    high: 0.0,
};
static HINTS: [Hint; PORTS] = [
    PLAIN,
    PLAIN,
    PLAIN,
    PLAIN,
    // Bounded on both sides; the usual value is the lowest here and the highest below
    Hint {
        kind: 3 | 0x40,
        low: 0.0,
        high: 18.0,
    },
    Hint {
        kind: 3 | 0x140,
        low: -20.0,
        high: 0.0,
    },
    PLAIN,
];

static LIMITER: Shared<Descriptor> = Shared(Descriptor {
    id: 0x4f53,
    label: c"osmund_limiter".as_ptr(),
    properties: 4, // never waits and never asks for memory while it runs
    name: c"OSmund limiter".as_ptr(),
    maker: c"OSmund".as_ptr(),
    copyright: c"MIT".as_ptr(),
    port_count: PORTS as c_ulong,
    port_kinds: KINDS.as_ptr(),
    port_names: NAMES.0.as_ptr(),
    port_hints: HINTS.as_ptr(),
    data: null_mut(),
    instantiate: Some(instantiate),
    connect_port: Some(connect_port),
    activate: Some(activate),
    run: Some(run),
    run_adding: null(),
    set_run_adding_gain: null(),
    deactivate: null(),
    cleanup: Some(cleanup),
});

struct Instance {
    limiter: Limiter,
    rate: u32,
    ports: [*mut f32; PORTS],
}

extern "C" fn instantiate(_: *const Descriptor, rate: c_ulong) -> Handle {
    let rate = u32::try_from(rate).unwrap_or(48_000);
    let one = Instance {
        limiter: Limiter::new(rate),
        rate,
        ports: [null_mut(); PORTS],
    };
    Box::into_raw(Box::new(one)).cast()
}

/// # Safety
/// `handle` comes from `instantiate` and is not in use elsewhere, as the interface promises.
unsafe extern "C" fn connect_port(handle: Handle, port: c_ulong, to: *mut f32) {
    // SAFETY: see above.
    let one = unsafe { &mut *handle.cast::<Instance>() };
    if let Some(p) = one.ports.get_mut(port as usize) {
        *p = to;
    }
}

/// # Safety
/// As for `connect_port`.
unsafe extern "C" fn activate(handle: Handle) {
    // SAFETY: see above.
    let one = unsafe { &mut *handle.cast::<Instance>() };
    one.limiter = Limiter::new(one.rate);
}

/// # Safety
/// As for `connect_port`; and every connected sound port has room for `count` samples. In and out may be the
/// same memory.
unsafe extern "C" fn run(handle: Handle, count: c_ulong) {
    // SAFETY: see above.
    let one = unsafe { &mut *handle.cast::<Instance>() };
    let [in_l, in_r, out_l, out_r, make_up, ceiling, latency] = one.ports;
    if [in_l, in_r, out_l, out_r].iter().any(|p| p.is_null()) {
        return;
    }
    let setting = |p: *mut f32, usual: f32| {
        if p.is_null() {
            usual
        } else {
            // SAFETY: a connected setting is one number.
            unsafe { p.read() }
        }
    };
    let (make_up, ceiling) = (setting(make_up, 0.0), setting(ceiling, -0.5));
    if !latency.is_null() {
        // SAFETY: a connected reading is one number.
        unsafe { latency.write(one.limiter.latency() as f32) };
    }
    let count = count as usize;
    let mut some = [[0.0; 2]; 64];
    let mut from = 0;
    while from < count {
        let part = &mut some[..(count - from).min(64)];
        for (i, s) in part.iter_mut().enumerate() {
            // SAFETY: from + i < count. Read before anything is written there, in case it is one memory.
            *s = unsafe { [in_l.add(from + i).read(), in_r.add(from + i).read()] };
        }
        one.limiter.process(part, make_up, ceiling);
        for (i, s) in part.iter().enumerate() {
            // SAFETY: from + i < count.
            unsafe {
                out_l.add(from + i).write(s[0]);
                out_r.add(from + i).write(s[1]);
            }
        }
        from += part.len();
    }
}

/// # Safety
/// As for `connect_port`; `handle` is not used again.
unsafe extern "C" fn cleanup(handle: Handle) {
    // SAFETY: it was made by `Box::into_raw` in `instantiate`.
    drop(unsafe { Box::from_raw(handle.cast::<Instance>()) });
}

/// The one name the host looks for.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
extern "C" fn ladspa_descriptor(index: c_ulong) -> *const Descriptor {
    if index == 0 {
        &raw const LIMITER.0
    } else {
        null()
    }
}
