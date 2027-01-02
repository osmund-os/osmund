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

#[cfg(test)]
mod tests {
    use super::*;
    use obuntu_win_runtime::WinRuntime;
    use std::path::PathBuf;

    #[test]
    fn real_pipes_crt_pipe_and_token_information_work() {
        let _rt = WinRuntime::init_global(PathBuf::from("/tmp/osmund-k32-test"), String::new(), Vec::new());

        // 1. kernel32!CreatePipe -> WriteFile -> ReadFile
        let mut hr: usize = 0;
        let mut hw: usize = 0;
        assert_eq!(kernel32_ext::CreatePipe(&mut hr, &mut hw, 0, 4096), 1);
        let msg = b"OSmund-Pipe-OK";
        let mut written = 0u32;
        assert_eq!(
            kernel32_impl::WriteFile(hw, msg.as_ptr(), msg.len() as u32, &mut written, std::ptr::null_mut()),
            1
        );
        assert_eq!(written as usize, msg.len());
        let mut buf = [0u8; 32];
        let mut read_n = 0u32;
        assert_eq!(
            kernel32_impl::ReadFile(hr, buf.as_mut_ptr(), buf.len() as u32, &mut read_n, std::ptr::null_mut()),
            1
        );
        assert_eq!(&buf[..read_n as usize], msg);
        kernel32_impl::CloseHandle(hw);
        kernel32_impl::CloseHandle(hr);

        // 2. msvcrt!_pipe -> _write -> _read
        let mut pfds = [-1i32; 2];
        assert_eq!(crt::crt_pipe(pfds.as_mut_ptr(), 4096, 0), 0);
        assert!(pfds[0] >= 3 && pfds[1] >= 3);
        let payload = b"CRT-PIPE";
        assert_eq!(crt::crt_write_fd(pfds[1], payload.as_ptr(), payload.len() as u32), payload.len() as i32);
        let mut rbuf = [0u8; 16];
        assert_eq!(crt::crt_read_fd(pfds[0], rbuf.as_mut_ptr(), rbuf.len() as u32), payload.len() as i32);
        assert_eq!(&rbuf[..payload.len()], payload);
        assert_eq!(crt::crt_close_fd(pfds[1]), 0);
        assert_eq!(crt::crt_close_fd(pfds[0]), 0);

        // 3. advapi32!GetTokenInformation(TokenUser) + DuplicateToken + GetProcessId
        let mut need = 0u32;
        assert_eq!(advapi32::GetTokenInformation(0x7001, 1, std::ptr::null_mut(), 0, &mut need), 0);
        assert!(need >= 44);
        let mut tok_buf = vec![0u8; need as usize];
        assert_eq!(advapi32::GetTokenInformation(0x7001, 1, tok_buf.as_mut_ptr(), need, &mut need), 1);
        let mut dup = 0usize;
        assert_eq!(advapi32::DuplicateToken(0x7001, 2, &mut dup), 1);
        assert_ne!(dup, 0);
        assert_ne!(kernel32_ext::GetProcessId(usize::MAX), 0);

        // 4. advapi32!GetSecurityInfo + EqualSid + IsValidSid + GetLengthSid
        let mut owner_sid: *mut u8 = std::ptr::null_mut();
        let mut sd: *mut u8 = std::ptr::null_mut();
        assert_eq!(
            advapi32::GetSecurityInfo(0, 1, 1, &mut owner_sid, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut sd),
            0
        );
        assert!(!owner_sid.is_null() && !sd.is_null());
        assert_eq!(advapi32::IsValidSid(owner_sid), 1);
        assert_eq!(advapi32::GetLengthSid(owner_sid), 28);
        let tok_sid = unsafe { *(tok_buf.as_ptr() as *const *const u8) };
        assert_eq!(advapi32::EqualSid(owner_sid, tok_sid), 1);
        obuntu_win_ntdll::RtlFreeHeap(0, 0, sd);
    }
}
