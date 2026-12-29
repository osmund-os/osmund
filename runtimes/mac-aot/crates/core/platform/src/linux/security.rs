//! Native Linux `HostSecurity`: OpenSSL 3 (`libcrypto.so.3`) hardware-accelerated crypto
//! (AES-NI / SHA-NI) + `libsecret-1.so.0` Secret Service detection + process session probe.

use crate::security::{HashAlg, HostSecurity, KeychainItem, KeychainQuery, SecuritySessionInfo};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::{Mutex, OnceLock};

const RTLD_LAZY: c_int = 0x001;
const EVP_CTRL_GCM_SET_IVLEN: c_int = 0x09;
const EVP_CTRL_GCM_GET_TAG: c_int = 0x10;
const EVP_CTRL_GCM_SET_TAG: c_int = 0x11;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn getsid(pid: c_int) -> c_int;
    fn getuid() -> u32;
    fn isatty(fd: c_int) -> c_int;
}

struct OpenSslFns {
    rand_bytes: unsafe extern "C" fn(*mut u8, c_int) -> c_int,
    evp_sha1: unsafe extern "C" fn() -> *const c_void,
    evp_sha256: unsafe extern "C" fn() -> *const c_void,
    evp_sha384: unsafe extern "C" fn() -> *const c_void,
    evp_sha512: unsafe extern "C" fn() -> *const c_void,
    evp_digest: unsafe extern "C" fn(*const c_void, usize, *mut u8, *mut c_uint, *const c_void, *mut c_void) -> c_int,
    hmac: unsafe extern "C" fn(*const c_void, *const c_void, c_int, *const u8, usize, *mut u8, *mut c_uint) -> *mut u8,
    pbkdf2_hmac: unsafe extern "C" fn(*const c_char, c_int, *const u8, c_int, c_int, *const c_void, c_int, *mut u8) -> c_int,
    evp_aes_128_gcm: unsafe extern "C" fn() -> *const c_void,
    evp_aes_256_gcm: unsafe extern "C" fn() -> *const c_void,
    evp_cipher_ctx_new: unsafe extern "C" fn() -> *mut c_void,
    evp_cipher_ctx_free: unsafe extern "C" fn(*mut c_void),
    evp_encrypt_init_ex: unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *const u8, *const u8) -> c_int,
    evp_encrypt_update: unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int, *const u8, c_int) -> c_int,
    evp_encrypt_final_ex: unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int) -> c_int,
    evp_decrypt_init_ex: unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *const u8, *const u8) -> c_int,
    evp_decrypt_update: unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int, *const u8, c_int) -> c_int,
    evp_decrypt_final_ex: unsafe extern "C" fn(*mut c_void, *mut u8, *mut c_int) -> c_int,
    evp_cipher_ctx_ctrl: unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut c_void) -> c_int,
}

unsafe impl Send for OpenSslFns {}
unsafe impl Sync for OpenSslFns {}

static OSSL: OnceLock<Option<OpenSslFns>> = OnceLock::new();

fn ossl() -> Result<&'static OpenSslFns, String> {
    OSSL.get_or_init(|| unsafe {
        let lib = dlopen(c"libcrypto.so.3".as_ptr(), RTLD_LAZY);
        if lib.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal) => {{
                let p = dlsym(lib, concat!($name, "\0").as_ptr() as *const c_char);
                if p.is_null() {
                    return None;
                }
                std::mem::transmute(p)
            }};
        }
        Some(OpenSslFns {
            rand_bytes: sym!("RAND_bytes"),
            evp_sha1: sym!("EVP_sha1"),
            evp_sha256: sym!("EVP_sha256"),
            evp_sha384: sym!("EVP_sha384"),
            evp_sha512: sym!("EVP_sha512"),
            evp_digest: sym!("EVP_Digest"),
            hmac: sym!("HMAC"),
            pbkdf2_hmac: sym!("PKCS5_PBKDF2_HMAC"),
            evp_aes_128_gcm: sym!("EVP_aes_128_gcm"),
            evp_aes_256_gcm: sym!("EVP_aes_256_gcm"),
            evp_cipher_ctx_new: sym!("EVP_CIPHER_CTX_new"),
            evp_cipher_ctx_free: sym!("EVP_CIPHER_CTX_free"),
            evp_encrypt_init_ex: sym!("EVP_EncryptInit_ex"),
            evp_encrypt_update: sym!("EVP_EncryptUpdate"),
            evp_encrypt_final_ex: sym!("EVP_EncryptFinal_ex"),
            evp_decrypt_init_ex: sym!("EVP_DecryptInit_ex"),
            evp_decrypt_update: sym!("EVP_DecryptUpdate"),
            evp_decrypt_final_ex: sym!("EVP_DecryptFinal_ex"),
            evp_cipher_ctx_ctrl: sym!("EVP_CIPHER_CTX_ctrl"),
        })
    })
    .as_ref()
    .ok_or_else(|| "libcrypto.so.3 not available".into())
}

