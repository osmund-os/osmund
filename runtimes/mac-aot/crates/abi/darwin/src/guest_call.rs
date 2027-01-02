//! Calling guest C callbacks (function pointers handed to libSystem by the app).
//!
//! x86_64 guest code is native and is called directly. Apple Silicon guest code runs through the
//! translator, so the runtime installs an invoker that recognises arm64 code addresses.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Runs `fn_addr(args...)` if it is foreign-architecture guest code; `None` otherwise.
pub type GuestCInvoker = fn(fn_addr: usize, args: &[u64]) -> Option<u64>;

static INVOKER: AtomicUsize = AtomicUsize::new(0);

pub fn set_guest_c_invoker(invoker: GuestCInvoker) {
    INVOKER.store(invoker as usize, Ordering::Release);
}

/// Calls code of another processor's; `None` if this is not that.
pub fn try_foreign(fn_addr: usize, args: &[u64]) -> Option<u64> {
    let hook = INVOKER.load(Ordering::Acquire);
    if hook == 0 {
        return None;
    }
    let hook: GuestCInvoker = unsafe { std::mem::transmute(hook) };
    hook(fn_addr, args)
}
/// Calls a guest C function with up to ten integer/pointer arguments; returns `x0`/`rax`.
pub fn call_c(fn_addr: usize, args: &[u64]) -> u64 {
    let hook = INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCInvoker = unsafe { std::mem::transmute(hook) };
        if let Some(r) = hook(fn_addr, args) {
            return r;
        }
    }
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    if args.len() > 6 {
        fits(args, 10);
        type F = extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
        let f: F = unsafe { std::mem::transmute(fn_addr) };
        return f(a(0), a(1), a(2), a(3), a(4), a(5), a(6), a(7), a(8), a(9));
    }
    let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(fn_addr) };
    f(a(0), a(1), a(2), a(3), a(4), a(5))
}

/// Runs `fn_addr(ints..., fps...)` for foreign-architecture guest code with floating-point
/// arguments in `v0..v7` (an HFA such as `CGRect` occupies consecutive registers).
/// Gives back `x0` and `d0..d3`.
pub type GuestCFpInvoker = fn(fn_addr: usize, ints: &[u64], fps: &[f64]) -> Option<(u64, [f64; 4])>;

static FP_INVOKER: AtomicUsize = AtomicUsize::new(0);

pub fn set_guest_c_fp_invoker(invoker: GuestCFpInvoker) {
    FP_INVOKER.store(invoker as usize, Ordering::Release);
}

/// The same for code of another processor's only: `None` if this is not that.
pub fn try_foreign_fp(fn_addr: usize, ints: &[u64], fps: &[f64]) -> Option<(u64, [f64; 4])> {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook == 0 {
        return None;
    }
    // SAFETY: only `set_guest_c_fp_invoker` puts one there.
    let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
    hook(fn_addr, ints, fps)
}

/// `CGPoint`/`CGSize` passed by value (2 doubles; passed in `xmm0, xmm1` on SysV64 and
/// by hidden pointer in the positional register slot on Win64).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuestPoint {
    pub x: f64,
    pub y: f64,
}

/// Calls `fn(ints..., point)` where `point` is a 16-byte `CGPoint`/`CGSize` struct passed by value.
#[inline(never)]
pub fn call_c_with_point(fn_addr: usize, ints: &[u64], x: f64, y: f64) -> u64 {
    call_c_with_point_tail(fn_addr, ints, x, y, &[])
}

