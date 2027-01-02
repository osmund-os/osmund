//! Unified modular Apple ABI symbol table aggregating all thin Linux-native ABI & bridge crates,
//! plus direct native binding to ABI-compatible host Linux libraries (`libc++.so.1`, `libc++abi.so.1`,
//! `libz.so.1`, `libbz2.so.1.0`, `liblzma.so.5`, `libsqlite3.so.0`, `libxml2.so.16`, `libGL.so.1`,
//! `libEGL.so.1`, `libm.so.6`, and ABI-safe `libc.so.6` functions).

use obuntu_platform::{platform, LibHandle};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static UNIFIED_SYMS: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
static REVERSE_SYMS: OnceLock<HashMap<usize, &'static str>> = OnceLock::new();
static CORE_LIBS: OnceLock<Vec<LibHandle>> = OnceLock::new();
static CXX_LIBS: OnceLock<Vec<LibHandle>> = OnceLock::new();
static DYNAMIC_CACHE: OnceLock<Mutex<HashMap<String, Option<usize>>>> = OnceLock::new();
static CALLED_NONEMPTY: AtomicBool = AtomicBool::new(false);

/// Darwin functions whose struct/flag/handle ABI differs from Linux glibc and MUST NEVER
/// bypass `obuntu-abi-darwin` via raw `dlsym(libc.so.6)`. Sorted for O(log N) binary search.
const DARWIN_INCOMPATIBLE_LIBC: &[&str] = &[
    "accept", "bind", "clearerr", "clock_gettime", "closedir", "confstr", "connect",
    "dladdr", "dlclose", "dlerror", "dlopen", "dlsym",
    "fclose", "fcntl", "fdopen", "feof", "ferror", "fflush", "fgetc", "fgets", "fileno",
    "flockfile", "fopen", "fprintf", "fputc", "fputs", "fread", "freopen", "fscanf",
    "fseek", "fseeko", "fstat", "fstat64", "fstatat", "fstatfs", "fstatvfs", "ftell",
    "ftello", "ftrylockfile", "funlockfile", "fwrite", "getc", "getc_unlocked",
    "getpeername", "getsockname", "getsockopt", "ioctl", "listen", "lstat", "lstat64",
    "mmap", "open", "openat", "opendir",
    "posix_spawn", "posix_spawn_file_actions_addchdir_np", "posix_spawn_file_actions_addclose",
    "posix_spawn_file_actions_adddup2", "posix_spawn_file_actions_addfchdir_np",
    "posix_spawn_file_actions_addopen", "posix_spawn_file_actions_destroy",
    "posix_spawn_file_actions_init", "posix_spawnattr_destroy", "posix_spawnattr_getflags",
    "posix_spawnattr_getpgroup", "posix_spawnattr_getsigdefault", "posix_spawnattr_getsigmask",
    "posix_spawnattr_init", "posix_spawnattr_setflags", "posix_spawnattr_setpgroup",
    "posix_spawnattr_setsigdefault", "posix_spawnattr_setsigmask", "posix_spawnp",
    "pthread_cond_broadcast", "pthread_cond_destroy", "pthread_cond_init",
    "pthread_cond_signal", "pthread_cond_timedwait", "pthread_cond_wait", "pthread_create",
    "pthread_getspecific", "pthread_key_create", "pthread_key_delete",
    "pthread_mutex_destroy", "pthread_mutex_init", "pthread_mutex_lock",
    "pthread_mutex_trylock", "pthread_mutex_unlock", "pthread_once",
    "pthread_rwlock_destroy", "pthread_rwlock_init", "pthread_rwlock_rdlock",
    "pthread_rwlock_unlock", "pthread_rwlock_wrlock", "pthread_setname_np",
    "pthread_setspecific", "pthread_sigmask", "putc", "putc_unlocked",
    "readdir", "readdir_r", "rewind", "scandir", "setbuf", "setsockopt", "setvbuf",
    "sigaction", "siglongjmp", "signal", "sigprocmask", "sigsetjmp", "sigwait",
    "socket", "socketpair", "stat", "stat64", "statfs", "statvfs", "sysctl", "sysctlbyname",
    "uname", "ungetc", "vfprintf", "vfscanf",
];

fn core_libs() -> &'static [LibHandle] {
    CORE_LIBS.get_or_init(|| {
        let exec = &platform().exec;
        ["libc.so.6", "libm.so.6", "libz.so.1"]
            .into_iter()
            .filter_map(|name| exec.open_library(name, true).ok())
            .collect()
    })
}

fn cxx_libs() -> &'static [LibHandle] {
    CXX_LIBS.get_or_init(|| {
        let exec = &platform().exec;
        ["libc++.so.1", "libc++abi.so.1"]
            .into_iter()
            .filter_map(|name| exec.open_library(name, true).ok())
            .collect()
    })
}

fn lazy_lib(slot: &'static OnceLock<Option<LibHandle>>, name: &str) -> Option<LibHandle> {
    *slot.get_or_init(|| platform().exec.open_library(name, true).ok())
}

fn icu_libs() -> &'static [LibHandle] {
    static ICU_LIBS: OnceLock<Vec<LibHandle>> = OnceLock::new();
    ICU_LIBS.get_or_init(|| {
        let exec = &platform().exec;
        let Some(major) = icu_major() else { return Vec::new() };
        ["libicuuc", "libicui18n"]
            .into_iter()
            .filter_map(|lib| exec.open_library(&format!("{lib}.so.{major}"), true).ok())
            .collect()
    })
}

