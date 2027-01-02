//! Sending and receiving texts.

use std::io;

use serde_json::{json, Value};

use crate::ids;
use crate::link::{hold, Fault};
use crate::service::Service;
use crate::store::UNSURE;
use crate::text::outgoing;
use crate::wire;

impl Service {
    /// On disk first, then the network is told. If the disk fails the network is told nothing, and it
    /// brings the text again later.
    pub fn new_text(&self, body: &[u8], keep: bool) {
        let Some((reference, pdu)) = wire::arrived(body) else {
            println!("modem: a text came that can't be told apart");
            return;
        };
        if keep {
            if let Err(e) = hold(&self.store).keep(pdu) {
                println!("modem: a text could not be stored, so the network keeps it: {e}");
                return;
            }
        }
        if let Err(e) = self.link.ask(ids::TEXT_STORED, &wire::stored(reference), 5) {
            println!("modem: the network was not told about a stored text: {e}");
            // it may come twice
        }
        self.sort_texts();
    }

    pub fn sort_texts(&self) {
        let mut store = hold(&self.store);
        let sorted = store.sort().and_then(|new| Ok((new, store.received()?)));
        drop(store);
        match sorted {
            Ok((new, all)) => {
                if new > 0 {
                    println!("modem: new texts: {new}");
                }
                self.change(|s| s.texts = all.iter().map(|t| t.id).collect());
            }
            Err(e) => println!("modem: the stored texts can't be read: {e}"),
        }
    }

    pub fn texts(&self) -> io::Result<Value> {
        let all = hold(&self.store).received()?;
        let each = all.iter().map(|t| {
            json!({
                "id": t.id.to_string(),
                "number": t.number,
                "text": t.text,
                "data": t.data,
                "timestamp": stamp(t.at, t.minutes_east),
            })
        });
        Ok(each.collect())
    }

    pub fn forget_text(&self, id: &str) -> io::Result<()> {
        let id = id
            .parse()
            .map_err(|_| io::Error::other("There is no such text"))?;
        hold(&self.store).forget(id)?;
        self.change(|s| s.texts.retain(|t| *t != id));
        Ok(())
    }

    /// Sends a text once for each token. Returns what became of it and why.
    pub fn send_text(&self, token: &str, number: &str, text: &str) -> io::Result<(String, String)> {
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if token.len() != 32 || !token.bytes().all(hex) {
            return Err(io::Error::other("The text has no proper token"));
        }
        let reference = u8::from_str_radix(&token[..2], 16).unwrap_or(0);
        let parts = outgoing(number, text, reference).ok_or_else(|| {
            io::Error::other("That can't be sent. Check the number and the length")
        })?;
        let _one = hold(&self.sending);
        if !self.state().voice {
            return Err(io::Error::other("No service for texts"));
        }
        let centre = self
            .link
            .ask(ids::TEXT_CENTRE, &[], 8)
            .map_err(Self::refused)?;
        let ready: Option<Vec<_>> = parts.iter().map(|p| wire::text(&centre, p)).collect();
        let ready = ready.ok_or_else(|| io::Error::other("The SIM has no text centre"))?;
        if let Some(before) = hold(&self.store).begin(token, number, text)? {
            return Ok(before);
        }
        let (state, why) = self.send_parts(&ready);
        println!("modem: a text: {state}");
        hold(&self.store).finish(token, state, why)?;
        Ok((state.into(), why.into()))
    }

    fn send_parts(&self, parts: &[Vec<u8>]) -> (&'static str, &'static str) {
        for (i, part) in parts.iter().enumerate() {
            let refused = match self.link.ask(ids::SEND_TEXT, part, 90) {
                Ok(b) => match wire::text_refused(&b) {
                    Some(0) => continue,
                    Some(cause) => Some(cause),
                    None => None,
                },
                Err(Fault::Refused(no)) => Some(no.into()),
                Err(_) => None,
            };
            return match refused {
                Some(cause) if i == 0 => {
                    println!("modem: the network turned a text down ({cause})");
                    ("failed", "The network did not take it")
                }
                Some(_) => ("unknown", "Only the beginning was sent"),
                None => ("unknown", UNSURE),
            };
        }
        ("sent", "")
    }
}

/// 2026-12-31T18:00:00+00:00
fn stamp(at: i64, minutes_east: i32) -> String {
    let local = at + i64::from(minutes_east) * 60;
    let (day, clock) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    // Years counted from March of year 0, in 400-year turns
    let z = day + 719_468;
    let turn = z.div_euclid(146_097);
    let d = z.rem_euclid(146_097);
    let y = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
    let d = d - (365 * y + y / 4 - y / 100);
    let m = (5 * d + 2) / 153;
    let date = d - (153 * m + 2) / 5 + 1;
    let (month, year) = if m < 10 { (m + 3, 0) } else { (m - 9, 1) };
    let year = year + y + turn * 400;
    let zone = minutes_east.abs();
    format!(
        "{year:04}-{month:02}-{date:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        clock / 3600,
        clock / 60 % 60,
        clock % 60,
        if minutes_east < 0 { '-' } else { '+' },
        zone / 60,
        zone % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_with_their_zone() {
        assert_eq!(stamp(0, 0), "1970-01-01T00:00:00+00:00");
        assert_eq!(stamp(1_798_740_000, 60), "2026-12-31T19:00:00+01:00");
        assert_eq!(stamp(1_709_184_600, -330), "2024-02-29T00:00:00-05:30");
        for day in 0..40_000 {
            let s = stamp(day * 86_400, 0);
            let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
            let back = wire::seconds(n(0, 4), n(5, 7) as u8, n(8, 10) as u8);
            assert_eq!(back, day * 86_400, "{s}");
        }
    }
}
