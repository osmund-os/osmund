//! What the modem's messages hold. Offsets count from the end of the message header, all numbers are
//! little-endian. Nothing here is ever printed: numbers, addresses and SIM identities pass through.

use std::net::Ipv4Addr;

use crate::ids::PROFILE_FOLDER;
use crate::link::Fault;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn put(b: &mut [u8], at: usize, data: &[u8]) {
    b[at..at + data.len()].copy_from_slice(data);
}

/// A carrier's internet access point and its sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Apn {
    pub name: String,
    pub user: String,
    pub password: String,
}

impl Apn {
    /// Refuses names and sign-ins that don't fit the messages.
    pub fn new(name: &str, user: &str, password: &str) -> Option<Self> {
        let label =
            |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let word = |w: &str| w.len() <= 49 && w.chars().all(|c| c.is_ascii_graphic());
        (name.len() <= 99 && name.split('.').all(label) && word(user) && word(password)).then(
            || Self {
                name: name.into(),
                user: user.into(),
                password: password.into(),
            },
        )
    }
}

/// IPv4 and IPv6 together
const BOTH: u8 = 3;
/// Whichever of the two sign-in ways the network wants
const PAP_OR_CHAP: u8 = 3;

/// `kind`, `user` and `password` are where this message keeps the sign-in.
fn sign_in(m: &mut [u8], apn: &Apn, kind: usize, user: usize, password: usize) {
    if !apn.user.is_empty() {
        m[kind] = PAP_OR_CHAP;
        put(m, user, apn.user.as_bytes());
        put(m, password, apn.password.as_bytes());
    }
}

/// The front that starting data and the attach have in common.
fn connection(m: &mut [u8], cid: u8, tech: u8, apn: &Apn) {
    m[0] = cid;
    m[1] = tech;
    put(m, 4, apn.name.as_bytes());
    sign_in(m, apn, 205, 105, 155);
    m[206] = BOTH;
}

pub fn attach(apn: &Apn) -> Vec<u8> {
    let mut m = vec![0; 239];
    connection(&mut m, 1, LTE, apn);
    m[236] = BOTH; // the same while roaming
    m
}

pub fn data_profile(apn: &Apn) -> Vec<u8> {
    let mut m = vec![0; 234];
    put(&mut m, 4, apn.name.as_bytes());
    m[105] = BOTH;
    m[106] = BOTH;
    sign_in(&mut m, apn, 107, 108, 158);
    m[221] = 1; // switched on
    m[222] = 1; // for the internet
    m
}

pub fn start_data(cid: u8, tech: u8, apn: &Apn) -> Vec<u8> {
    let mut m = vec![0; 971];
    connection(&mut m, cid, tech, apn);
    m[229] = 1; // for the internet
    m[233] = 2;
    put(&mut m, 240, &[0xff; 4]); // no network slice asked for
    put(&mut m, 245, &[0xff; 4]);
    m[249] = 1; // any traffic
    m
}

pub fn carrier_profile(manifest: [u8; 20]) -> Vec<u8> {
    let mut m = vec![0; 520];
    put(&mut m, 0, &(PROFILE_FOLDER.len() as u32).to_le_bytes());
    put(&mut m, 4, PROFILE_FOLDER);
    put(&mut m, 260, &20_u32.to_le_bytes());
    put(&mut m, 264, &manifest);
    m
}

/// Switches the radio's search on (2) or off (1). This is not the emergency form.
pub fn radio(on: bool) -> [u8; 6] {
    [1 + u8::from(on), 0, 0, 0, 0, 0]
}

pub const LTE: u8 = 14;

/// The names the phone's screens know.
pub fn tech_name(tech: u8) -> &'static str {
    match tech {
        1 => "GPRS",
        2 => "EDGE",
        3 => "UMTS",
        9..=11 | 15 => "HSPA",
        14 | 20 => "LTE",
        16 => "GSM",
        21 | 22 => "NR",
        _ => "",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Registration {
    #[default]
    Unknown,
    No,
    Home,
    Searching,
    Denied,
    Roaming,
}

impl Registration {
    fn from(state: u8) -> Self {
        match state {
            0 => Self::No,
            1 => Self::Home,
            2 => Self::Searching,
            3 => Self::Denied,
            5 => Self::Roaming,
            _ => Self::Unknown,
        }
    }
    pub fn on(self) -> bool {
        matches!(self, Self::Home | Self::Roaming)
    }
    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::No => "not-registered",
            Self::Home => "home",
            Self::Searching => "searching",
            Self::Denied => "denied",
            Self::Roaming => "roaming",
        }
    }
}