/// Fast filter for Itanium C++ symbols that can actually reside in `libc++.so.1` / `libc++abi.so.1`
/// (standard library `std::*` / `__cxxabiv1` RTTI / ABI operators / runtime helpers), skipping tens
/// of thousands of app-private C++ symbols (e.g. `_ZN7blender...`, `_ZN3pxr...`) without `dlsym`.
#[inline]
fn is_stdlib_cxx_symbol(name: &str) -> bool {
    name.starts_with("_ZNSt")
        || name.starts_with("_ZNKSt")
        || name.starts_with("_ZTVNSt")
        || name.starts_with("_ZTINSt")
        || name.starts_with("_ZTSNSt")
        || name.starts_with("_ZTTNSt")
        || name.starts_with("_ZTCNSt")
        || name.starts_with("_ZTVSt")
        || name.starts_with("_ZTISt")
        || name.starts_with("_ZTSSt")
        || name.starts_with("_ZTTSt")
        || name.starts_with("_ZTCSt")
        || name.starts_with("_ZTVN10__cxxabiv1")
        || name.starts_with("_ZTIN10__cxxabiv1")
        || name.starts_with("_ZTSN10__cxxabiv1")
        || name.starts_with("_ZN10__cxxabiv1")
        || name.starts_with("_ZThn")
        || name.starts_with("_ZTv")
        || name.starts_with("_ZGV")
        || name.starts_with("_ZSt")
        || name.starts_with("_Znw")
        || name.starts_with("_Zna")
        || name.starts_with("_Zdl")
        || name.starts_with("_Zda")
        || (name.starts_with("_ZTI") && name.len() <= 8)
        || (name.starts_with("_ZTS") && name.len() <= 8)
        || (name.starts_with("_ZTV") && name.len() <= 16)
        || name.starts_with("__cxa_")
        || name.starts_with("__gxx_")
        || name == "__dynamic_cast"
}

fn lookup_libgcc_s(name: &str) -> Option<usize> {
    static LIBGCC_S: OnceLock<Option<LibHandle>> = OnceLock::new();
    lazy_lib(&LIBGCC_S, "libgcc_s.so.1").and_then(|h| platform().exec.get_symbol(h, name))
}

