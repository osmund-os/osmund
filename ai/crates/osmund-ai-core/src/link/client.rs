//! The phone's side. Every call opens a connection, asks one thing and closes it.
//! Blocking: call it off the UI thread.

use std::io::{self, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use p256::SecretKey;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use super::auth::{self, Envelope, Signed};
use super::proto::*;
use crate::model::*;
use crate::usage::{parse_usage, UsageChip};

type Result<T> = std::result::Result<T, LinkError>;

const CONNECT: Duration = Duration::from_secs(6);
/// The hub may ask every AI tool for its models before it answers.
const ANSWER: Duration = Duration::from_secs(90);
const WATCH: Duration = Duration::from_secs(PING_SECS * 3);

/// What a phone keeps after pairing. It holds the phone's private key: keep it in a
/// file only its owner can read (`save` does).
#[derive(Clone, Serialize, Deserialize)]
pub struct Pairing {
    /// The desktop's Tailscale address.
    pub address: IpAddr,
    pub port: u16,
    /// The name this phone was given.
    pub name: String,
    pub device: String,
    /// The desktop's identity key. Nothing it doesn't sign is believed.
    desktop_key: String,
    secret: String,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pairing({} with {}:{})", self.device, self.address, self.port)
    }
}

impl Pairing {
    pub fn load(path: &Path) -> io::Result<Pairing> {
        serde_json::from_slice(&std::fs::read(path)?).map_err(io::Error::other)
    }

    /// Writes it as 0600, all or nothing.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(&serde_json::to_vec(self).map_err(io::Error::other)?)?;
        f.sync_all()?;
        std::fs::rename(tmp, path)
    }
}

fn offline(e: io::Error) -> LinkError {
    LinkError::new(Code::Offline, format!("The computer didn't answer ({e})."))
}

fn odd(what: impl std::fmt::Display) -> LinkError {
    LinkError::new(Code::Other, format!("The computer sent something unexpected: {what}"))
}

fn connect(addr: IpAddr, port: u16) -> Result<TcpStream> {
    let s = TcpStream::connect_timeout(&SocketAddr::new(addr, port), CONNECT).map_err(offline)?;
    s.set_read_timeout(Some(ANSWER)).map_err(offline)?;
    s.set_write_timeout(Some(ANSWER)).map_err(offline)?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

fn error_in(v: &Value) -> Option<LinkError> {
    let e = v.get("error").and_then(Value::as_str)?;
    let code = v.get("code").and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or(Code::Other);
    Some(LinkError::new(code, e))
}

/// The answers to one request, each checked against the desktop's key.
struct Answers {
    stream: TcpStream,
    key: Arc<Vec<u8>>,
    nonce: String,
    n: u64,
}

impl Answers {
    fn next(&mut self) -> Result<Value> {
        let raw = auth::read_frame(&mut self.stream, MAX_ANSWER).map_err(offline)?;
        let v: Value = serde_json::from_slice(&raw).map_err(odd)?;
        // Turned away at the door, before this phone could say who it is, so it isn't signed.
        // It can only ever be a refusal.
        if let Some(e) = (v.get("sig").is_none() && self.n == 0).then(|| error_in(&v)).flatten() {
            return Err(e);
        }
        let a: Signed = serde_json::from_value(v).map_err(odd)?;
        if !a.verify(&self.key, &self.nonce, self.n) {
            return Err(LinkError::new(Code::Other, "The answer isn't from the computer this phone is paired with."));
        }
        self.n += 1;
        serde_json::from_str(&a.body).map_err(odd)
    }
}

// ---- pairing ----------------------------------------------------------------------------

/// What the desktop's pairing code says: `obuntu-phone pair`, the QR in Phone companion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    pub token: String,
    /// Recognises the desktop's identity key.
    pub fingerprint: String,
    /// `host:port` of the companion, in the order given.
    pub hosts: Vec<String>,
}

fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        out.push(if c == b'%' {
            let hex = [b.next()?, b.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            c
        });
    }
    String::from_utf8(out).ok()
}

/// Tailscale's own ranges.
pub fn is_tailnet(a: IpAddr) -> bool {
    match a {
        IpAddr::V4(v) => v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

impl PairLink {
    /// `https://host:port/pair#t=..&k=..[&h=..]`, `osm1://pair?u=..&t=..&k=..` or `obp1://`.
    pub fn parse(text: &str) -> Option<PairLink> {
        let text = text.trim();
        let (mut hosts, query) = match text.strip_prefix("https://") {
            Some(rest) => {
                let (host, q) = rest.split_once("/pair#")?;
                (vec![host.to_string()], q)
            }
            None => (Vec::new(), ["osm1://pair?", "osmund://pair?", "obp1://pair?"].iter().find_map(|p| text.strip_prefix(p))?),
        };
        let (mut token, mut fingerprint) = (String::new(), String::new());
        for kv in query.split('&') {
            let (k, v) = kv.split_once('=')?;
            let v = percent_decode(v)?;
            match k {
                "t" => token = v,
                "k" => fingerprint = v,
                "u" => hosts.push(v.strip_prefix("https://")?.trim_end_matches('/').to_string()),
                "h" => hosts.extend(v.split(',').map(str::to_string)),
                _ => {}
            }
        }
        (auth::good_nonce(&token) && fingerprint.len() == 22 && !hosts.is_empty())
            .then_some(PairLink { token, fingerprint, hosts })
    }

    /// The desktop's Tailscale address. The link may name its other networks too.
    fn address(&self) -> Option<IpAddr> {
        use std::net::ToSocketAddrs;
        self.hosts
            .iter()
            .filter_map(|h| h.to_socket_addrs().ok())
            .flatten()
            .map(|a| a.ip())
            .find(|a| is_tailnet(*a) || a.is_loopback())
    }
}

/// Pairing in two steps, because a person types the desktop's login password in between.
pub struct Pairer {
    link: PairLink,
    address: IpAddr,
    port: u16,
    desktop_key: Vec<u8>,
    enc_pub: Vec<u8>,
    user: String,
}

impl Pairer {
    /// Fetches the desktop's keys and checks that they are the ones in the link.
    pub fn begin(link: PairLink, port: u16) -> Result<Pairer> {
        let address = link.address().ok_or_else(|| {
            LinkError::new(Code::Offline, "That code has no Tailscale address. Turn Tailscale on on both, then make a new code.")
        })?;
        let v = plain(address, port, &serde_json::json!({ "pairkey": true }))?;
        let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        let (desktop_key, enc_pub) =
            (auth::unb64u(get("srv_pub")).unwrap_or_default(), auth::unb64u(get("enc_pub")).unwrap_or_default());
        if auth::fingerprint(&desktop_key) != link.fingerprint
            || !auth::verify(&desktop_key, &[b"enc\n", enc_pub.as_slice()].concat(), get("enc_sig"))
        {
            return Err(LinkError::new(Code::Unpaired, "That isn't the computer in the code, so it wasn't paired."));
        }
        if v.get("require_pq") == Some(&Value::Bool(true)) {
            return Err(LinkError::new(
                Code::NotAllowed,
                "That computer takes quantum-safe phones only, and this phone can't do that yet.",
            ));
        }
        let user = get("user").to_string();
        Ok(Pairer { link, address, port, desktop_key, enc_pub, user })
    }

    /// Whose password to ask for.
    pub fn user(&self) -> &str {
        &self.user
    }

    /// `name` is what the desktop will call this phone. The password is encrypted for the desktop's
    /// own key and kept nowhere. `WrongPassword`: try again, the code is still good.
    pub fn finish(&self, name: &str, password: &str) -> Result<Client> {
        let other = |e: io::Error| LinkError::new(Code::Other, e.to_string());
        let key = auth::new_key().map_err(other)?;
        let nonce = auth::new_nonce().map_err(other)?;
        let pw = auth::seal_password(&self.enc_pub, password.as_bytes(), &self.link.token, &nonce).map_err(other)?;
        let v = plain(
            self.address,
            self.port,
            &serde_json::json!({ "pair": {
                "token": self.link.token, "name": name, "pub": auth::b64u(&auth::public_raw(&key)), "nonce": nonce,
                "sig": auth::sign(&key, auth::pair_text(&self.link.token, name, &nonce).as_bytes()), "pw": pw,
            }}),
        )?;
        let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        let body = get("body");
        if !auth::verify(&self.desktop_key, auth::response_text(&nonce, 200, body.as_bytes()).as_bytes(), get("sig")) {
            return Err(LinkError::new(Code::Unpaired, "The answer isn't from the computer in the code."));
        }
        let a: Value = serde_json::from_str(body).map_err(odd)?;
        let word = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Client::new(Pairing {
            address: self.address,
            port: self.port,
            name: word("name"),
            device: word("device"),
            desktop_key: auth::b64u(&self.desktop_key),
            secret: auth::b64u(&key.to_bytes()),
        })
    }
}

/// One exchange before there is a key: the answer is checked by whoever asks.
fn plain(address: IpAddr, port: u16, ask: &Value) -> Result<Value> {
    let mut s = connect(address, port)?;
    auth::write_frame(&mut s, ask.to_string().as_bytes()).map_err(offline)?;
    let raw = auth::read_frame(&mut s, MAX_REQUEST).map_err(offline)?;
    let v: Value = serde_json::from_slice(&raw).map_err(odd)?;
    error_in(&v).map_or(Ok(v), Err)
}

// ---- requests ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Client {
    pairing: Pairing,
    key: SecretKey,
    desktop_key: Arc<Vec<u8>>,
    /// (desktop's epoch, its clock minus ours). Shared by clones.
    clock: Arc<Mutex<(String, i64)>>,
}

impl Client {
    pub fn new(pairing: Pairing) -> Result<Client> {
        let key = auth::unb64u(&pairing.secret).and_then(|k| SecretKey::from_slice(&k).ok());
        let desktop = auth::unb64u(&pairing.desktop_key).filter(|k| k.len() == 65);
        let (Some(key), Some(desktop)) = (key, desktop) else {
            return Err(LinkError::new(Code::Unpaired, "The saved key is damaged. Pair again."));
        };
        Ok(Client { pairing, key, desktop_key: Arc::new(desktop), clock: Default::default() })
    }

    pub fn pairing(&self) -> &Pairing {
        &self.pairing
    }

    /// Sends the request and reads the first answer. The connection stays open for what follows.
    fn open(&self, req: &Request) -> Result<(Answers, Value)> {
        let body = serde_json::to_string(req).map_err(odd)?;
        if body.len() > MAX_REQUEST / 2 {
            return Err(LinkError::new(Code::TooBig, "That is too long to send."));
        }
        let mut tries = 0;
        loop {
            let (epoch, skew) = self.clock.lock().map(|c| c.clone()).unwrap_or_default();
            let ts = auth::now().saturating_add_signed(skew);
            let env = Envelope::sign(&self.key, &self.pairing.device, &epoch, ts, body.clone())
                .map_err(|e| LinkError::new(Code::Other, e.to_string()))?;
            let mut stream = connect(self.pairing.address, self.pairing.port)?;
            auth::write_frame(&mut stream, &serde_json::to_vec(&env).map_err(odd)?).map_err(offline)?;
            let mut a = Answers { stream, key: self.desktop_key.clone(), nonce: env.nonce, n: 0 };
            let mut v = a.next()?;
            let Some(e) = error_in(&v) else {
                return Ok((a, v.get_mut("data").map(Value::take).unwrap_or(Value::Null)));
            };
            // The desktop started again, or the clocks differ: it says so before doing anything.
            if e.code != Code::Stale || tries == 2 {
                return Err(e);
            }
            tries += 1;
            if let (Ok(mut c), Some(epoch)) = (self.clock.lock(), v.get("epoch").and_then(Value::as_str)) {
                *c = (epoch.to_string(), v.get("now").and_then(Value::as_i64).unwrap_or(0) - auth::now() as i64);
            }
        }
    }

    /// Any request with one JSON answer.
    pub fn call(&self, req: &Request) -> Result<Value> {
        self.open(req).map(|(_, v)| v)
    }

    fn get<T: DeserializeOwned>(&self, req: &Request) -> Result<T> {
        serde_json::from_value(self.call(req)?).map_err(odd)
    }

    pub fn hello(&self) -> Result<Hello> {
        self.get(&Request::Hello)
    }
    pub fn list(&self, archived: bool) -> Result<Vec<ThreadSummary>> {
        self.get(&Request::List { archived })
    }
    pub fn show(&self, id: &str, after: u64) -> Result<Thread> {
        self.get(&Request::Show { id: id.into(), after })
    }
    pub fn new_thread(&self, r: NewReq) -> Result<NewThread> {
        self.get(&Request::New(r))
    }
    pub fn delegate(&self, r: DelegateReq) -> Result<NewThread> {
        self.get(&Request::Delegate(r))
    }
    pub fn providers(&self) -> Result<Vec<ProviderChoice>> {
        self.get(&Request::Providers)
    }
    pub fn models(&self) -> Result<Vec<ModelChoice>> {
        self.get(&Request::Models)
    }
    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.get(&Request::Accounts)
    }
    pub fn projects(&self) -> Result<Vec<Project>> {
        self.get(&Request::Projects)
    }
    pub fn diff(&self, id: &str) -> Result<Diff> {
        self.get(&Request::Diff { id: id.into() })
    }
    pub fn usage(&self) -> Result<Vec<UsageChip>> {
        self.call(&Request::Usage).map(|v| parse_usage(&v))
    }
    /// scope "thread": all that apply to it. "global" or "group": that one, or none.
    pub fn rules(&self, scope: &str, target: &str) -> Result<Vec<Rule>> {
        self.get(&Request::RulesGet { scope: scope.into(), target: target.into() })
    }

    /// Uploads one attachment. The id goes in `attachments` of the next message, within the hour.
    pub fn attach(&self, name: &str, kind: &str, bytes: &[u8]) -> Result<String> {
        if bytes.len() as u64 > MAX_ATTACHMENT {
            return Err(LinkError::new(Code::TooBig, "That file is over 20 MB."));
        }
        let (mut s, _) = self.open(&Request::Attach(AttachReq {
            name: name.into(),
            kind: kind.into(),
            size: bytes.len() as u64,
            sha256: auth::sha256_hex(bytes),
        }))?;
        auth::write_frame(&mut s.stream, bytes).map_err(offline)?;
        let v = s.next()?;
        if let Some(e) = error_in(&v) {
            return Err(e);
        }
        v.pointer("/data/upload").and_then(Value::as_str).map(str::to_string).ok_or_else(|| odd("no upload id"))
    }

    pub fn attachment(&self, id: &str, attachment: &str) -> Result<(Attachment, Vec<u8>)> {
        let (mut s, v) = self.open(&Request::Attachment { id: id.into(), attachment: attachment.into() })?;
        let bytes = auth::read_frame(&mut s.stream, MAX_ATTACHMENT as usize).map_err(offline)?;
        if v.get("sha256").and_then(Value::as_str) != Some(&auth::sha256_hex(&bytes)) {
            return Err(odd("the file changed on the way"));
        }
        Ok((serde_json::from_value(v).map_err(odd)?, bytes))
    }

    /// Live events. Give the last [`Watch::cursor`] to miss nothing after a break.
    pub fn watch(&self, after: Option<Cursor>) -> Result<Watch> {
        let (answers, _) = self.open(&Request::Watch { after: after.clone() })?;
        answers.stream.set_read_timeout(Some(WATCH)).map_err(offline)?;
        Ok(Watch { answers, cursor: after.unwrap_or_default(), done: false })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WatchItem {
    /// Always first: where every thread this phone can see stands. A thread in it that
    /// you don't have is new; its events follow if you gave a cursor.
    Cursor(Cursor),
    Event(WatchLine),
    /// Nothing happened; the desktop is still there.
    Ping,
}

/// A running watch. Ends with one `Err` when the connection does.
pub struct Watch {
    answers: Answers,
    cursor: Cursor,
    done: bool,
}

impl Watch {
    /// Keep this, and give it to the next [`Client::watch`].
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// Ends the watch from another thread.
    pub fn stopper(&self) -> io::Result<impl FnOnce() + Send + 'static> {
        let s = self.answers.stream.try_clone()?;
        Ok(move || {
            let _ = s.shutdown(Shutdown::Both);
        })
    }

    fn read(&mut self) -> Result<WatchItem> {
        loop {
            let v = self.answers.next()?;
            if let Some(e) = error_in(&v) {
                return Err(e);
            }
            if v.get("ping").is_some() {
                return Ok(WatchItem::Ping);
            }
            if let Some(c) = v.get("cursor") {
                let c: Cursor = serde_json::from_value(c.clone()).map_err(odd)?;
                // Threads we already follow keep our own place until their missed events arrive.
                for (id, seq) in &c {
                    self.cursor.entry(id.clone()).or_insert(*seq);
                }
                return Ok(WatchItem::Cursor(c));
            }
            // A kind of line this version doesn't know is skipped.
            let Ok(line) = serde_json::from_value::<WatchLine>(v) else { continue };
            if line.thread_id.is_empty() {
                continue;
            }
            if line.is_deleted() {
                self.cursor.remove(&line.thread_id);
            } else {
                let at = self.cursor.entry(line.thread_id.clone()).or_default();
                *at = (*at).max(line.event.seq);
            }
            return Ok(WatchItem::Event(line));
        }
    }
}

impl Iterator for Watch {
    type Item = Result<WatchItem>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let r = self.read();
        self.done = r.is_err();
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_links() {
        let k = "K60P1hDZnq5EPpMqJhQryg";
        let t = "pairTok_0123456789abcd";
        let l = PairLink::parse(&format!(" https://100.64.0.10:47800/pair#t={t}&k={k}&h=192.168.1.4:47800 ")).unwrap();
        assert_eq!((l.token.as_str(), l.fingerprint.as_str()), (t, k));
        assert_eq!(l.address(), Some("100.64.0.10".parse().unwrap()));
        let l = PairLink::parse(&format!("osm1://pair?u=https%3A%2F%2F192.168.1.4%3A47800&t={t}&k={k}&h=100.99.1.2:47800")).unwrap();
        assert_eq!(l.address(), Some("100.99.1.2".parse().unwrap()));
        assert_eq!(PairLink::parse(&format!("https://192.168.1.4:47800/pair#t={t}&k={k}")).unwrap().address(), None);
        for bad in ["", "https://100.64.0.10/", "http://100.64.0.10/pair#t=a&k=b", "osm1://pair?t=x", "osm1://pair?u=%zz"] {
            assert_eq!(PairLink::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_tailscale_addresses() {
        for (a, yes) in [("100.64.0.1", true), ("100.127.255.254", true), ("100.128.0.1", false), ("100.63.0.1", false),
                         ("192.168.1.1", false), ("fd7a:115c:a1e0::1", true), ("fd00::1", false), ("8.8.8.8", false)] {
            assert_eq!(is_tailnet(a.parse().unwrap()), yes, "{a}");
        }
    }
}
