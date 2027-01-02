//! The few typed commands the modem takes on its second line: switching the radio on, and ordinary calls.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nix::poll::{poll, PollFd, PollFlags, PollTimeout};

use crate::link::hold;

#[derive(Clone, Copy, Debug)]
pub enum Command<'a> {
    RadioOn,
    RadioState,
    Dial(&'a str),
    Answer,
    HangUp,
    /// Holds the call in the ear and answers the waiting one
    SwapCalls,
    /// Turns the waiting call away, or ends the held one
    DropOther,
    /// 3GPP TS 27.007 quoted DTMF with explicit 200 ms duration: `AT+VTS="1",2`
    Tone(char),
    /// Fallback for AT parsers that reject quotes around the DTMF character: `AT+VTS=1,2`
    ToneUnquoted(char),
    /// Legacy fallback for AT parsers that reject the duration argument: `AT+VTS=1`
    ToneBare(char),
}

fn is_dtmf(key: char) -> bool {
    key.is_ascii_digit() || "*#".contains(key)
}

impl Command<'_> {
    fn text(self) -> Option<(String, u64)> {
        Some(match self {
            Self::RadioOn => ("AT+CFUN=1".into(), 25),
            Self::RadioState => ("AT+CFUN?".into(), 10),
            Self::Dial(number) if may_dial(number) => (format!("ATD{number};"), 20),
            Self::Dial(_) => return None,
            Self::Answer => ("ATA".into(), 20),
            Self::HangUp => ("AT+CHUP".into(), 8),
            Self::SwapCalls => ("AT+CHLD=2".into(), 20),
            Self::DropOther => ("AT+CHLD=0".into(), 8),
            Self::Tone(key) if is_dtmf(key) => (format!("AT+VTS=\"{key}\",2"), 8),
            Self::ToneUnquoted(key) if is_dtmf(key) => (format!("AT+VTS={key},2"), 8),
            Self::ToneBare(key) if is_dtmf(key) => (format!("AT+VTS={key}"), 8),
            Self::Tone(_) | Self::ToneUnquoted(_) | Self::ToneBare(_) => return None,
        })
    }
}

/// A plain number. One that starts with * or # is a command to the network or the modem: it could show the
/// IMEI, bar calls or change the SIM's PIN, so none is dialled.
pub fn may_dial(number: &str) -> bool {
    let digits = number.strip_prefix('+').unwrap_or(number);
    (2..=20).contains(&digits.len())
        && digits.starts_with(|c: char| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || "*#".contains(c))
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Ok(String),
    /// It said no
    No,
    /// Nobody knows
    Silent,
    /// It isn't a command this service sends
    Forbidden,
}

type Opener = Box<dyn Fn() -> io::Result<File> + Send + Sync>;

pub struct Typed {
    open: Opener,
    one: Mutex<()>,
}

impl Typed {
    pub fn new(open: Opener) -> Self {
        Self {
            open,
            one: Mutex::default(),
        }
    }

    /// Never logs what it sends or gets: numbers are in there.
    pub fn send(&self, command: Command) -> Reply {
        let Some((text, wait)) = command.text() else {
            return Reply::Forbidden;
        };
        let _one = hold(&self.one);
        let said = (self.open)().and_then(|mut line| exchange(&mut line, &text, wait));
        let said = said.unwrap_or_default();
        let ends = |word: &str| said.lines().any(|l| l.trim().starts_with(word));
        if ends("OK") {
            Reply::Ok(said)
        } else if ["ERROR", "+CME ERROR", "NO CARRIER", "BUSY", "NO ANSWER"]
            .iter()
            .any(|w| ends(w))
        {
            Reply::No
        } else {
            Reply::Silent
        }
    }

    /// 1 is on, 0 and 4 are off.
    pub fn radio(&self) -> Option<u8> {
        let Reply::Ok(said) = self.send(Command::RadioState) else {
            return None;
        };
        said.split_once("+CFUN:")?
            .1
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    }
}

fn exchange(line: &mut File, text: &str, wait: u64) -> io::Result<String> {
    line.write_all(format!("{text}\r").as_bytes())?;
    let end = Instant::now() + Duration::from_secs(wait);
    let mut said = Vec::new();
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || said.len() > 16 * 1024 {
            break;
        }
        let ready = {
            let mut one = [PollFd::new(line.as_fd(), PollFlags::POLLIN)];
            poll(
                &mut one,
                PollTimeout::try_from(left).unwrap_or(PollTimeout::MAX),
            )?;
            one[0].revents().unwrap_or(PollFlags::empty())
        };
        let mut raw = [0; 4096];
        let n = match line.read(&mut raw) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
            Err(e) => return Err(e),
        };
        if n == 0 && ready.intersects(PollFlags::POLLHUP | PollFlags::POLLERR) {
            break;
        }
        said.extend_from_slice(&raw[..n]);
        let so_far = String::from_utf8_lossy(&said);
        let done = so_far.split_inclusive(['\r', '\n']).any(|l| {
            let word = l.trim_end_matches(['\r', '\n']);
            word.len() < l.len()
                && (["OK", "ERROR", "NO CARRIER", "BUSY", "NO ANSWER"].contains(&word)
                    || word.starts_with("+CME ERROR"))
        });
        if done {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&said).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_dialled_as_typed_but_codes_are_not() {
        for good in ["999", "112", "07700900123", "+447700900123", "0800123456*2"] {
            assert!(may_dial(good), "{good}");
        }
        for bad in [
            "",
            "1",
            "+",
            "*#06#",
            "#31#07700900123",
            "**04*1234#",
            "07700;AT",
            "12 3",
            "0A9",
        ] {
            assert!(!may_dial(bad), "{bad}");
        }
        let nothing = Typed::new(Box::new(|| panic!("nothing may be sent")));
        assert_eq!(nothing.send(Command::Dial("*#06#")), Reply::Forbidden);
        assert_eq!(nothing.send(Command::Tone(';')), Reply::Forbidden);
        assert_eq!(nothing.send(Command::ToneUnquoted(';')), Reply::Forbidden);
        assert_eq!(nothing.send(Command::ToneBare('A')), Reply::Forbidden);
    }

    #[test]
    fn dtmf_commands_format_all_keypad_digits_with_explicit_duration() {
        for key in "0123456789*#".chars() {
            assert_eq!(
                Command::Tone(key).text(),
                Some((format!("AT+VTS=\"{key}\",2"), 8))
            );
            assert_eq!(
                Command::ToneUnquoted(key).text(),
                Some((format!("AT+VTS={key},2"), 8))
            );
            assert_eq!(
                Command::ToneBare(key).text(),
                Some((format!("AT+VTS={key}"), 8))
            );
        }
    }
}
