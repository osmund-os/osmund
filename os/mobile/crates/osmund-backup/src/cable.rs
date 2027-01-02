//! A backup to or from a computer on the USB cable. For ten minutes one page on the phone's end of the cable, and on
//! nothing else, has the backup to save, and a place to hand one over. What goes over the cable is encrypted already,
//! and the page's address has a code in it that only the phone's screen shows.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::make::ENDING;
use crate::seal::{hex, Reader, MAGIC};
use crate::things::Places;
use crate::{Problem, Result};

const PORT: u16 = 8070;
const OPEN_FOR: Duration = Duration::from_secs(600);

pub struct Cable {
    door: TcpListener,
    code: String,
    file: Option<PathBuf>,
}

impl Cable {
    pub fn new(file: Option<PathBuf>) -> Result<Self> {
        let at: SocketAddr = std::env::var("OSMUND_BACKUP_CABLE")
            .ok()
            .and_then(|a| a.parse().ok())
            .unwrap_or_else(|| (IpAddr::from([172, 16, 42, 1]), PORT).into());
        let door = TcpListener::bind(at).map_err(|_| {
            Problem(
                "The cable's network isn't there. Connect the phone to the computer first".into(),
            )
        })?;
        door.set_nonblocking(true)?;
        let mut raw = [0; 4];
        File::open("/dev/urandom")?.read_exact(&mut raw)?;
        Ok(Self {
            door,
            code: hex(&raw),
            file,
        })
    }
    pub fn address(&self) -> String {
        self.door
            .local_addr()
            .map_or(String::new(), |a| format!("http://{a}/{}", self.code))
    }

    /// Until the time is over or `stop` says so. `told` hears about each file that went or came.
    pub fn serve(&self, p: &Places, stop: &dyn Fn() -> bool, told: &mut dyn FnMut(&str)) {
        let end = Instant::now() + OPEN_FOR;
        while Instant::now() < end && !stop() {
            match self.door.accept() {
                Ok((s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(20)));
                    if let Some(words) = self.one(&s, p) {
                        told(&words);
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }

    fn one(&self, s: &TcpStream, p: &Places) -> Option<String> {
        let mut from = BufReader::new(s);
        let mut head = String::new();
        // No longer than any browser's
        let mut lines = (&mut from).take(32_000);
        loop {
            let n = head.len();
            lines.read_line(&mut head).ok().filter(|n| *n > 0)?;
            if head[n..].trim().is_empty() {
                break;
            }
        }
        let mut words = head.lines().next()?.split(' ');
        let (how, path) = (words.next()?, words.next()?);
        let Some(rest) = path
            .strip_prefix('/')
            .and_then(|r| r.strip_prefix(self.code.as_str()))
        else {
            reply(s, "404 Not Found", "text/plain", "Nothing here");
            return None;
        };
        match (how, rest) {
            ("GET", "" | "/") => {
                reply(s, "200 OK", "text/html; charset=utf-8", &self.page());
                None
            }
            ("GET", "/backup") => self.give(s),
            ("PUT", "/backup") => {
                let size = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<u64>().ok())?;
                match take(&mut from, size, p) {
                    Ok(name) => {
                        reply(s, "200 OK", "text/plain", "It is on the phone");
                        Some(format!("{name} came over the cable. It is in Backups"))
                    }
                    Err(e) => {
                        reply(s, "400 Bad Request", "text/plain", &e.0);
                        None
                    }
                }
            }
            _ => {
                reply(s, "404 Not Found", "text/plain", "Nothing here");
                None
            }
        }
    }

    fn page(&self) -> String {
        let code = &self.code;
        let save = self.file.as_ref().map_or(String::new(), |f| {
            let name = name_of(f);
            format!("<p><a href=\"/{code}/backup\" download=\"{name}\">Save the backup on this computer</a></p>")
        });
        format!(
            "<!doctype html><html lang=\"en-GB\"><meta name=\"viewport\" content=\"width=device-width\"><title>OSmund backup</title>\
             <style>body{{font:18px system-ui;max-width:34em;margin:3em auto;padding:0 1em}}a,input{{font-size:20px}}</style>\
             <h1>OSmund backup</h1>{save}<p>Or hand a backup to the phone:</p><p><input type=\"file\" id=\"f\"></p><p id=\"s\"></p>\
             <script>f.onchange=async()=>{{s.textContent='Sending\u{2026}';try{{const r=await fetch('/{code}/backup',{{method:'PUT',body:f.files[0]}});s.textContent=await r.text()}}catch(e){{s.textContent='It did not arrive'}}}}</script>"
        )
    }

    fn give(&self, mut s: &TcpStream) -> Option<String> {
        let f = self.file.as_ref()?;
        let mut from = File::open(f).ok()?;
        let size = from.metadata().ok()?.len();
        let name = name_of(f);
        write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nConnection: close\r\n\r\n").ok()?;
        let n = std::io::copy(&mut from, &mut s).ok()?;
        (n == size).then(|| "The computer has the backup".into())
    }
}

/// A name with nothing in it that means something to a page or a header.
fn name_of(f: &Path) -> String {
    let name = f.file_name().unwrap_or_default().to_string_lossy();
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || " -_.()".contains(*c))
        .collect()
}

fn reply(mut s: &TcpStream, code: &str, kind: &str, text: &str) {
    let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{text}", text.len());
}

fn take(from: &mut impl Read, size: u64, p: &Places) -> Result<String> {
    let dir = p.backups();
    fs::create_dir_all(&dir)?;
    let room = rustix::fs::statvfs(&dir).map_err(std::io::Error::from)?;
    if room.f_bavail * room.f_frsize < size + (200 << 20) {
        return crate::said("There isn't enough room on the phone");
    }
    let part = dir.join(".from-computer.osmund-part");
    let _ = fs::remove_file(&part);
    let done = (|| {
        let mut out = File::create_new(&part)?;
        let mut first = [0; 16];
        let strange = || Problem("This is not an OSmund backup".into());
        from.read_exact(&mut first).map_err(|_| strange())?;
        if &first != MAGIC {
            return Err(strange());
        }
        out.write_all(&first)?;
        std::io::copy(&mut from.take(size.saturating_sub(16)), &mut out)?;
        out.sync_all()?;
        Reader::open(File::open(&part)?)?;
        let name = (1..)
            .map(|n| format!("From a computer {n}.{ENDING}"))
            .find(|n| !dir.join(n).exists())
            .unwrap_or_default();
        fs::rename(&part, dir.join(&name))?;
        Ok(name)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}