/// Calls a function taking `head_ints`, then a `CGPoint`/`NSPoint` by value, then `tail_ints`.
#[inline(never)]
pub fn call_c_with_point_tail(fn_addr: usize, head_ints: &[u64], x: f64, y: f64, tail_ints: &[u64]) -> u64 {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let mut all_ints = Vec::with_capacity(head_ints.len() + tail_ints.len());
        all_ints.extend_from_slice(head_ints);
        all_ints.extend_from_slice(tail_ints);
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some(r) = hook(fn_addr, &all_ints, &[x, y]) {
            return r.0;
        }
    }
    let pt = GuestPoint { x, y };
    #[cfg(not(windows))]
    {
        let mut all = [0u64; 6];
        let mut k = 0;
        for &v in head_ints.iter().chain(tail_ints.iter()) {
            if k < 6 {
                all[k] = v;
                k += 1;
            }
        }
        let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, GuestPoint) -> u64 = unsafe { std::mem::transmute(fn_addr) };
        f(all[0], all[1], all[2], all[3], all[4], all[5], pt)
    }
    #[cfg(windows)]
    {
        let h = |i: usize| head_ints.get(i).copied().unwrap_or(0);
        let t = |i: usize| tail_ints.get(i).copied().unwrap_or(0);
        match (head_ints.len(), tail_ints.len()) {
            (0, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(GuestPoint) -> u64>(fn_addr)(pt) },
            (1, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, GuestPoint) -> u64>(fn_addr)(h(0), pt) },
            (2, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, GuestPoint) -> u64>(fn_addr)(h(0), h(1), pt) },
            (3, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, GuestPoint) -> u64>(fn_addr)(h(0), h(1), h(2), pt) },
            (3, 1) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, GuestPoint, u64) -> u64>(fn_addr)(h(0), h(1), h(2), pt, t(0)) },
            (4, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, GuestPoint) -> u64>(fn_addr)(h(0), h(1), h(2), h(3), pt) },
            (4, 1) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, GuestPoint, u64) -> u64>(fn_addr)(h(0), h(1), h(2), h(3), pt, t(0)) },
            (5, 0) => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, GuestPoint) -> u64>(fn_addr)(h(0), h(1), h(2), h(3), h(4), pt) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, GuestPoint) -> u64>(fn_addr)(h(0), h(1), h(2), h(3), h(4), h(5), pt) },
        }
    }
}

/// `CGRect`/`NSRect` passed by value.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuestRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Calls `fn(a0, a1, rect)` (two pointer arguments then a rect by value, as block
/// invokes like `BOOL (^)(NSRect)` receive it) and returns the integer result. arm64 passes
/// the rect in `d0..d3`; x86_64 passes it in memory on the stack.
#[inline(never)]
pub fn call_c_with_rect(fn_addr: usize, ints: &[u64], rect: GuestRect) -> u64 {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some(r) = hook(fn_addr, ints, &[rect.x, rect.y, rect.w, rect.h]) {
            return r.0;
        }
    }
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    fits(ints, 6);
    #[cfg(not(windows))]
    {
        // The rectangle is on the stack wherever it stands, and the rest are in registers.
        let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, GuestRect) -> u64 = unsafe { std::mem::transmute(fn_addr) };
        f(a(0), a(1), a(2), a(3), a(4), a(5), rect)
    }
    #[cfg(windows)]
    {
        // On Win64, a >8-byte struct (`GuestRect`) is passed by hidden pointer in the exact
        // positional slot following the preceding integer arguments.
        match ints.len() {
            0 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(GuestRect) -> u64>(fn_addr)(rect) },
            1 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, GuestRect) -> u64>(fn_addr)(a(0), rect) },
            2 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, GuestRect) -> u64>(fn_addr)(a(0), a(1), rect) },
            3 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, GuestRect) -> u64>(fn_addr)(a(0), a(1), a(2), rect) },
            4 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, GuestRect) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), rect) },
            5 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, GuestRect) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), rect) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, GuestRect) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), a(5), rect) },
        }
    }
}

// --- Catching guest exceptions at top-level callouts ---

/// Called with a caught exception (`__cxa_begin_catch` already done): the thrown object
/// and its C++ type info. The catch is ended when it returns.
pub type CaughtExceptionHandler = fn(thrown: *mut c_void, type_info: *const c_void);

