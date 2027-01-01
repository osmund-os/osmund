//! Frames, signatures and the pairing password.
//!
//! The keys are the phone companion's (mobile/osmund-companion/PROTOCOL.md): one P-256 key
//! per phone, one for the desktop, and the same text is signed. A phone paired with the
//! companion needs nothing new here, and removing it there removes it here.

use std::io::{self, Read, Write};

use aes_gcm::{aead::{Aead, KeyInit, Payload}, Aes256Gcm};
use p256::ecdsa::{signature::{Signer, Verifier}, Signature, SigningKey, VerifyingKey};
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Signed in place of the companion's method and path, so a signature made for one
/// service is never good for the other.
const METHOD: &str = "HUB";
const PATH: &str = "/hub/1";
/// How far a phone's clock may be off, as the companion has it.
pub const SKEW_SECS: u64 = 60;

// ---- frames: a 4-byte big-endian length, then that many bytes ---------------------------

pub fn write_frame(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let n = u32::try_from(bytes.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too big"))?;
    w.write_all(&n.to_be_bytes())?;
    w.write_all(bytes)?;
    w.flush()
}

/// Reads one frame. The buffer grows with what really arrives, so a frame that only
/// claims to be big costs nothing. Over `max`: `InvalidData`.
pub fn read_frame(r: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too big"));
    }
    let mut out = Vec::with_capacity(n.min(64 * 1024));
    r.take(n as u64).read_to_end(&mut out)?;
    if out.len() != n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(out)
}

// ---- small helpers ----------------------------------------------------------------------

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// URL-safe base64 without `=`.
pub fn b64u(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

pub fn unb64u(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.chunks(4) {
        if c.len() == 1 {
            return None;
        }
        let mut n = 0u32;
        for i in 0..4 {
            let v = match c.get(i) {
                Some(x) => B64.iter().position(|b| b == x)? as u32,
                None => 0,
            };
            n = n << 6 | v;
        }
        out.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    Some(out)
}

/// Random bytes from the system. Errors are passed on: a guessable key is never made.
pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(format!("no random numbers from the system: {e}")))?;
    Ok(b)
}

pub fn new_nonce() -> io::Result<String> {
    Ok(b64u(&random::<16>()?))
}

/// 16 to 64 of `A-Za-z0-9_-`.
pub fn good_nonce(s: &str) -> bool {
    (16..=64).contains(&s.len()) && s.bytes().all(|b| B64.contains(&b))
}

pub fn new_key() -> io::Result<SecretKey> {
    loop {
        // Nearly every 32 bytes are a key; the few that aren't are drawn again.
        if let Ok(k) = SecretKey::from_slice(&random::<32>()?) {
            return Ok(k);
        }
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The 65 bytes `0x04 || X || Y`.
pub fn public_raw(key: &SecretKey) -> Vec<u8> {
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    key.public_key().to_encoded_point(false).as_bytes().to_vec()
}

/// What the pairing link carries to recognise a desktop by.
pub fn fingerprint(public: &[u8]) -> String {
    b64u(&Sha256::digest(public)[..16])
}

pub fn sign(key: &SecretKey, text: &[u8]) -> String {
    let s: Signature = SigningKey::from(key).sign(text);
    b64u(&s.to_bytes())
}

pub fn verify(public: &[u8], text: &[u8], sig: &str) -> bool {
    let Some(sig) = unb64u(sig).and_then(|s| Signature::from_slice(&s).ok()) else { return false };
    public.len() == 65 && VerifyingKey::from_sec1_bytes(public).is_ok_and(|k| k.verify(text, &sig).is_ok())
}

/// The companion's texts to sign.
pub fn request_text(method: &str, path: &str, ts: &str, nonce: &str, body: &[u8], session: &str) -> String {
    format!("req\n{method}\n{path}\n{ts}\n{nonce}\n{}\n{session}", sha256_hex(body))
}
pub fn response_text(nonce: &str, status: u64, body: &[u8]) -> String {
    format!("resp\n{nonce}\n{status}\n{}", sha256_hex(body))
}
pub fn pair_text(token: &str, name: &str, nonce: &str) -> String {
    format!("pair\n{token}\n{name}\n{nonce}")
}

// ---- requests and answers ---------------------------------------------------------------

/// The first frame of a connection from a paired phone. `body` is the request as text, so
/// what was signed is exactly what is read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Envelope {
    pub v: u32,
    pub device: String,
    pub ts: u64,
    pub nonce: String,
    /// A word the desktop picked when it started: what was sent before a restart is no good after it.
    pub epoch: String,
    pub body: String,
    pub sig: String,
}

impl Envelope {
    fn text(&self) -> String {
        request_text(METHOD, PATH, &self.ts.to_string(), &self.nonce, self.body.as_bytes(), &self.epoch)
    }

    pub fn sign(key: &SecretKey, device: &str, epoch: &str, ts: u64, body: String) -> io::Result<Envelope> {
        let mut e = Envelope {
            v: super::proto::VERSION,
            device: device.into(),
            ts,
            nonce: new_nonce()?,
            epoch: epoch.into(),
            body,
            sig: String::new(),
        };
        e.sig = sign(key, e.text().as_bytes());
        Ok(e)
    }

    pub fn verify(&self, public: &[u8]) -> bool {
        good_nonce(&self.nonce) && verify(public, self.text().as_bytes(), &self.sig)
    }
}

/// Every JSON frame a desktop sends. Signed with its identity key over the request's nonce
/// and the frame's place, so none can be made up, repeated, dropped from the middle or swapped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signed {
    pub body: String,
    pub sig: String,
}

fn answer_text(nonce: &str, n: u64, body: &str) -> String {
    response_text(&format!("hub.{nonce}"), n, body.as_bytes())
}

