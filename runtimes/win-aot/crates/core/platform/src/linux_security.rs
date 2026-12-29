//! OpenSSL 3 (`libcrypto.so.3` / `libssl.so.3`), `libsecret-1.so.0`, and D-Bus
//! (`libdbus-1.so.3`) platform adapter for BCrypt, Crypt32/DPAPI, and desktop integration.

use crate::DynLib;
use std::ffi::{c_int, c_uint, c_void};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct SecurityProbe {
    pub has_openssl3: bool,
    pub has_libsecret: bool,
    pub has_dbus: bool,
}

pub struct OpenSsl3 {
    lib: DynLib,
}

static OSSL: OnceLock<Option<OpenSsl3>> = OnceLock::new();

impl OpenSsl3 {
    pub fn global() -> Option<&'static Self> {
        OSSL.get_or_init(|| {
            DynLib::open(&["libcrypto.so.3", "libcrypto.so"]).map(|lib| OpenSsl3 { lib })
        })
        .as_ref()
    }

    /// Cryptographically secure random bytes via OpenSSL 3 `RAND_bytes`.
    pub fn random_bytes(&self, out: &mut [u8]) -> bool {
        type FnRand = unsafe extern "C" fn(*mut u8, c_int) -> c_int;
        let Some(p) = self.lib.symbol("RAND_bytes") else {
            return false;
        };
        let f: FnRand = unsafe { std::mem::transmute(p) };
        unsafe { f(out.as_mut_ptr(), out.len() as c_int) == 1 }
    }

    /// Computes SHA-256 via OpenSSL 3 `EVP_Digest` (`EVP_sha256`).
    pub fn sha256(&self, data: &[u8]) -> Option<[u8; 32]> {
        self.evp_hash("EVP_sha256", data, 32).map(|v| v.try_into().unwrap())
    }

    /// Computes SHA-512 via OpenSSL 3 `EVP_Digest` (`EVP_sha512`).
    pub fn sha512(&self, data: &[u8]) -> Option<[u8; 64]> {
        self.evp_hash("EVP_sha512", data, 64).map(|v| v.try_into().unwrap())
    }

    /// Computes SHA-1 via OpenSSL 3 `EVP_Digest` (`EVP_sha1`).
    pub fn sha1(&self, data: &[u8]) -> Option<[u8; 20]> {
        self.evp_hash("EVP_sha1", data, 20).map(|v| v.try_into().unwrap())
    }

    /// Computes MD5 via OpenSSL 3 `EVP_Digest` (`EVP_md5`).
    pub fn md5(&self, data: &[u8]) -> Option<[u8; 16]> {
        self.evp_hash("EVP_md5", data, 16).map(|v| v.try_into().unwrap())
    }

    fn evp_hash(&self, md_fn: &str, data: &[u8], expected: usize) -> Option<Vec<u8>> {
        type FnMd = unsafe extern "C" fn() -> *const c_void;
        type FnDigest = unsafe extern "C" fn(
            *const c_void,
            usize,
            *mut u8,
            *mut c_uint,
            *const c_void,
            *mut c_void,
        ) -> c_int;
        let md_p: FnMd = unsafe { std::mem::transmute(self.lib.symbol(md_fn)?) };
        let digest: FnDigest = unsafe { std::mem::transmute(self.lib.symbol("EVP_Digest")?) };
        let md = unsafe { md_p() };
        if md.is_null() {
            return None;
        }
        let mut out = vec![0u8; 64];
        let mut len = 0u32;
        let ok = unsafe {
            digest(
                data.as_ptr() as *const c_void,
                data.len(),
                out.as_mut_ptr(),
                &mut len,
                md,
                std::ptr::null_mut(),
            )
        };
        if ok == 1 && (len as usize) == expected {
            out.truncate(expected);
            Some(out)
        } else {
            None
        }
    }

    /// AES-256-CBC encrypt/decrypt via OpenSSL 3 EVP_Cipher (used by BCrypt and DPAPI).
    pub fn aes256_cbc(&self, key: &[u8; 32], iv: &[u8; 16], input: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        type FnCtxNew = unsafe extern "C" fn() -> *mut c_void;
        type FnCtxFree = unsafe extern "C" fn(*mut c_void);
        type FnCipher = unsafe extern "C" fn() -> *const c_void;
        type FnInit = unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *const u8, *const u8, c_int) -> c_int;
        type FnUpdate = unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int, *const u8, c_int) -> c_int;
        type FnFinal = unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int) -> c_int;

        let ctx_new: FnCtxNew = unsafe { std::mem::transmute(self.lib.symbol("EVP_CIPHER_CTX_new")?) };
        let ctx_free: FnCtxFree = unsafe { std::mem::transmute(self.lib.symbol("EVP_CIPHER_CTX_free")?) };
        let cipher_fn: FnCipher = unsafe { std::mem::transmute(self.lib.symbol("EVP_aes_256_cbc")?) };
        let init_ex: FnInit = unsafe { std::mem::transmute(self.lib.symbol("EVP_CipherInit_ex")?) };
        let update: FnUpdate = unsafe { std::mem::transmute(self.lib.symbol("EVP_CipherUpdate")?) };
        let final_ex: FnFinal = unsafe { std::mem::transmute(self.lib.symbol("EVP_CipherFinal_ex")?) };

        let ctx = unsafe { ctx_new() };
        if ctx.is_null() {
            return None;
        }
        let cipher = unsafe { cipher_fn() };
        let mut out = vec![0u8; input.len() + 32];
        let mut out_len1: c_int = 0;
        let mut out_len2: c_int = 0;
        let ok = unsafe {
            init_ex(ctx, cipher, std::ptr::null_mut(), key.as_ptr(), iv.as_ptr(), if encrypt { 1 } else { 0 }) == 1
                && update(ctx, out.as_mut_ptr(), &mut out_len1, input.as_ptr(), input.len() as c_int) == 1
                && final_ex(ctx, out.as_mut_ptr().add(out_len1 as usize), &mut out_len2) == 1
        };
        unsafe { ctx_free(ctx) };
        if ok {
            out.truncate((out_len1 + out_len2) as usize);
            Some(out)
        } else {
            None
        }
    }
}

pub fn probe_security() -> SecurityProbe {
    SecurityProbe {
        has_openssl3: OpenSsl3::global().is_some(),
        has_libsecret: DynLib::open(&["libsecret-1.so.0", "libsecret-1.so"]).is_some(),
        has_dbus: DynLib::open(&["libdbus-1.so.3", "libdbus-1.so"]).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openssl3_sha256_and_aes256_cbc_roundtrip() {
        let ossl = OpenSsl3::global().expect("OpenSSL 3 must load");
        let digest = ossl.sha256(b"abc").expect("SHA-256");
        assert_eq!(
            digest,
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
                0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
            ]
        );
        let key = [0x42u8; 32];
        let iv = [0x11u8; 16];
        let ct = ossl.aes256_cbc(&key, &iv, b"Obuntu DPAPI secret!", true).unwrap();
        let pt = ossl.aes256_cbc(&key, &iv, &ct, false).unwrap();
        assert_eq!(pt, b"Obuntu DPAPI secret!");
    }
}