static CAUGHT_HANDLER: AtomicUsize = AtomicUsize::new(0);

/// Installs the policy for exceptions that escape a top-level callout (the ObjC runtime
/// installs AppKit's: report and continue inside the application run loop, otherwise the
/// uncaught-exception path).
pub fn set_caught_exception_handler(h: CaughtExceptionHandler) {
    CAUGHT_HANDLER.store(h as usize, Ordering::Release);
}

/// The host C++ ABI routine used for guest exceptions: `libc++abi`, the runtime the guest's
/// `__cxa_throw` goes to (its personality and catch routines must match the thrower's).
#[cfg(all(target_arch = "x86_64", unix))]
fn cxx_abi(name: &std::ffi::CStr) -> usize {
    extern "C" {
        fn dlopen(f: *const std::ffi::c_char, flags: i32) -> *mut c_void;
        fn dlsym(h: *mut c_void, s: *const std::ffi::c_char) -> *mut c_void;
    }
    static H: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let h = *H.get_or_init(|| unsafe { dlopen(c"libc++abi.so.1".as_ptr(), 0x101) } as usize);
    let p = if h != 0 { unsafe { dlsym(h as *mut c_void, name.as_ptr()) } } else { std::ptr::null_mut() };
    if !p.is_null() {
        return p as usize;
    }
    unsafe { dlsym(std::ptr::null_mut(), name.as_ptr()) as usize }
}

/// Personality for the catching trampoline: the host C++ personality, so the trampoline's
/// catch-all clause matches exceptions thrown through `__cxa_throw`.
#[cfg(all(target_arch = "x86_64", unix))]
extern "C" fn obuntu_try_personality(version: i32, actions: i32, class: u64, ue: *mut c_void, ctx: *mut c_void) -> i32 {
    static P: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let p = *P.get_or_init(|| cxx_abi(c"__gxx_personality_v0"));
    if p == 0 {
        return 8; // _URC_CONTINUE_UNWIND: nothing here can handle it
    }
    let f: extern "C-unwind" fn(i32, i32, u64, *mut c_void, *mut c_void) -> i32 = unsafe { std::mem::transmute(p) };
    f(version, actions, class, ue, ctx)
}

// `obuntu_try_call(f, ctx)`: calls `f(ctx)`; returns 0, or the `_Unwind_Exception*` of an
// exception that unwound out of `f` (a catch-all landing pad, as `catch (...)`).
#[cfg(all(target_arch = "x86_64", unix))]
std::arch::global_asm!(
    ".text",
    ".globl obuntu_try_call",
    ".type obuntu_try_call,@function",
    "obuntu_try_call:",
    ".cfi_startproc",
    ".cfi_personality 0x9b, obuntu_try_personality_ref",
    ".cfi_lsda 0x1b, .Lobuntu_try_lsda",
    "push rbp",
    ".cfi_def_cfa_offset 16",
    ".cfi_offset rbp, -16",
    "mov rbp, rsp",
    ".cfi_def_cfa_register rbp",
    "mov rax, rdi",
    "mov rdi, rsi",
    ".Lobuntu_try_begin:",
    "call rax",
    ".Lobuntu_try_end:",
    "xor eax, eax",
    ".Lobuntu_try_ret:",
    "pop rbp",
    ".cfi_def_cfa rsp, 8",
    "ret",
    ".cfi_def_cfa rbp, 16",
    ".Lobuntu_try_pad:",
    "jmp .Lobuntu_try_ret",
    ".cfi_endproc",
    ".size obuntu_try_call, . - obuntu_try_call",
    ".section .gcc_except_table,\"a\",@progbits",
    ".p2align 2",
    ".Lobuntu_try_lsda:",
    ".byte 0xff",          // @LPStart: omitted (function start)
    ".byte 0x9b",          // @TType: indirect pcrel sdata4
    ".uleb128 .Lobuntu_try_tt - .Lobuntu_try_ttref",
    ".Lobuntu_try_ttref:",
    ".byte 0x01",          // call sites: uleb128
    ".uleb128 .Lobuntu_try_cs_end - .Lobuntu_try_cs",
    ".Lobuntu_try_cs:",
    ".uleb128 .Lobuntu_try_begin - obuntu_try_call",
    ".uleb128 .Lobuntu_try_end - .Lobuntu_try_begin",
    ".uleb128 .Lobuntu_try_pad - obuntu_try_call",
    ".byte 0x01",          // action 1
    ".Lobuntu_try_cs_end:",
    ".byte 0x01",          // action: type filter 1 ...
    ".byte 0x00",          // ... no further actions
    ".p2align 2",
    ".long 0",             // type 1: catch-all
    ".Lobuntu_try_tt:",
    ".section .data.rel.ro.obuntu_try_personality_ref,\"aw\",@progbits",
    ".p2align 3",
    "obuntu_try_personality_ref:",
    ".quad {personality}",
    ".text",
    personality = sym obuntu_try_personality,
);

