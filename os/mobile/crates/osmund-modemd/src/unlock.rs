//! The SIM's PIN. Three wrong ones block the card, so each is a person's own doing: nothing here tries by
//! itself or remembers one, and the last try goes out only when that was asked for.

use std::io;

use crate::ids;
use crate::link::{hold, Fault};
use crate::service::Service;
use crate::wire::{self, SimState};

fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

impl Service {
    /// The card's own word on how often it may still be tried.
    fn tries(&self) -> io::Result<(wire::Sim, u8)> {
        let sim = self.link.ask(ids::SIM_STATUS, &[], 8);
        let sim = sim.and_then(|b| wire::sim(&b)).map_err(Self::refused)?;
        match (sim.state, sim.pin_tries) {
            (SimState::Pin, Some(n)) => Ok((sim, n)),
            (SimState::Puk, _) => Err(wrong("The SIM is blocked and needs its PUK")),
            _ => Err(wrong("The SIM does not ask for a PIN")),
        }
    }

    pub fn unlock(&self, pin: &str, last_try: bool) -> io::Result<()> {
        let _one = hold(&self.unlocking);
        let (sim, tries) = self.tries()?;
        let request =
            wire::pin(&sim.application, pin).ok_or_else(|| wrong("A PIN has 4 to 8 digits"))?;
        if tries == 0 || (tries == 1 && !last_try) {
            return Err(wrong(
                "Only one try is left. A wrong PIN now blocks the SIM until its PUK is entered",
            ));
        }
        let answer = self.link.ask(ids::SIM_PIN, &request, 20);
        self.change(|s| s.look = true);
        println!(
            "modem: a PIN was tried: {}",
            if answer.is_ok() { "right" } else { "not taken" }
        );
        match answer {
            Ok(_) => Ok(()),
            Err(Fault::Refused(3)) => Err(match self.tries() {
                Ok((_, n)) => wrong(format!("That is not the PIN. Tries left: {n}")),
                Err(e) => e,
            }),
            Err(e) => Err(Self::refused(e)),
        }
    }
}
