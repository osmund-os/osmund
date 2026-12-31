//! OSmund's modem service (`osmund-modemd`), on a Unix socket: one JSON request per line, one JSON reply per
//! line.

use std::env;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use crate::modem::{Call, CallState, IncomingText, Modem, Sent, Sim, Sound, Status};
use crate::{now, said, Problem, Result};

/// The modem service, and the test service it replaces while a phone still runs that one.
const PLACES: [&str; 2] = ["/run/osmund-modem/socket", "/run/omamobile-sit/socket"];

pub struct SocketModem {
    /// The first one that answers is used
    places: Vec<PathBuf>,
}

impl SocketModem {
    pub fn from_env() -> Self {
        match env::var_os("OSMUND_MODEM_SOCKET") {
            Some(path) => Self::at(vec![path.into()]),
            None => Self::at(PLACES.map(PathBuf::from).to_vec()),
        }
    }

    pub fn at(places: Vec<PathBuf>) -> Self {
        Self { places }
    }

    fn connect(&self, wait: u64) -> Result<UnixStream> {
        let mut why = "No modem";
        let line = self.places.iter().find_map(|path| {
            UnixStream::connect(path)
                .map_err(|e| {
                    if e.kind() == ErrorKind::PermissionDenied {
                        why = "This user is not allowed to use the modem";
                    }
                })
                .ok()
        });
        let line = line.ok_or_else(|| Problem::NoModem(why.into()))?;
        let wait = Some(Duration::from_secs(wait));
        if line.set_read_timeout(wait).is_err() || line.set_write_timeout(wait).is_err() {
            return Err(Problem::NoModem("No modem".into()));
        }
        Ok(line)
    }

    fn ask(&self, request: &Value, wait: u64) -> Result<Value> {
        let unsure = |_| Problem::Unsure("The modem did not answer".into());
        let mut line = self.connect(wait)?;
        line.write_all(format!("{request}\n").as_bytes())
            .map_err(unsure)?;
        let mut raw = String::new();
        BufReader::new(line).read_line(&mut raw).map_err(unsure)?;
        let mut reply: Value = serde_json::from_str(&raw)
            .map_err(|_| Problem::Unsure("The modem stopped answering".into()))?;
        if reply["ok"] == true {
            return Ok(reply["result"].take());
        }
        match reply["error"].as_str().unwrap_or("") {
            "" | "Invalid or unavailable phone request" => said("The modem refused that"),
            words => said(words.trim_end_matches('.')),
        }
    }