#[cfg(all(target_arch = "x86_64", windows))]
#[no_mangle]
extern "C-unwind" fn obuntu_try_call(
    f: unsafe extern "C-unwind" fn(*mut c_void),
    ctx: *mut c_void,
) -> *mut c_void {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { f(ctx) })) {
        Ok(()) => std::ptr::null_mut(),
        Err(_) => 1usize as *mut c_void,
    }
}

/// Runs `f(ctx)` as a top-level callout: an exception escaping it is handed to the
/// installed handler instead of unwinding into frames that cannot unwind. Returns false
/// if an exception was caught.
#[cfg(target_arch = "x86_64")]
pub fn call_catching(f: unsafe extern "C-unwind" fn(*mut c_void), ctx: *mut c_void) -> bool {
    call_catching_with(f, ctx, &mut |thrown, tinfo| {
        let h = CAUGHT_HANDLER.load(Ordering::Acquire);
        if h != 0 {
            let h: CaughtExceptionHandler = unsafe { std::mem::transmute(h) };
            h(thrown, tinfo);
        }
    })
}
/// The same, with what is to be done with the exception while it is being handled.
#[cfg(target_arch = "x86_64")]
pub fn call_catching_with(f: unsafe extern "C-unwind" fn(*mut c_void), ctx: *mut c_void, caught: &mut dyn FnMut(*mut c_void, *const c_void)) -> bool {
    extern "C-unwind" {
        fn obuntu_try_call(f: unsafe extern "C-unwind" fn(*mut c_void), ctx: *mut c_void) -> *mut c_void;
    }
    let exc = unsafe { obuntu_try_call(f, ctx) };
    if exc.is_null() {
        return true;
    }
    let (begin, end, ty) = (cxx_abi(c"__cxa_begin_catch"), cxx_abi(c"__cxa_end_catch"), cxx_abi(c"__cxa_current_exception_type"));
    if begin == 0 || end == 0 {
        return false;
    }
    let begin: extern "C-unwind" fn(*mut c_void) -> *mut c_void = unsafe { std::mem::transmute(begin) };
    let end: extern "C-unwind" fn() = unsafe { std::mem::transmute(end) };
    let thrown = begin(exc);
    let tinfo = if ty != 0 {
        let ty: extern "C" fn() -> *const c_void = unsafe { std::mem::transmute(ty) };
        ty()
    } else {
        std::ptr::null()
    };
    caught(thrown, tinfo);
    end();
    false
}

#[cfg(not(target_arch = "x86_64"))]
pub fn call_catching_with(
    f: unsafe extern "C-unwind" fn(*mut c_void),
    ctx: *mut c_void,
    _caught: &mut dyn FnMut(*mut c_void, *const c_void),
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { f(ctx) })).is_ok()
}

