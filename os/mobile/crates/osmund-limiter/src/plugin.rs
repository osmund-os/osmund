//! The C face of the limiter (LADSPA), as PipeWire's filter chain loads it: the only file in this crate that
//! may use unsafe.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::ptr::{null, null_mut};

use crate::{Limiter, Loud, Settings};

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

const SOUND_IN: c_int = 1 | 8;
const SOUND_OUT: c_int = 2 | 8;
const SETTING: c_int = 1 | 4;
const READING: c_int = 2 | 4;

/// The sound comes first, then the settings, and the reading is last.
const LIMITER_PORTS: usize = 7;
const LOUD_PORTS: usize = 10;

const fn kinds<const N: usize>() -> [c_int; N] {
    let mut k = [SETTING; N];
    (k[0], k[1], k[2], k[3]) = (SOUND_IN, SOUND_IN, SOUND_OUT, SOUND_OUT);
    k[N - 1] = READING;
    k
}
static LIMITER_KINDS: [c_int; LIMITER_PORTS] = kinds();
static LOUD_KINDS: [c_int; LOUD_PORTS] = kinds();
static LIMITER_NAMES: Shared<[*const c_char; LIMITER_PORTS]> = Shared([
    c"In L".as_ptr(),
    c"In R".as_ptr(),
    c"Out L".as_ptr(),
    c"Out R".as_ptr(),
    c"Make-up (dB)".as_ptr(),
    c"Ceiling (dB)".as_ptr(),
    c"latency".as_ptr(),
]);
static LOUD_NAMES: Shared<[*const c_char; LOUD_PORTS]> = Shared([
    c"In L".as_ptr(),
    c"In R".as_ptr(),
    c"Out L".as_ptr(),
    c"Out R".as_ptr(),
    c"Make-up (dB)".as_ptr(),
    c"Ceiling (dB)".as_ptr(),
    c"Low cut (Hz)".as_ptr(),
    c"Presence (dB)".as_ptr(),
    c"Power budget (dBFS)".as_ptr(),
    c"latency".as_ptr(),
]);

/// Bounded on both sides.
const fn between(low: f32, high: f32, usual: c_int) -> Hint {
    Hint {
        kind: 3 | usual,
        low,
        high,
    }
}
const LOWEST: c_int = 0x40;
const MIDDLE: c_int = 0xc0;
const HIGHEST: c_int = 0x140;
const PLAIN: Hint = Hint {
    kind: 0,
    low: 0.0,
    high: 0.0,
};
static LIMITER_HINTS: [Hint; LIMITER_PORTS] = [
    PLAIN,
    PLAIN,
    PLAIN,
    PLAIN,
    between(0.0, 18.0, LOWEST),
    between(-20.0, 0.0, HIGHEST),
    PLAIN,
];
static LOUD_HINTS: [Hint; LOUD_PORTS] = [
    PLAIN,
    PLAIN,
    PLAIN,
    PLAIN,
    between(0.0, 18.0, LOWEST),
    between(-20.0, 0.0, MIDDLE),
    between(60.0, 500.0, MIDDLE),
    between(0.0, 9.0, LOWEST),
    between(-40.0, 0.0, MIDDLE),
    PLAIN,
];

const fn descriptor(
    id: c_ulong,
    label: *const c_char,
    name: *const c_char,
    count: usize,
    kinds: *const c_int,
    names: *const *const c_char,
    hints: *const Hint,
) -> Descriptor {
    Descriptor {
        id,
        label,
        properties: 4, // never waits and never asks for memory while it runs
        name,
        maker: c"OSmund".as_ptr(),
        copyright: c"MIT".as_ptr(),
        port_count: count as c_ulong,
        port_kinds: kinds,
        port_names: names,
        port_hints: hints,
        data: null_mut(),
        instantiate: Some(instantiate),
        connect_port: Some(connect_port),
        activate: Some(activate),
        run: Some(run),
        run_adding: null(),
        set_run_adding_gain: null(),
        deactivate: null(),
        cleanup: Some(cleanup),
    }
}

static PLUGINS: Shared<[Descriptor; 2]> = Shared([
    descriptor(
        0x4f53,
        c"osmund_limiter".as_ptr(),
        c"OSmund limiter".as_ptr(),
        LIMITER_PORTS,
        LIMITER_KINDS.as_ptr(),
        LIMITER_NAMES.0.as_ptr(),
        LIMITER_HINTS.as_ptr(),
    ),
    descriptor(
        0x4f54,
        c"osmund_loud".as_ptr(),
        c"OSmund louder speakers".as_ptr(),
        LOUD_PORTS,
        LOUD_KINDS.as_ptr(),
        LOUD_NAMES.0.as_ptr(),
        LOUD_HINTS.as_ptr(),
    ),
]);

enum Work {
    Limiter(Limiter),
    Loud(Box<Loud>),
}

const USUAL: Settings = Settings {
    make_up: 0.0,
    ceiling: -3.0,
    low_cut: 200.0,
    presence: 0.0,
    budget: -20.0,
};

impl Work {
    fn new(loud: bool, rate: u32) -> Self {
        if loud {
            Self::Loud(Box::new(Loud::new(rate, USUAL)))
        } else {
            Self::Limiter(Limiter::new(rate))
        }
    }
}

struct Instance {
    work: Work,
    rate: u32,
    ports: [*mut f32; LOUD_PORTS],
}

extern "C" fn instantiate(which: *const Descriptor, rate: c_ulong) -> Handle {
    let rate = u32::try_from(rate).unwrap_or(48_000);
    let one = Instance {
        work: Work::new(std::ptr::eq(which, &raw const PLUGINS.0[1]), rate),
        rate,
        ports: [null_mut(); LOUD_PORTS],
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
    one.work = Work::new(matches!(one.work, Work::Loud(_)), one.rate);
}

/// # Safety
/// As for `connect_port`; and every connected sound port has room for `count` samples. In and out may be the
/// same memory.
unsafe extern "C" fn run(handle: Handle, count: c_ulong) {
    // SAFETY: see above.
    let one = unsafe { &mut *handle.cast::<Instance>() };
    let [in_l, in_r, out_l, out_r, ..] = one.ports;
    if [in_l, in_r, out_l, out_r].iter().any(|p| p.is_null()) {
        return;
    }
    let setting = |at: usize, usual: f32| {
        let p = one.ports[at];
        if p.is_null() {
            usual
        } else {
            // SAFETY: a connected setting is one number.
            unsafe { p.read() }
        }
    };
    let set = Settings {
        make_up: setting(4, USUAL.make_up),
        ceiling: setting(5, USUAL.ceiling),
        low_cut: setting(6, USUAL.low_cut),
        presence: setting(7, USUAL.presence),
        budget: setting(8, USUAL.budget),
    };
    let (late, reading) = match &one.work {
        Work::Limiter(l) => (l.latency(), one.ports[LIMITER_PORTS - 1]),
        Work::Loud(l) => (l.latency(), one.ports[LOUD_PORTS - 1]),
    };
    if !reading.is_null() {
        // SAFETY: a connected reading is one number.
        unsafe { reading.write(late as f32) };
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
        match &mut one.work {
            Work::Limiter(l) => l.process(part, set.make_up, set.ceiling),
            Work::Loud(l) => l.process(part, set),
        }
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
    match PLUGINS.0.get(index as usize) {
        Some(d) => d,
        None => null(),
    }
}