/// Data registration and the radio technology.
pub fn data_state(b: &[u8]) -> Result<(Registration, u8), Fault> {
    if b.len() < 4 {
        return Err(Fault::Garbled);
    }
    Ok((Registration::from(b[0]), b[3]))
}

pub fn voice_state(b: &[u8]) -> Result<Registration, Fault> {
    b.first()
        .map(|s| Registration::from(*s))
        .ok_or(Fault::Garbled)
}

/// Whether the radio is on, when the modem says something we know.
pub fn radio_on(b: &[u8]) -> Option<bool> {
    match u32_at(b, 0)? {
        0 | 1 | 3 => Some(false),
        2 | 10 => Some(true),
        _ => None,
    }
}

/// The network's number and name.
pub fn operator(b: &[u8]) -> (String, String) {
    let text = |from: usize, to: usize| {
        let raw = b.get(from..to).unwrap_or(&[]);
        let end = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
        let t = String::from_utf8_lossy(&raw[..end]).trim().to_string();
        if t.chars().any(char::is_control) {
            String::new()
        } else {
            t
        }
    };
    let number = text(0, 6).trim_end_matches('#').to_string();
    let number = if number.bytes().all(|c| c.is_ascii_digit()) {
        number
    } else {
        String::new()
    };
    let (short, long) = (text(6, 38), text(38, 102));
    (number, if short.is_empty() { long } else { short })
}

/// Signal from 0 to 100. The modem reports it for each radio technology; only 4G's is known.
pub fn signal(b: &[u8]) -> Option<u8> {
    if u16_at(b, 0)? & 4 == 0 || b.len() < 198 {
        return None;
    }
    let weak = u32_at(b, 66)?; // 44 (strong) to 140 (weak)
    (44..=140)
        .contains(&weak)
        .then(|| ((140 - weak) * 100 / 96) as u8)
}

/// The network's clock: when it says it is, in seconds since 1970, and how far local time is from that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub utc: i64,
    pub minutes_east: i32,
}

pub fn clock(b: &[u8]) -> Option<Clock> {
    let [_, year, month, day, hour, minute, second, zone, ..] = *b else {
        return None;
    };
    let good = (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60;
    good.then(|| Clock {
        utc: seconds(2000 + i64::from(year), month, day)
            + i64::from(hour) * 3600
            + i64::from(minute) * 60
            + i64::from(second),
        minutes_east: i32::from(zone.cast_signed()) * 15,
    })
}

/// The start of a day, in seconds since 1970.
pub fn seconds(year: i64, month: u8, day: u8) -> i64 {
    // Years counted from March, so a leap day is the last day of its year
    let (y, m) = match i64::from(month) {
        m @ 3.. => (year, m - 3),
        m => (year - 1, m + 9),
    };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100)
        + y.div_euclid(400)
        + (153 * m + 2) / 5
        + i64::from(day)
        - 1
        - 719_468;
    days * 86_400
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimState {
    #[default]
    Unknown,
    Absent,
    /// There, but still starting
    Starting,
    Pin,
    Puk,
    NetworkLocked,
    Ready,
    Error,
}

impl SimState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Absent => "absent",
            Self::Starting => "detected",
            Self::Pin => "pin",
            Self::Puk => "puk",
            Self::NetworkLocked => "network-locked",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sim {
    pub state: SimState,
    /// The built-in eSIM rather than a card in the tray
    pub esim: bool,
    /// The eSIM is there but holds no switched-on plan
    pub no_plan: bool,
    /// How often a wrong PIN may still be tried, while the SIM asks for it
    pub pin_tries: Option<u8>,
    /// Names the SIM's phone application, for reading the subscriber number. Never shown.
    pub application: Vec<u8>,
}

const APPLICATION: usize = 63;

pub fn sim(b: &[u8]) -> Result<Sim, Fault> {
    let [card, _, count, rest @ ..] = b else {
        return Err(Fault::Garbled);
    };
    let count = usize::from(*count);
    if count > 8 || rest.len() < count * APPLICATION {
        return Err(Fault::Garbled);
    }
    let (applications, extra) = rest.split_at(count * APPLICATION);
    let applications = applications.as_chunks::<APPLICATION>().0;
    // The phone application of a modern SIM, or else of an old one
    let app = [2, 1]
        .iter()
        .find_map(|kind| applications.iter().find(|a| a[0] == *kind));
    let state = match (card, app) {
        (0, _) => SimState::Absent,
        (2, _) => SimState::Error,
        (1, None) => SimState::Starting,
        (1, Some(a)) => match a[1] {
            1 => SimState::Starting,
            2 => SimState::Pin,
            3 => SimState::Puk,
            4 => SimState::NetworkLocked,
            5 => SimState::Ready,
            _ => SimState::Unknown,
        },
        _ => SimState::Unknown,
    };
    let application = app.map_or_else(Vec::new, |a| a[4..4 + usize::from(a[3]).min(16)].to_vec());
    Ok(Sim {
        state,
        esim: extra.get(47).is_some_and(|n| *n > 0),
        no_plan: extra.first() == Some(&1),
        pin_tries: app.filter(|_| state == SimState::Pin).map(|a| a[59]),
        application,
    })
}

/// The PIN as digits, for the SIM's phone application. `None` unless it has 4 to 8 of them.
pub fn pin(application: &[u8], pin: &str) -> Option<Vec<u8>> {
    if !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut m = vec![0; 9];
    m[0] = pin.len() as u8;
    put(&mut m, 1, pin.as_bytes());
    m.extend(named(application));
    Some(m)
}

/// The SIM's application name in the form requests want it.
pub fn named(application: &[u8]) -> Vec<u8> {
    let mut m = vec![0; 17];
    let n = application.len().min(16);
    m[0] = n as u8;
    m[1..=n].copy_from_slice(&application[..n]);
    m
}

/// The subscriber's number on the SIM.
pub fn subscriber(b: &[u8]) -> Result<String, Fault> {
    let digits = b
        .split_first()
        .and_then(|(n, rest)| rest.get(..usize::from(*n)))
        .and_then(|d| std::str::from_utf8(d).ok())
        .filter(|d| (6..=15).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit()));
    digits.map(String::from).ok_or(Fault::Garbled)
}

