//! Work on a project on this computer from another of your devices, over Tailscale.
//!
//! On the computer: `dev share ~/code/shop --with pixel`. On the phone: `dev join laptop`.
//!
//! The other device never gets a shell on the computer. It can open the projects shared with it, each
//! in the sandbox of [`crate::dev`], and nothing else. Tailscale encrypts the connection and says who
//! is calling: it has to be your own account, and a device you named. A session goes on when the phone
//! sleeps or loses its signal, and is there again when it comes back.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

pub const PORT: u16 = 7717;
const HELLO: &str = "OSMUND-DEV 1";
const DATA: u8 = 0;
const SIZE: u8 = 1;
const END: u8 = 2;
const PING: u8 = 3;
/// Another screen took over
const MOVED: u8 = 4;
/// Longest piece of terminal traffic in one go
const MOST: usize = 64 * 1024;
/// What a device that comes back is shown again
const KEEP: usize = 256 * 1024;
/// Nothing for this long means the other side is gone. Pings come every [`PING_EVERY`].
const QUIET: Duration = Duration::from_secs(40);
const PING_EVERY: Duration = Duration::from_secs(12);
/// Callers at once, so a device can't fill the computer with half-open connections
const CALLERS: usize = 16;

pub const USAGE: &str = "usage:
  osmund-headless dev share <folder>... --with <device>   let one of your devices open these projects
  osmund-headless dev shared                              what is shared, and with which device
  osmund-headless dev unshare [<project or device>]       stop sharing it, or everything
  osmund-headless dev join <computer> [<project>]         open a project shared by that computer; Ctrl-] leaves it running
  osmund-headless dev projects <computer>                 list them, one per line, and open nothing";

// ---- Just enough JSON to read what `tailscale` says -------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Text(String),
    Number(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
    Other,
}

impl Json {
    fn read(s: &str) -> Option<Json> {
        let mut at = s.char_indices().peekable();
        let v = Json::value(s, &mut at, 0)?;
        at.all(|(_, c)| c.is_ascii_whitespace()).then_some(v)
    }

    fn value(
        s: &str,
        at: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        deep: u8,
    ) -> Option<Json> {
        if deep > 32 {
            return None;
        }
        let space = |at: &mut std::iter::Peekable<std::str::CharIndices<'_>>| {
            while at.next_if(|(_, c)| c.is_ascii_whitespace()).is_some() {}
        };
        space(at);
        let (start, first) = *at.peek()?;
        match first {
            '"' => Json::text(at).map(Json::Text),
            '[' | '{' => {
                at.next();
                let end = if first == '[' { ']' } else { '}' };
                let (mut list, mut map) = (Vec::new(), Vec::new());
                space(at);
                if at.next_if(|(_, c)| *c == end).is_none() {
                    loop {
                        space(at);
                        if first == '[' {
                            list.push(Json::value(s, at, deep + 1)?);
                        } else {
                            let key = Json::text(at)?;
                            space(at);
                            at.next_if(|(_, c)| *c == ':')?;
                            map.push((key, Json::value(s, at, deep + 1)?));
                        }
                        space(at);
                        match at.next()?.1 {
                            ',' => {}
                            c if c == end => break,
                            _ => return None,
                        }
                    }
                }
                Some(if first == '[' {
                    Json::List(list)
                } else {
                    Json::Map(map)
                })
            }
            _ => {
                while at
                    .next_if(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.'))
                    .is_some()
                {}
                let word = &s[start..at.peek().map_or(s.len(), |(i, _)| *i)];
                match word {
                    "true" | "false" | "null" => Some(Json::Other),
                    w if w.parse::<f64>().is_ok() => Some(Json::Number(w.to_string())),
                    _ => None,
                }
            }
        }
    }

