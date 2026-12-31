//! The line to the modem: numbered requests and their answers, and the news it sends by itself.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use nix::poll::{poll, PollFd, PollFlags, PollTimeout};

use crate::ids;

/// Why a request came to nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// It isn't one this service may send
    Forbidden,
    /// The modem said no, with this number
    Refused(u8),
    /// No answer, so nobody knows what came of it
    Silent,
    /// The line is gone
    Gone,
    /// An answer that makes no sense
    Garbled,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Forbidden => write!(f, "not allowed"),
            Self::Refused(n) => write!(f, "refused ({n})"),
            Self::Silent => write!(f, "no answer"),
            Self::Gone => write!(f, "the modem has gone"),
            Self::Garbled => write!(f, "an answer that makes no sense"),
        }
    }
}

/// Something the modem says by itself.
#[derive(Debug, PartialEq)]
pub struct News {
    pub id: u16,
    pub body: Vec<u8>,
}

type Answer = Result<Vec<u8>, u8>;

#[derive(Default)]
struct Waiting {
    last: u32,
    answers: HashMap<u32, (u16, Sender<Answer>)>,
    gone: bool,
}

pub struct Link {
    out: Mutex<File>,
    waiting: Mutex<Waiting>,
    /// Short requests go one at a time; the slow ones must not hold them up
    turn: Mutex<()>,
}

pub fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

const SLOW: [u16; 3] = [ids::SEND_TEXT, ids::START_DATA, ids::SET_RADIO];
const LONGEST: usize = 64 * 1024;

impl Link {
    /// Starts reading. The receiver ends when the line does.
    pub fn open(line: File) -> io::Result<(Arc<Self>, Receiver<News>)> {
        let input = line.try_clone()?;
        let link = Arc::new(Self {
            out: Mutex::new(line),
            waiting: Mutex::default(),
            turn: Mutex::default(),
        });
        let (send, news) = channel();
        let reader = Arc::clone(&link);
        thread::Builder::new()
            .name("modem-reader".into())
            .spawn(move || {
                let _ = reader.read(input, &send);
                let mut w = hold(&reader.waiting);
                w.gone = true;
                w.answers.clear();
            })?;
        Ok((link, news))
    }

    fn read(&self, mut input: File, news: &Sender<News>) -> io::Result<()> {
        let mut held = Vec::new();
        let mut raw = vec![0; LONGEST];
        loop {
            let ready = {
                let mut one = [PollFd::new(input.as_fd(), PollFlags::POLLIN)];
                poll(&mut one, PollTimeout::NONE)?;
                one[0].revents().unwrap_or(PollFlags::empty())
            };
            let n = if ready.contains(PollFlags::POLLIN) {
                match input.read(&mut raw) {
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
                    Err(e) => return Err(e),
                }
            } else {
                0
            };
            if n == 0 && ready.intersects(PollFlags::POLLHUP | PollFlags::POLLERR) {
                return Ok(());
            }
            held.extend_from_slice(&raw[..n]);
            while let Some(message) = split(&mut held)? {
                if !self.sort(&message, news) {
                    return Ok(());
                }
            }
        }
    }

    fn sort(&self, m: &[u8], news: &Sender<News>) -> bool {
        let id = u16::from_le_bytes([m[2], m[3]]);
        if m[0] == 2 {
            let body = m[8..].to_vec();
            return news.send(News { id, body }).is_ok();
        }
        let token = u32::from_le_bytes([m[6], m[7], m[8], m[9]]);
        let mut w = hold(&self.waiting);
        if w.answers.get(&token).is_some_and(|a| a.0 == id) {
            if let Some((_, send)) = w.answers.remove(&token) {
                let answer = match m[10] {
                    0 => Ok(m[12..].to_vec()),
                    no => Err(no),
                };
                let _ = send.send(answer);
            }
        }
        true
    }

