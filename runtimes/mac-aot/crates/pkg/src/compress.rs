//! Native host shared-library decompression (`libz.so.1`/`zlib1.dll`, `libbz2.so.1.0`/`bz2.dll`,
//! `liblzma.so.5`/`liblzma.dll`, `libzstd.so.1`/`libzstd.dll`) via `obuntu-platform` `HostExec`.
//! Zero pure-Rust codec bloat, C-speed hardware-optimized decompression.

use obuntu_platform::{try_platform, LibHandle};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

fn open_any_lib(names: &[&str]) -> Option<LibHandle> {
    let p = try_platform()?;
    for name in names {
        if let Ok(h) = p.exec.open_library(name, false) {
            return Some(h);
        }
    }
    None
}

fn sym_addr(lib: LibHandle, name: &str) -> Option<usize> {
    try_platform()?.exec.get_symbol(lib, name)
}

#[repr(C)]
struct ZStream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,
    msg: *const c_char,
    state: *mut c_void,
    zalloc: *mut c_void,
    zfree: *mut c_void,
    opaque: *mut c_void,
    data_type: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}

struct ZlibFns {
    inflate_init2: extern "C" fn(*mut ZStream, c_int, *const c_char, c_int) -> c_int,
    inflate: extern "C" fn(*mut ZStream, c_int) -> c_int,
    inflate_end: extern "C" fn(*mut ZStream) -> c_int,
    compress2: extern "C" fn(*mut u8, *mut c_ulong, *const u8, c_ulong, c_int) -> c_int,
}

static ZLIB: OnceLock<Option<ZlibFns>> = OnceLock::new();

fn zlib() -> Result<&'static ZlibFns, String> {
    ZLIB.get_or_init(|| unsafe {
        let names: &[&str] = if cfg!(target_os = "windows") {
            &["zlib1.dll", "zlib.dll", "libz.dll"]
        } else {
            &["libz.so.1", "libz.so"]
        };
        let lib = open_any_lib(names)?;
        Some(ZlibFns {
            inflate_init2: std::mem::transmute(sym_addr(lib, "inflateInit2_")?),
            inflate: std::mem::transmute(sym_addr(lib, "inflate")?),
            inflate_end: std::mem::transmute(sym_addr(lib, "inflateEnd")?),
            compress2: std::mem::transmute(sym_addr(lib, "compress2")?),
        })
    })
    .as_ref()
    .ok_or_else(|| "host zlib shared library not available".to_string())
}

fn inflate_with_wbits(input: &[u8], window_bits: c_int) -> Result<Vec<u8>, String> {
    let f = zlib()?;
    let mut zs: ZStream = unsafe { std::mem::zeroed() };
    zs.next_in = input.as_ptr();
    zs.avail_in = input.len() as c_uint;
    let ver = b"1.3\0".as_ptr() as *const c_char;
    let rc = (f.inflate_init2)(&mut zs, window_bits, ver, std::mem::size_of::<ZStream>() as c_int);
    if rc != 0 {
        return Err(format!("zlib inflateInit2 failed: {rc}"));
    }
    let mut out = Vec::with_capacity(input.len().saturating_mul(3).max(4096));
    let mut chunk = [0u8; 32768];
    loop {
        zs.next_out = chunk.as_mut_ptr();
        zs.avail_out = chunk.len() as c_uint;
        let ret = (f.inflate)(&mut zs, 0);
        let produced = chunk.len() - (zs.avail_out as usize);
        if produced > 0 {
            out.extend_from_slice(&chunk[..produced]);
        }
        if ret == 1 {
            // Z_STREAM_END
            break;
        }
        if ret != 0 {
            (f.inflate_end)(&mut zs);
            return Err(format!("zlib inflate failed: {ret}"));
        }
        if produced == 0 && zs.avail_in == 0 {
            break;
        }
    }
    (f.inflate_end)(&mut zs);
    Ok(out)
}

/// Decompress zlib-wrapped stream (e.g., xar TOC, UDIF zlib chunk, HFS+ decmpfs).
pub fn decompress_zlib(input: &[u8]) -> Result<Vec<u8>, String> {
    if zlib().is_ok() {
        inflate_with_wbits(input, 15)
    } else {
        crate::deflate_fallback::decompress_zlib(input)
    }
}

/// Decompress raw deflate stream (ZIP method 8).
pub fn decompress_raw_deflate(input: &[u8]) -> Result<Vec<u8>, String> {
    if zlib().is_ok() {
        inflate_with_wbits(input, -15)
    } else {
        crate::deflate_fallback::inflate_raw(input)
    }
}

/// Decompress gzip stream (`.pkg` gzip Payload, `.gz`).
pub fn decompress_gzip(input: &[u8]) -> Result<Vec<u8>, String> {
    if zlib().is_ok() {
        inflate_with_wbits(input, 16 + 15)
    } else {
        crate::deflate_fallback::decompress_gzip(input)
    }
}

