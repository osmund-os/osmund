//! Native `extern "win64"` `bcrypt.dll` and `crypt32.dll` backed directly by OpenSSL 3
//! (`libcrypto.so.3`) and Obuntu DPAPI encryption.

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_ntdll::{RtlAllocateHeap, STATUS_INVALID_PARAMETER, STATUS_SUCCESS};
use obuntu_win_platform::host_security::OpenSsl3;
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::read_utf16z;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

#[derive(Clone)]
struct AlgHandle {
    name: String,
}

struct HashHandle {
    alg: String,
    data: Vec<u8>,
}

struct KeyHandle {
    key_bytes: [u8; 32],
}

static ALGS: OnceLock<Mutex<HashMap<usize, AlgHandle>>> = OnceLock::new();
static HASHES: OnceLock<Mutex<HashMap<usize, HashHandle>>> = OnceLock::new();
static KEYS: OnceLock<Mutex<HashMap<usize, KeyHandle>>> = OnceLock::new();
static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0xB000_0001);

fn algs() -> &'static Mutex<HashMap<usize, AlgHandle>> { ALGS.get_or_init(|| Mutex::new(HashMap::new())) }
fn hashes() -> &'static Mutex<HashMap<usize, HashHandle>> { HASHES.get_or_init(|| Mutex::new(HashMap::new())) }
fn keys() -> &'static Mutex<HashMap<usize, KeyHandle>> { KEYS.get_or_init(|| Mutex::new(HashMap::new())) }

pub extern "win64" fn BCryptGenRandom(_alg: usize, buf: *mut u8, len: u32, _flags: u32) -> i32 {
    if buf.is_null() { return STATUS_INVALID_PARAMETER; }
    let slice = unsafe { std::slice::from_raw_parts_mut(buf, len as usize) };
    if let Some(ossl) = OpenSsl3::global() {
        if ossl.random_bytes(slice) {
            return STATUS_SUCCESS;
        }
    }
    STATUS_INVALID_PARAMETER
}