impl Signed {
    pub fn new(key: &SecretKey, nonce: &str, n: u64, body: String) -> Signed {
        let sig = sign(key, answer_text(nonce, n, &body).as_bytes());
        Signed { body, sig }
    }
    pub fn verify(&self, public: &[u8], nonce: &str, n: u64) -> bool {
        verify(public, answer_text(nonce, n, &self.body).as_bytes(), &self.sig)
    }
}

// ---- the desktop's login password, once, when pairing -----------------------------------

/// Encrypts it so that only the desktop's own key opens it: PROTOCOL.md, section 5.
pub fn seal_password(enc_pub: &[u8], password: &[u8], token: &str, nonce: &str) -> io::Result<String> {
    seal_with(&new_key()?, random::<12>()?, enc_pub, password, &format!("pair|{token}|{nonce}"))
}

fn seal_with(eph: &SecretKey, iv: [u8; 12], enc_pub: &[u8], password: &[u8], bind: &str) -> io::Result<String> {
    let bad = |_| io::Error::new(io::ErrorKind::InvalidData, "the computer's key is damaged");
    let to = PublicKey::from_sec1_bytes(enc_pub).map_err(bad)?;
    let shared = p256::ecdh::diffie_hellman(eph.to_nonzero_scalar(), to.as_affine());
    let mut key = zeroize::Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(None, shared.raw_secret_bytes())
        .expand(format!("obuntu-phone/pw/v1|{bind}").as_bytes(), &mut *key)
        .map_err(|_| io::Error::other("no key"))?;
    let ct = Aes256Gcm::new((&*key).into())
        .encrypt(&iv.into(), Payload { msg: password, aad: bind.as_bytes() })
        .map_err(|_| io::Error::other("couldn't encrypt"))?;
    Ok(b64u(&[public_raw(eph).as_slice(), &iv, &ct].concat()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn key(byte: u8) -> SecretKey {
        SecretKey::from_slice(&[byte; 32]).unwrap()
    }

    /// The companion's own test vectors: the phone apps, its Python and this agree byte for byte.
    #[test]
    fn agrees_with_the_companion() {
        let v: Value =
            serde_json::from_str(include_str!("../../../../../mobile/osmund-companion/test-vectors.json")).unwrap();
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or_else(|| panic!("{p}")).to_string();
        let (id, enc, dev) = (key(0x11), key(0x22), key(0x33));
        assert_eq!(b64u(&public_raw(&id)), s("/keys/identity/public_raw_b64u"));
        assert_eq!(fingerprint(&public_raw(&id)), s("/keys/identity/fingerprint"));
        assert!(verify(&public_raw(&id), &[b"enc\n", public_raw(&enc).as_slice()].concat(), &s("/keys/enc/enc_sig_b64u")));

        let (token, name, nonce) = (s("/pairing/token"), s("/pairing/name"), s("/pairing/nonce"));
        assert_eq!(pair_text(&token, &name, &nonce), s("/pairing/pair_message_utf8"));
        assert!(verify(&public_raw(&dev), pair_text(&token, &name, &nonce).as_bytes(), &s("/pairing/pair_sig_b64u")));
        let iv: [u8; 12] = std::array::from_fn(|i| i as u8);
        let pw = s("/pairing/password_utf8");
        assert_eq!(
            seal_with(&key(0x44), iv, &public_raw(&enc), pw.as_bytes(), &s("/pairing/pair_bind")).unwrap(),
            s("/pairing/pw_blob_b64u")
        );
        let r = "/signed_request_response";
        let g = |k: &str| s(&format!("{r}/{k}"));
        let text = request_text(&g("method"), &g("path"), &g("ts"), &g("nonce"), g("body_utf8").as_bytes(), &g("session"));
        assert_eq!(text, g("request_message_utf8"));
        assert!(verify(&public_raw(&dev), text.as_bytes(), &g("request_sig_b64u")));
    }

    #[test]
    fn base64_goes_both_ways() {
        for n in 0..70usize {
            let b: Vec<u8> = (0..n).map(|i| (i * 37) as u8).collect();
            assert_eq!(unb64u(&b64u(&b)).as_deref(), Some(b.as_slice()));
        }
        assert_eq!(unb64u("a"), None);
        assert_eq!(unb64u("ab+/"), None);
    }

    #[test]
    fn a_signature_covers_every_part() {
        let k = key(7);
        let e = Envelope::sign(&k, "0123456789abcdef", "ep", 1000, "{\"op\":\"list\"}".into()).unwrap();
        let p = public_raw(&k);
        assert!(e.verify(&p));
        for change in [
            |e: &mut Envelope| e.ts += 1,
            |e: &mut Envelope| e.epoch.push('x'),
            |e: &mut Envelope| e.body.push(' '),
            |e: &mut Envelope| e.nonce = "another-nonce-0000".into(),
            |e: &mut Envelope| e.nonce = "short".into(),
            |e: &mut Envelope| e.sig.clear(),
        ] {
            let mut x = e.clone();
            change(&mut x);
            assert!(!x.verify(&p));
        }
        assert!(!e.verify(&public_raw(&key(8))));
        let a = Signed::new(&k, &e.nonce, 3, "x".into());
        assert!(a.verify(&p, &e.nonce, 3) && !a.verify(&p, &e.nonce, 4) && !a.verify(&p, "other-nonce-000000", 3));
    }

    #[test]
    fn frames() {
        let mut b = Vec::new();
        write_frame(&mut b, b"hello").unwrap();
        assert_eq!(read_frame(&mut b.as_slice(), 5).unwrap(), b"hello");
        assert_eq!(read_frame(&mut b.as_slice(), 4).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read_frame(&mut &b[..7], 5).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert!(read_frame(&mut [0xff; 8].as_slice(), 1 << 20).is_err());
    }
}
