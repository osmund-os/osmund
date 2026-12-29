//! `HostSecurity`: hardware-accelerated cryptography, CSPRNG, data protection, and
//! native OS keychain storage (OpenSSL 3 + `libsecret` vs Windows CNG + DPAPI + Credential Manager).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashAlg {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Debug, Clone)]
pub struct KeychainItem {
    pub service: String,
    pub account: String,
    pub label: String,
    pub secret: Vec<u8>,
    pub attributes: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct KeychainQuery {
    pub service: Option<String>,
    pub account: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct SecuritySessionInfo {
    pub session_id: u32,
    pub is_root: bool,
    pub has_graphics: bool,
    pub has_tty: bool,
    pub is_remote: bool,
}

/// Narrow Host Security delegate (OpenSSL 3 + `libsecret` vs CNG + DPAPI + CredManager).
pub trait HostSecurity: Send + Sync + 'static {
    fn backend_name(&self) -> &'static str;
    fn random_bytes(&self, dst: &mut [u8]) -> Result<(), String>;
    fn hash(&self, alg: HashAlg, data: &[u8]) -> Result<Vec<u8>, String>;
    fn hmac(&self, alg: HashAlg, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String>;
    fn pbkdf2_hmac(
        &self,
        alg: HashAlg,
        password: &[u8],
        salt: &[u8],
        iterations: u32,
        out_len: usize,
    ) -> Result<Vec<u8>, String>;
    fn aes_gcm_seal(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(Vec<u8>, [u8; 16]), String>;
    fn aes_gcm_open(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
        tag: &[u8; 16],
    ) -> Result<Vec<u8>, String>;
    fn protect_data(&self, plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String>;
    fn unprotect_data(&self, ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String>;
    fn keychain_available(&self) -> bool;
    fn keychain_add(&self, item: &KeychainItem) -> Result<(), String>;
    fn keychain_find(&self, query: &KeychainQuery) -> Result<Vec<KeychainItem>, String>;
    fn keychain_update(&self, query: &KeychainQuery, secret: &[u8]) -> Result<(), String>;
    fn keychain_delete(&self, query: &KeychainQuery) -> Result<usize, String>;
    fn session_info(&self) -> SecuritySessionInfo;
}