#[cfg(all(test, target_arch = "x86_64"))]
mod catch_tests {
    use super::*;

    static SEEN: AtomicUsize = AtomicUsize::new(0);

    fn record(thrown: *mut c_void, _tinfo: *const c_void) {
        SEEN.store(unsafe { *(thrown as *const i32) } as usize, Ordering::SeqCst);
    }

    unsafe extern "C-unwind" fn throws(_: *mut c_void) {
        let alloc: extern "C-unwind" fn(usize) -> *mut c_void = unsafe { std::mem::transmute(cxx_abi(c"__cxa_allocate_exception")) };
        let throw: extern "C-unwind" fn(*mut c_void, *const c_void, *const c_void) -> ! =
            unsafe { std::mem::transmute(cxx_abi(c"__cxa_throw")) };
        let e = alloc(4) as *mut i32;
        unsafe { *e = 42 };
        throw(e.cast(), cxx_abi(c"_ZTIi") as *const c_void, std::ptr::null());
    }

    unsafe extern "C-unwind" fn returns(_: *mut c_void) {}

    #[test]
    fn exceptions_escaping_a_callout_are_caught() {
        if cxx_abi(c"__cxa_throw") == 0 || cxx_abi(c"_ZTIi") == 0 {
            eprintln!("libc++abi not installed; skipping");
            return;
        }
        set_caught_exception_handler(record);
        assert!(call_catching(returns, std::ptr::null_mut()));
        assert!(!call_catching(throws, std::ptr::null_mut()));
        assert_eq!(SEEN.load(Ordering::SeqCst), 42);
    }
}

/// An argument that has no place in a call would be lost without a word.
fn fits<T>(args: &[T], most: usize) {
    assert!(args.len() <= most, "{} arguments for a call that takes {most}", args.len());
}

/// Calls a function with up to eight plain arguments and up to eight doubles in
/// floating-point registers (an Objective-C method taking a `CGPoint`/`CGSize`, or
/// scalars), returning the integer result.
#[inline(never)]
pub fn call_c_fp(fn_addr: usize, ints: &[u64], fps: &[f64]) -> u64 {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some(r) = hook(fn_addr, ints, fps) {
            return r.0;
        }
    }
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    let d = |i: usize| fps.get(i).copied().unwrap_or(0.0);
    fits(ints, 8);
    fits(fps, 8);
    #[cfg(not(windows))]
    {
        // System V passes integer and floating-point arguments in separate register files, so
        // unused trailing slots of either kind are ignored by the callee.
        type F = extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64, f64, f64, f64, f64, u64, u64) -> u64;
        let f: F = unsafe { std::mem::transmute(fn_addr) };
        f(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7), a(6), a(7))
    }
    #[cfg(windows)]
    {
        // Win64 shares 4 positional register slots (`rcx/xmm0`, `rdx/xmm1`, `r8/xmm2`, `r9/xmm3`)
        // followed by stack slots, so dispatch by the exact integer argument count.
        match ints.len() {
            0 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            1 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(a(0), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            2 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(a(0), a(1), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            3 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(a(0), a(1), a(2), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            4 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            5 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, f64, f64, f64, f64, f64, f64, f64, f64) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7)) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64, f64, f64, f64, f64, u64, u64) -> u64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7), a(6), a(7)) },
        }
    }
}

