//! Native `extern "win64"` Windows Core Subsystem DLLs:
//! - `kernel32.dll` / `kernelbase.dll`
//! - `ucrtbase.dll` / `msvcrt.dll` / `vcruntime140.dll`
//! - `advapi32.dll` (Registry + Crypto RNG + UserName)
//! - `ws2_32.dll` (Real Linux BSD socket-backed Winsock2)
//! - `bcrypt.dll` & `crypt32.dll` (OpenSSL 3 + DPAPI)

#![allow(non_snake_case, non_camel_case_types)]

pub mod advapi32;
pub mod bcrypt_crypt32;
pub mod crt;
pub mod kernel32_ext;
pub mod kernel32_impl;
pub mod ws2_32;

use obuntu_win_runtime::apiset::SymbolRegistry;

pub fn register_symbols(reg: &SymbolRegistry) {
    kernel32_impl::register_symbols(reg);
    kernel32_ext::register_symbols(reg);
    crt::register_symbols(reg);
    advapi32::register_symbols(reg);
    ws2_32::register_symbols(reg);
    bcrypt_crypt32::register_symbols(reg);
}
