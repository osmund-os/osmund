//! Native Windows `HostSecurity`: Windows CNG (`bcrypt.dll`), DPAPI (`crypt32.dll`),
//! and Windows Credential Manager (`advapi32.dll`) for native Keychain CRUD.

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{credential_target, from_wide, parse_credential_target, to_wide};
use super::win32_ffi::{GetCurrentProcessId, BOOL, DWORD, NTSTATUS};
use crate::{HashAlg, HostSecurity, KeychainItem, KeychainQuery, SecuritySessionInfo};
use std::ffi::c_void;

type BCRYPT_ALG_HANDLE = *mut c_void;
type BCRYPT_HASH_HANDLE = *mut c_void;
type BCRYPT_KEY_HANDLE = *mut c_void;

const BCRYPT_USE_SYSTEM_PREFERRED_RNG: DWORD = 0x0000_0002;
const BCRYPT_ALG_HANDLE_HMAC_FLAG: DWORD = 0x0000_0008;
const BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION: DWORD = 1;
const CRED_TYPE_GENERIC: DWORD = 1;
const CRED_PERSIST_LOCAL_MACHINE: DWORD = 2;

#[repr(C)]
struct BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
    cbSize: DWORD,
    dwInfoVersion: DWORD,
    pbNonce: *mut u8,
    cbNonce: DWORD,
    pbAuthData: *mut u8,
    cbAuthData: DWORD,
    pbTag: *mut u8,
    cbTag: DWORD,
    pbMacContext: *mut u8,
    cbMacContext: DWORD,
    cbAAD: DWORD,
    cbData: u64,
    dwFlags: DWORD,
}

#[repr(C)]
struct DATA_BLOB {
    cbData: DWORD,
    pbData: *mut u8,
}