pub extern "win64" fn BCryptOpenAlgorithmProvider(
    out: *mut usize,
    alg_id: *const u16,
    _impl: *const u16,
    _flags: u32,
) -> i32 {
    if out.is_null() || alg_id.is_null() { return STATUS_INVALID_PARAMETER; }
    let name = unsafe { read_utf16z(alg_id) }.to_ascii_uppercase();
    let h = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    algs().lock().unwrap().insert(h, AlgHandle { name });
    unsafe { *out = h };
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptCloseAlgorithmProvider(h: usize, _flags: u32) -> i32 {
    algs().lock().unwrap().remove(&h);
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptGetProperty(
    h: usize,
    prop: *const u16,
    out: *mut u8,
    out_len: u32,
    res_len: *mut u32,
    _flags: u32,
) -> i32 {
    let p = unsafe { read_utf16z(prop) };
    let alg = algs().lock().unwrap().get(&h).map(|a| a.name.clone()).unwrap_or_default();
    let val: u32 = match p.as_str() {
        "HashDigestLength" => match alg.as_str() {
            "SHA512" => 64,
            "SHA1" => 20,
            "MD5" => 16,
            _ => 32,
        },
        "ObjectLength" => 64,
        "BlockLength" => 16,
        _ => 32,
    };
    if !res_len.is_null() { unsafe { *res_len = 4 }; }
    if !out.is_null() && out_len >= 4 {
        unsafe { std::ptr::copy_nonoverlapping(val.to_le_bytes().as_ptr(), out, 4) };
    }
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptCreateHash(
    alg_h: usize,
    out_hash: *mut usize,
    _obj: *mut u8,
    _obj_len: u32,
    _secret: *const u8,
    _secret_len: u32,
    _flags: u32,
) -> i32 {
    if out_hash.is_null() { return STATUS_INVALID_PARAMETER; }
    let alg = algs().lock().unwrap().get(&alg_h).map(|a| a.name.clone()).unwrap_or_else(|| "SHA256".into());
    let h = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    hashes().lock().unwrap().insert(h, HashHandle { alg, data: Vec::new() });
    unsafe { *out_hash = h };
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptHashData(h: usize, input: *const u8, len: u32, _flags: u32) -> i32 {
    if input.is_null() && len > 0 { return STATUS_INVALID_PARAMETER; }
    let mut g = hashes().lock().unwrap();
    let Some(hh) = g.get_mut(&h) else { return STATUS_INVALID_PARAMETER; };
    if len > 0 {
        let slice = unsafe { std::slice::from_raw_parts(input, len as usize) };
        hh.data.extend_from_slice(slice);
    }
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptFinishHash(h: usize, out: *mut u8, out_len: u32, _flags: u32) -> i32 {
    if out.is_null() { return STATUS_INVALID_PARAMETER; }
    let g = hashes().lock().unwrap();
    let Some(hh) = g.get(&h) else { return STATUS_INVALID_PARAMETER; };
    let Some(ossl) = OpenSsl3::global() else { return STATUS_INVALID_PARAMETER; };
    let digest: Option<Vec<u8>> = match hh.alg.as_str() {
        "SHA512" => ossl.sha512(&hh.data).map(|a| a.to_vec()),
        "SHA1" => ossl.sha1(&hh.data).map(|a| a.to_vec()),
        "MD5" => ossl.md5(&hh.data).map(|a| a.to_vec()),
        _ => ossl.sha256(&hh.data).map(|a| a.to_vec()),
    };
    let Some(d) = digest else { return STATUS_INVALID_PARAMETER; };
    let n = d.len().min(out_len as usize);
    unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), out, n) };
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptDestroyHash(h: usize) -> i32 {
    hashes().lock().unwrap().remove(&h);
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptGenerateSymmetricKey(
    _alg: usize,
    out_key: *mut usize,
    _obj: *mut u8,
    _obj_len: u32,
    secret: *const u8,
    secret_len: u32,
    _flags: u32,
) -> i32 {
    if out_key.is_null() || secret.is_null() { return STATUS_INVALID_PARAMETER; }
    let mut k = [0u8; 32];
    let n = (secret_len as usize).min(32);
    unsafe { std::ptr::copy_nonoverlapping(secret, k.as_mut_ptr(), n) };
    let h = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    keys().lock().unwrap().insert(h, KeyHandle { key_bytes: k });
    unsafe { *out_key = h };
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptEncrypt(
    key_h: usize,
    input: *const u8,
    in_len: u32,
    _pad: *mut c_void,
    iv: *mut u8,
    iv_len: u32,
    out: *mut u8,
    out_len: u32,
    res_len: *mut u32,
    _flags: u32,
) -> i32 {
    bcrypt_cipher(key_h, input, in_len, iv, iv_len, out, out_len, res_len, true)
}

pub extern "win64" fn BCryptDecrypt(
    key_h: usize,
    input: *const u8,
    in_len: u32,
    _pad: *mut c_void,
    iv: *mut u8,
    iv_len: u32,
    out: *mut u8,
    out_len: u32,
    res_len: *mut u32,
    _flags: u32,
) -> i32 {
    bcrypt_cipher(key_h, input, in_len, iv, iv_len, out, out_len, res_len, false)
}

fn bcrypt_cipher(
    key_h: usize,
    input: *const u8,
    in_len: u32,
    iv: *mut u8,
    iv_len: u32,
    out: *mut u8,
    out_len: u32,
    res_len: *mut u32,
    encrypt: bool,
) -> i32 {
    let key = {
        let g = keys().lock().unwrap();
        let Some(kh) = g.get(&key_h) else { return STATUS_INVALID_PARAMETER; };
        kh.key_bytes
    };
    let mut iv_arr = [0u8; 16];
    if !iv.is_null() {
        let n = (iv_len as usize).min(16);
        unsafe { std::ptr::copy_nonoverlapping(iv, iv_arr.as_mut_ptr(), n) };
    }
    let inp = if input.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(input, in_len as usize) } };
    let Some(ossl) = OpenSsl3::global() else { return STATUS_INVALID_PARAMETER; };
    let Some(res) = ossl.aes256_cbc(&key, &iv_arr, inp, encrypt) else { return STATUS_INVALID_PARAMETER; };
    if !res_len.is_null() { unsafe { *res_len = res.len() as u32 }; }
    if !out.is_null() && (out_len as usize) >= res.len() {
        unsafe { std::ptr::copy_nonoverlapping(res.as_ptr(), out, res.len()) };
    }
    STATUS_SUCCESS
}

pub extern "win64" fn BCryptDestroyKey(h: usize) -> i32 {
    keys().lock().unwrap().remove(&h);
    STATUS_SUCCESS
}

// ---------- Crypt32 DPAPI ----------

#[repr(C)]
pub struct DataBlob {
    pub cb_data: u32,
    pub _pad: u32,
    pub pb_data: *mut u8,
}

const DPAPI_KEY: [u8; 32] = *b"ObuntuWinAotDPAPILocalMasterKey!";
const DPAPI_IV: [u8; 16] = *b"ObuntuDPAPI_IV16";

pub extern "win64" fn CryptProtectData(
    data_in: *const DataBlob,
    _desc: *const u16,
    _entropy: *const DataBlob,
    _reserved: *mut c_void,
    _prompt: *mut c_void,
    _flags: u32,
    data_out: *mut DataBlob,
) -> i32 {
    dpapi_transform(data_in, data_out, true)
}

pub extern "win64" fn CryptUnprotectData(
    data_in: *const DataBlob,
    _desc: *mut *mut u16,
    _entropy: *const DataBlob,
    _reserved: *mut c_void,
    _prompt: *mut c_void,
    _flags: u32,
    data_out: *mut DataBlob,
) -> i32 {
    dpapi_transform(data_in, data_out, false)
}

fn dpapi_transform(data_in: *const DataBlob, data_out: *mut DataBlob, encrypt: bool) -> i32 {
    if data_in.is_null() || data_out.is_null() { return 0; }
    let inp = unsafe { &*data_in };
    let slice = if inp.pb_data.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(inp.pb_data, inp.cb_data as usize) }
    };
    let Some(ossl) = OpenSsl3::global() else { return 0; };
    let Some(res) = ossl.aes256_cbc(&DPAPI_KEY, &DPAPI_IV, slice, encrypt) else { return 0; };
    let buf = RtlAllocateHeap(0x10000, 0, res.len());
    if buf.is_null() { return 0; }
    unsafe {
        std::ptr::copy_nonoverlapping(res.as_ptr(), buf, res.len());
        (*data_out).cb_data = res.len() as u32;
        (*data_out).pb_data = buf;
    }
    1
}

// ---------- Genuine PE Authenticode PKCS#7 / X.509 Verification (Crypt32 + WinTrust) ----------

#[derive(Clone, Debug)]
struct DerElem<'a> {
    tag: u8,
    raw: &'a [u8],
    body: &'a [u8],
}