    pub fn ask(&self, id: u16, payload: &[u8], wait: u64) -> Result<Vec<u8>, Fault> {
        if !ids::may_send(id, payload) {
            return Err(Fault::Forbidden);
        }
        let _turn = (!SLOW.contains(&id)).then(|| hold(&self.turn));
        let (send, answer) = channel();
        let token = {
            let mut w = hold(&self.waiting);
            if w.gone {
                return Err(Fault::Gone);
            }
            w.last = w.last.wrapping_add(1) % u32::MAX;
            let token = w.last;
            w.answers.insert(token, (id, send));
            token
        };
        let mut m = vec![0, 0];
        m.extend(id.to_le_bytes());
        m.extend((12 + payload.len() as u16).to_le_bytes());
        m.extend(token.to_le_bytes());
        m.extend([0, 0]);
        m.extend(payload);
        let forget = |fault| {
            hold(&self.waiting).answers.remove(&token);
            Err(fault)
        };
        if !self.write(&m) {
            return forget(Fault::Gone);
        }
        match answer.recv_timeout(Duration::from_secs(wait)) {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(no)) => Err(Fault::Refused(no)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => forget(Fault::Silent),
            Err(_) => Err(Fault::Gone),
        }
    }

    /// The driver takes a message whole or not at all, and may ask to be tried again just after the start.
    fn write(&self, m: &[u8]) -> bool {
        let mut out = hold(&self.out);
        for _ in 0..50 {
            match out.write(m) {
                Ok(n) => return n == m.len(),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return false,
            }
        }
        false
    }

    pub fn gone(&self) -> bool {
        hold(&self.waiting).gone
    }
}

/// Takes one whole message off the front.
fn split(held: &mut Vec<u8>) -> io::Result<Option<Vec<u8>>> {
    if held.len() < 6 {
        return Ok(None);
    }
    let size = usize::from(u16::from_le_bytes([held[4], held[5]]));
    let least = match held[0] {
        1 => 12,
        2 => 8,
        _ => usize::MAX,
    };
    if size < least {
        return Err(io::Error::other("the modem's messages are out of step"));
    }
    if held.len() < size {
        return Ok(None);
    }
    let rest = held.split_off(size);
    Ok(Some(std::mem::replace(held, rest)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    fn line() -> (File, UnixStream) {
        let (a, b) = UnixStream::pair().unwrap();
        (File::from(OwnedFd::from(a)), b)
    }

    #[test]
    fn answers_find_their_request_and_news_goes_its_own_way() {
        let (ours, mut modem) = line();
        let (link, news) = Link::open(ours).unwrap();
        let side = thread::spawn(move || {
            let mut m = [0; 12];
            modem.read_exact(&mut m).unwrap();
            let mut out = vec![2, 0, 0x06, 0x09, 9, 0, 0, 0, 7];
            // An answer to nobody, then ours, cut in two
            let mut stray = m.to_vec();
            stray[0] = 1;
            stray[6] ^= 0x55;
            out.extend(stray);
            let mut ours = m.to_vec();
            ours[0] = 1;
            ours[4] = 14;
            ours.extend([3, 4]);
            out.extend(&ours[..5]);
            modem.write_all(&out).unwrap();
            thread::sleep(Duration::from_millis(30));
            modem.write_all(&ours[5..]).unwrap();
            modem.read_exact(&mut m).unwrap();
            m[0] = 1;
            m[10] = 31;
            modem.write_all(&m).unwrap();
            modem.read_exact(&mut m).unwrap();
        });
        assert_eq!(link.ask(ids::SIM_STATUS, &[], 5), Ok(vec![3, 4]));
        assert_eq!(
            news.recv().unwrap(),
            News {
                id: 0x0906,
                body: vec![7]
            }
        );
        assert_eq!(link.ask(ids::SIGNAL, &[], 5), Err(Fault::Refused(31)));
        assert_eq!(link.ask(ids::SIGNAL, &[], 5), Err(Fault::Gone));
        side.join().unwrap();
        assert!(news.recv().is_err());
        assert_eq!(link.ask(ids::SIGNAL, &[], 5), Err(Fault::Gone));
        assert!(link.gone());
    }

    #[test]
    fn a_forbidden_request_never_reaches_the_line() {
        let (ours, modem) = line();
        let (link, _news) = Link::open(ours).unwrap();
        for id in [0x0201, 0x0401, 0x0947, 0x0250, 0x4104, 0x0e02, 0x1300] {
            assert_eq!(link.ask(id, &[], 1), Err(Fault::Forbidden));
        }
        modem.set_nonblocking(true).unwrap();
        let mut raw = [0; 4];
        let left = (&modem).read(&mut raw);
        assert_eq!(left.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
