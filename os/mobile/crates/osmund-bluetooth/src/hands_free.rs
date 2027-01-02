//! What a headset and a phone say to each other about calls: the Hands-Free Profile's gateway side, in lines of text
//! over a connection that BlueZ opens. Only the talking. The sound of a call goes another way: docs/BLUETOOTH.md.
//!
//! A headset can answer and end calls. It can't dial, and it is never told who rings.

use serde_json::Value;

/// The phone's side of hands-free.
pub const UUID: &str = "0000111f-0000-1000-8000-00805f9b34fb";
/// Calls can be turned away (bit 5). Nothing else is offered: no codec but the plain one, no voice dialling.
const FEATURES: u32 = 1 << 5;

/// What the headset shows about calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Calls {
    pub id: String,
    pub active: bool,
    /// 0 nothing, 1 it rings here, 2 dialling
    pub setup: u8,
    pub held: bool,
    pub service: bool,
    /// 0 to 5
    pub signal: u8,
}

impl Calls {
    /// From the state file of `telephony watch`.
    pub fn read(v: &Value) -> Self {
        let (c, m) = (&v["call"], &v["modem"]);
        let some = c.is_object();
        let state = c["state"].as_str().unwrap_or("");
        let talks = some && matches!(state, "active" | "held");
        let id = &c["id"];
        Self {
            id: id.as_str().map_or_else(|| id.to_string(), Into::into),
            active: talks,
            setup: if !some || talks {
                0
            } else if c["ringing"] == true {
                1
            } else {
                2
            },
            held: some && state == "held",
            service: m["calls"] == true,
            signal: u8::try_from(m["signal"].as_u64().unwrap_or(0).min(100).div_ceil(20))
                .unwrap_or(0),
        }
    }
    fn values(&self) -> [u8; 7] {
        [
            u8::from(self.service),
            u8::from(self.active),
            self.setup,
            if self.held { 2 } else { 0 },
            self.signal,
            0,
            5,
        ]
    }
    pub fn rings(&self) -> bool {
        self.setup == 1
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    Say(String),
    Answer,
    End,
    Battery(u32),
}

/// One headset.
#[derive(Default)]
pub struct Talk {
    line: String,
    /// It has asked to be told of changes
    tells: bool,
    told: Calls,
}

impl Talk {
    /// What came from the headset, in whatever pieces.
    pub fn hear(&mut self, raw: &[u8], now: &Calls) -> Vec<Act> {
        let mut out = Vec::new();
        for b in raw {
            match b {
                b'\r' | b'\n' => {
                    let line = std::mem::take(&mut self.line);
                    if !line.trim().is_empty() {
                        self.one(line.trim(), now, &mut out);
                    }
                }
                // Nothing true is this long
                _ if self.line.len() < 300 => self.line.push(char::from(*b)),
                _ => {}
            }
        }
        out
    }

    fn one(&mut self, line: &str, now: &Calls, out: &mut Vec<Act>) {
        let say = |t: &str| Act::Say(format!("\r\n{t}\r\n"));
        let line = line.to_ascii_uppercase();
        let (what, args) = line.split_once('=').unwrap_or((&line, ""));
        let busy = now.active || now.setup > 0;
        match (what, args) {
            ("AT+BRSF", _) => out.push(say(&format!("+BRSF: {FEATURES}"))),
            ("AT+CIND", "?") => out.push(say(concat!(
                "+CIND: (\"service\",(0,1)),(\"call\",(0,1)),(\"callsetup\",(0-3)),(\"callheld\",(0-2)),",
                "(\"signal\",(0-5)),(\"roam\",(0,1)),(\"battchg\",(0-5))"
            ))),
            ("AT+CIND?", _) => {
                self.told = now.clone();
                let v = now.values().map(|v| v.to_string()).join(",");
                out.push(say(&format!("+CIND: {v}")));
            }
            ("AT+CMER", a) => self.tells = a.replace(' ', "").split(',').nth(3) == Some("1"),
            ("AT+CHLD", "?") => out.push(say("+CHLD: (0)")),
            ("AT+COPS?", _) => out.push(say("+COPS: 0")),
            ("AT+CLCC", _) => {
                if busy {
                    let state = match (now.held, now.active, now.setup) {
                        (true, ..) => 1,
                        (_, true, _) => 0,
                        (.., 1) => 4,
                        _ => 2,
                    };
                    let inward = u8::from(now.setup == 1);
                    out.push(say(&format!("+CLCC: 1,{inward},{state},0,0")));
                }
            }
            ("ATA", _) if now.rings() => out.push(Act::Answer),
            ("AT+CHUP", _) if busy => out.push(Act::End),
            // The one button of an old headset
            ("AT+CKPD", _) if now.rings() => out.push(Act::Answer),
            ("AT+CKPD", _) if busy => out.push(Act::End),
            // How full its battery is, in Apple's words: pairs of a number and a value, 1 is the battery in tenths
            ("AT+XAPL", _) => out.push(say("+XAPL=OSmund,2")),
            ("AT+IPHONEACCEV", a) => {
                let n: Vec<u32> = a.split(',').map(|v| v.trim().parse().unwrap_or(99)).collect();
                if let Some(v) = n[1..].as_chunks::<2>().0.iter().find(|p| p[0] == 1 && p[1] < 10) {
                    out.push(Act::Battery((v[1] + 1) * 10));
                }
            }
            (
                "AT+CMEE" | "AT+CLIP" | "AT+CCWA" | "AT+BIA" | "AT+VGS" | "AT+VGM" | "AT+NREC" | "AT+COPS",
                _,
            ) => {}
            // Dialling, redialling and voice dialling too: nothing rings out from a headset
            _ => {
                out.push(say("ERROR"));
                return;
            }
        }
        out.push(say("OK"));
    }