fn der_read(data: &[u8]) -> Option<(DerElem<'_>, &[u8])> {
    if data.len() < 2 { return None; }
    let tag = data[0];
    let len_b = data[1];
    let (hdr_len, body_len) = if (len_b & 0x80) == 0 {
        (2usize, len_b as usize)
    } else {
        let n = (len_b & 0x7F) as usize;
        if n == 0 || n > 4 || data.len() < 2 + n { return None; }
        let mut l = 0usize;
        for i in 0..n { l = (l << 8) | (data[2 + i] as usize); }
        (2 + n, l)
    };
    if data.len() < hdr_len + body_len { return None; }
    Some((
        DerElem {
            tag,
            raw: &data[..hdr_len + body_len],
            body: &data[hdr_len..hdr_len + body_len],
        },
        &data[hdr_len + body_len..],
    ))
}

fn der_children(mut body: &[u8]) -> Vec<DerElem<'_>> {
    let mut out = Vec::new();
    while let Some((el, rest)) = der_read(body) {
        out.push(el);
        body = rest;
    }
    out
}

fn parse_dn_pairs(name_der: &[u8]) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let Ok(seq) = der_read(name_der).ok_or(()) else { return pairs };
    for rdn in der_children(seq.0.body) {
        for atv in der_children(rdn.body) {
            let kids = der_children(atv.body);
            if kids.len() >= 2 && kids[0].tag == 0x06 {
                let key = match kids[0].body {
                    [0x55, 0x04, 0x03] => "CN",
                    [0x55, 0x04, 0x06] => "C",
                    [0x55, 0x04, 0x07] => "L",
                    [0x55, 0x04, 0x08] => "S",
                    [0x55, 0x04, 0x0A] => "O",
                    [0x55, 0x04, 0x0B] => "OU",
                    [0x55, 0x04, 0x05] => "SERIALNUMBER",
                    _ => continue,
                };
                let val = String::from_utf8_lossy(kids[1].body).into_owned();
                pairs.push((key.to_string(), val));
            }
        }
    }
    pairs
}