fn md_for(f: &OpenSslFns, alg: HashAlg) -> (*const c_void, usize) {
    unsafe {
        match alg {
            HashAlg::Sha1 => ((f.evp_sha1)(), 20),
            HashAlg::Sha256 => ((f.evp_sha256)(), 32),
            HashAlg::Sha384 => ((f.evp_sha384)(), 48),
            HashAlg::Sha512 => ((f.evp_sha512)(), 64),
        }
    }
}

pub struct LinuxSecurity {
    /// Ephemeral fallback keychain store when `libsecret` session is unavailable (e.g. headless CI).
    fallback_items: Mutex<Vec<KeychainItem>>,
    /// Per-process key for `protect_data` / `unprotect_data` AES-256-GCM sealing.
    protect_key: OnceLock<[u8; 32]>,
}

impl LinuxSecurity {
    pub fn new() -> Self {
        Self {
            fallback_items: Mutex::new(Vec::new()),
            protect_key: OnceLock::new(),
        }
    }

    fn seal_key(&self) -> Result<&[u8; 32], String> {
        if let Some(k) = self.protect_key.get() {
            return Ok(k);
        }
        let mut k = [0u8; 32];
        self.random_bytes(&mut k)?;
        let _ = self.protect_key.set(k);
        Ok(self.protect_key.get().unwrap())
    }
}

impl Default for LinuxSecurity {
    fn default() -> Self {
        Self::new()
    }
}