    /// What to tell the headset when something about calls has changed.
    pub fn news(&mut self, now: &Calls) -> Vec<String> {
        if !self.tells {
            return Vec::new();
        }
        let (was, is) = (self.told.values(), now.values());
        self.told = now.clone();
        let mut out: Vec<String> = was
            .iter()
            .zip(is)
            .enumerate()
            .filter(|(_, (a, b))| *a != b)
            .map(|(i, (_, b))| format!("\r\n+CIEV: {},{b}\r\n", i + 1))
            .collect();
        if now.rings() && was[2] != 1 {
            out.push("\r\nRING\r\n".into());
        }
        out
    }

    /// Said again and again while it rings.
    pub fn ring(&self, now: &Calls) -> Option<&'static str> {
        (self.tells && now.rings()).then_some("\r\nRING\r\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn say(a: &[Act]) -> String {
        a.iter()
            .map(|a| match a {
                Act::Say(t) => t.trim().to_string(),
                a => format!("{a:?}"),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn a_headset_gets_to_know_the_phone() {
        let quiet = Calls::read(&json!({"modem": {"calls": true, "signal": 70}, "call": null}));
        let mut t = Talk::default();
        assert_eq!(say(&t.hear(b"AT+BRSF=127\rAT+CI", &quiet)), "+BRSF: 32|OK");
        assert!(say(&t.hear(b"ND=?\r", &quiet)).contains("callsetup"));
        assert_eq!(
            say(&t.hear(b"AT+CIND?\r", &quiet)),
            "+CIND: 1,0,0,0,4,0,5|OK"
        );
        assert!(t.news(&Calls::default()).is_empty(), "not before it asks");
        assert_eq!(say(&t.hear(b"AT+CMER=3,0,0,1\r", &quiet)), "OK");

        let rings = Calls::read(
            &json!({"modem": {"calls": true, "signal": 70}, "call": {"id": 7, "ringing": true, "incoming": true, "state": "incoming", "number": "+44 7700 900123", "name": "Test"}}),
        );
        t.told = quiet.clone();
        let news = t.news(&rings).concat();
        assert!(news.contains("+CIEV: 3,1") && news.contains("RING"));
        assert!(
            !news.contains("7700") && !news.contains("Test"),
            "it isn't told who"
        );
        assert_eq!(rings.id, "7");
        assert_eq!(say(&t.hear(b"ATA\r", &rings)), "Answer|OK");
        assert_eq!(say(&t.hear(b"AT+CHUP\r", &rings)), "End|OK");
        let talks = Calls::read(
            &json!({"modem": {"calls": true}, "call": {"id": 7, "ringing": false, "state": "active"}}),
        );
        assert!(t.news(&talks).concat().contains("+CIEV: 2,1"));
        assert_eq!(say(&t.hear(b"AT+CHUP\r", &talks)), "End|OK");
        assert!(t.ring(&talks).is_none());
    }

    #[test]
    fn it_can_not_dial_and_nonsense_is_an_error() {
        let quiet = Calls::default();
        let mut t = Talk::default();
        for line in [
            "ATD07700900123;",
            "ATD>1;",
            "AT+BLDN",
            "AT+BVRA=1",
            "AT+CHUP",
            "ATA",
            "HELLO",
            "AT+CPIN=1234",
        ] {
            assert_eq!(
                say(&t.hear(format!("{line}\r").as_bytes(), &quiet)),
                "ERROR",
                "{line}"
            );
        }
        let _ = t.hear(&[255; 5000], &quiet);
        assert!(t.line.len() <= 600);
        let mut t = Talk::default();
        assert_eq!(
            say(&t.hear(b"AT+IPHONEACCEV=2,1,7,2,0\r", &quiet)),
            "Battery(80)|OK"
        );
        for odd in [
            "AT+IPHONEACCEV=",
            "AT+IPHONEACCEV=1",
            "AT+IPHONEACCEV=1,1,77",
            "AT+IPHONEACCEV=1,1",
        ] {
            assert_eq!(
                say(&t.hear(format!("{odd}\r").as_bytes(), &quiet)),
                "OK",
                "{odd}"
            );
        }
    }
}