/// Calls a method that gives back a single `f64` (e.g. `doubleValue`, `timeIntervalSinceReferenceDate`).
/// Distinct from `call_c_for_pair` because Win64 returns a single `f64` directly in `xmm0`
/// without a hidden `sret` pointer in `rcx`.
#[inline(never)]
pub fn call_c_for_f64(fn_addr: usize, ints: &[u64], fps: &[f64]) -> f64 {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some((_, d)) = hook(fn_addr, ints, fps) {
            return d[0];
        }
    }
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    let d = |i: usize| fps.get(i).copied().unwrap_or(0.0);
    fits(ints, 6);
    fits(fps, 4);
    #[cfg(not(windows))]
    {
        let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(fn_addr) };
        f(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3))
    }
    #[cfg(windows)]
    {
        match ints.len() {
            0 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(f64, f64, f64, f64) -> f64>(fn_addr)(d(0), d(1), d(2), d(3)) },
            1 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), d(0), d(1), d(2), d(3)) },
            2 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), a(1), d(0), d(1), d(2), d(3)) },
            3 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), a(1), a(2), d(0), d(1), d(2), d(3)) },
            4 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), a(1), a(2), a(3), d(0), d(1), d(2), d(3)) },
            5 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), d(0), d(1), d(2), d(3)) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64) -> f64>(fn_addr)(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3)) },
        }
    }
}

/// Calls a method that gives back two doubles, such as an `NSSize`.
#[inline(never)]
pub fn call_c_for_pair(fn_addr: usize, ints: &[u64], fps: &[f64]) -> (f64, f64) {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some((_, d)) = hook(fn_addr, ints, fps) {
            return (d[0], d[1]);
        }
    }
    #[repr(C)]
    struct Pair(f64, f64);
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    let d = |i: usize| fps.get(i).copied().unwrap_or(0.0);
    fits(ints, 6);
    fits(fps, 4);
    #[cfg(not(windows))]
    {
        let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64) -> Pair = unsafe { std::mem::transmute(fn_addr) };
        let p = f(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3));
        (p.0, p.1)
    }
    #[cfg(windows)]
    {
        let p = match ints.len() {
            0 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(f64, f64, f64, f64) -> Pair>(fn_addr)(d(0), d(1), d(2), d(3)) },
            1 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), d(0), d(1), d(2), d(3)) },
            2 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), a(1), d(0), d(1), d(2), d(3)) },
            3 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), a(1), a(2), d(0), d(1), d(2), d(3)) },
            4 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), a(1), a(2), a(3), d(0), d(1), d(2), d(3)) },
            5 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), a(1), a(2), a(3), a(4), d(0), d(1), d(2), d(3)) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64) -> Pair>(fn_addr)(a(0), a(1), a(2), a(3), a(4), a(5), d(0), d(1), d(2), d(3)) },
        };
        (p.0, p.1)
    }
}

/// Calls a method that gives back four doubles, such as an `NSEdgeInsets`.
#[inline(never)]
pub fn call_c_for_four(fn_addr: usize, ints: &[u64]) -> [f64; 4] {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some((_, d)) = hook(fn_addr, ints, &[]) {
            return d;
        }
    }
    #[repr(C)]
    struct Four([f64; 4]);
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    fits(ints, 5);
    let f: extern "C-unwind" fn(u64, u64, u64, u64, u64) -> Four = unsafe { std::mem::transmute(fn_addr) };
    f(a(0), a(1), a(2), a(3), a(4)).0
}

/// Calls a method that takes a rectangle and gives one back.
#[inline(never)]
pub fn call_c_rect_for_rect(fn_addr: usize, ints: &[u64], r: GuestRect) -> GuestRect {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        if let Some((_, [x, y, w, h])) = hook(fn_addr, ints, &[r.x, r.y, r.w, r.h]) {
            return GuestRect { x, y, w, h };
        }
    }
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    fits(ints, 5);
    #[cfg(not(windows))]
    {
        let f: extern "C-unwind" fn(u64, u64, u64, u64, u64, GuestRect) -> GuestRect = unsafe { std::mem::transmute(fn_addr) };
        f(a(0), a(1), a(2), a(3), a(4), r)
    }
    #[cfg(windows)]
    {
        match ints.len() {
            0 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(GuestRect) -> GuestRect>(fn_addr)(r) },
            1 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, GuestRect) -> GuestRect>(fn_addr)(a(0), r) },
            2 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, GuestRect) -> GuestRect>(fn_addr)(a(0), a(1), r) },
            3 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, GuestRect) -> GuestRect>(fn_addr)(a(0), a(1), a(2), r) },
            4 => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, GuestRect) -> GuestRect>(fn_addr)(a(0), a(1), a(2), a(3), r) },
            _ => unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(u64, u64, u64, u64, u64, GuestRect) -> GuestRect>(fn_addr)(a(0), a(1), a(2), a(3), a(4), r) },
        }
    }
}