/// How many SIM slots hold a card. The modem's reply gives each slot 65 bytes after a count.
pub fn slots(b: &[u8]) -> Option<Vec<bool>> {
    let (count, rest) = b.split_first()?;
    let slots = rest.as_chunks::<65>().0;
    (1..=4).contains(count).then(|| {
        slots
            .iter()
            .take(usize::from(*count))
            .map(|s| s[0] == 1)
            .collect()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallState {
    Active,
    Held,
    Dialling,
    /// It rings at the other end
    Calling,
    /// It rings here
    Ringing,
    Waiting,
}

impl CallState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Held => "held",
            Self::Dialling => "dialing",
            Self::Calling => "ringing-out",
            Self::Ringing => "ringing-in",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModemCall {
    pub index: u8,
    pub state: CallState,
    pub incoming: bool,
    pub number: String,
}

const CALL: usize = 364;

pub fn calls(b: &[u8]) -> Result<Vec<ModemCall>, Fault> {
    let count = u32_at(b, 0).ok_or(Fault::Garbled)? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let entries = &b[4..];
    if count > 16 || entries.len() < count * CALL {
        return Err(Fault::Garbled);
    }
    entries.as_chunks::<CALL>().0[..count]
        .iter()
        .map(|c| {
            let number = &c[15..15 + usize::from(c[14]).min(81)];
            let number = number.split(|b| *b == 0).next().unwrap_or(&[]);
            Ok(ModemCall {
                index: c[1],
                incoming: c[10] == 1,
                number: String::from_utf8_lossy(number).into_owned(),
                state: match c[0] {
                    0 => CallState::Active,
                    1 => CallState::Held,
                    2 => CallState::Dialling,
                    3 => CallState::Calling,
                    4 => CallState::Ringing,
                    5 => CallState::Waiting,
                    _ => return Err(Fault::Garbled),
                },
            })
        })
        .collect()
}

/// A data connection as the modem describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bearer {
    pub cid: u8,
    pub active: bool,
    pub failed: u16,
    pub address: Option<Ipv4Addr>,
    pub servers: Vec<Ipv4Addr>,
}

const BEARER: usize = 132;

pub fn bearer(b: &[u8]) -> Result<Bearer, Fault> {
    if b.len() < BEARER {
        return Err(Fault::Garbled);
    }
    let address = |at: usize| {
        let a = Ipv4Addr::new(b[at], b[at + 1], b[at + 2], b[at + 3]);
        (!a.is_unspecified() && !a.is_multicast() && !a.is_broadcast()).then_some(a)
    };
    let mut servers: Vec<Ipv4Addr> = [26, 46].into_iter().filter_map(address).collect();
    servers.dedup();
    Ok(Bearer {
        failed: u16_at(b, 0).unwrap_or(u16::MAX),
        cid: b[2],
        active: matches!(b[3], 1 | 2),
        address: address(5),
        servers,
    })
}

/// All data connections: a count, then that many records of one size.
pub fn bearers(b: &[u8]) -> Result<Vec<Bearer>, Fault> {
    let (count, rest) = b.split_first().ok_or(Fault::Garbled)?;
    let count = usize::from(*count);
    if count == 0 {
        return Ok(Vec::new());
    }
    let size = rest.len() / count;
    if count > 15 || size < BEARER || rest.len() != size * count {
        return Err(Fault::Garbled);
    }
    rest.chunks_exact(size).map(bearer).collect()
}

/// A text as it goes to the modem: over the ordinary network, by the SIM's own text centre.
pub fn text(centre: &[u8], tpdu: &[u8]) -> Option<Vec<u8>> {
    if centre.len() != 13 || !(1..=12).contains(&centre[0]) || tpdu.len() > 244 {
        return None;
    }
    let mut m = vec![0; 259];
    put(&mut m, 1, centre);
    m[14] = tpdu.len() as u8;
    put(&mut m, 15, tpdu);
    Some(m)
}

/// Why the network turned a text down, or 0. `None` when the answer can't tell.
pub fn text_refused(b: &[u8]) -> Option<u32> {
    u32_at(b, 249)
}

/// The reference to acknowledge an arrived text with, and the text itself.
pub fn arrived(b: &[u8]) -> Option<(u8, &[u8])> {
    let (reference, size) = (*b.first()?, usize::from(*b.get(1)?));
    let pdu = b.get(2..2 + size)?;
    (!pdu.is_empty()).then_some((reference, pdu))
}

pub fn stored(reference: u8) -> Vec<u8> {
    let mut m = 1_u32.to_le_bytes().to_vec();
    m.push(reference);
    m.extend(0_u32.to_le_bytes());
    m
}

/// 1 is a carrier profile in place.
pub fn profile_status(b: &[u8]) -> Option<u32> {
    u32_at(b, 0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn lebara() -> Apn {
        Apn::new("uk.lebara.mobi", "wap", "wap").unwrap()
    }

    /// `at` counts from the start of the message, as the modem's documents do.
    fn has(m: &[u8], at: usize, want: &[u8]) -> bool {
        &m[at - 12..at - 12 + want.len()] == want
    }

    #[test]
    fn the_sign_in_is_where_the_modem_looks_for_it() {
        for m in [attach(&lebara()), start_data(1, LTE, &lebara())] {
            assert!(has(&m, 0x10, b"uk.lebara.mobi\0"));
            assert!(has(&m, 0x75, b"wap\0"));
            assert!(has(&m, 0xa7, b"wap\0"));
            assert!(has(&m, 0xd9, &[3, 3]));
        }
        let p = data_profile(&lebara());
        assert!(has(&p, 0x10, b"uk.lebara.mobi\0"));
        assert!(has(&p, 0x75, &[3, 3, 3]) && has(&p, 0x78, b"wap\0") && has(&p, 0xaa, b"wap\0"));
        assert!(has(&p, 0xe9, &[1, 1]));
        assert_eq!((attach(&lebara()).len(), p.len()), (251 - 12, 246 - 12));
        let s = start_data(1, LTE, &lebara());
        assert_eq!(s.len(), 983 - 12);
        assert!(has(&s, 0xf1, &[1, 0, 0, 0, 2]) && has(&s, 0x105, &[1]));
        let open = attach(&Apn::new("internet", "", "").unwrap());
        assert!(has(&open, 0xd9, &[0, 3]));
    }

    #[test]
    fn a_bad_access_point_is_refused() {
        assert!(Apn::new("", "", "").is_none());
        assert!(Apn::new("a..b", "", "").is_none());
        assert!(Apn::new("web page", "", "").is_none());
        assert!(Apn::new("web", &"u".repeat(50), "").is_none());
    }

    #[test]
    fn the_carrier_profile_names_its_folder_and_manifest() {
        let m = carrier_profile([7; 20]);
        assert_eq!(m.len(), 532 - 12);
        assert!(has(&m, 0x0c, &[30, 0, 0, 0]) && has(&m, 0x110, &[20, 0, 0, 0, 7]));
        assert!(crate::ids::may_send(crate::ids::CARRIER_PROFILE, &m));
    }

    pub fn call(state: u8, index: u8, incoming: bool, number: &str) -> Vec<u8> {
        let mut c = vec![0; CALL];
        c[0] = state;
        c[1] = index;
        c[10] = u8::from(incoming);
        c[14] = number.len() as u8;
        c[15..15 + number.len()].copy_from_slice(number.as_bytes());
        c
    }

    #[test]
    fn calls_are_read() {
        assert_eq!(calls(&[0; 4]), Ok(vec![]));
        let mut b = vec![2, 0, 0, 0];
        b.extend(call(0, 1, false, "+447700900123"));
        b.extend(call(5, 2, true, ""));
        let got = calls(&b).unwrap();
        assert_eq!(got[0].number, "+447700900123");
        assert_eq!((got[1].state, got[1].incoming), (CallState::Waiting, true));
        assert_eq!(calls(&b[..400]), Err(Fault::Garbled));
        assert_eq!(calls(&[]), Err(Fault::Garbled));
    }

    #[test]
    fn a_sim_is_read_without_its_identity() {
        assert_eq!(sim(&[0, 0, 0]).unwrap().state, SimState::Absent);
        let mut b = vec![1, 0, 2];
        let mut app = vec![0; 126];
        app[0] = 5; // some other application first
        app[63..67].copy_from_slice(&[2, 5, 3, 16]);
        app[63 + 4..63 + 20].copy_from_slice(&[9; 16]);
        b.extend(app);
        let ready = sim(&b).unwrap();
        assert_eq!(
            (ready.state, ready.esim, ready.application.len()),
            (SimState::Ready, false, 16)
        );
        let mut extra = vec![0; 64];
        extra[0] = 1;
        extra[47] = 16;
        b.extend(extra);
        let esim = sim(&b).unwrap();
        assert!(esim.esim && esim.no_plan);
        assert_eq!(sim(&[1, 0, 3, 0]), Err(Fault::Garbled));
    }

    #[test]
    fn data_connections_are_read() {
        let mut one = vec![0; 280];
        one[2] = 1;
        one[3] = 2;
        one[5..9].copy_from_slice(&[10, 1, 2, 3]);
        one[26..30].copy_from_slice(&[10, 9, 9, 9]);
        let got = bearer(&one).unwrap();
        assert!(got.active && got.cid == 1 && got.address.is_some());
        assert_eq!(got.servers.len(), 1);
        let mut list = vec![1];
        list.extend(&one);
        assert_eq!(bearers(&list), Ok(vec![got]));
        assert_eq!(bearers(&[0]), Ok(vec![]));
        list.pop();
        assert!(bearers(&list).is_ok()); // a shorter record is still a record
        assert_eq!(bearers(&list[..100]), Err(Fault::Garbled));
    }

    #[test]
    fn signal_clock_and_names_are_read() {
        let mut s = vec![0; 198];
        s[0] = 4;
        s[66] = 92;
        assert_eq!(signal(&s), Some(50));
        s[0] = 1;
        assert_eq!(signal(&s), None);
        let c = clock(&[0, 26, 12, 31, 18, 0, 0, 4, 0]).unwrap();
        assert_eq!((c.utc, c.minutes_east), (1_798_740_000, 60));
        assert_eq!(
            clock(&[0, 26, 12, 31, 18, 0, 0, 0xfc])
                .unwrap()
                .minutes_east,
            -60
        );
        assert_eq!(clock(&[0, 26, 13, 31, 18, 0, 0, 0]), None);
        let mut o = b"23415#Vodafone".to_vec();
        o.resize(102, 0);
        assert_eq!(operator(&o), ("23415".into(), "Vodafone".into()));
    }

    #[test]
    fn a_text_is_packed_for_the_ordinary_network() {
        let centre = [7, 0x91, 0x44, 0x77, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let m = text(&centre, &[1, 2, 3]).unwrap();
        assert_eq!(
            (m.len(), m[0], m[14], &m[15..18]),
            (259, 0, 3, &[1_u8, 2, 3][..])
        );
        assert_eq!(&m[1..14], &centre);
        assert!(text(&[0; 13], &[1]).is_none());
        assert_eq!(arrived(&[5, 2, 8, 9, 0]), Some((5, &[8_u8, 9][..])));
        assert_eq!(arrived(&[5, 9, 8]), None);
        assert_eq!(stored(5), [1, 0, 0, 0, 5, 0, 0, 0, 0]);
    }
}