    fn act(&self, request: &Value, wait: u64) -> Result<()> {
        self.ask(request, wait).map(|_| ())
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn call(v: &Value) -> Call {
    Call {
        id: text(&v["id"]),
        number: text(&v["number"]),
        incoming: v["direction"] != "outgoing",
        state: match v["state"].as_str().unwrap_or("") {
            "dialing" => CallState::Dialling,
            "ringing-out" => CallState::Calling,
            "ringing-in" => CallState::Ringing,
            "waiting" => CallState::Waiting,
            "held" => CallState::Held,
            "terminated" => CallState::Ended,
            _ => CallState::Active,
        },
        since: v["since"].as_f64().map_or_else(now, |s| s as i64),
        failed: v["reason"] == "error",
    }
}

fn status(v: &Value) -> Status {
    let (m, a) = (&v["modem"], &v["audio"]);
    let running = a["running"] == true;
    Status {
        starting: !matches!(m["stage"].as_str(), None | Some("running")),
        radio_on: !matches!(m["radio"].as_str(), Some("off" | "unavailable")),
        sim: match m["sim"]["state"].as_str().unwrap_or("") {
            "ready" => Sim::Ready,
            "absent" => Sim::Absent,
            "pin" => Sim::NeedsPin,
            "puk" => Sim::NeedsPuk,
            "error" | "network-locked" => Sim::Refused,
            _ => Sim::Unknown,
        },
        registered: matches!(m["registration"].as_str(), Some("home" | "roaming")),
        can_call: m["voice"] == true,
        can_text: m["sms"] == true,
        operator: text(&m["operator"]),
        tech: text(&m["tech"]),
        signal: m["signal"].as_i64().unwrap_or(0),
        calls: v["calls"]
            .as_array()
            .map_or_else(Vec::new, |l| l.iter().map(call).collect()),
        sound: Sound {
            running,
            muted: a["mute"] == true,
            can_mute: running,
            speaker: a["speaker_on"] == true,
            can_speaker: running && a["speaker_available"] == true,
            recording: a["recording"] == true,
            can_record: running && a["record_available"] == true,
        },
        texts_waiting: v["sms"]["received"]
            .as_array()
            .is_some_and(|l| !l.is_empty()),
    }
}

fn outcome(v: &Value) -> (Sent, String) {
    let state = match v["state"].as_str().unwrap_or("") {
        "sent" => Sent::Sent,
        "failed" => Sent::Failed,
        "sending" => Sent::Sending,
        _ => Sent::Unknown,
    };
    (state, text(&v["error"]))
}

impl Modem for SocketModem {
    fn status(&self) -> Result<Status> {
        Ok(status(&self.ask(&json!({"action": "status"}), 5)?))
    }
    fn dial(&self, number: &str) -> Result<String> {
        // The service drops a dial it hasn't started when we hang up on it, so giving up is safe
        let got = self.ask(&json!({"action": "dial", "number": number}), 25)?;
        Ok(text(&got["call"]))
    }
    fn accept(&self, call: &str) -> Result<()> {
        self.act(&json!({"action": "accept", "id": call}), 20)
    }
    fn hang_up(&self, call: &str) -> Result<()> {
        self.act(&json!({"action": "hangup", "id": call}), 15)
    }
    fn forget(&self, call: &str) -> Result<()> {
        self.act(&json!({"action": "delete-call", "id": call}), 10)
    }
    fn tones(&self, call: &str, keys: &str) -> Result<()> {
        self.act(&json!({"action": "dtmf", "id": call, "keys": keys}), 15)
    }
    fn mute(&self, on: bool) -> Result<()> {
        let value = if on { "on" } else { "off" };
        self.act(
            &json!({"action": "audio", "what": "mute", "value": value}),
            10,
        )
    }
    fn speaker(&self, on: bool) -> Result<()> {
        let value = if on { "on" } else { "off" };
        self.act(
            &json!({"action": "audio", "what": "speaker", "value": value}),
            10,
        )
    }
    fn record(&self, on: bool) -> Result<()> {
        let value = if on { "on" } else { "off" };
        self.act(
            &json!({"action": "audio", "what": "record", "value": value}),
            10,
        )
    }
    fn volume(&self, level: u8) -> Result<()> {
        self.act(
            &json!({"action": "audio", "what": "volume", "value": level.min(100)}),
            10,
        )
    }
    fn send(&self, token: &str, number: &str, text: &str) -> Result<(Sent, String)> {
        // A long text goes in parts, and each may take a minute and a half
        let parts = 1 + text.chars().count() as u64 / 60;
        let request =
            json!({"action": "sms-send", "request_id": token, "number": number, "text": text});
        Ok(outcome(&self.ask(&request, 60 + 95 * parts)?))
    }
    fn outcome(&self, token: &str) -> Result<(Sent, String)> {
        Ok(outcome(&self.ask(
            &json!({"action": "sms-status", "request_id": token}),
            10,
        )?))
    }
    fn texts(&self) -> Result<Vec<IncomingText>> {
        let list = self.ask(&json!({"action": "sms-list"}), 10)?;
        let each = |t: &Value| IncomingText {
            id: text(&t["id"]),
            number: text(&t["number"]),
            text: text(&t["text"]),
            at: seconds(t["timestamp"].as_str().unwrap_or("")).unwrap_or_else(now),
            data: text(&t["data"]),
        };
        Ok(list
            .as_array()
            .map_or_else(Vec::new, |l| l.iter().map(each).collect()))
    }
    fn drop_text(&self, id: &str) -> Result<()> {
        self.act(&json!({"action": "sms-delete", "id": id}), 10)
    }
    fn follow(&self, each: &mut dyn FnMut(Status) -> bool) -> Result<()> {
        let gone = |_| Problem::NoModem("No modem".into());
        let mut line = self.connect(5)?;
        line.write_all(b"{\"action\":\"subscribe\"}\n")
            .map_err(gone)?;
        line.set_read_timeout(None).map_err(gone)?; // it may be quiet for hours
        for raw in BufReader::new(line).lines() {
            let Ok(message) = serde_json::from_str::<Value>(&raw.map_err(gone)?) else {
                break;
            };
            if message["ok"] == false {
                break;
            }
            if message["event"] == "status" && !each(status(&message["status"])) {
                return Ok(());
            }
        }
        Err(Problem::NoModem("No modem".into()))
    }
}

/// 2026-12-31T18:00:00+00:00 as seconds since 1970.
fn seconds(stamp: &str) -> Option<i64> {
    let n = |a: usize, b: usize| stamp.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let clock = n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    let zone = stamp
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        Some(sign @ (b'+' | b'-')) => {
            let part = |a, b| zone.get(a..b).and_then(|s: &str| s.parse::<i64>().ok());
            let size = part(1, 3)? * 3600 + part(4, 6).unwrap_or(0) * 60;
            if *sign == b'-' {
                -size
            } else {
                size
            }
        }
        _ => 0,
    };
    // Years counted from March, so a leap day is the last day of its year
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days =
        365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + d
            - 1
            - 719_468;
    Some(days * 86_400 + clock - offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn the_first_service_that_answers_is_used() {
        let dir = env::temp_dir().join(format!("osmund-sockets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (new, old) = (dir.join("new"), dir.join("old"));
        let modem = SocketModem::at(vec![new.clone(), old.clone()]);
        assert!(modem.connect(1).is_err());
        let first = UnixListener::bind(&old).unwrap();
        assert!(modem.connect(1).is_ok());
        first.accept().unwrap();
        let second = UnixListener::bind(&new).unwrap();
        assert!(modem.connect(1).is_ok());
        second.accept().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn times_are_read_with_their_zone() {
        assert_eq!(seconds("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(seconds("2026-12-31T18:00:00+00:00"), Some(1_798_740_000));
        assert_eq!(seconds("2026-12-31T19:00:00+01:00"), Some(1_798_740_000));
        assert_eq!(seconds("2026-12-31T18:00:00.250Z"), Some(1_798_740_000));
        assert_eq!(seconds("2024-02-29T00:00:00-05:30"), Some(1_709_184_600));
        assert_eq!(seconds("rubbish"), None);
    }
}