/// Calls a block that takes two rectangles, with plain arguments before and after them.
pub fn call_c_with_two_rects(fn_addr: usize, before: u64, rects: [GuestRect; 2], after: [u64; 4]) -> u64 {
    let hook = FP_INVOKER.load(Ordering::Acquire);
    if hook != 0 {
        let hook: GuestCFpInvoker = unsafe { std::mem::transmute(hook) };
        let fps: Vec<f64> = rects.iter().flat_map(|r| [r.x, r.y, r.w, r.h]).collect();
        if let Some(r) = hook(fn_addr, &[before, after[0], after[1], after[2], after[3]], &fps) {
            return r.0;
        }
    }
    let f: extern "C-unwind" fn(u64, GuestRect, GuestRect, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(fn_addr) };
    f(before, rects[0], rects[1], after[0], after[1], after[2], after[3])
}

#[cfg(test)]
mod argument_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn every_argument_arrives() {
        extern "C" fn many(a: u64, _: u64, _: u64, p: f64, q: f64, b: u64, c: u64, d: u64, e: u64, g: u64) -> u64 {
            a + 10 * (b + c + d) + 100 * e + 1000 * g + 10000 * (p + q) as u64
        }
        extern "C" fn after_rect(a: u64, _: u64, r: GuestRect, b: u64) -> u64 {
            a + 10 * b + 100 * r.h as u64
        }
        assert_eq!(call_c_fp(many as *const () as usize, &[1, 0, 0, 1, 1, 1, 4, 5], &[2.0, 1.0]), 35431);
        assert_eq!(call_c_with_rect(after_rect as *const () as usize, &[1, 0, 2], GuestRect { x: 0.0, y: 0.0, w: 0.0, h: 3.0 }), 321);
    }

    #[test]
    fn fp_pair_f64_and_rect_roundtrip() {
        #[repr(C)]
        struct Pair(f64, f64);
        extern "C" fn add_fp(a: u64, b: u64, x: f64, y: f64) -> u64 {
            a + b + (x * 10.0) as u64 + (y * 100.0) as u64
        }
        extern "C" fn ret_f64(a: u64, b: u64) -> f64 {
            (a + b) as f64 + 0.5
        }
        extern "C" fn ret_pair(a: u64, b: u64, x: f64, y: f64) -> Pair {
            Pair(a as f64 + x, b as f64 + y)
        }
        extern "C" fn shift_rect(_a: u64, _b: u64, r: GuestRect) -> GuestRect {
            GuestRect { x: r.x + 1.0, y: r.y + 2.0, w: r.w + 3.0, h: r.h + 4.0 }
        }
        assert_eq!(call_c_fp(std::hint::black_box(add_fp as *const () as usize), &[1, 2], &[3.0, 4.0]), 433);
        assert_eq!(call_c_for_f64(std::hint::black_box(ret_f64 as *const () as usize), &[10, 5], &[]), 15.5);
        assert_eq!(call_c_for_pair(std::hint::black_box(ret_pair as *const () as usize), &[2, 3], &[0.25, 0.75]), (2.25, 3.75));
        assert_eq!(
            call_c_rect_for_rect(std::hint::black_box(shift_rect as *const () as usize), &[0, 0], GuestRect { x: 1.0, y: 2.0, w: 3.0, h: 4.0 }),
            GuestRect { x: 2.0, y: 4.0, w: 6.0, h: 8.0 }
        );
    }
}
