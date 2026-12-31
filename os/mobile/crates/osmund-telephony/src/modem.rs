//! What the rest of this crate needs from a modem, and nothing about how it is reached.
//!
//! OSmund's own modem service will implement [`Modem`]. Until then `socket_modem` talks to a stand-in.

use crate::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallState {
    Dialling,
    /// It rings at the other end
    Calling,
    /// It rings here
    Ringing,
    /// It rings here during another call
    Waiting,
    Active,
    Held,
    Ended,
}

impl CallState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Dialling => "dialling",
            Self::Calling => "calling",
            Self::Ringing => "ringing",
            Self::Waiting => "waiting",
            Self::Active => "active",
            Self::Held => "held",
            Self::Ended => "ended",
        }
    }
    pub fn rings_here(self) -> bool {
        matches!(self, Self::Ringing | Self::Waiting)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    /// Empty when the caller withholds it
    pub number: String,
    pub incoming: bool,
    pub state: CallState,
    /// When it came into this state, in seconds since 1970
    pub since: i64,
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sim {
    Ready,
    Absent,
    NeedsPin,
    NeedsPuk,
    Refused,
    Unknown,
}

/// The sound of a call, and which of its controls really work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sound {
    pub running: bool,
    pub muted: bool,
    pub can_mute: bool,
    pub speaker: bool,
    pub can_speaker: bool,
    /// Both sides are being kept in a file
    pub recording: bool,
    pub can_record: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub starting: bool,
    pub radio_on: bool,
    pub sim: Sim,
    /// On a network, home or roaming
    pub registered: bool,
    pub can_call: bool,
    pub can_text: bool,
    pub operator: String,
    pub tech: String,
    pub signal: i64,
    pub calls: Vec<Call>,
    pub sound: Sound,
    /// Texts are waiting to be fetched
    pub texts_waiting: bool,
}

impl Status {
    pub fn live(&self) -> impl Iterator<Item = &Call> {
        self.calls.iter().filter(|c| c.state != CallState::Ended)
    }
}

#[derive(Clone, Debug)]
pub struct IncomingText {
    pub id: String,
    pub number: String,
    pub text: String,
    /// Seconds since 1970, by the network's clock
    pub at: i64,
    /// What came instead of words (a picture message's notice), or empty
    pub data: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Sending,
    Sent,
    Failed,
    /// It may have gone
    Unknown,
}

impl Sent {
    pub fn word(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

pub trait Modem {
    fn status(&self) -> Result<Status>;
    /// Starts a call. When this gives up waiting, the call must not start later by itself.
    fn dial(&self, number: &str) -> Result<String>;
    fn accept(&self, call: &str) -> Result<()>;
    fn hang_up(&self, call: &str) -> Result<()>;
    /// The call is over and in our store, so the modem need not remember it.
    fn forget(&self, call: &str) -> Result<()>;
    fn tones(&self, call: &str, keys: &str) -> Result<()>;
    fn mute(&self, on: bool) -> Result<()>;
    fn speaker(&self, on: bool) -> Result<()>;
    fn record(&self, on: bool) -> Result<()>;
    /// How loud the other person is, 0 to 100. Kept for later calls too.
    fn volume(&self, level: u8) -> Result<()>;
    /// Sends a text at most once for each token of 32 hex digits. Returns what became of it and why.
    fn send(&self, token: &str, number: &str, text: &str) -> Result<(Sent, String)>;
    fn outcome(&self, token: &str) -> Result<(Sent, String)>;
    fn texts(&self) -> Result<Vec<IncomingText>>;
    fn drop_text(&self, id: &str) -> Result<()>;
    /// Calls `each` with the status now and after every change, until the modem goes away or `each`
    /// says to stop.
    fn follow(&self, each: &mut dyn FnMut(Status) -> bool) -> Result<()>;
}