/// Compress bytes with zlib (useful for generating real test `.dmg`/`.pkg` archives).
pub fn compress_zlib(input: &[u8]) -> Result<Vec<u8>, String> {
    let Ok(f) = zlib() else {
        return Ok(crate::deflate_fallback::compress_zlib(input));
    };
    let mut dst_len = (input.len() + input.len() / 100 + 64) as c_ulong;
    let mut dst = vec![0u8; dst_len as usize];
    let rc = (f.compress2)(dst.as_mut_ptr(), &mut dst_len, input.as_ptr(), input.len() as c_ulong, 6);
    if rc != 0 {
        return Err(format!("zlib compress2 failed: {rc}"));
    }
    dst.truncate(dst_len as usize);
    Ok(dst)
}

/// Decompress bzip2 stream via host libbz2 (UDIF bzip2 chunks, `.tar.bz2`).
pub fn decompress_bzip2(input: &[u8]) -> Result<Vec<u8>, String> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["bz2.dll", "libbz2.dll", "libbz2-1.dll"]
    } else {
        &["libbz2.so.1.0", "libbz2.so.1"]
    };
    let lib = open_any_lib(names).ok_or_else(|| "host libbz2 not found".to_string())?;
    let sym = sym_addr(lib, "BZ2_bzBuffToBuffDecompress").ok_or("BZ2_bzBuffToBuffDecompress missing")?;
    let bz2: extern "C" fn(*mut u8, *mut c_uint, *const u8, c_uint, c_int, c_int) -> c_int =
        unsafe { std::mem::transmute(sym) };
    let mut cap = input.len().saturating_mul(6).max(65536);
    for _ in 0..8 {
        let mut out = vec![0u8; cap];
        let mut out_len = cap as c_uint;
        let rc = bz2(out.as_mut_ptr(), &mut out_len, input.as_ptr(), input.len() as c_uint, 0, 0);
        if rc == 0 {
            out.truncate(out_len as usize);
            return Ok(out);
        }
        if rc == -8 {
            // BZ_OUTBUFF_FULL
            cap *= 2;
            continue;
        }
        return Err(format!("bzip2 decompress failed: {rc}"));
    }
    Err("bzip2 output buffer limit exceeded".into())
}

/// Decompress XZ / LZMA2 stream via host liblzma (`.pkg` pbzx chunks, UDIF LZMA chunks).
pub fn decompress_xz(input: &[u8]) -> Result<Vec<u8>, String> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["liblzma.dll", "liblzma-5.dll", "lzma.dll"]
    } else {
        &["liblzma.so.5", "liblzma.so"]
    };
    let lib = open_any_lib(names).ok_or_else(|| "host liblzma not found".to_string())?;
    let sym = sym_addr(lib, "lzma_stream_buffer_decode").ok_or("lzma_stream_buffer_decode missing")?;
    let decode: extern "C" fn(
        *mut u64,
        u32,
        *const c_void,
        *const u8,
        *mut usize,
        usize,
        *mut u8,
        *mut usize,
        usize,
    ) -> c_int = unsafe { std::mem::transmute(sym) };

    let mut cap = input.len().saturating_mul(8).max(65536);
    for _ in 0..10 {
        let mut memlimit = 512u64 * 1024 * 1024;
        let mut in_pos = 0usize;
        let mut out_pos = 0usize;
        let mut out = vec![0u8; cap];
        let rc = decode(
            &mut memlimit,
            0,
            std::ptr::null(),
            input.as_ptr(),
            &mut in_pos,
            input.len(),
            out.as_mut_ptr(),
            &mut out_pos,
            out.len(),
        );
        if rc == 0 {
            out.truncate(out_pos);
            return Ok(out);
        }
        if rc == 10 {
            // LZMA_BUF_ERROR -> grow output buffer
            cap *= 2;
            continue;
        }
        return Err(format!("liblzma decode failed: {rc}"));
    }
    Err("xz output buffer limit exceeded".into())
}

/// Decompress Zstandard stream via host libzstd (`.tar.zst`).
pub fn decompress_zstd(input: &[u8]) -> Result<Vec<u8>, String> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["libzstd.dll", "zstd.dll"]
    } else {
        &["libzstd.so.1", "libzstd.so"]
    };
    let lib = open_any_lib(names).ok_or_else(|| "host libzstd not found".to_string())?;
    let get_sz: extern "C" fn(*const u8, usize) -> u64 =
        unsafe { std::mem::transmute(sym_addr(lib, "ZSTD_getFrameContentSize").ok_or("ZSTD_getFrameContentSize missing")?) };
    let decomp: extern "C" fn(*mut u8, usize, *const u8, usize) -> usize =
        unsafe { std::mem::transmute(sym_addr(lib, "ZSTD_decompress").ok_or("ZSTD_decompress missing")?) };
    let is_err: extern "C" fn(usize) -> c_uint =
        unsafe { std::mem::transmute(sym_addr(lib, "ZSTD_isError").ok_or("ZSTD_isError missing")?) };

    let hint = get_sz(input.as_ptr(), input.len());
    let cap = if hint == u64::MAX || hint == u64::MAX - 1 || hint == 0 {
        input.len().saturating_mul(8).max(65536)
    } else {
        hint as usize
    };
    let mut out = vec![0u8; cap];
    let rc = decomp(out.as_mut_ptr(), out.len(), input.as_ptr(), input.len());
    if is_err(rc) != 0 {
        return Err(format!("zstd decompress error code {rc}"));
    }
    out.truncate(rc);
    Ok(out)
}