#[repr(C)]
struct CREDENTIALW {
    Flags: DWORD,
    Type: DWORD,
    TargetName: *mut u16,
    Comment: *mut u16,
    LastWritten: [DWORD; 2],
    CredentialBlobSize: DWORD,
    CredentialBlob: *mut u8,
    Persist: DWORD,
    AttributeCount: DWORD,
    Attributes: *mut c_void,
    TargetAlias: *mut u16,
    UserName: *mut u16,
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(hAlgorithm: BCRYPT_ALG_HANDLE, pbBuffer: *mut u8, cbBuffer: DWORD, dwFlags: DWORD) -> NTSTATUS;
    fn BCryptOpenAlgorithmProvider(
        phAlgorithm: *mut BCRYPT_ALG_HANDLE,
        pszAlgId: *const u16,
        pszImplementation: *const u16,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptCloseAlgorithmProvider(hAlgorithm: BCRYPT_ALG_HANDLE, dwFlags: DWORD) -> NTSTATUS;
    fn BCryptSetProperty(
        hObject: *mut c_void,
        pszProperty: *const u16,
        pbInput: *const u8,
        cbInput: DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptCreateHash(
        hAlgorithm: BCRYPT_ALG_HANDLE,
        phHash: *mut BCRYPT_HASH_HANDLE,
        pbHashObject: *mut u8,
        cbHashObject: DWORD,
        pbSecret: *const u8,
        cbSecret: DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptHashData(hHash: BCRYPT_HASH_HANDLE, pbInput: *const u8, cbInput: DWORD, dwFlags: DWORD) -> NTSTATUS;
    fn BCryptFinishHash(hHash: BCRYPT_HASH_HANDLE, pbOutput: *mut u8, cbOutput: DWORD, dwFlags: DWORD) -> NTSTATUS;
    fn BCryptDestroyHash(hHash: BCRYPT_HASH_HANDLE) -> NTSTATUS;
    fn BCryptDeriveKeyPBKDF2(
        hPrf: BCRYPT_ALG_HANDLE,
        pbPassword: *const u8,
        cbPassword: DWORD,
        pbSalt: *const u8,
        cbSalt: DWORD,
        cIterations: u64,
        pbDerivedKey: *mut u8,
        cbDerivedKey: DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptGenerateSymmetricKey(
        hAlgorithm: BCRYPT_ALG_HANDLE,
        phKey: *mut BCRYPT_KEY_HANDLE,
        pbKeyObject: *mut u8,
        cbKeyObject: DWORD,
        pbSecret: *const u8,
        cbSecret: DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptDestroyKey(hKey: BCRYPT_KEY_HANDLE) -> NTSTATUS;
    fn BCryptEncrypt(
        hKey: BCRYPT_KEY_HANDLE,
        pbInput: *const u8,
        cbInput: DWORD,
        pPaddingInfo: *mut c_void,
        pbIV: *mut u8,
        cbIV: DWORD,
        pbOutput: *mut u8,
        cbOutput: DWORD,
        pcbResult: *mut DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
    fn BCryptDecrypt(
        hKey: BCRYPT_KEY_HANDLE,
        pbInput: *const u8,
        cbInput: DWORD,
        pPaddingInfo: *mut c_void,
        pbIV: *mut u8,
        cbIV: DWORD,
        pbOutput: *mut u8,
        cbOutput: DWORD,
        pcbResult: *mut DWORD,
        dwFlags: DWORD,
    ) -> NTSTATUS;
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        pDataIn: *const DATA_BLOB,
        szDataDescr: *const u16,
        pOptionalEntropy: *const DATA_BLOB,
        pvReserved: *mut c_void,
        pPromptStruct: *mut c_void,
        dwFlags: DWORD,
        pDataOut: *mut DATA_BLOB,
    ) -> BOOL;
    fn CryptUnprotectData(
        pDataIn: *const DATA_BLOB,
        ppszDataDescr: *mut *mut u16,
        pOptionalEntropy: *const DATA_BLOB,
        pvReserved: *mut c_void,
        pPromptStruct: *mut c_void,
        dwFlags: DWORD,
        pDataOut: *mut DATA_BLOB,
    ) -> BOOL;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(hMem: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredWriteW(Credential: *const CREDENTIALW, Flags: DWORD) -> BOOL;
    fn CredEnumerateW(
        Filter: *const u16,
        Flags: DWORD,
        Count: *mut DWORD,
        Credentials: *mut *mut *mut CREDENTIALW,
    ) -> BOOL;
    fn CredDeleteW(TargetName: *const u16, Type: DWORD, Flags: DWORD) -> BOOL;
    fn CredFree(Buffer: *mut c_void);
}

fn alg_name_and_len(alg: HashAlg) -> (&'static str, usize) {
    match alg {
        HashAlg::Sha1 => ("SHA1", 20),
        HashAlg::Sha256 => ("SHA256", 32),
        HashAlg::Sha384 => ("SHA384", 48),
        HashAlg::Sha512 => ("SHA512", 64),
    }
}

pub struct WindowsSecurity;

impl WindowsSecurity {
    pub fn new() -> Self {
        Self
    }

    fn cng_hash(&self, alg: HashAlg, key: Option<&[u8]>, data: &[u8]) -> Result<Vec<u8>, String> {
        let (name, out_len) = alg_name_and_len(alg);
        let wname = to_wide(name);
        let flags = if key.is_some() { BCRYPT_ALG_HANDLE_HMAC_FLAG } else { 0 };
        let mut h_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        let st = unsafe { BCryptOpenAlgorithmProvider(&mut h_alg, wname.as_ptr(), std::ptr::null(), flags) };
        if st < 0 {
            return Err(format!("BCryptOpenAlgorithmProvider({name}) failed: {st:#x}"));
        }
        let mut h_hash: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
        let (kp, kl) = match key {
            Some(k) => (k.as_ptr(), k.len() as DWORD),
            None => (std::ptr::null(), 0),
        };
        let mut out = vec![0u8; out_len];
        let res = (|| -> Result<(), String> {
            let st = unsafe { BCryptCreateHash(h_alg, &mut h_hash, std::ptr::null_mut(), 0, kp, kl, 0) };
            if st < 0 {
                return Err(format!("BCryptCreateHash failed: {st:#x}"));
            }
            let st = unsafe { BCryptHashData(h_hash, data.as_ptr(), data.len() as DWORD, 0) };
            if st < 0 {
                return Err(format!("BCryptHashData failed: {st:#x}"));
            }
            let st = unsafe { BCryptFinishHash(h_hash, out.as_mut_ptr(), out.len() as DWORD, 0) };
            if st < 0 {
                return Err(format!("BCryptFinishHash failed: {st:#x}"));
            }
            Ok(())
        })();
        unsafe {
            if !h_hash.is_null() { BCryptDestroyHash(h_hash); }
            BCryptCloseAlgorithmProvider(h_alg, 0);
        }
        res.map(|()| out)
    }
}

impl Default for WindowsSecurity {
    fn default() -> Self {
        Self::new()
    }
}

impl HostSecurity for WindowsSecurity {
    fn backend_name(&self) -> &'static str {
        "Windows CNG + DPAPI + Credential Manager"
    }

    fn random_bytes(&self, dst: &mut [u8]) -> Result<(), String> {
        if dst.is_empty() {
            return Ok(());
        }
        let st = unsafe {
            BCryptGenRandom(std::ptr::null_mut(), dst.as_mut_ptr(), dst.len() as DWORD, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if st < 0 {
            return Err(format!("BCryptGenRandom failed: {st:#x}"));
        }
        Ok(())
    }

    fn hash(&self, alg: HashAlg, data: &[u8]) -> Result<Vec<u8>, String> {
        self.cng_hash(alg, None, data)
    }

    fn hmac(&self, alg: HashAlg, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
        self.cng_hash(alg, Some(key), data)
    }

    fn pbkdf2_hmac(
        &self,
        alg: HashAlg,
        password: &[u8],
        salt: &[u8],
        iterations: u32,
        out_len: usize,
    ) -> Result<Vec<u8>, String> {
        let (name, _) = alg_name_and_len(alg);
        let wname = to_wide(name);
        let mut h_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        let st = unsafe {
            BCryptOpenAlgorithmProvider(&mut h_alg, wname.as_ptr(), std::ptr::null(), BCRYPT_ALG_HANDLE_HMAC_FLAG)
        };
        if st < 0 {
            return Err(format!("BCryptOpenAlgorithmProvider(PBKDF2) failed: {st:#x}"));
        }
        let mut out = vec![0u8; out_len];
        let st = unsafe {
            BCryptDeriveKeyPBKDF2(
                h_alg,
                password.as_ptr(),
                password.len() as DWORD,
                salt.as_ptr(),
                salt.len() as DWORD,
                iterations.max(1) as u64,
                out.as_mut_ptr(),
                out.len() as DWORD,
                0,
            )
        };
        unsafe { BCryptCloseAlgorithmProvider(h_alg, 0) };
        if st < 0 {
            return Err(format!("BCryptDeriveKeyPBKDF2 failed: {st:#x}"));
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
        let waes = to_wide("AES");
        let wprop = to_wide("ChainingMode");
        let wgcm = to_wide("ChainingModeGCM");
        let mut h_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        let st = unsafe { BCryptOpenAlgorithmProvider(&mut h_alg, waes.as_ptr(), std::ptr::null(), 0) };
        if st < 0 {
            return Err(format!("BCryptOpenAlgorithmProvider(AES) failed: {st:#x}"));
        }
        let mut h_key: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        let mut ct = vec![0u8; plaintext.len()];
        let mut tag = [0u8; 16];
        let mut nonce_copy = nonce.to_vec();
        let mut aad_copy = aad.to_vec();
        let res = (|| -> Result<usize, String> {
            let st = unsafe {
                BCryptSetProperty(
                    h_alg,
                    wprop.as_ptr(),
                    wgcm.as_ptr() as *const u8,
                    (wgcm.len() * 2) as DWORD,
                    0,
                )
            };
            if st < 0 {
                return Err(format!("BCryptSetProperty(GCM) failed: {st:#x}"));
            }
            let st = unsafe {
                BCryptGenerateSymmetricKey(h_alg, &mut h_key, std::ptr::null_mut(), 0, key.as_ptr(), key.len() as DWORD, 0)
            };
            if st < 0 {
                return Err(format!("BCryptGenerateSymmetricKey failed: {st:#x}"));
            }
            let mut auth = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
                cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as DWORD,
                dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
                pbNonce: nonce_copy.as_mut_ptr(),
                cbNonce: nonce_copy.len() as DWORD,
                pbAuthData: if aad_copy.is_empty() { std::ptr::null_mut() } else { aad_copy.as_mut_ptr() },
                cbAuthData: aad_copy.len() as DWORD,
                pbTag: tag.as_mut_ptr(),
                cbTag: 16,
                pbMacContext: std::ptr::null_mut(),
                cbMacContext: 0,
                cbAAD: 0,
                cbData: 0,
                dwFlags: 0,
            };
            let mut out_len: DWORD = 0;
            let st = unsafe {
                BCryptEncrypt(
                    h_key,
                    plaintext.as_ptr(),
                    plaintext.len() as DWORD,
                    (&raw mut auth).cast(),
                    std::ptr::null_mut(),
                    0,
                    ct.as_mut_ptr(),
                    ct.len() as DWORD,
                    &mut out_len,
                    0,
                )
            };
            if st < 0 {
                return Err(format!("BCryptEncrypt(GCM) failed: {st:#x}"));
            }
            Ok(out_len as usize)
        })();
        unsafe {
            if !h_key.is_null() { BCryptDestroyKey(h_key); }
            BCryptCloseAlgorithmProvider(h_alg, 0);
        }
        let written = res?;
        ct.truncate(written);
        Ok((ct, tag))
    }

    fn aes_gcm_open(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
        tag: &[u8; 16],
    ) -> Result<Vec<u8>, String> {
        let waes = to_wide("AES");
        let wprop = to_wide("ChainingMode");
        let wgcm = to_wide("ChainingModeGCM");
        let mut h_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        let st = unsafe { BCryptOpenAlgorithmProvider(&mut h_alg, waes.as_ptr(), std::ptr::null(), 0) };
        if st < 0 {
            return Err(format!("BCryptOpenAlgorithmProvider(AES) failed: {st:#x}"));
        }
        let mut h_key: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        let mut pt = vec![0u8; ciphertext.len()];
        let mut tag_copy = *tag;
        let mut nonce_copy = nonce.to_vec();
        let mut aad_copy = aad.to_vec();
        let res = (|| -> Result<usize, String> {
            let st = unsafe {
                BCryptSetProperty(
                    h_alg,
                    wprop.as_ptr(),
                    wgcm.as_ptr() as *const u8,
                    (wgcm.len() * 2) as DWORD,
                    0,
                )
            };
            if st < 0 {
                return Err(format!("BCryptSetProperty(GCM) failed: {st:#x}"));
            }
            let st = unsafe {
                BCryptGenerateSymmetricKey(h_alg, &mut h_key, std::ptr::null_mut(), 0, key.as_ptr(), key.len() as DWORD, 0)
            };
            if st < 0 {
                return Err(format!("BCryptGenerateSymmetricKey failed: {st:#x}"));
            }
            let mut auth = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
                cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as DWORD,
                dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
                pbNonce: nonce_copy.as_mut_ptr(),
                cbNonce: nonce_copy.len() as DWORD,
                pbAuthData: if aad_copy.is_empty() { std::ptr::null_mut() } else { aad_copy.as_mut_ptr() },
                cbAuthData: aad_copy.len() as DWORD,
                pbTag: tag_copy.as_mut_ptr(),
                cbTag: 16,
                pbMacContext: std::ptr::null_mut(),
                cbMacContext: 0,
                cbAAD: 0,
                cbData: 0,
                dwFlags: 0,
            };
            let mut out_len: DWORD = 0;
            let st = unsafe {
                BCryptDecrypt(
                    h_key,
                    ciphertext.as_ptr(),
                    ciphertext.len() as DWORD,
                    (&raw mut auth).cast(),
                    std::ptr::null_mut(),
                    0,
                    pt.as_mut_ptr(),
                    pt.len() as DWORD,
                    &mut out_len,
                    0,
                )
            };
            if st < 0 {
                return Err(format!("BCryptDecrypt(GCM) failed: {st:#x}"));
            }
            Ok(out_len as usize)
        })();
        unsafe {
            if !h_key.is_null() { BCryptDestroyKey(h_key); }
            BCryptCloseAlgorithmProvider(h_alg, 0);
        }
        let written = res?;
        pt.truncate(written);
        Ok(pt)
    }

    fn protect_data(&self, plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let mut pt_buf = plaintext.to_vec();
        let mut ent_buf = entropy.to_vec();
        let in_blob = DATA_BLOB { cbData: pt_buf.len() as DWORD, pbData: pt_buf.as_mut_ptr() };
        let ent_blob = DATA_BLOB { cbData: ent_buf.len() as DWORD, pbData: ent_buf.as_mut_ptr() };
        let mut out_blob = DATA_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                std::ptr::null(),
                if ent_buf.is_empty() { std::ptr::null() } else { &ent_blob },
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("CryptProtectData failed".into());
        }
        let out = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec() };
        unsafe { LocalFree(out_blob.pbData.cast()) };
        Ok(out)
    }

    fn unprotect_data(&self, ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let mut ct_buf = ciphertext.to_vec();
        let mut ent_buf = entropy.to_vec();
        let in_blob = DATA_BLOB { cbData: ct_buf.len() as DWORD, pbData: ct_buf.as_mut_ptr() };
        let ent_blob = DATA_BLOB { cbData: ent_buf.len() as DWORD, pbData: ent_buf.as_mut_ptr() };
        let mut out_blob = DATA_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                std::ptr::null_mut(),
                if ent_buf.is_empty() { std::ptr::null() } else { &ent_blob },
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("CryptUnprotectData failed".into());
        }
        let out = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec() };
        unsafe { LocalFree(out_blob.pbData.cast()) };
        Ok(out)
    }

    fn keychain_available(&self) -> bool {
        true
    }

    fn keychain_add(&self, item: &KeychainItem) -> Result<(), String> {
        let mut target = to_wide(&credential_target(&item.service, &item.account));
        let mut user = to_wide(&item.account);
        let mut comment = to_wide(&item.label);
        let mut secret = item.secret.clone();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Comment: comment.as_mut_ptr(),
            LastWritten: [0, 0],
            CredentialBlobSize: secret.len() as DWORD,
            CredentialBlob: secret.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err("CredWriteW failed".into());
        }
        Ok(())
    }

    fn keychain_find(&self, query: &KeychainQuery) -> Result<Vec<KeychainItem>, String> {
        let filter = to_wide("obuntu-mac:*");
        let mut count: DWORD = 0;
        let mut creds: *mut *mut CREDENTIALW = std::ptr::null_mut();
        if unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut creds) } == 0 || creds.is_null() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        unsafe {
            for i in 0..count as usize {
                let c = &**creds.add(i);
                if c.TargetName.is_null() {
                    continue;
                }
                let tlen = (0..512).take_while(|&k| *c.TargetName.add(k) != 0).count();
                let target_str = from_wide(std::slice::from_raw_parts(c.TargetName, tlen));
                let Some((service, account)) = parse_credential_target(&target_str) else { continue };
                let label = if c.Comment.is_null() {
                    String::new()
                } else {
                    let llen = (0..512).take_while(|&k| *c.Comment.add(k) != 0).count();
                    from_wide(std::slice::from_raw_parts(c.Comment, llen))
                };
                if query.service.as_ref().is_some_and(|s| s != service)
                    || query.account.as_ref().is_some_and(|a| a != account)
                    || query.label.as_ref().is_some_and(|l| l != &label)
                {
                    continue;
                }
                let secret = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
                };
                out.push(KeychainItem {
                    service: service.to_owned(),
                    account: account.to_owned(),
                    label,
                    secret,
                    attributes: Vec::new(),
                });
            }
            CredFree(creds.cast());
        }
        Ok(out)
    }

    fn keychain_update(&self, query: &KeychainQuery, secret: &[u8]) -> Result<(), String> {
        let items = self.keychain_find(query)?;
        if items.is_empty() {
            return Err("credential not found".into());
        }
        for mut it in items {
            it.secret = secret.to_vec();
            self.keychain_add(&it)?;
        }
        Ok(())
    }

    fn keychain_delete(&self, query: &KeychainQuery) -> Result<usize, String> {
        let items = self.keychain_find(query)?;
        let mut deleted = 0usize;
        for it in items {
            let target = to_wide(&credential_target(&it.service, &it.account));
            if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    fn session_info(&self) -> SecuritySessionInfo {
        SecuritySessionInfo {
            session_id: unsafe { GetCurrentProcessId() },
            is_root: false,
            has_graphics: true,
            has_tty: false,
            is_remote: false,
        }
    }
}