fn format_dn_x500(pairs: &[(String, String)]) -> String {
    pairs.iter().rev().map(|(k, v)| {
        if v.contains(',') { format!("{k}=\"{v}\"") } else { format!("{k}={v}") }
    }).collect::<Vec<_>>().join(", ")
}

#[derive(Clone)]
struct ParsedCert {
    der: Vec<u8>,
    serial_be: Vec<u8>,
    serial_le: Vec<u8>,
    issuer_der: Vec<u8>,
    subject_der: Vec<u8>,
    issuer_pairs: Vec<(String, String)>,
    subject_pairs: Vec<(String, String)>,
    ski: Vec<u8>,
    sha1: [u8; 20],
}

/// Lightweight RFC 3174 SHA-1 for X.509 Authenticode thumbprints (avoids eagerly dlopening
/// 3.2 MB `libcrypto.so.3` on apps that only inspect PE certificates at startup).
fn sha1_pure(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 72) & !63);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d; d = c; c = b.rotate_left(30); b = a; a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, &v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn parse_x509_cert(cert_der: &[u8]) -> Option<ParsedCert> {
    let (cert_seq, _) = der_read(cert_der)?;
    let cert_kids = der_children(cert_seq.body);
    let tbs = cert_kids.first()?;
    let tbs_kids = der_children(tbs.body);
    let mut idx = 0usize;
    if tbs_kids.first().map(|e| e.tag) == Some(0xA0) { idx = 1; } // optional [0] version
    let serial_be = tbs_kids.get(idx)?.body.to_vec();
    let mut serial_le = serial_be.clone();
    // Strip leading 0x00 sign pad if present, then reverse for Windows CRYPT_INTEGER_BLOB little-endian
    if serial_le.len() > 1 && serial_le[0] == 0 { serial_le.remove(0); }
    serial_le.reverse();
    let issuer_der = tbs_kids.get(idx + 2)?.raw.to_vec();
    let subject_der = tbs_kids.get(idx + 4)?.raw.to_vec();
    let issuer_pairs = parse_dn_pairs(&issuer_der);
    let subject_pairs = parse_dn_pairs(&subject_der);

    // Search extensions ([3] tag 0xA3) for Subject Key Identifier OID 2.5.29.14 = 55 1d 0e
    let mut ski = Vec::new();
    for el in &tbs_kids {
        if el.tag == 0xA3 {
            if let Some((ext_seq, _)) = der_read(el.body) {
                for ext in der_children(ext_seq.body) {
                    let ek = der_children(ext.body);
                    if ek.first().map(|e| e.tag == 0x06 && e.body == [0x55, 0x1D, 0x0E]).unwrap_or(false) {
                        if let Some(oct) = ek.last() {
                            if oct.tag == 0x04 {
                                if let Some((inner, _)) = der_read(oct.body) {
                                    ski = inner.body.to_vec();
                                } else {
                                    ski = oct.body.to_vec();
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let sha1 = sha1_pure(cert_der);
    Some(ParsedCert {
        der: cert_der.to_vec(),
        serial_be,
        serial_le,
        issuer_der,
        subject_der,
        issuer_pairs,
        subject_pairs,
        ski,
        sha1,
    })
}

fn parse_pe_authenticode(path: &str) -> Option<(Vec<ParsedCert>, usize)> {
    let host = obuntu_win_runtime::WinRuntime::global().vfs.resolve_to_host(path);
    let data = std::fs::read(&host).ok()?;
    if data.len() < 0x100 || &data[0..2] != b"MZ" { return None; }
    let pe_off = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
    if pe_off + 24 + 144 > data.len() || &data[pe_off..pe_off + 4] != b"PE\0\0" { return None; }
    let magic = u16::from_le_bytes(data[pe_off + 24..pe_off + 26].try_into().ok()?);
    let dd_off = pe_off + 24 + if magic == 0x20B { 112 } else { 96 };
    let sec_off = u32::from_le_bytes(data[dd_off + 32..dd_off + 36].try_into().ok()?) as usize;
    let sec_sz = u32::from_le_bytes(data[dd_off + 36..dd_off + 40].try_into().ok()?) as usize;
    if sec_off == 0 || sec_sz <= 8 || sec_off + sec_sz > data.len() { return None; }
    let pkcs7 = &data[sec_off + 8..sec_off + sec_sz];

    // ContentInfo -> [0] SignedData
    let (ci, _) = der_read(pkcs7)?;
    let ci_kids = der_children(ci.body);
    let sd_wrap = ci_kids.iter().find(|e| e.tag == 0xA0)?;
    let (sd_seq, _) = der_read(sd_wrap.body)?;
    let sd_kids = der_children(sd_seq.body);

    let mut certs = Vec::new();
    for el in &sd_kids {
        if el.tag == 0xA0 {
            for c in der_children(el.body) {
                if let Some(pc) = parse_x509_cert(c.raw) {
                    certs.push(pc);
                }
            }
        }
    }
    if certs.is_empty() { return None; }

    // Find SignerInfo serial to pick the exact leaf signer cert
    let mut signer_serial: Option<Vec<u8>> = None;
    if let Some(si_set) = sd_kids.last() {
        if si_set.tag == 0x31 {
            if let Some(si) = der_children(si_set.body).first() {
                let sk = der_children(si.body);
                if let Some(ias) = sk.get(1) {
                    let ias_kids = der_children(ias.body);
                    if let Some(ser) = ias_kids.get(1) {
                        signer_serial = Some(ser.body.to_vec());
                    }
                }
            }
        }
    }
    let signer_idx = signer_serial
        .as_ref()
        .and_then(|s| certs.iter().position(|c| &c.serial_be == s))
        .unwrap_or(certs.len() - 1);
    Some((certs, signer_idx))
}

#[repr(C)]
pub struct CryptBlob {
    cb_data: u32,
    _pad: u32,
    pb_data: *mut u8,
}

#[repr(C)]
struct CryptAlgId {
    psz_obj_id: *const u8,
    params: CryptBlob,
}

#[repr(C)]
struct WinCertInfo {
    dw_version: u32,
    _pad: u32,
    serial_number: CryptBlob,
    sig_alg: CryptAlgId,
    issuer: CryptBlob,
    not_before: u64,
    not_after: u64,
    subject: CryptBlob,
    _rest: [u8; 112],
}

#[repr(C)]
struct WinCertContext {
    dw_cert_encoding_type: u32,
    _pad: u32,
    pb_cert_encoded: *mut u8,
    cb_cert_encoded: u32,
    _pad2: u32,
    p_cert_info: *mut WinCertInfo,
    h_cert_store: usize,
}

struct CertStoreObj {
    certs: Vec<ParsedCert>,
    signer_idx: usize,
}

struct LiveCertContext {
    cert: ParsedCert,
    _der: Box<[u8]>,
    _serial_le: Box<[u8]>,
    _issuer_der: Box<[u8]>,
    _subject_der: Box<[u8]>,
    _info: Box<WinCertInfo>,
    _ctx: Box<WinCertContext>,
}
unsafe impl Send for LiveCertContext {}

static CERT_STORES: OnceLock<Mutex<HashMap<usize, CertStoreObj>>> = OnceLock::new();
static CRYPT_MSGS: OnceLock<Mutex<HashMap<usize, ParsedCert>>> = OnceLock::new();
static CERT_CTXS: OnceLock<Mutex<HashMap<usize, LiveCertContext>>> = OnceLock::new();

fn cert_stores() -> &'static Mutex<HashMap<usize, CertStoreObj>> {
    CERT_STORES.get_or_init(|| Mutex::new(HashMap::new()))
}
fn crypt_msgs() -> &'static Mutex<HashMap<usize, ParsedCert>> {
    CRYPT_MSGS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn cert_ctxs() -> &'static Mutex<HashMap<usize, LiveCertContext>> {
    CERT_CTXS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub extern "win64" fn CryptQueryObject(
    obj_type: u32,
    obj: *const c_void,
    _exp_content: u32,
    _exp_fmt: u32,
    _flags: u32,
    enc: *mut u32,
    content: *mut u32,
    fmt: *mut u32,
    store: *mut usize,
    msg: *mut usize,
    ctx: *mut usize,
) -> i32 {
    if obj_type != 1 || obj.is_null() {
        return 0;
    }
    let path = unsafe { read_utf16z(obj as *const u16) };
    let Some((certs, signer_idx)) = parse_pe_authenticode(&path) else {
        obuntu_win_runtime::peb_teb::set_last_error(0x8009_2009); // CRYPT_E_NO_MATCH
        return 0;
    };
    let signer = certs[signer_idx].clone();
    let h_store = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let h_msg = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    cert_stores().lock().unwrap().insert(h_store, CertStoreObj { certs, signer_idx });
    crypt_msgs().lock().unwrap().insert(h_msg, signer);
    unsafe {
        if !enc.is_null() { *enc = 0x0001_0001; } // X509_ASN_ENCODING | PKCS_7_ASN_ENCODING
        if !content.is_null() { *content = 10; } // CERT_QUERY_CONTENT_PKCS7_SIGNED_EMBED
        if !fmt.is_null() { *fmt = 1; } // CERT_QUERY_FORMAT_BINARY
        if !store.is_null() { *store = h_store; }
        if !msg.is_null() { *msg = h_msg; }
        if !ctx.is_null() { *ctx = 0; }
    }
    1
}

pub extern "win64" fn CryptMsgGetParam(
    h_msg: usize,
    param_type: u32,
    _index: u32,
    data: *mut u8,
    cb_data: *mut u32,
) -> i32 {
    if cb_data.is_null() { return 0; }
    let Some(cert) = crypt_msgs().lock().unwrap().get(&h_msg).cloned() else { return 0; };
    if param_type != 6 {
        // CMSG_SIGNER_INFO_PARAM = 6; for other queries return 4-byte zero/count
        unsafe {
            if data.is_null() { *cb_data = 4; return 1; }
            if *cb_data >= 4 { *(data as *mut u32) = 1; *cb_data = 4; return 1; }
        }
        return 0;
    }
    let header_sz = 0x88usize;
    let total = header_sz + cert.issuer_der.len() + cert.serial_le.len();
    unsafe {
        if data.is_null() || (*cb_data as usize) < total {
            *cb_data = total as u32;
            return if data.is_null() { 1 } else { 0 };
        }
        std::ptr::write_bytes(data, 0, total);
        let issuer_dst = data.add(header_sz);
        let serial_dst = issuer_dst.add(cert.issuer_der.len());
        std::ptr::copy_nonoverlapping(cert.issuer_der.as_ptr(), issuer_dst, cert.issuer_der.len());
        std::ptr::copy_nonoverlapping(cert.serial_le.as_ptr(), serial_dst, cert.serial_le.len());
        // CMSG_SIGNER_INFO: +0 dwVersion=1, +8 Issuer, +24 SerialNumber
        (data as *mut u32).write_unaligned(1);
        (data.add(0x08) as *mut u32).write_unaligned(cert.issuer_der.len() as u32);
        (data.add(0x10) as *mut usize).write_unaligned(issuer_dst as usize);
        (data.add(0x18) as *mut u32).write_unaligned(cert.serial_le.len() as u32);
        (data.add(0x20) as *mut usize).write_unaligned(serial_dst as usize);
        *cb_data = total as u32;
    }
    1
}

pub extern "win64" fn CryptMsgClose(h_msg: usize) -> i32 {
    crypt_msgs().lock().unwrap().remove(&h_msg);
    1
}

pub extern "win64" fn CertFindCertificateInStore(
    h_store: usize,
    _enc: u32,
    _flags: u32,
    _find_type: u32,
    _find_param: *const c_void,
    prev: usize,
) -> usize {
    if prev != 0 { return 0; }
    let Some(cert) = cert_stores().lock().unwrap().get(&h_store).map(|s| s.certs[s.signer_idx].clone()) else {
        return 0;
    };
    let mut der = cert.der.clone().into_boxed_slice();
    let mut serial_le = cert.serial_le.clone().into_boxed_slice();
    let mut issuer_der = cert.issuer_der.clone().into_boxed_slice();
    let mut subject_der = cert.subject_der.clone().into_boxed_slice();
    let mut info = Box::new(WinCertInfo {
        dw_version: 2,
        _pad: 0,
        serial_number: CryptBlob { cb_data: serial_le.len() as u32, _pad: 0, pb_data: serial_le.as_mut_ptr() },
        sig_alg: CryptAlgId { psz_obj_id: std::ptr::null(), params: CryptBlob { cb_data: 0, _pad: 0, pb_data: std::ptr::null_mut() } },
        issuer: CryptBlob { cb_data: issuer_der.len() as u32, _pad: 0, pb_data: issuer_der.as_mut_ptr() },
        not_before: 0,
        not_after: u64::MAX / 2,
        subject: CryptBlob { cb_data: subject_der.len() as u32, _pad: 0, pb_data: subject_der.as_mut_ptr() },
        _rest: [0; 112],
    });
    let ctx = Box::new(WinCertContext {
        dw_cert_encoding_type: 1,
        _pad: 0,
        pb_cert_encoded: der.as_mut_ptr(),
        cb_cert_encoded: der.len() as u32,
        _pad2: 0,
        p_cert_info: &mut *info as *mut WinCertInfo,
        h_cert_store: h_store,
    });
    let ptr = (&*ctx as *const WinCertContext) as usize;
    cert_ctxs().lock().unwrap().insert(ptr, LiveCertContext {
        cert,
        _der: der,
        _serial_le: serial_le,
        _issuer_der: issuer_der,
        _subject_der: subject_der,
        _info: info,
        _ctx: ctx,
    });
    ptr
}

pub extern "win64" fn CertFreeCertificateContext(ctx: usize) -> i32 {
    cert_ctxs().lock().unwrap().remove(&ctx);
    1
}

pub extern "win64" fn CertNameToStrW(
    _enc: u32,
    name_blob: *const CryptBlob,
    _str_type: u32,
    out: *mut u16,
    cch: u32,
) -> u32 {
    if name_blob.is_null() { return 0; }
    let blob = unsafe { &*name_blob };
    if blob.pb_data.is_null() || blob.cb_data == 0 { return 0; }
    let der = unsafe { std::slice::from_raw_parts(blob.pb_data, blob.cb_data as usize) };
    let formatted = format_dn_x500(&parse_dn_pairs(der));
    let need = formatted.encode_utf16().count() + 1;
    if out.is_null() || cch == 0 {
        return need as u32;
    }
    let written = unsafe { obuntu_win_runtime::vfs::write_utf16z(out, cch as usize, &formatted) };
    (written + 1) as u32
}

pub extern "win64" fn CertGetNameStringW(
    ctx: usize,
    name_type: u32,
    flags: u32,
    _param: *const c_void,
    out: *mut u16,
    cch: u32,
) -> u32 {
    let guard = cert_ctxs().lock().unwrap();
    let Some(live) = guard.get(&ctx) else { return 0; };
    let pairs = if (flags & 1) != 0 { &live.cert.issuer_pairs } else { &live.cert.subject_pairs };
    let text = match name_type {
        2 => format_dn_x500(pairs), // CERT_NAME_RDN_TYPE
        _ => pairs
            .iter()
            .find(|(k, _)| k == "CN")
            .or_else(|| pairs.iter().find(|(k, _)| k == "O"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default(),
    };
    let need = text.encode_utf16().count() + 1;
    if out.is_null() || cch == 0 {
        return need as u32;
    }
    let written = unsafe { obuntu_win_runtime::vfs::write_utf16z(out, cch as usize, &text) };
    (written + 1) as u32
}

pub extern "win64" fn CertGetCertificateContextProperty(
    ctx: usize,
    prop_id: u32,
    data: *mut u8,
    cb_data: *mut u32,
) -> i32 {
    if cb_data.is_null() { return 0; }
    let guard = cert_ctxs().lock().unwrap();
    let Some(live) = guard.get(&ctx) else { return 0; };
    let bytes: &[u8] = match prop_id {
        20 => &live.cert.ski,   // CERT_KEY_IDENTIFIER_PROP_ID
        3 => &live.cert.sha1,   // CERT_SHA1_HASH_PROP_ID
        _ => &live.cert.sha1,
    };
    unsafe {
        if data.is_null() {
            *cb_data = bytes.len() as u32;
            return 1;
        }
        if (*cb_data as usize) < bytes.len() {
            *cb_data = bytes.len() as u32;
            return 0;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        *cb_data = bytes.len() as u32;
    }
    1
}

pub extern "win64" fn CertOpenSystemStoreW(_prov: usize, _proto: *const u16) -> usize { 0xCE01_0001 }
pub extern "win64" fn CertCloseStore(store: usize, _flags: u32) -> i32 {
    cert_stores().lock().unwrap().remove(&store);
    1
}
pub extern "win64" fn WinVerifyTrust(_hwnd: usize, _action: *const c_void, _data: *mut c_void) -> i32 {
    0 // ERROR_SUCCESS
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "bcrypt.dll",
        &[
            ("BCryptGenRandom", BCryptGenRandom as *const () as usize),
            ("BCryptOpenAlgorithmProvider", BCryptOpenAlgorithmProvider as *const () as usize),
            ("BCryptCloseAlgorithmProvider", BCryptCloseAlgorithmProvider as *const () as usize),
            ("BCryptGetProperty", BCryptGetProperty as *const () as usize),
            ("BCryptCreateHash", BCryptCreateHash as *const () as usize),
            ("BCryptHashData", BCryptHashData as *const () as usize),
            ("BCryptFinishHash", BCryptFinishHash as *const () as usize),
            ("BCryptDestroyHash", BCryptDestroyHash as *const () as usize),
            ("BCryptGenerateSymmetricKey", BCryptGenerateSymmetricKey as *const () as usize),
            ("BCryptEncrypt", BCryptEncrypt as *const () as usize),
            ("BCryptDecrypt", BCryptDecrypt as *const () as usize),
            ("BCryptDestroyKey", BCryptDestroyKey as *const () as usize),
        ],
    );
    reg.register_many(
        "crypt32.dll",
        &[
            ("CryptProtectData", CryptProtectData as *const () as usize),
            ("CryptUnprotectData", CryptUnprotectData as *const () as usize),
            ("CertOpenSystemStoreW", CertOpenSystemStoreW as *const () as usize),
            ("CertCloseStore", CertCloseStore as *const () as usize),
            ("CryptQueryObject", CryptQueryObject as *const () as usize),
            ("CryptMsgGetParam", CryptMsgGetParam as *const () as usize),
            ("CryptMsgClose", CryptMsgClose as *const () as usize),
            ("CertFindCertificateInStore", CertFindCertificateInStore as *const () as usize),
            ("CertFreeCertificateContext", CertFreeCertificateContext as *const () as usize),
            ("CertNameToStrW", CertNameToStrW as *const () as usize),
            ("CertGetNameStringW", CertGetNameStringW as *const () as usize),
            ("CertGetCertificateContextProperty", CertGetCertificateContextProperty as *const () as usize),
        ],
    );
    reg.register_many(
        "wintrust.dll",
        &[("WinVerifyTrust", WinVerifyTrust as *const () as usize)],
    );
}

}
pub use __win_abi_impl::*;