    fn text(at: &mut std::iter::Peekable<std::str::CharIndices<'_>>) -> Option<String> {
        at.next_if(|(_, c)| *c == '"')?;
        let mut out = String::new();
        loop {
            match at.next()?.1 {
                '"' => return Some(out),
                '\\' => match at.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' | 'f' => {}
                    'u' => {
                        let hex: String = (0..4).map_while(|_| at.next().map(|(_, c)| c)).collect();
                        // Halves of a pair become a mark; no name we compare has one
                        out.push(
                            char::from_u32(u32::from_str_radix(&hex, 16).ok()?)
                                .unwrap_or('\u{fffd}'),
                        );
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn word(&self) -> Option<&str> {
        match self {
            Json::Text(t) | Json::Number(t) => Some(t),
            _ => None,
        }
    }
}

// ---- Who is who, according to Tailscale -------------------------------------------------------------

fn tailscale(words: &[&str]) -> Result<String, String> {
    let out = Command::new("tailscale")
        .args(words)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("tailscale: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "tailscale {}: {}",
            words[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|_| "tailscale said something unreadable".into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Stays the same for as long as it is on the network
    pub id: String,
    pub name: String,
    pub address: String,
}

/// This account's number, and its other devices.
fn my_devices(status: &Json) -> Option<(String, Vec<Device>)> {
    let me = status.get("Self")?.get("UserID")?.word()?.to_string();
    let mut out = Vec::new();
    if let Some(Json::Map(peers)) = status.get("Peer") {
        for (_, p) in peers {
            if p.get("UserID").and_then(Json::word) != Some(&me) || is_tagged(p) {
                continue;
            }
            let first = match p.get("TailscaleIPs") {
                Some(Json::List(l)) => l.first().and_then(Json::word),
                _ => None,
            };
            // The first part of its Tailscale name, which is the only one of its kind
            let name = p
                .get("DNSName")
                .and_then(Json::word)
                .and_then(|n| n.split('.').next())
                .filter(|n| !n.is_empty());
            if let (Some(id), Some(name), Some(address)) =
                (p.get("ID").and_then(Json::word), name, first)
            {
                out.push(Device {
                    id: id.into(),
                    name: name.into(),
                    address: address.into(),
                });
            }
        }
    }
    Some((me, out))
}

/// A device with a tag belongs to the network, not to a person.
fn is_tagged(node: &Json) -> bool {
    matches!(node.get("Tags"), Some(Json::List(t)) if !t.is_empty())
}

/// The caller's device, if `whois` says it is this account's own.
fn my_own(whois: &Json, me: &str) -> Option<String> {
    let node = whois.get("Node")?;
    if is_tagged(node) || whois.get("UserProfile")?.get("ID")?.word()? != me {
        return None;
    }
    node.get("StableID")?.word().map(str::to_string)
}

/// This account's number, and its other devices without a tag.
pub fn devices() -> Result<(String, Vec<Device>), String> {
    let said =
        Json::read(&tailscale(&["status", "--json"])?).ok_or("tailscale's list is unreadable")?;
    my_devices(&said).ok_or_else(|| "Tailscale is not signed in".into())
}

fn device_named(name: &str) -> Result<Device, String> {
    let (_, all) = devices()?;
    all.iter()
        .find(|d| d.name.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<_> = all.iter().map(|d| d.name.as_str()).collect();
            format!(
                "none of your own devices is called {name}. You have: {}",
                names.join(", ")
            )
        })
}

/// Which of your own devices is calling. Everyone else is refused: other accounts, devices with a tag,
/// devices shared with you. Ask before reading anything they send. Also used by `osmund-hub-link`.
pub fn caller(from: SocketAddr) -> Result<String, String> {
    let (me, _) = devices()?;
    let whois = Json::read(&tailscale(&["whois", "--json", &from.to_string()])?)
        .ok_or("unreadable answer")?;
    my_own(&whois, &me).ok_or_else(|| "not one of this account's own devices".into())
}

// ---- What is shared ---------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Share {
    device: String,
    device_name: String,
    project: String,
    folder: PathBuf,
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".into())
}
fn list_file(home: &Path) -> PathBuf {
    home.join(".config/osmund/dev-share.tsv")
}
fn shares(home: &Path) -> Vec<Share> {
    let text = fs::read_to_string(list_file(home)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f: Vec<_> = l.split('\t').collect();
            let [device, device_name, project, folder] = f[..] else {
                return None;
            };
            Some(Share {
                device: device.into(),
                device_name: device_name.into(),
                project: project.into(),
                folder: folder.into(),
            })
        })
        .collect()
}
fn keep(home: &Path, all: &[Share]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = list_file(home);
    fs::create_dir_all(file.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    let text: String = all
        .iter()
        .map(|s| {
            format!(
                "{}\t{}\t{}\t{}\n",
                s.device,
                s.device_name,
                s.project,
                s.folder.display()
            )
        })
        .collect();
    let new = file.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    fs::rename(new, file).map_err(|e| e.to_string())
}

fn systemctl(words: &[&str]) -> Result<(), String> {
    let done = Command::new("systemctl")
        .arg("--user")
        .args(words)
        .status()
        .map_err(|e| format!("systemctl: {e}"))?;
    if done.success() {
        Ok(())
    } else {
        Err(format!("systemctl --user {} failed", words.join(" ")))
    }
}
const UNIT: &str = "osmund-dev-link.service";

/// `dev share`
pub fn share(words: &[String]) -> Result<ExitCode, String> {
    let (mut folders, mut with) = (Vec::new(), None);
    let mut it = words.iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "--with" => with = it.next(),
            w if w.starts_with('-') => return Err(USAGE.into()),
            w => folders.push(PathBuf::from(w)),
        }
    }
    let with = with.filter(|_| !folders.is_empty()).ok_or(USAGE)?;
    let home = home()?;
    let uid = std::os::unix::fs::MetadataExt::uid(
        &fs::metadata("/proc/self").map_err(|e| e.to_string())?,
    );
    let device = device_named(with)?;
    let mut all = shares(&home);
    for f in &folders {
        let folder = crate::dev::check_folder(f, &home, uid)?;
        let name = folder
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.chars().any(char::is_whitespace));
        let name = name
            .ok_or("a shared folder's name can't have spaces in it")?
            .to_string();
        if folder.to_string_lossy().contains('\t') {
            return Err("a shared folder's path can't have a tab in it".into());
        }
        if all
            .iter()
            .any(|s| s.device == device.id && s.project == name && s.folder != folder)
        {
            return Err(format!(
                "{} already has another project called {name}",
                device.name
            ));
        }
        all.retain(|s| !(s.device == device.id && s.folder == folder));
        all.push(Share {
            device: device.id.clone(),
            device_name: device.name.clone(),
            project: name,
            folder,
        });
    }
    keep(&home, &all)?;

    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let unit = home.join(".config/systemd/user").join(UNIT);
    fs::create_dir_all(unit.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    let text = format!(
        "[Unit]\nDescription=OSmund: open shared projects from your own devices, in a sandbox\n\n[Service]\nExecStart=\"{}\" dev serve\nRestart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n",
        me.display()
    );
    fs::write(unit, text).map_err(|e| e.to_string())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", UNIT])?;
    systemctl(&["restart", UNIT])?;
    println!(
        "{} can now open: {}",
        device.name,
        all.iter()
            .filter(|s| s.device == device.id)
            .map(|s| s.project.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "On it, run: osmund-headless dev join {}",
        tailscale(&["status", "--json"])
            .ok()
            .and_then(|s| Some(
                Json::read(&s)?
                    .get("Self")?
                    .get("DNSName")?
                    .word()?
                    .split('.')
                    .next()?
                    .to_string()
            ))
            .unwrap_or_else(|| "<this computer>".into())
    );
    Ok(ExitCode::SUCCESS)
}

/// `dev shared`
pub fn shared() -> Result<ExitCode, String> {
    let all = shares(&home()?);
    if all.is_empty() {
        println!("Nothing is shared.");
    }
    for s in all {
        println!("{}\t{}\t{}", s.device_name, s.project, s.folder.display());
    }
    Ok(ExitCode::SUCCESS)
}

/// `dev unshare`: ends open sessions too, because the service starts again or stops.
pub fn unshare(words: &[String]) -> Result<ExitCode, String> {
    let home = home()?;
    let mut all = shares(&home);
    let before = all.len();
    match words {
        [] => all.clear(),
        [one] => all.retain(|s| s.project != *one && !s.device_name.eq_ignore_ascii_case(one)),
        _ => return Err(USAGE.into()),
    }
    if before == all.len() {
        return Err("that isn't shared".into());
    }
    keep(&home, &all)?;
    if all.is_empty() {
        systemctl(&["disable", "--now", "--quiet", UNIT])?
    } else {
        systemctl(&["restart", UNIT])?
    }
    println!("{} no longer shared.", before - all.len());
    Ok(ExitCode::SUCCESS)
}

// ---- Terminal traffic -------------------------------------------------------------------------------

fn send(to: &mut impl Write, kind: u8, body: &[u8]) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(body.len() + 5);
    b.push(kind);
    b.extend_from_slice(&(body.len() as u32).to_be_bytes());
    b.extend_from_slice(body);
    to.write_all(&b)
}
fn receive(from: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let size = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if size > MOST {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; size];
    from.read_exact(&mut body)?;
    Ok((head[0], body))
}
fn size_words(b: &[u8]) -> Option<(u16, u16)> {
    let [a, b, c, d] = *b else { return None };
    let (rows, columns) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
    ((1..=1000).contains(&rows) && (1..=1000).contains(&columns)).then_some((rows, columns))
}
/// One line of the greeting, without reading past it.
fn line(from: &mut impl Read) -> Result<String, String> {
    let mut out = Vec::new();
    let mut b = [0u8];
    while out.len() < 512 {
        from.read_exact(&mut b).map_err(|e| e.to_string())?;
        if b[0] == b'\n' {
            return String::from_utf8(out).map_err(|_| "unreadable".into());
        }
        out.push(b[0]);
    }
    Err("too long".into())
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ---- The computer -----------------------------------------------------------------------------------

struct Session {
    keys: ChildStdin,
    /// Where the terminal's own name is written once it has one
    tty_file: PathBuf,
    said: VecDeque<u8>,
    /// Who is looking: a number for each visit, and the way to them
    watching: Option<(u64, TcpStream)>,
}
type Sessions = Arc<Mutex<BTreeMap<(String, String), Arc<Mutex<Session>>>>>;

fn resize(tty_file: &Path, rows: u16, columns: u16) {
    if let Ok(tty) = fs::read_to_string(tty_file) {
        let tty = tty.trim();
        if tty.starts_with("/dev/pts/") {
            let _ = Command::new("stty")
                .args([
                    "-F",
                    tty,
                    "rows",
                    &rows.to_string(),
                    "columns",
                    &columns.to_string(),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// This computer's own Tailscale address: the only one to listen on.
pub fn address() -> Result<String, String> {
    let said = tailscale(&["ip", "-4"])?;
    Ok(said.lines().next().unwrap_or_default().trim().to_string())
}

/// `dev serve`: run by the service `dev share` sets up.
pub fn serve() -> Result<ExitCode, String> {
    let address = address()?;
    let port = std::env::var("OSMUND_DEV_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(PORT);
    // Tailscale's address only: the local network and the internet never see this port
    let door = TcpListener::bind((address.as_str(), port))
        .map_err(|e| format!("{address}:{port}: {e}"))?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or("XDG_RUNTIME_DIR is not set")?;
    let run = runtime.join("osmund-dev-link");
    let _ = fs::remove_dir_all(&run);
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
        .create(&run)
        .map_err(|e| e.to_string())?;
    let sessions: Sessions = Arc::default();
    let callers = Arc::new(());
    let mut visit = 0;
    println!("osmund dev: open to your named devices at {address}:{port}");
    for c in door.incoming().flatten() {
        if Arc::strong_count(&callers) > CALLERS {
            continue;
        }
        visit += 1;
        let (sessions, run, here) = (Arc::clone(&sessions), run.clone(), Arc::clone(&callers));
        thread::spawn(move || {
            let _here = here;
            let mut c = c;
            if let Err(why) = answer(&mut c, visit, &sessions, &run) {
                eprintln!(
                    "osmund dev: {}: {why}",
                    c.peer_addr().map_or("?".into(), |a| a.ip().to_string())
                );
                let _ = writeln!(c, "NO {}", why.replace('\n', " "));
                let _ = c.shutdown(Shutdown::Both);
            }
        });
    }
    Ok(ExitCode::SUCCESS)
}

fn answer(c: &mut TcpStream, visit: u64, sessions: &Sessions, run: &Path) -> Result<(), String> {
    let _ = c.set_nodelay(true);
    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = c.set_write_timeout(Some(Duration::from_secs(20)));
    // Who first, before a word of theirs is read
    let device = caller(c.peer_addr().map_err(|e| e.to_string())?)?;
    let open: Vec<Share> = shares(&home()?)
        .into_iter()
        .filter(|s| s.device == device)
        .collect();
    if open.is_empty() {
        return Err("nothing is shared with this device".into());
    }
    if line(c)? != HELLO {
        return Err("this computer has another version of OSmund; update both".into());
    }
    let ask = line(c)?;
    let words: Vec<_> = ask.split(' ').collect();
    match words[..] {
        ["LIST"] => {
            let names: Vec<_> = open.iter().map(|s| s.project.as_str()).collect();
            writeln!(c, "OK {}", names.join(" ")).map_err(|e| e.to_string())
        }
        ["OPEN", project] => {
            let s = open
                .iter()
                .find(|s| s.project == project)
                .ok_or("that project isn't shared with this device")?;
            writeln!(c, "OK").map_err(|e| e.to_string())?;
            watch(c, visit, sessions, s, run)
        }
        _ => Err("unknown request".into()),
    }
}

/// Joins a session, or starts it, and carries the device's keys to it until the device goes.
fn watch(
    c: &mut TcpStream,
    visit: u64,
    sessions: &Sessions,
    share: &Share,
    run: &Path,
) -> Result<(), String> {
    let key = (share.device.clone(), share.project.clone());
    let session = {
        let mut all = held(sessions);
        match all.get(&key) {
            Some(s) => Arc::clone(s),
            None => {
                let s = start(sessions, &key, &share.folder, run, visit)?;
                all.insert(key, Arc::clone(&s));
                s
            }
        }
    };
    {
        let mut s = held(&session);
        let mut to = c.try_clone().map_err(|e| e.to_string())?;
        let said: Vec<u8> = s.said.iter().copied().collect();
        for part in said.chunks(MOST) {
            send(&mut to, DATA, part).map_err(|e| e.to_string())?;
        }
        if let Some((_, mut old)) = s.watching.replace((visit, to)) {
            // Told, or it would come back and take the session again
            let _ = send(&mut old, MOVED, &[]);
            let _ = old.shutdown(Shutdown::Both);
        }
    }
    let _ = c.set_read_timeout(Some(QUIET));
    let mut last = (0, 0);
    while let Ok((kind, body)) = receive(c) {
        match kind {
            DATA => {
                let mut s = held(&session);
                if s.keys
                    .write_all(&body)
                    .and_then(|()| s.keys.flush())
                    .is_err()
                {
                    break;
                }
            }
            SIZE => {
                if let Some(now) = size_words(&body).filter(|n| *n != last) {
                    let tty = held(&session).tty_file.clone();
                    // Full-screen programs draw themselves again only when the size really changes
                    if last == (0, 0) {
                        for _ in 0..40 {
                            if fs::metadata(&tty).is_ok_and(|m| m.len() > 0) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                        resize(&tty, now.0.saturating_sub(1).max(1), now.1);
                    }
                    resize(&tty, now.0, now.1);
                    last = now;
                }
            }
            PING => {
                if let Some((v, to)) = held(&session).watching.as_mut() {
                    if *v == visit {
                        let _ = send(to, PING, &[]);
                    }
                }
            }
            _ => break,
        }
    }
    let mut s = held(&session);
    if s.watching.as_ref().is_some_and(|(v, _)| *v == visit) {
        s.watching = None;
    }
    Ok(())
}

/// `script` gives the sandbox a terminal of its own, so none of our code has to.
fn start(
    sessions: &Sessions,
    key: &(String, String),
    folder: &Path,
    run: &Path,
    visit: u64,
) -> Result<Arc<Mutex<Session>>, String> {
    let tty_file = run.join(format!("tty-{visit}"));
    let mut child = Command::new("script")
        .args([
            "-qfec",
            "tty > \"$OSMUND_DEV_TTY\"; exec \"$OSMUND_DEV_SELF\" dev \"$OSMUND_DEV_FOLDER\"",
            "/dev/null",
        ])
        .env("SHELL", "/bin/sh")
        .env("TERM", "xterm-256color")
        .env("OSMUND_DEV_TTY", &tty_file)
        .env(
            "OSMUND_DEV_SELF",
            std::env::current_exe().map_err(|e| e.to_string())?,
        )
        .env("OSMUND_DEV_FOLDER", folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("script: {e}"))?;
    let keys = child.stdin.take().ok_or("no way in")?;
    let mut out = child.stdout.take().ok_or("no way out")?;
    let session = Arc::new(Mutex::new(Session {
        keys,
        tty_file,
        said: VecDeque::new(),
        watching: None,
    }));
    let (mine, sessions, key) = (Arc::clone(&session), Arc::clone(sessions), key.clone());
    thread::spawn(move || {
        let mut b = [0u8; 16 * 1024];
        while let Ok(n @ 1..) = out.read(&mut b) {
            let mut s = held(&mine);
            s.said.extend(&b[..n]);
            let extra = s.said.len().saturating_sub(KEEP);
            s.said.drain(..extra);
            if s.watching
                .as_mut()
                .is_some_and(|(_, to)| send(to, DATA, &b[..n]).is_err())
            {
                s.watching = None;
            }
        }
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        held(&sessions).remove(&key);
        let mut s = held(&mine);
        let _ = fs::remove_file(&s.tty_file);
        if let Some((_, mut to)) = s.watching.take() {
            let _ = send(&mut to, END, &[code.clamp(0, 255) as u8]);
            let _ = to.shutdown(Shutdown::Write);
        }
    });
    Ok(session)
}

// ---- The other device -------------------------------------------------------------------------------

/// The terminal as it was, whatever happens.
struct Raw(String);
impl Raw {
    fn new() -> Option<Raw> {
        let was = Command::new("stty")
            .arg("-g")
            .stdin(Stdio::inherit())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let ok = Command::new("stty")
            .args(["raw", "-echo"])
            .status()
            .is_ok_and(|s| s.success());
        ok.then(|| Raw(String::from_utf8_lossy(&was.stdout).trim().to_string()))
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        let _ = Command::new("stty").arg(&self.0).status();
        // Whatever a full-screen program had switched on
        print!("\x1b[?1049l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[0m\r\n");
        let _ = std::io::stdout().flush();
    }
}
fn my_size() -> Option<[u8; 4]> {
    let out = Command::new("stty")
        .arg("size")
        .stdin(Stdio::inherit())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut n = text.split_whitespace().map_while(|w| w.parse::<u16>().ok());
    let (rows, columns) = (n.next()?.to_be_bytes(), n.next()?.to_be_bytes());
    Some([rows[0], rows[1], columns[0], columns[1]])
}

fn call(address: &str, ask: &str) -> Result<(TcpStream, String), String> {
    let port = std::env::var("OSMUND_DEV_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(PORT);
    let to: SocketAddr = format!("{address}:{port}")
        .parse()
        .map_err(|_| "a strange address".to_string())?;
    let mut c = TcpStream::connect_timeout(&to, Duration::from_secs(6))
        .map_err(|e| format!("it doesn't answer ({e})"))?;
    let _ = c.set_nodelay(true);
    let _ = c.set_read_timeout(Some(Duration::from_secs(15)));
    write!(c, "{HELLO}\n{ask}\n").map_err(|e| e.to_string())?;
    let said = line(&mut c)?;
    match said.split_once(' ').unwrap_or((&said, "")) {
        ("OK", rest) => Ok((c, rest.to_string())),
        ("NO", why) => Err(format!("refused: {why}")),
        _ => Err("it doesn't speak OSmund".into()),
    }
}

/// `dev projects`: the list alone, for a page to show
pub fn projects(words: &[String]) -> Result<ExitCode, String> {
    let [computer] = words else {
        return Err(USAGE.into());
    };
    let (_, names) =
        call(&device_named(computer)?.address, "LIST").map_err(|e| format!("{computer}: {e}"))?;
    for name in names.split_whitespace() {
        println!("{name}");
    }
    Ok(ExitCode::SUCCESS)
}

/// `dev join`
pub fn join(words: &[String]) -> Result<ExitCode, String> {
    let (computer, project) = match words {
        [c] => (c, None),
        [c, p] => (c, Some(p.clone())),
        _ => return Err(USAGE.into()),
    };
    let at = device_named(computer)?.address;
    let project = match project {
        Some(p) => p,
        None => {
            let (_, names) = call(&at, "LIST").map_err(|e| format!("{computer}: {e}"))?;
            match names.split_whitespace().collect::<Vec<_>>()[..] {
                [one] => one.to_string(),
                _ => {
                    println!("{}", names.replace(' ', "\n"));
                    return Ok(ExitCode::SUCCESS);
                }
            }
        }
    };
    if project.contains(char::is_whitespace) {
        return Err("no project is called that".into());
    }
    let ask = format!("OPEN {project}");
    let (first, _) = call(&at, &ask).map_err(|e| format!("{computer}: {e}"))?;
    if std::io::stdin().is_terminal() {
        eprintln!("{project} on {computer}. Ctrl-] leaves it running there.");
    }
    let raw = std::io::stdin().is_terminal().then(Raw::new).flatten();
    let line_out: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
    let left = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Keys, for as long as we run
    let (to, gone, is_raw) = (Arc::clone(&line_out), Arc::clone(&left), raw.is_some());
    thread::spawn(move || {
        let mut from = BufReader::new(std::io::stdin());
        while let Ok(b) = from.fill_buf() {
            let n = b.len().min(MOST);
            if n == 0 {
                break;
            }
            let part = b[..n].to_vec();
            from.consume(n);
            if is_raw && part.contains(&0x1d) {
                gone.store(true, std::sync::atomic::Ordering::SeqCst);
                if let Some(c) = held(&to).as_ref() {
                    let _ = c.shutdown(Shutdown::Both);
                }
                break;
            }
            if let Some(c) = held(&to).as_mut() {
                let _ = send(c, DATA, &part);
            }
        }
    });
    // The window's size when it changes, and a sign of life
    let to = Arc::clone(&line_out);
    thread::spawn(move || {
        let mut pinged = Instant::now();
        let mut sent = (None, None);
        loop {
            let size = my_size();
            if let Some(c) = held(&to).as_mut() {
                let who = c.local_addr().ok();
                if let Some(s) = size.filter(|s| sent != (who, Some(*s))) {
                    let _ = send(c, SIZE, &s);
                    sent = (who, Some(s));
                }
                if pinged.elapsed() > PING_EVERY {
                    let _ = send(c, PING, &[]);
                    pinged = Instant::now();
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });

    let mut next = Some(first);
    let mut lost = Instant::now();
    loop {
        let mut c = match next.take() {
            Some(c) => c,
            None => match call(&at, &ask) {
                Ok((c, _)) => {
                    // It sends what was on the screen again
                    print!("\x1b[2J\x1b[H");
                    c
                }
                Err(why)
                    if why.starts_with("refused") || lost.elapsed() > Duration::from_secs(600) =>
                {
                    drop(raw);
                    return Err(format!("{computer}: {why}"));
                }
                Err(_) => {
                    if left.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
            },
        };
        let _ = c.set_read_timeout(Some(QUIET));
        *held(&line_out) = c.try_clone().ok();
        let mut out = std::io::stdout();
        while let Ok((kind, body)) = receive(&mut c) {
            if kind == DATA {
                let _ = out.write_all(&body).and_then(|()| out.flush());
            } else if kind == MOVED {
                drop(raw);
                println!("{project} was opened on another screen.");
                return Ok(ExitCode::SUCCESS);
            } else if kind == END {
                drop(raw);
                return Ok(ExitCode::from(body.first().copied().unwrap_or(0)));
            }
        }
        *held(&line_out) = None;
        if left.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        lost = Instant::now();
    }
    drop(raw);
    println!("{project} goes on without you. osmund-headless dev join {computer} {project} brings it back.");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{"BackendState":"Running","Self":{"ID":"nME","UserID":42,"DNSName":"laptop.tail.ts.net."},
      "Peer":{"k1":{"ID":"nPHONE","UserID":42,"DNSName":"pixel.tail.ts.net.","TailscaleIPs":["100.64.0.2","fd7a::2"],"Online":true},
              "k2":{"ID":"nFRIEND","UserID":7,"DNSName":"friend.tail.ts.net.","TailscaleIPs":["100.64.0.3"]},
              "k3":{"ID":"nSERVER","UserID":42,"DNSName":"server.tail.ts.net.","TailscaleIPs":["100.64.0.4"],"Tags":["tag:ci"]}}}"#;

    #[test]
    fn json() {
        let j = Json::read(r#" {"a":[1,-2.5e3,"x\"\u0041\n"],"b":{},"c":[],"d":null} "#).unwrap();
        assert_eq!(
            j.get("a"),
            Some(&Json::List(vec![
                Json::Number("1".into()),
                Json::Number("-2.5e3".into()),
                Json::Text("x\"A\n".into())
            ]))
        );
        for bad in [
            "", "{", "{\"a\"}", "[1,]", "[1 2]", "\"x", "{} {}", "nope", "{\"a\":}",
        ] {
            assert_eq!(Json::read(bad), None, "{bad}");
        }
        assert_eq!(
            Json::read(&"[".repeat(5000)),
            None,
            "deep nesting ends early"
        );
    }

    #[test]
    fn only_my_own_devices() {
        let (me, all) = my_devices(&Json::read(STATUS).unwrap()).unwrap();
        assert_eq!(me, "42");
        assert_eq!(
            all,
            [Device {
                id: "nPHONE".into(),
                name: "pixel".into(),
                address: "100.64.0.2".into()
            }],
            "not a friend's, not a tagged server"
        );
    }

    #[test]
    fn callers() {
        let who = |id: &str, tags: &str| {
            Json::read(&format!(r#"{{"Node":{{"StableID":"nX","Name":"x"{tags}}},"UserProfile":{{"ID":{id},"LoginName":"a@b"}}}}"#)).unwrap()
        };
        assert_eq!(my_own(&who("42", ""), "42").as_deref(), Some("nX"));
        assert_eq!(my_own(&who("7", ""), "42"), None);
        assert_eq!(my_own(&who("42", r#","Tags":["tag:x"]"#), "42"), None);
        assert_eq!(my_own(&Json::read("{}").unwrap(), "42"), None);
    }

    #[test]
    fn traffic() {
        let mut b = Vec::new();
        send(&mut b, DATA, b"hello").unwrap();
        assert_eq!(receive(&mut &b[..]).unwrap(), (DATA, b"hello".to_vec()));
        assert!(
            receive(&mut &[0u8, 0xff, 0xff, 0xff, 0xff][..]).is_err(),
            "nobody can ask for four gigabytes"
        );
        assert_eq!(size_words(&[0, 40, 0, 100]), Some((40, 100)));
        for bad in [&[0u8, 0, 0, 1][..], &[0xff, 0xff, 0, 1], &[1]] {
            assert_eq!(size_words(bad), None);
        }
        assert_eq!(line(&mut &b"one\ntwo"[..]), Ok("one".into()));
        assert!(line(&mut &[b'x'; 600][..]).is_err());
    }
}