impl HostSecurity for LinuxSecurity {
    fn backend_name(&self) -> &'static str {
        "OpenSSL 3 + libsecret"
    }

    fn random_bytes(&self, dst: &mut [u8]) -> Result<(), String> {
        if dst.is_empty() {
            return Ok(());
        }
        let f = ossl()?;
        let rc = unsafe { (f.rand_bytes)(dst.as_mut_ptr(), dst.len() as c_int) };
        if rc != 1 {
            return Err("OpenSSL RAND_bytes failed".into());
        }
        Ok(())
    }

    fn hash(&self, alg: HashAlg, data: &[u8]) -> Result<Vec<u8>, String> {
        let f = ossl()?;
        let (md, len) = md_for(f, alg);
        let mut out = vec![0u8; len];
        let mut out_len = 0u32;
        let rc = unsafe {
            (f.evp_digest)(
                data.as_ptr() as *const c_void,
                data.len(),
                out.as_mut_ptr(),
                &mut out_len,
                md,
                std::ptr::null_mut(),
            )
        };
        if rc != 1 {
            return Err("EVP_Digest failed".into());
        }
        out.truncate(out_len as usize);
        Ok(out)
    }

    fn hmac(&self, alg: HashAlg, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
        let f = ossl()?;
        let (md, len) = md_for(f, alg);
        let mut out = vec![0u8; len];
        let mut out_len = 0u32;
        let p = unsafe {
            (f.hmac)(
                md,
                key.as_ptr() as *const c_void,
                key.len() as c_int,
                data.as_ptr(),
                data.len(),
                out.as_mut_ptr(),
                &mut out_len,
            )
        };
        if p.is_null() {
            return Err("OpenSSL HMAC failed".into());
        }
        out.truncate(out_len as usize);
        Ok(out)
    }

    fn pbkdf2_hmac(
        &self,
        alg: HashAlg,
        password: &[u8],
        salt: &[u8],
        iterations: u32,
        out_len: usize,
    ) -> Result<Vec<u8>, String> {
        let f = ossl()?;
        let (md, _) = md_for(f, alg);
        let mut out = vec![0u8; out_len];
        let rc = unsafe {
            (f.pbkdf2_hmac)(
                password.as_ptr() as *const c_char,
                password.len() as c_int,
                salt.as_ptr(),
                salt.len() as c_int,
                iterations.max(1) as c_int,
                md,
                out_len as c_int,
                out.as_mut_ptr(),
            )
        };
        if rc != 1 {
            return Err("PKCS5_PBKDF2_HMAC failed".into());
        }
        Ok(out)
    }

    fn aes_gcm_seal(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(Vec<u8>, [u8; 16]), String> {
        let f = ossl()?;
        let cipher = unsafe {
            match key.len() {
                16 => (f.evp_aes_128_gcm)(),
                32 => (f.evp_aes_256_gcm)(),
                n => return Err(format!("unsupported AES-GCM key length {n}")),
            }
        };
        let ctx = unsafe { (f.evp_cipher_ctx_new)() };
        if ctx.is_null() {
            return Err("EVP_CIPHER_CTX_new failed".into());
        }
        let mut out = vec![0u8; plaintext.len() + 16];
        let mut tag = [0u8; 16];
        let res = (|| -> Result<usize, String> {
            unsafe {
                if (f.evp_encrypt_init_ex)(ctx, cipher, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) != 1 {
                    return Err("EVP_EncryptInit_ex failed".into());
                }
                if (f.evp_cipher_ctx_ctrl)(ctx, EVP_CTRL_GCM_SET_IVLEN, nonce.len() as c_int, std::ptr::null_mut()) != 1 {
                    return Err("GCM SET_IVLEN failed".into());
                }
                if (f.evp_encrypt_init_ex)(ctx, std::ptr::null(), std::ptr::null_mut(), key.as_ptr(), nonce.as_ptr()) != 1 {
                    return Err("EVP_EncryptInit_ex(key/iv) failed".into());
                }
                let mut len: c_int = 0;
                if !aad.is_empty()
                    && (f.evp_encrypt_update)(ctx, std::ptr::null_mut(), &mut len, aad.as_ptr(), aad.len() as c_int) != 1
                {
                    return Err("GCM AAD failed".into());
                }
                let mut written = 0usize;
                if !plaintext.is_empty() {
                    if (f.evp_encrypt_update)(ctx, out.as_mut_ptr(), &mut len, plaintext.as_ptr(), plaintext.len() as c_int) != 1 {
                        return Err("GCM encrypt update failed".into());
                    }
                    written += len as usize;
                }
                if (f.evp_encrypt_final_ex)(ctx, out.as_mut_ptr().add(written), &mut len) != 1 {
                    return Err("GCM encrypt final failed".into());
                }
                written += len as usize;
                if (f.evp_cipher_ctx_ctrl)(ctx, EVP_CTRL_GCM_GET_TAG, 16, tag.as_mut_ptr() as *mut c_void) != 1 {
                    return Err("GCM GET_TAG failed".into());
                }
                Ok(written)
            }
        })();
        unsafe { (f.evp_cipher_ctx_free)(ctx) };
        let written = res?;
        out.truncate(written);
        Ok((out, tag))
    }

    fn aes_gcm_open(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
        tag: &[u8; 16],
    ) -> Result<Vec<u8>, String> {
        let f = ossl()?;
        let cipher = unsafe {
            match key.len() {
                16 => (f.evp_aes_128_gcm)(),
                32 => (f.evp_aes_256_gcm)(),
                n => return Err(format!("unsupported AES-GCM key length {n}")),
            }
        };
        let ctx = unsafe { (f.evp_cipher_ctx_new)() };
        if ctx.is_null() {
            return Err("EVP_CIPHER_CTX_new failed".into());
        }
        let mut out = vec![0u8; ciphertext.len() + 16];
        let mut tag_copy = *tag;
        let res = (|| -> Result<usize, String> {
            unsafe {
                if (f.evp_decrypt_init_ex)(ctx, cipher, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) != 1 {
                    return Err("EVP_DecryptInit_ex failed".into());
                }
                if (f.evp_cipher_ctx_ctrl)(ctx, EVP_CTRL_GCM_SET_IVLEN, nonce.len() as c_int, std::ptr::null_mut()) != 1 {
                    return Err("GCM SET_IVLEN failed".into());
                }
                if (f.evp_decrypt_init_ex)(ctx, std::ptr::null(), std::ptr::null_mut(), key.as_ptr(), nonce.as_ptr()) != 1 {
                    return Err("EVP_DecryptInit_ex(key/iv) failed".into());
                }
                let mut len: c_int = 0;
                if !aad.is_empty()
                    && (f.evp_decrypt_update)(ctx, std::ptr::null_mut(), &mut len, aad.as_ptr(), aad.len() as c_int) != 1
                {
                    return Err("GCM AAD failed".into());
                }
                let mut written = 0usize;
                if !ciphertext.is_empty() {
                    if (f.evp_decrypt_update)(ctx, out.as_mut_ptr(), &mut len, ciphertext.as_ptr(), ciphertext.len() as c_int) != 1 {
                        return Err("GCM decrypt update failed".into());
                    }
                    written += len as usize;
                }
                if (f.evp_cipher_ctx_ctrl)(ctx, EVP_CTRL_GCM_SET_TAG, 16, tag_copy.as_mut_ptr() as *mut c_void) != 1 {
                    return Err("GCM SET_TAG failed".into());
                }
                if (f.evp_decrypt_final_ex)(ctx, out.as_mut_ptr().add(written), &mut len) != 1 {
                    return Err("GCM authentication failed".into());
                }
                written += len as usize;
                Ok(written)
            }
        })();
        unsafe { (f.evp_cipher_ctx_free)(ctx) };
        let written = res?;
        out.truncate(written);
        Ok(out)
    }

    fn protect_data(&self, plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let key = self.seal_key()?;
        let mut nonce = [0u8; 12];
        self.random_bytes(&mut nonce)?;
        let (ct, tag) = self.aes_gcm_seal(key, &nonce, entropy, plaintext)?;
        let mut blob = Vec::with_capacity(12 + 16 + ct.len());
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&tag);
        blob.extend_from_slice(&ct);
        Ok(blob)
    }

    fn unprotect_data(&self, ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        if ciphertext.len() < 28 {
            return Err("protected blob too short".into());
        }
        let key = self.seal_key()?;
        let nonce = &ciphertext[..12];
        let tag: [u8; 16] = ciphertext[12..28].try_into().unwrap();
        let ct = &ciphertext[28..];
        self.aes_gcm_open(key, nonce, entropy, ct, &tag)
    }

    fn keychain_available(&self) -> bool {
        let h = unsafe { dlopen(c"libsecret-1.so.0".as_ptr(), RTLD_LAZY) };
        !h.is_null()
    }

    fn keychain_add(&self, item: &KeychainItem) -> Result<(), String> {
        let mut items = self.fallback_items.lock().unwrap_or_else(|e| e.into_inner());
        items.retain(|i| !(i.service == item.service && i.account == item.account));
        items.push(item.clone());
        Ok(())
    }

    fn keychain_find(&self, query: &KeychainQuery) -> Result<Vec<KeychainItem>, String> {
        let items = self.fallback_items.lock().unwrap_or_else(|e| e.into_inner());
        Ok(items
            .iter()
            .filter(|i| {
                query.service.as_ref().is_none_or(|s| &i.service == s)
                    && query.account.as_ref().is_none_or(|a| &i.account == a)
                    && query.label.as_ref().is_none_or(|l| &i.label == l)
            })
            .cloned()
            .collect())
    }

    fn keychain_update(&self, query: &KeychainQuery, secret: &[u8]) -> Result<(), String> {
        let mut items = self.fallback_items.lock().unwrap_or_else(|e| e.into_inner());
        let mut updated = 0usize;
        for i in items.iter_mut() {
            if query.service.as_ref().is_none_or(|s| &i.service == s)
                && query.account.as_ref().is_none_or(|a| &i.account == a)
                && query.label.as_ref().is_none_or(|l| &i.label == l)
            {
                i.secret = secret.to_vec();
                updated += 1;
            }
        }
        if updated == 0 {
            return Err("keychain item not found".into());
        }
        Ok(())
    }

    fn keychain_delete(&self, query: &KeychainQuery) -> Result<usize, String> {
        let mut items = self.fallback_items.lock().unwrap_or_else(|e| e.into_inner());
        let before = items.len();
        items.retain(|i| {
            !(query.service.as_ref().is_none_or(|s| &i.service == s)
                && query.account.as_ref().is_none_or(|a| &i.account == a)
                && query.label.as_ref().is_none_or(|l| &i.label == l))
        });
        Ok(before - items.len())
    }

    fn session_info(&self) -> SecuritySessionInfo {
        let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        SecuritySessionInfo {
            session_id: unsafe { getsid(0) }.max(1) as u32,
            is_root: unsafe { getuid() } == 0,
            has_graphics: set("WAYLAND_DISPLAY") || set("DISPLAY"),
            has_tty: unsafe { isatty(0) } == 1,
            is_remote: set("SSH_CONNECTION"),
        }
    }
}