/// Route a C symbol name directly to the optional host library that owns its prefix (loaded
/// lazily on first demand so apps never pay `dlopen` cost or RSS for libraries they don't import).
fn lookup_prefixed_optional_lib(name: &str) -> Option<usize> {
    let exec = &platform().exec;
    static LIBBZ2: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBLZMA: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBSQLITE3: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBXML2: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBCURL: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBSSL: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBCRYPTO: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBEXPAT: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBGL: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBEGL: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBOPENAL: OnceLock<Option<LibHandle>> = OnceLock::new();
    static LIBCUPS: OnceLock<Option<LibHandle>> = OnceLock::new();

    if name.starts_with("_Unwind_") {
        return lookup_libgcc_s(name);
    }

    if name.starts_with("sqlite3") {
        return lazy_lib(&LIBSQLITE3, "libsqlite3.so.0").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("curl_") {
        return lazy_lib(&LIBCURL, "libcurl.so.4").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("BZ2_") {
        return lazy_lib(&LIBBZ2, "libbz2.so.1.0").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("lzma_") {
        return lazy_lib(&LIBLZMA, "liblzma.so.5").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("XML_") {
        return lazy_lib(&LIBEXPAT, "libexpat.so.1").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("xml") || name.starts_with("html") || name.starts_with("xslt") {
        return lazy_lib(&LIBXML2, "libxml2.so.16").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("gl") && name.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase) {
        return lazy_lib(&LIBGL, "libGL.so.1")
            .and_then(|h| exec.get_symbol(h, name))
            .or_else(|| obuntu_bridge_appkit::opengl::function(name));
    }
    if name.starts_with("egl") && name.as_bytes().get(3).is_some_and(u8::is_ascii_uppercase) {
        return lazy_lib(&LIBEGL, "libEGL.so.1").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("al") && name.as_bytes().get(2).is_some_and(|b| b.is_ascii_uppercase() || *b == b'c') {
        return lazy_lib(&LIBOPENAL, "libopenal.so.1").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("cups") || name.starts_with("ipp") || name.starts_with("ppd") || name.starts_with("http") {
        if let Some(a) = lazy_lib(&LIBCUPS, "libcups.so.2").and_then(|h| exec.get_symbol(h, name)) {
            return Some(a);
        }
    }
    if name.starts_with("SSL_") || name.starts_with("TLS_") || name.starts_with("DTLS_") {
        return lazy_lib(&LIBSSL, "libssl.so.3").and_then(|h| exec.get_symbol(h, name));
    }
    if name.starts_with("EVP_")
        || name.starts_with("BIO_")
        || name.starts_with("X509_")
        || name.starts_with("RSA_")
        || name.starts_with("EC_")
        || name.starts_with("ECDSA_")
        || name.starts_with("SHA")
        || name.starts_with("AES_")
        || name.starts_with("BN_")
        || name.starts_with("CRYPTO_")
        || name.starts_with("ERR_")
        || name.starts_with("PEM_")
        || name.starts_with("PKCS")
        || name.starts_with("ASN1_")
        || name.starts_with("OBJ_")
        || name.starts_with("OPENSSL_")
        || name.starts_with("HMAC")
        || name.starts_with("RAND_")
        || name.starts_with("MD5")
        || name.starts_with("i2d_")
        || name.starts_with("d2i_")
        || name.starts_with("sk_")
    {
        return lazy_lib(&LIBCRYPTO, "libcrypto.so.3").and_then(|h| exec.get_symbol(h, name));
    }
    None
}

/// Build or fetch the process-wide modular ABI symbol table.
pub fn symbol_table() -> &'static HashMap<&'static str, usize> {
    UNIFIED_SYMS.get_or_init(|| {
        let mut syms = HashMap::with_capacity(20_000);
        let (cf_base, cf_ext) = obuntu_abi_darwin::sysctl::cf_isa_addrs();
        obuntu_abi_objc::runtime::register_cf_isa(cf_base, cf_ext);
        obuntu_abi_objc::runtime::register_cf_const_str_isa(
            obuntu_abi_darwin::cf_extra::cf_const_string_isa_addr(),
        );
        obuntu_abi_darwin::register_symbols(&mut syms);
        obuntu_abi_objc::register_symbols(&mut syms);
        obuntu_abi_foundation::register_symbols(&mut syms);
        obuntu_abi_swift::register_symbols(&mut syms);
        obuntu_abi_accelerate::register_symbols(&mut syms);
        obuntu_bridge_wayland::register_symbols(&mut syms);
        obuntu_bridge_cg::register_symbols(&mut syms);
        obuntu_bridge_appkit::register_symbols(&mut syms);
        obuntu_bridge_gpu::register_symbols(&mut syms);
        obuntu_bridge_audio::register_symbols(&mut syms);
        obuntu_bridge_media::register_symbols(&mut syms);
        obuntu_bridge_webkit::register_symbols(&mut syms);
        obuntu_bridge_security::register_symbols(&mut syms);
        obuntu_bridge_desktop::register_symbols(&mut syms);
        obuntu_bridge_hid::register_symbols(&mut syms);
        obuntu_bridge_coreimage::register_symbols(&mut syms);
        obuntu_bridge_nearby::register_symbols(&mut syms);
        obuntu_bridge_print::register_symbols(&mut syms);
        obuntu_bridge_swiftui::register_symbols(&mut syms);
        obuntu_bridge_uikit::register_symbols(&mut syms);
        syms.insert("__NSGetExecutablePath", crate::linker::dyld_ns_get_executable_path as *const () as usize);
        syms.insert("__NSGetMachExecuteHeader", crate::linker::dyld_ns_get_mach_execute_header as *const () as usize);
        syms.insert("__dyld_is_objc_constant", crate::linker::dyld_is_objc_constant as *const () as usize);
        syms.insert("_objc_addLoadImageFunc", crate::linker::objc_add_load_image_func as *const () as usize);
        syms.insert("__dyld_image_count", crate::linker::dyld_image_count as *const () as usize);
        syms.insert("__dyld_get_image_name", crate::linker::dyld_get_image_name as *const () as usize);
        syms.insert("__dyld_get_image_header", crate::linker::dyld_get_image_header as *const () as usize);
        syms.insert("__dyld_get_image_vmaddr_slide", crate::linker::dyld_get_image_vmaddr_slide as *const () as usize);
        syms.insert("__dyld_register_func_for_add_image", crate::linker::dyld_register_func_for_add_image as *const () as usize);
        syms.insert("__dyld_register_func_for_remove_image", crate::linker::dyld_register_func_for_remove_image as *const () as usize);
        syms.insert("_dlopen", darwin_dlopen as *const () as usize);
        syms.insert("_dlsym", darwin_dlsym as *const () as usize);
        syms.insert("_CFBundleGetFunctionPointerForName", function_in_bundle as *const () as usize);
        syms.insert("_CFBundleGetDataPointerForName", function_in_bundle as *const () as usize);
        syms.insert("_dlclose", darwin_dlclose as *const () as usize);
        syms.insert("_dladdr", darwin_dladdr as *const () as usize);
        obuntu_abi_darwin::cf_fd::set_symbol_finder(|name| CString::new(name).map_or(0, |n| darwin_dlsym_inner(DARWIN_DL_MAIN_HANDLE as *mut c_void, n.as_ptr()) as usize));
        syms.insert("_dlerror", darwin_dlerror as *const () as usize);
        syms.insert(
            "_$s6AppKit17NSApplicationMainys5Int32VAD_SpySpys4Int8VGSgGtF",
            obuntu_bridge_appkit::app::ns_application_main as *const () as usize,
        );
        syms.insert(
            "_$ss11CommandLineO4argcs5Int32VvgZ",
            crate::linker::swift_command_line_argc as *const () as usize,
        );
        syms.insert(
            "_$ss11CommandLineO10unsafeArgvSpySpys4Int8VGSgGvgZ",
            crate::linker::swift_command_line_unsafe_argv as *const () as usize,
        );
        if std::env::var_os("OBUNTU_MAC_TRACE_EXCEPTIONS").is_some() {
            syms.insert("___cxa_throw", traced_cxa_throw as *const () as usize);
        }
        syms
    })
}

/// Reverse lookup from a host ABI function/global address back to its Darwin symbol name.
pub fn symbol_name_for_addr(addr: usize) -> Option<&'static str> {
    if addr == 0 {
        return None;
    }
    let rev = REVERSE_SYMS.get_or_init(|| {
        let mut m = HashMap::with_capacity(symbol_table().len());
        for (&name, &a) in symbol_table() {
            m.entry(a).or_insert(name);
        }
        m
    });
    rev.get(&addr).copied()
}

/// Major version of the host's ICU (`libicuuc.so.<major>`), found by probing common versions first.
fn icu_major() -> Option<u32> {
    static MAJOR: OnceLock<Option<u32>> = OnceLock::new();
    *MAJOR.get_or_init(|| {
        let exec = &platform().exec;
        const COMMON: &[u32] = &[78, 76, 74, 72, 70, 77, 75, 73, 71];
        COMMON
            .iter()
            .copied()
            .chain((60..=120).rev())
            .find(|m| exec.open_library(&format!("libicuuc.so.{m}"), true).is_ok())
    })
}

/// ICU C API names (`u_charDirection`, `ucol_open`, `ubrk_next`, ...). Linux ICU exports them
/// with a version suffix (`u_charDirection_78`), Apple's libicucore without one.
fn is_icu_c_api(name: &str) -> bool {
    let Some((prefix, rest)) = name.split_once('_') else { return false };
    !rest.is_empty()
        && prefix.starts_with('u')
        && prefix.len() <= 9
        && prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Allocator entry points resolved in the global scope (`RTLD_DEFAULT`) instead of libc's handle.
const INTERPOSABLE_ALLOCATOR: &[&str] = &[
    "malloc", "calloc", "realloc", "free", "reallocf", "valloc", "aligned_alloc", "posix_memalign",
    "malloc_usable_size", "strdup", "strndup",
];

fn resolve_via_host_so(darwin_base: &str) -> Option<usize> {
    // Mach-O C/C++ symbols carry one extra leading underscore compared to Linux ELF.
    let linux_name = darwin_base.strip_prefix('_').unwrap_or(darwin_base);
    if linux_name.is_empty() || linux_name.starts_with("$s") || linux_name.starts_with("OBJC_") {
        return None;
    }
    if DARWIN_INCOMPATIBLE_LIBC.binary_search(&linux_name).is_ok() {
        return None;
    }
    let exec = &platform().exec;
    // Fast-path Itanium C++ mangled symbols: only probe libc++/libc++abi, and skip
    // app-private C++ namespaces (e.g. `_ZN7blender...`) that cannot live in libc++.
    if linux_name.starts_with("_Z")
        || linux_name.starts_with("__cxa_")
        || linux_name.starts_with("__gxx_")
        || linux_name == "__dynamic_cast"
    {
        if !is_stdlib_cxx_symbol(linux_name) {
            return None;
        }
        return cxx_libs().iter().find_map(|&h| exec.get_symbol(h, linux_name));
    }
    if INTERPOSABLE_ALLOCATOR.contains(&linux_name) {
        // The process-global definition, so an LD_PRELOAD allocator (jemalloc, mimalloc,
        // sanitizers) serves guest and host frees alike.
        if let Some(addr) = exec.get_symbol(LibHandle::NULL, linux_name) {
            return Some(addr);
        }
    }
    if let Some(addr) = lookup_prefixed_optional_lib(linux_name) {
        return Some(addr);
    }
    if let Some(addr) = core_libs().iter().find_map(|&h| exec.get_symbol(h, linux_name)) {
        return Some(addr);
    }
    if linux_name.starts_with("__") {
        if let Some(addr) = lookup_libgcc_s(linux_name) {
            return Some(addr);
        }
    }
    if is_icu_c_api(linux_name) {
        if let Some(major) = icu_major() {
            let versioned = format!("{linux_name}_{major}");
            if let Some(addr) = icu_libs().iter().find_map(|&h| exec.get_symbol(h, &versioned)) {
                return Some(addr);
            }
        }
    }
    crate::terminal::find(linux_name)
}

/// Lazy local handles for host BLAS/LAPACK (`libblas.so.3` / `liblapack.so.3`), used only
/// when an app imports macOS Accelerate `$NEWLAPACK` LP64 routines (e.g. Blender/NumPy).
fn resolve_newlapack(raw: &str) -> Option<usize> {
    let base = raw.strip_suffix("$NEWLAPACK")?;
    let linux_name = base.strip_prefix('_').unwrap_or(base);
    if linux_name.is_empty() {
        return None;
    }
    static BLAS_LAPACK: OnceLock<Vec<LibHandle>> = OnceLock::new();
    let libs = BLAS_LAPACK.get_or_init(|| {
        let p = platform();
        ["libblas.so.3", "liblapack.so.3"]
            .into_iter()
            .filter_map(|name| p.exec.open_library(name, false).ok())
            .collect()
    });
    let p = platform();
    let try_sym = |sym: &str| -> Option<usize> {
        libs.iter().find_map(|&h| p.exec.get_symbol(h, sym))
    };
    try_sym(linux_name).or_else(|| try_sym(&format!("{linux_name}_")))
}

/// Lazy local handles for BSD `dbm_*` (`libgdbm_compat.so.4`) and Kerberos GSS-API
/// (`libgssapi_krb5.so.2`), queried only when an app imports those prefixes.
fn resolve_extra_host_so(darwin_base: &str) -> Option<usize> {
    let linux_name = darwin_base.strip_prefix('_').unwrap_or(darwin_base);
    let lib_name = if linux_name.starts_with("dbm_") {
        "libgdbm_compat.so.4"
    } else if linux_name.starts_with("__gss_") || linux_name.starts_with("gss_") {
        "libgssapi_krb5.so.2"
    } else {
        return None;
    };
    static GDBM: OnceLock<Option<LibHandle>> = OnceLock::new();
    static GSS: OnceLock<Option<LibHandle>> = OnceLock::new();
    let slot = if linux_name.starts_with("dbm_") { &GDBM } else { &GSS };
    let h = (*slot.get_or_init(|| platform().exec.open_library(lib_name, false).ok()))?;
    platform().exec.get_symbol(h, linux_name)
}

/// Resolve an imported Mach-O symbol name across:
/// 1. Our modular Darwin/ObjC/Foundation/Swift/Bridge ABI crates (priority #1)
/// 2. Live Objective-C class registry (`_OBJC_CLASS_$_*` / `_OBJC_METACLASS_$_*`)
/// 3. Direct host Linux native libraries (`libc++.so.1`, `libc++abi.so.1`, `libz`, `libsqlite3`, `libGL`, `libm`, safe `libc`)
pub fn resolve_symbol(raw: &str) -> Option<usize> {
    if crate::arm64_nest::any_image() {
        if let Some(f) = crate::arm64_unwind::symbol(raw).or_else(|| crate::arm64_jit::symbol(raw)).or_else(|| crate::arm64_cxx::symbol(raw)).or_else(|| obuntu_abi_darwin::fenv::arm64_symbol(raw)) {
            return Some(f);
        }
    }
    let table = symbol_table();
    if let Some(&addr) = table.get(raw) {
        return Some(addr);
    }
    if let Some(addr) = obuntu_bridge_swiftui::resolve_dynamic_symbol(raw) {
        return Some(addr);
    }
    // Strip Darwin versioned suffixes like `_open$NOCANCEL`, `_stat$INODE64`, `_fopen$DARWIN_EXTSN`
    let base = raw.split_once('$').map(|(b, _)| b).unwrap_or(raw);
    if base != raw {
        if let Some(&addr) = table.get(base) {
            return Some(addr);
        }
    }
    // Not from `__exit` to `_exit`: those are C's `_exit` and `exit`.
    if let Some(stripped) = base.strip_prefix('_').filter(|s| !s.starts_with('_')) {
        if let Some(&addr) = table.get(stripped) {
            return Some(addr);
        }
    }

    // Objective-C exception type infos for runtime-provided classes (`@catch (NSException *e)`)
    if let Some(cls_name) = raw.strip_prefix("_OBJC_EHTYPE_$_") {
        return Some(obuntu_abi_objc::exceptions::ehtype_for(Some(cls_name)));
    }
    if raw == "_OBJC_EHTYPE_id" {
        return Some(obuntu_abi_objc::exceptions::ehtype_for(None));
    }

    // Check live ObjC class registry for dynamically registered classes
    if let Some(cls_name) = raw.strip_prefix("_OBJC_CLASS_$_") {
        if let Ok(cname) = CString::new(cls_name) {
            let cls = obuntu_abi_objc::runtime::objc_getClass(cname.as_ptr());
            if !cls.is_null() {
                return Some(cls as usize);
            }
        }
    }
    if let Some(cls_name) = raw.strip_prefix("_OBJC_METACLASS_$_") {
        if let Ok(cname) = CString::new(cls_name) {
            let meta = obuntu_abi_objc::runtime::objc_getMetaClass(cname.as_ptr());
            if !meta.is_null() {
                return Some(meta as usize);
            }
        }
    }

    // Swift type and protocol descriptors of frameworks this runtime does not implement as
    // code still name their types: bind them to descriptors that carry that name, so type
    // names referring to them resolve to whatever metadata the runtime has for the type.
    if raw.starts_with("_$s") {
        return obuntu_bridge_swiftui::resolve_symbol(raw)
            .or_else(|| obuntu_abi_swift::metadata::named_descriptor_for_symbol(raw));
    }

    let cache = DYNAMIC_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&cached) = cache.lock().unwrap().get(raw) {
        return cached;
    }
    let resolved = resolve_newlapack(raw)
        .or_else(|| resolve_via_host_so(base))
        .or_else(|| resolve_extra_host_so(base))
        .or_else(|| if is_called(raw) { None } else { crate::constants::known(base.strip_prefix('_').unwrap_or(base)).or_else(|| synthesize_apple_const_nsstring(base)) });
    cache.lock().unwrap().insert(raw.to_owned(), resolved);
    resolved
}

/// What the programs loaded so far call as functions, by their own tables of calls.
fn called() -> &'static Mutex<std::collections::HashSet<String>> {
    static CALLED: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    CALLED.get_or_init(Default::default)
}

/// Tells the resolver which imports a program calls: one nobody implements is missing then,
/// however much its name looks like a constant's.
pub fn note_called<'a>(names: impl Iterator<Item = &'a str>) {
    let mut all = called().lock().unwrap();
    let mut cache = DYNAMIC_CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    for n in names {
        if !all.contains(n) {
            all.insert(n.to_owned());
            cache.remove(n);
            CALLED_NONEMPTY.store(true, Ordering::Release);
        }
    }
}

fn is_called(raw: &str) -> bool {
    CALLED_NONEMPTY.load(Ordering::Acquire) && called().lock().unwrap().contains(raw)
}

/// Whether the only thing known of a constant is its name.
pub fn is_guessed(raw: &str) -> bool {
    resolve_symbol(raw).is_some_and(|a| guessed().lock().unwrap().contains(&a))
}

fn guessed() -> &'static Mutex<std::collections::HashSet<usize>> {
    static GUESSED: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new();
    GUESSED.get_or_init(Default::default)
}

/// Synthesize a real static `NSString*` global cell for standard Apple SDK string constant symbols
/// (`NS*Notification`, `NS*Key`, `NS*Mode`, `AV*Key`, `kCF*`, `kCG*`, `kSec*`, `kUT*`, etc.) so
/// indirect GOT dereferences (`mov (%rax), %rdx`) always yield a valid, immutable `NSString`.
fn synthesize_apple_const_nsstring(raw: &str) -> Option<usize> {
    let name = raw.strip_prefix('_')?;
    let is_const_str = (name.starts_with("NS")
        && (name.ends_with("Notification")
            || name.ends_with("Key")
            || name.ends_with("Mode")
            || name.ends_with("Domain")
            || name.ends_with("Name")
            || name.ends_with("Type")
            || name.ends_with("Role")
            || name.ends_with("Subrole")
            || name.ends_with("Attribute")
            || name.ends_with("AttributeName")
            || name.ends_with("Exception")
            || name.ends_with("Pboard")
            || name.ends_with("PboardType")
            || name.ends_with("Option")
            || name.ends_with("Code")
            || name.ends_with("Identifier")
            || name.ends_with("Factor")
            || name.starts_with("NSAppearanceName")
            || name.starts_with("NSPasteboardType")
            || name.starts_with("NSPasteboardName")
            || name.starts_with("NSImageName")
            || name.starts_with("NSFontTextStyle")
            || name.starts_with("NSLocale")
            || name.starts_with("NSFile")
            || name.starts_with("NSProgress")
            || name.starts_with("NSRunLoop")
            || name.starts_with("NSDefaultRunLoop")
            || name.starts_with("NSAccessibility")
            || name.starts_with("NSColorSpace")
            || name.starts_with("NSDevice")
            || name.starts_with("NSPrint")
            || name.starts_with("NSURL")))
        || (name.starts_with("AX") && (name.ends_with("Notification") || name.ends_with("Attribute") || name.ends_with("Key")))
        || name.starts_with("MPMediaItemProperty")
        || name.starts_with("MPNowPlayingInfoProperty")
        || (name.starts_with("CB") && name.ends_with("Key"))
        || name.starts_with("ASAuthorization")
        || name.starts_with("ASWebAuthentication")
        || name.starts_with("CSSearchableItem")
        || name.starts_with("UNNotification")
        || name.starts_with("SCStreamFrameInfo")
        || name.starts_with("UTType")
        || (name.starts_with("AV")
            && (name.ends_with("Notification")
                || name.ends_with("Key")
                || name.starts_with("AVFileType")
                || name.starts_with("AVMediaType")
                || name.starts_with("AVVideo")
                || name.starts_with("AVAudio")))
        || (name.starts_with("kCF")
            || name.starts_with("kCG")
            || name.starts_with("kCT")
            || name.starts_with("kCV")
            || name.starts_with("kCM")
            || name.starts_with("kSC")
            || name.starts_with("kLS")
            || name.starts_with("kMD")
            || name.starts_with("kMA")
            || name.starts_with("kMIDI")
            || name.starts_with("kSec")
            || name.starts_with("kUT")
            || name.starts_with("kCA"))
            && !name.contains("Allocator")
            && !name.contains("CallBacks");
    let is_explicit_k_const = (name.starts_with('k')
        && name.as_bytes().get(1).is_some_and(|b| b.is_ascii_uppercase()))
        || name.ends_with("Notification")
        || name.ends_with("AttributeName")
        || name.ends_with("PboardType");
    let is_fn_like = !is_explicit_k_const
        && (matches!(
            name,
            "NSUserName"
                | "NSFullUserName"
                | "NSHomeDirectory"
                | "NSHomeDirectoryForUser"
                | "NSTemporaryDirectory"
                | "NSOpenStepRootDirectory"
                | "NSGetSizeAndAlignment"
                | "NSPageSize"
                | "NSLogPageSize"
                | "NSRoundUpToMultipleOfPageSize"
                | "NSRoundDownToMultipleOfPageSize"
                | "NSRealMemoryAvailable"
                | "NSAllocateMemoryPages"
                | "NSDeallocateMemoryPages"
        ) || name.contains("Create")
            || name.contains("Copy")
            || name.contains("Post")
            || name.contains("Register")
            || name.contains("Unregister")
            || name.contains("Unignored")
            || name.contains("FromString")
            || name.contains("StringFrom")
            || name.contains("Equal")
            || name.contains("Intersects"));
    if !is_const_str || is_fn_like {
        return None;
    }
    let ns = obuntu_abi_foundation::strings::nsstring_from_str(name) as usize;
    let cell: &'static usize = Box::leak(Box::new(ns));
    let cell_addr = (cell as *const usize) as usize;
    guessed().lock().unwrap().insert(cell_addr);
    crate::diag::tag_address(cell_addr, format!("synthesized_const_nsstring_cell:{name}"));
    crate::diag::tag_address(ns, format!("synthesized_const_nsstring:{name}"));
    Some(cell_addr)
}

// --- Darwin dyld `dlopen`/`dlsym`/`dlclose`/`dladdr`/`dlerror` ---

const DARWIN_DL_MAIN_HANDLE: usize = 0x4f42_444c_0000_0001;

pub extern "C" fn darwin_dlopen(path: *const c_char, mode: c_int) -> *mut c_void {
    let r = darwin_dlopen_inner(path, mode);
    if std::env::var_os("OBUNTU_MAC_TRACE_DLSYM").is_some() {
        let name = if path.is_null() { "(null)".into() } else { unsafe { std::ffi::CStr::from_ptr(path).to_string_lossy() } };
        eprintln!("[dlopen] {name} -> {r:p}");
    }
    r
}

/// macOS system libraries under `/usr/lib` that the runtime implements; their symbols
/// resolve through the process-wide table.
const SYSTEM_DYLIBS: &[&str] = &[
    "libSystem", "libc++", "libc++abi", "libobjc", "libz", "libbz2", "libiconv", "libcharset", "libxml2",
    "libxslt", "libsqlite3", "libcompression", "libresolv", "libncurses", "libedit", "libcurl", "libbsm",
    "libutil", "libdl", "libm", "libpthread", "libc.", "libicucore", "libarchive", "liblzma", "libexpat",
    "libffi", "libnetwork", "libMobileGestalt", "libsandbox", "libswift", "libcups", "libpam",
    "libapple_nghttp2", "libboringssl", "libcoretls", "libDiagnosticMessagesClient", "libenergytrace",
];

fn is_system_library(path: &str) -> bool {
    if path.starts_with("/System/Library/Frameworks/") || path.starts_with("/System/Library/PrivateFrameworks/") {
        return true;
    }
    let name = path.strip_prefix("/usr/lib/").or_else(|| path.strip_prefix("/usr/lib/swift/"));
    name.is_some_and(|n| SYSTEM_DYLIBS.iter().any(|p| n.starts_with(p)))
}

fn set_dlerror(msg: String) {
    if let Ok(c) = std::ffi::CString::new(msg) {
        DLERROR.with(|e| *e.borrow_mut() = Some(c));
    }
}

thread_local! {
    static DLERROR: std::cell::RefCell<Option<std::ffi::CString>> = const { std::cell::RefCell::new(None) };
}

fn darwin_dlopen_inner(path: *const c_char, mode: c_int) -> *mut c_void {
    if path.is_null() {
        return DARWIN_DL_MAIN_HANDLE as *mut c_void;
    }
    let s = unsafe { std::ffi::CStr::from_ptr(path).to_string_lossy() };
    if is_system_library(&s) {
        return DARWIN_DL_MAIN_HANDLE as *mut c_void;
    }
    let p = std::path::Path::new(s.as_ref());
    const ONLY_IF_LOADED: c_int = 0x10;
    if mode & ONLY_IF_LOADED != 0 && !crate::linker::is_loaded(p) {
        set_dlerror(format!("dlopen({s}, {mode}): image not already loaded"));
        return std::ptr::null_mut();
    }
    if p.is_file() {
        if let Some(handle) = crate::linker::dlopen_macho_image(p) {
            return handle as *mut c_void;
        }
        set_dlerror(format!("dlopen({s}, {mode}): not a loadable Mach-O image"));
        return std::ptr::null_mut();
    }
    // A bare `libfoo.dylib` searches the same places dyld does for a leaf name: the
    // main executable's directory and its Frameworks folder.
    if !s.contains('/') {
        if let Some(main) = crate::linker::main_executable_dir() {
            for dir in [main.clone(), main.join("../Frameworks")] {
                let cand = dir.join(s.as_ref());
                if cand.is_file() {
                    if let Some(handle) = crate::linker::dlopen_macho_image(&cand) {
                        return handle as *mut c_void;
                    }
                }
            }
        }
    }
    set_dlerror(format!("dlopen({s}, {mode}): image not found"));
    std::ptr::null_mut()
}

/// A function or variable by its name, wherever it is.
extern "C" fn function_in_bundle(_bundle: *const c_void, name: *const c_void) -> *mut c_void {
    let name = obuntu_abi_darwin::cf_extra::cf_string_to_rust(name).and_then(|n| CString::new(n).ok());
    name.map_or(std::ptr::null_mut(), |n| darwin_dlsym(DARWIN_DL_MAIN_HANDLE as *mut c_void, n.as_ptr()))
}
/// `dlsym`; `OBUNTU_MAC_TRACE_DLSYM` logs every lookup and its result.
pub extern "C-unwind" fn darwin_dlsym(handle: *mut c_void, sym: *const c_char) -> *mut c_void {
    let r = darwin_dlsym_inner(handle, sym);
    if std::env::var_os("OBUNTU_MAC_TRACE_DLSYM").is_some() && !sym.is_null() {
        let name = unsafe { std::ffi::CStr::from_ptr(sym).to_string_lossy() };
        eprintln!("[dlsym] {handle:p} {name} -> {r:p}");
    }
    r
}

fn darwin_dlsym_inner(handle: *mut c_void, sym: *const c_char) -> *mut c_void {
    if sym.is_null() {
        return std::ptr::null_mut();
    }
    let name = unsafe { std::ffi::CStr::from_ptr(sym).to_string_lossy() };
    let h = handle as usize;
    // Darwin `RTLD_NEXT` ((void*)-1): skip guest interposer exports and resolve directly from host ABI/.so!
    if h == usize::MAX {
        let prefixed = format!("_{name}");
        if let Some(addr) = resolve_symbol(&prefixed).or_else(|| resolve_symbol(&name)) {
            return addr as *mut c_void;
        }
        return std::ptr::null_mut();
    }
    if let Some(addr) = crate::linker::dlsym_macho_handle(h, &name) {
        return addr as *mut c_void;
    }
    let prefixed = format!("_{name}");
    if let Some(addr) = resolve_symbol(&prefixed).or_else(|| resolve_symbol(&name)) {
        return addr as *mut c_void;
    }
    // Every handle is one of `darwin_dlopen`'s, none of which mean anything to the host.
    set_dlerror(format!("dlsym({handle:p}, {name}): symbol not found"));
    std::ptr::null_mut()
}

pub extern "C" fn darwin_dlclose(_handle: *mut c_void) -> c_int {
    0
}

#[repr(C)]
pub struct DarwinDlInfo {
    pub dli_fname: *const c_char,
    pub dli_fbase: *mut c_void,
    pub dli_sname: *const c_char,
    pub dli_saddr: *mut c_void,
}

#[repr(C)]
pub(crate) struct HostDlInfo {
    fname: *const c_char,
    fbase: *mut c_void,
    pub(crate) sname: *const c_char,
    pub(crate) saddr: *mut c_void,
}
impl HostDlInfo {
    /// What a system library has at an address.
    pub(crate) fn at(addr: *const c_void) -> Option<HostDlInfo> {
        extern "C" {
            #[link_name = "dladdr"]
            fn host_dladdr(addr: *const c_void, info: *mut HostDlInfo) -> c_int;
        }
        let mut h = HostDlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
        (unsafe { host_dladdr(addr, &mut h) } != 0).then_some(h)
    }
}

/// `dladdr`: guest code reports its Mach-O image; addresses in the runtime itself (the
/// libSystem/framework implementations) report the system library they stand in for.
pub extern "C" fn darwin_dladdr(addr: *const c_void, info: *mut DarwinDlInfo) -> c_int {
    if addr.is_null() || info.is_null() {
        return 0;
    }
    if let Some((fname, base, sname, saddr)) = crate::linker::guest_dladdr(addr as usize) {
        unsafe {
            (*info).dli_fname = fname;
            (*info).dli_fbase = base as *mut c_void;
            (*info).dli_sname = sname;
            (*info).dli_saddr = saddr as *mut c_void;
        }
        return 1;
    }
    let Some(h) = HostDlInfo::at(addr) else { return 0 };
    unsafe {
        (*info).dli_fname = b"/usr/lib/libSystem.B.dylib\0".as_ptr() as *const c_char;
        (*info).dli_fbase = h.fbase;
        (*info).dli_sname = h.sname;
        (*info).dli_saddr = h.saddr;
    }
    1
}

/// `dlerror`: the last failure on this thread, cleared once read.
pub extern "C" fn darwin_dlerror() -> *const c_char {
    static KEEP: std::sync::Mutex<Vec<std::ffi::CString>> = std::sync::Mutex::new(Vec::new());
    match DLERROR.with(|e| e.borrow_mut().take()) {
        Some(c) => {
            let p = c.as_ptr();
            let mut k = KEEP.lock().unwrap();
            if k.len() > 16 {
                k.remove(0);
            }
            k.push(c);
            p
        }
        None => std::ptr::null(),
    }
}

pub extern "C" fn traced_cxa_throw(exc: *mut c_void, tinfo: *mut c_void, dtor: *mut c_void) -> ! {
    let mut rbp: u64;
    unsafe { std::arch::asm!("mov {}, rbp", out(reg) rbp, options(nomem, nostack)); }
    let tname = if !tinfo.is_null() {
        let p = unsafe { *((tinfo as usize + 8) as *const *const c_char) };
        if !p.is_null() { unsafe { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() } } else { "?".into() }
    } else {
        "?".into()
    };
    crate::linker::dump_guest_frames(&format!("__cxa_throw({tname})"), rbp);
    if tname.contains("system_error") && !exc.is_null() {
        // libc++ std::system_error: { vptr, __libcpp_refstring (char*), error_code { int, category* } }
        let what = unsafe { *((exc as usize + 8) as *const *const c_char) };
        let code = unsafe { *((exc as usize + 16) as *const i32) };
        let msg = if what.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(what) }.to_string_lossy().into_owned() };
        eprintln!("[obuntu-mac-aot]   system_error code={code}: {msg}");
    }
    extern "C" {
        fn backtrace(buf: *mut *mut c_void, size: c_int) -> c_int;
    }
    let mut frames = [std::ptr::null_mut::<c_void>(); 24];
    let n = unsafe { backtrace(frames.as_mut_ptr(), frames.len() as c_int) };
    for (i, pc) in frames.iter().take(n.max(0) as usize).enumerate() {
        eprintln!("[obuntu-mac-aot]   #{i} {}", crate::linker::describe_pc(*pc as u64));
    }
    let real = resolve_via_host_so("___cxa_throw").expect("host __cxa_throw");
    let f: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> ! = unsafe { std::mem::transmute(real) };
    f(exc, tinfo, dtor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darwin_incompatible_libc_is_sorted_and_cxx_filter_matches_stdlib() {
        for w in DARWIN_INCOMPATIBLE_LIBC.windows(2) {
            assert!(w[0] < w[1], "DARWIN_INCOMPATIBLE_LIBC must be strictly sorted: {} >= {}", w[0], w[1]);
        }
        assert!(is_stdlib_cxx_symbol("_ZNSt3__112basic_stringIcNS_11char_traitsIcEENS_9allocatorIcEEEC1Ev"));
        assert!(is_stdlib_cxx_symbol("_ZTISt11range_error"));
        assert!(is_stdlib_cxx_symbol("_ZTVSt13runtime_error"));
        assert!(is_stdlib_cxx_symbol("_ZTVN10__cxxabiv120__si_class_type_infoE"));
        assert!(is_stdlib_cxx_symbol("__cxa_throw"));
        assert!(is_stdlib_cxx_symbol("__dynamic_cast"));
        assert!(!is_stdlib_cxx_symbol("_ZN7blender3gpu12GLContext10activateEv"));
        assert!(!is_stdlib_cxx_symbol("_ZN3pxr10pxrInternal10UsdStage4OpenEv"));
    }

    #[test]
    fn icu_and_cups_resolve_to_working_host_functions() {
        assert!(is_icu_c_api("u_charDirection") && is_icu_c_api("ucol_open") && is_icu_c_api("ubrk_next"));
        assert!(!is_icu_c_api("uname") && !is_icu_c_api("strlen") && !is_icu_c_api("u_"));
        if icu_major().is_some() {
            let dir = resolve_symbol("_u_charDirection").expect("ICU u_charDirection");
            let f: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(dir) };
            assert_eq!(f('A' as i32), 0, "U_LEFT_TO_RIGHT");
            assert_eq!(f(0x05D0), 1, "U_RIGHT_TO_LEFT (Hebrew alef)");
        }
        if let Some(server) = resolve_symbol("_cupsServer") {
            let f: extern "C" fn() -> *const c_char = unsafe { std::mem::transmute(server) };
            assert!(!f().is_null());
        }
        if let Some(ddot) = resolve_symbol("_cblas_ddot$NEWLAPACK") {
            let f: extern "C" fn(i32, *const f64, i32, *const f64, i32) -> f64 = unsafe { std::mem::transmute(ddot) };
            let a = [1.0, 2.0, 3.0];
            let b = [4.0, 5.0, 6.0];
            assert!((f(3, a.as_ptr(), 1, b.as_ptr(), 1) - 32.0).abs() < 1e-12);
            assert!(resolve_symbol("_dgetrf$NEWLAPACK").is_some());
        }
    }
}

#[cfg(test)]
mod dlsym_tests {
    use super::*;

    #[test]
    fn a_function_nobody_has_is_missing_however_it_is_spelled() {
        assert!(resolve_symbol("_NSFileObuntuTestCode").is_some() && is_guessed("_NSFileObuntuTestCode"));
        note_called(["_NSFileObuntuTestCode"].into_iter());
        assert!(resolve_symbol("_NSFileObuntuTestCode").is_none());
    }

    #[test]
    fn a_symbol_nobody_has_is_not_found_whatever_the_handle() {
        let not_a_host_handle = [0xfcf7_d805_b40c_e8b3u64; 64];
        for handle in [0, DARWIN_DL_MAIN_HANDLE, usize::MAX - 1, not_a_host_handle.as_ptr() as usize] {
            assert!(darwin_dlsym(handle as *mut c_void, c"obuntu_no_such_symbol".as_ptr()).is_null());
        }
    }
}
