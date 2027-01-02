//! The whole service against a pretend modem, asked through the phone app's own code.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use osmund_modemd::at::Typed;
use osmund_modemd::carrier::Settings;
use osmund_modemd::link::Link;
use osmund_modemd::net::Route;
use osmund_modemd::service::{Pace, Parts, Service};
use osmund_modemd::store::Store;
use osmund_modemd::wire::Bearer;
use osmund_modemd::{ids, server};
use osmund_sound::voice::CallSound;
use osmund_telephony::modem::{CallState, Modem, Sent, Sim as SimWord, Status};
use osmund_telephony::socket_modem::SocketModem;
use tempfile::TempDir;

const MANIFEST: &str = "00112233445566778899aabbccddeeff00112233";
const FRIEND: &str = "+447700900999";

#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Asked(u16, Vec<u8>),
    Typed(String),
    /// A call's sound was set up, or a route
    Sound(String),
    Route(String),
}

/// What the modem is and does. It outlives the service, like the real one.
struct World {
    seen: Vec<Seen>,
    refuse: HashMap<u16, u8>,
    silent: Vec<u16>,
    sim: u8,
    profile_works: bool,
    profile: bool,
    cfun: bool,
    radio: bool,
    registered: bool,
    tech: u8,
    nr: u8,
    data_service: u8,
    bearer: Option<[u8; 4]>,
    calls: Vec<Vec<u8>>,
    text_cause: u32,
    signal: u8,
    /// Run when the service says that a text is stored
    on_stored: Option<Box<dyn FnMut() + Send>>,
    line: Option<UnixStream>,
    typed_no: bool,
    unprotected: bool,
    tries: u8,
}

type Shared = Arc<Mutex<World>>;

fn world() -> Shared {
    Arc::new(Mutex::new(World {
        seen: vec![],
        refuse: HashMap::new(),
        silent: vec![],
        sim: 5,
        profile_works: true,
        profile: false,
        cfun: false,
        radio: false,
        registered: false,
        tech: 14,
        nr: 3,
        data_service: 0,
        bearer: None,
        calls: vec![],
        text_cause: 0,
        signal: 92,
        on_stored: None,
        line: None,
        typed_no: false,
        unprotected: false,
        tries: 3,
    }))
}

fn bearer(address: [u8; 4]) -> Vec<u8> {
    let mut b = vec![0; 280];
    b[2] = 1;
    b[3] = 2;
    b[4] = 1;
    b[5..9].copy_from_slice(&address);
    b[26..30].copy_from_slice(&[10, 0, 0, 1]);
    b
}

fn a_call(state: u8, index: u8, incoming: bool, number: &str) -> Vec<u8> {
    let mut c = vec![0; 364];
    c[0] = state;
    c[1] = index;
    c[10] = u8::from(incoming);
    c[14] = number.len() as u8;
    c[15..15 + number.len()].copy_from_slice(number.as_bytes());
    c
}

impl World {
    fn news(&mut self, id: u16, body: &[u8]) {
        let mut m = vec![2, 0];
        m.extend(id.to_le_bytes());
        m.extend((8 + body.len() as u16).to_le_bytes());
        m.extend([0, 0]);
        m.extend(body);
        self.line.as_mut().unwrap().write_all(&m).unwrap();
    }

    fn answer(&mut self, id: u16, p: &[u8]) -> Vec<u8> {
        let on = u8::from(self.registered);
        match id {
            ids::SIM_STATUS => {
                let mut b = vec![u8::from(self.sim != 0), 0, 1];
                b.resize(66, 0);
                b[3..7].copy_from_slice(&[2, self.sim, 1, 16]);
                b[7..23].copy_from_slice(&[0xa0; 16]);
                b[62] = self.tries;
                b
            }
            ids::SUBSCRIBER => {
                assert_eq!(p, [&[16][..], &[0xa0; 16]].concat());
                b"\x0f234150123456789".to_vec()
            }
            ids::SIM_FILE => {
                let mut b = vec![0x90, 0, 17, 0, 1];
                b.extend(b"Lebara\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff");
                b
            }
            ids::SLOTS => {
                let mut b = vec![0; 261];
                b[0] = 2;
                b[1] = 1;
                b
            }
            ids::GET_RADIO => vec![if self.radio { 10 } else { 0 }, 0, 0, 0],
            ids::SET_RADIO => {
                self.radio = p[0] == 2;
                self.registered = self.radio;
                if self.radio && !self.profile {
                    self.tech = 2; // it loses 4G
                }
                vec![]
            }
            ids::DATA_STATE => vec![on, 0, 0, self.tech],
            ids::VOICE_STATE => vec![u8::from(self.registered && self.profile), 0, self.tech],
            ids::OPERATOR => {
                let mut b = b"23415#Vodafone".to_vec();
                b.resize(102, 0);
                b
            }
            ids::SIGNAL => {
                let mut b = vec![0; 198];
                b[0] = 4;
                b[66] = self.signal;
                b
            }
            ids::CARRIER_PROFILE => {
                assert!(!self.radio, "the profile goes in with the radio off");
                self.profile = self.profile_works;
                let status = u8::from(self.profile_works) ^ 1;
                self.news(
                    ids::CARRIER_PROFILE_STATUS,
                    &[status + 1, 0, 0, 0, 0, 0, 0, 0],
                );
                vec![]
            }
            ids::GET_NR_MODE => vec![self.nr],
            ids::SET_NR_MODE => {
                self.nr = p[0];
                vec![]
            }
            ids::SET_DATA_SERVICE => {
                self.data_service = p[0];
                vec![]
            }
            ids::GET_DATA_SERVICE => vec![self.data_service],
            ids::DATA_LIST => match self.bearer {
                Some(a) => [&[1][..], &bearer(a)].concat(),
                None => vec![0],
            },
            ids::START_DATA => {
                self.bearer = Some([10, 1, 2, 3]);
                bearer([10, 1, 2, 3])
            }
            ids::STOP_DATA => {
                self.bearer = None;
                vec![]
            }
            ids::CALLS => {
                let mut b = (self.calls.len() as u32).to_le_bytes().to_vec();
                b.extend(self.calls.concat());
                b
            }
            ids::TEXT_CENTRE => vec![7, 0x91, 0x44, 0x77, 0x58, 0x10, 0x06, 0x50, 0, 0, 0, 0, 0],
            ids::SEND_TEXT => {
                let mut b = vec![0; 253];
                b[249..].copy_from_slice(&self.text_cause.to_le_bytes());
                b
            }
            ids::TEXT_STORED => {
                if let Some(f) = &mut self.on_stored {
                    f();
                }
                vec![]
            }
            _ => vec![],
        }
    }

    fn typed(&mut self, command: &str) -> &'static str {
        match command {
            "AT+CFUN?" => {
                return if self.cfun {
                    "\r\n+CFUN: 1\r\n\r\nOK\r\n"
                } else {
                    "\r\n+CFUN: 4\r\n\r\nOK\r\n"
                }
            }
            "AT+CFUN=1" => {
                (self.cfun, self.radio, self.registered) = (true, true, self.sim == 5);
            }
            _ if self.typed_no => return "\r\nERROR\r\n",
            "AT+CHUP" => self.calls.clear(),
            _ => {}
        }
        "\r\nOK\r\n"
    }
}

/// Plugs the modem's end of a new line in, as when the service starts again.
fn plug(world: &Shared) -> (File, Typed) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    world.lock().unwrap().line = Some(theirs.try_clone().unwrap());
    let (w, mut line) = (Arc::clone(world), theirs);
    thread::spawn(move || {
        let mut head = [0; 12];
        while line.read_exact(&mut head).is_ok() {
            let id = u16::from_le_bytes([head[2], head[3]]);
            let size = usize::from(u16::from_le_bytes([head[4], head[5]]));
            let mut payload = vec![0; size - 12];
            line.read_exact(&mut payload).unwrap();
            let mut w = w.lock().unwrap();
            w.seen.push(Seen::Asked(id, payload.clone()));
            if w.silent.contains(&id) {
                continue;
            }
            let mut no = w.refuse.get(&id).copied().unwrap_or(0);
            if id == ids::SIM_PIN {
                if &payload[..9] == b"\x044321\0\0\0\0" {
                    w.sim = 5;
                } else {
                    w.tries -= 1;
                    no = 3;
                }
            }
            let body = if no == 0 {
                w.answer(id, &payload)
            } else {
                vec![]
            };
            let mut m = head.to_vec();
            m[0] = 1;
            m[4..6].copy_from_slice(&(12 + body.len() as u16).to_le_bytes());
            m[10] = no;
            m.extend(body);
            if line.write_all(&m).is_err() {
                return;
            }
        }
    });
    let w = Arc::clone(world);
    let typed = Typed::new(Box::new(move || {
        let (ours, mut theirs) = UnixStream::pair()?;
        let w = Arc::clone(&w);
        thread::spawn(move || {
            let (mut said, mut one) = (Vec::new(), [0]);
            while matches!(theirs.read(&mut one), Ok(1)) && one[0] != b'\r' {
                said.push(one[0]);
            }
            let said = String::from_utf8(said).unwrap();
            let mut w = w.lock().unwrap();
            let reply = w.typed(&said);
            w.seen.push(Seen::Typed(said));
            let _ = theirs.write_all(reply.as_bytes());
        });
        Ok(File::from(OwnedFd::from(ours)))
    }));
    (File::from(OwnedFd::from(ours)), typed)
}

struct FakeRoute(Shared);

impl Route for FakeRoute {
    fn set(&self, b: &Bearer) -> io::Result<()> {
        let what = format!("set {}", b.address.unwrap());
        self.0.lock().unwrap().seen.push(Seen::Route(what));
        Ok(())
    }
    fn clear(&self) {
        self.0
            .lock()
            .unwrap()
            .seen
            .push(Seen::Route("clear".into()));
    }
    fn tend(&self, _: &Bearer) -> bool {
        true
    }
}

struct FakeSound(Shared, bool);

impl FakeSound {
    fn say(&self, what: &str) {
        self.0.lock().unwrap().seen.push(Seen::Sound(what.into()));
    }
}

impl CallSound for FakeSound {
    fn mute(&mut self, on: bool) -> io::Result<()> {
        self.say(if on { "mute" } else { "unmute" });
        Ok(())
    }
    fn loudness(&mut self, loud: bool, volume: u8) -> io::Result<()> {
        self.say(&format!("{} {volume}", if loud { "loud" } else { "ear" }));
        Ok(())
    }
    fn works(&self) -> bool {
        !self.0.lock().unwrap().unprotected
    }
    fn record(&mut self, _: Box<dyn Write + Send>) -> io::Result<()> {
        self.1 = true;
        Ok(())
    }
    fn stop_recording(&mut self) {
        self.1 = false;
    }
    fn recording(&self) -> bool {
        self.1
    }
}

impl Drop for FakeSound {
    fn drop(&mut self) {
        self.say("end");
    }
}

struct Phone {
    world: Shared,
    folder: TempDir,
}

struct Running {
    service: Arc<Service>,
    keeper: thread::JoinHandle<()>,
    app: SocketModem,
    world: Shared,
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn vendor(root: &Path) {
    let folder = root.join("vendor/firmware/carrierconfig");
    fs::create_dir_all(folder.join("manifests")).unwrap();
    fs::write(folder.join("manifests").join(MANIFEST), "").unwrap();
}

impl Phone {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        vendor(&folder.path().join("vendor"));
        for d in ["run", "state"] {
            fs::create_dir(folder.path().join(d)).unwrap();
        }
        Self {
            world: world(),
            folder,
        }
    }

    fn path(&self, what: &str) -> PathBuf {
        self.folder.path().join(what)
    }

    fn start(&self) -> Running {
        self.start_with(&format!("carrier_profile = {MANIFEST}"))
    }

    fn start_with(&self, settings: &str) -> Running {
        let (line, typed) = plug(&self.world);
        let (link, news) = Link::open(line).unwrap();
        let sound = Arc::clone(&self.world);
        let quick = Duration::from_millis;
        let parts = Parts {
            typed,
            settings: Settings::read(settings),
            route: Box::new(FakeRoute(Arc::clone(&self.world))),
            sound: Box::new(move |volume| {
                if sound.lock().unwrap().unprotected {
                    return Err(io::Error::other("no protection"));
                }
                let s = FakeSound(Arc::clone(&sound), false);
                s.say(&format!("start {volume}"));
                Ok(Box::new(s))
            }),
            store: Store::open(&self.path("state")).unwrap(),
            run: self.path("run"),
            keep: self.path("state"),
            vendor: self.path("vendor"),
            pace: Pace {
                look: quick(50),
                call: quick(20),
                breath: quick(1),
                quiet: quick(20),
                profile: Duration::from_secs(2),
                again: quick(30),
            },
        };
        let service = Service::new(link, parts);
        let keeper = service.start(news).unwrap();
        let path = self.path("run").join("socket");
        let socket = server::open(&path, None).unwrap();
        let served = Arc::clone(&service);
        thread::spawn(move || server::serve(&served, &socket));
        Running {
            service,
            keeper,
            app: SocketModem::at(vec![path]),
            world: Arc::clone(&self.world),
        }
    }
}

impl Running {
    fn status(&self) -> Status {
        self.app.status().unwrap()
    }
    fn wait_status(&self, what: &str, f: impl Fn(&Status) -> bool) -> Status {
        wait_until(what, || f(&self.status()));
        self.status()
    }
    fn ready(&self) {
        self.wait_status("calls and texts", |s| s.can_call && !s.starting);
        wait_until("data", || self.service.status()["modem"]["data"] == true);
    }
    /// Ends the service as a restart would; the modem goes on.
    fn stop(self) {
        let line = self.world.lock().unwrap().line.take().unwrap();
        line.shutdown(std::net::Shutdown::Both).unwrap();
        self.keeper.join().unwrap();
    }
    fn seen(&self) -> Vec<Seen> {
        self.world.lock().unwrap().seen.clone()
    }
    fn forget_seen(&self) {
        self.world.lock().unwrap().seen.clear();
    }
    fn typed(&self) -> Vec<String> {
        let typed = |s| match s {
            Seen::Typed(t) if t != "AT+CFUN?" => Some(t),
            _ => None,
        };
        self.seen().into_iter().filter_map(typed).collect()
    }
}

/// Where in the list the first request like this is.
fn at(seen: &[Seen], f: impl Fn(&Seen) -> bool) -> Option<usize> {
    seen.iter().position(f)
}

fn asked(seen: &[Seen], id: u16) -> Option<usize> {
    at(seen, |s| matches!(s, Seen::Asked(i, _) if *i == id))
}

fn payload(seen: &[Seen], id: u16) -> Vec<u8> {
    match &seen[asked(seen, id).unwrap()] {
        Seen::Asked(_, p) => p.clone(),
        _ => unreachable!(),
    }
}

#[test]
fn it_registers_in_the_order_that_works_and_signs_in() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let seen = on.seen();
    let step = |id| asked(&seen, id).unwrap_or_else(|| panic!("{id:04x} was never sent"));
    let radio = |way: u8| {
        at(&seen, |s| {
            *s == Seen::Asked(ids::SET_RADIO, vec![way, 0, 0, 0, 0, 0])
        })
    };
    let order = [
        step(ids::SIM_STATUS),
        step(ids::SUBSCRIBER),
        step(ids::ATTACH_APN),
        step(ids::DATA_PROFILE),
        step(ids::SET_NR_MODE),
        step(ids::CARRIER_PROFILE),
        at(&seen, |s| *s == Seen::Typed("AT+CFUN=1".into())).unwrap(),
        radio(1).unwrap(),
        step(ids::SIM_COUNT),
        radio(2).unwrap(),
        step(ids::SET_DATA_SERVICE),
        step(ids::START_DATA),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert_eq!(on.typed(), ["AT+CFUN=1"]); // once
    assert_eq!(
        seen.iter()
            .filter(|s| matches!(s, Seen::Asked(ids::SET_RADIO, _)))
            .count(),
        2
    );

    for (id, kind, user, password) in [
        (ids::ATTACH_APN, 0xd9, 0x75, 0xa7),
        (ids::DATA_PROFILE, 0x77, 0x78, 0xaa),
        (ids::START_DATA, 0xd9, 0x75, 0xa7),
    ] {
        let p = payload(&seen, id);
        assert_eq!(p[kind - 12], 3, "{id:04x}");
        assert_eq!(&p[user - 12..user - 8], b"wap\0", "{id:04x}");
        assert_eq!(&p[password - 12..password - 8], b"wap\0", "{id:04x}");
        assert!(p.windows(15).any(|w| w == b"uk.lebara.mobi\0"), "{id:04x}");
    }
    assert!(step(ids::ROOM_FOR_TEXTS) > radio(2).unwrap());
    assert!(seen.contains(&Seen::Route("set 10.1.2.3".into())));

    let s = on.status();
    assert_eq!(
        (s.operator.as_str(), s.tech.as_str(), s.signal),
        ("Vodafone", "LTE", 50)
    );
    assert!(s.registered && s.can_text && s.radio_on && s.sim == SimWord::Ready);
    let forbidden = seen
        .iter()
        .any(|s| matches!(s, Seen::Asked(id, p) if !ids::may_send(*id, p)));
    assert!(!forbidden);
}

#[test]
fn without_the_carrier_profile_the_radio_is_never_switched_off() {
    for settings in [
        "carrier_profile = none".to_string(),
        format!("carrier_profile = {MANIFEST}"),
    ] {
        let phone = Phone::new();
        phone.world.lock().unwrap().profile_works = false;
        let on = phone.start_with(&settings);
        wait_until("data", || on.service.status()["modem"]["data"] == true);
        assert_eq!(asked(&on.seen(), ids::SET_RADIO), None);
        assert!(on.status().registered && !on.status().can_call);
        assert_eq!(phone.world.lock().unwrap().tech, 14);
    }
}

#[test]
fn a_restart_keeps_the_connection_and_leaves_the_radio_alone() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.stop();
    {
        let mut w = phone.world.lock().unwrap();
        w.seen.clear();
        w.nr = 3; // the modem took this back by itself
    }
    let on = phone.start();
    on.ready();
    let seen = on.seen();
    for id in [
        ids::SET_RADIO,
        ids::ATTACH_APN,
        ids::DATA_PROFILE,
        ids::CARRIER_PROFILE,
        ids::START_DATA,
        ids::STOP_DATA,
        ids::SIM_COUNT,
        ids::SET_DATA_SERVICE,
    ] {
        assert_eq!(asked(&seen, id), None, "{id:04x}");
    }
    assert_eq!(on.typed(), [""; 0]);
    assert_eq!(phone.world.lock().unwrap().nr, 0);
    assert!(seen.contains(&Seen::Route("set 10.1.2.3".into())));
}

#[test]
fn a_start_that_broke_off_only_ever_switches_on() {
    let phone = Phone::new();
    {
        let mut w = phone.world.lock().unwrap();
        (w.cfun, w.profile) = (true, true); // it ended between off and on
    }
    fs::write(phone.path("run/radio"), "starting").unwrap();
    let on = phone.start();
    on.ready();
    let radio: Vec<_> = on
        .seen()
        .into_iter()
        .filter(|s| matches!(s, Seen::Asked(ids::SET_RADIO, _)))
        .collect();
    assert_eq!(radio, [Seen::Asked(ids::SET_RADIO, vec![2, 0, 0, 0, 0, 0])]);
}

fn incoming(text: &str, reference: u8) -> Vec<u8> {
    // The text centre, an ordinary text from FRIEND, in the plain alphabet
    let mut pdu = vec![
        3, 0x91, 0x44, 0xf7, 0, 12, 0x91, 0x44, 0x77, 0x00, 0x09, 0x90, 0x99, 0, 0,
    ];
    pdu.extend([0x62, 0x21, 0x13, 0x81, 0x00, 0x00, 0x00, text.len() as u8]);
    let mut bits = vec![0_u8; (text.len() * 7).div_ceil(8)];
    for (i, c) in text.bytes().enumerate() {
        for b in 0..7 {
            let at = i * 7 + b;
            bits[at / 8] |= (c >> b & 1) << (at % 8);
        }
    }
    pdu.extend(bits);
    [&[reference, pdu.len() as u8][..], &pdu].concat()
}

#[test]
fn a_text_is_on_disk_before_the_network_is_told() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let db = phone.path("state/texts.db");
    let found = Arc::new(Mutex::new(Vec::new()));
    let note = Arc::clone(&found);
    phone.world.lock().unwrap().on_stored = Some(Box::new(move || {
        let db = rusqlite::Connection::open(&db).unwrap();
        let n: i64 = db
            .query_row("SELECT count(*) FROM raw", [], |r| r.get(0))
            .unwrap();
        note.lock().unwrap().push(n);
    }));
    phone
        .world
        .lock()
        .unwrap()
        .news(ids::NEW_TEXT, &incoming("Hello", 9));
    on.wait_status("the text", |s| s.texts_waiting);
    assert_eq!(*found.lock().unwrap(), [1]);
    assert_eq!(
        payload(&on.seen(), ids::TEXT_STORED),
        [1, 0, 0, 0, 9, 0, 0, 0, 0]
    );
    let texts = on.app.texts().unwrap();
    assert_eq!(
        (texts[0].number.as_str(), texts[0].text.as_str()),
        (FRIEND, "Hello")
    );
    assert_eq!(texts[0].at, 1_798_740_000);
    on.app.drop_text(&texts[0].id).unwrap();
    assert!(!on.status().texts_waiting && on.app.texts().unwrap().is_empty());
}

#[test]
fn a_text_that_cannot_be_stored_is_left_to_the_network() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let db = rusqlite::Connection::open(phone.path("state/texts.db")).unwrap();
    db.execute_batch("ALTER TABLE raw RENAME TO gone").unwrap();
    on.forget_seen();
    phone
        .world
        .lock()
        .unwrap()
        .news(ids::NEW_TEXT, &incoming("Hello", 9));
    phone.world.lock().unwrap().news(ids::NETWORK_CHANGED, &[]); // comes after it
    wait_until("the news", || asked(&on.seen(), ids::SIM_STATUS).is_some());
    thread::sleep(Duration::from_millis(100));
    assert_eq!(asked(&on.seen(), ids::TEXT_STORED), None);
}

#[test]
fn texts_are_sent_once_and_said_truly() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let token = |n: u8| format!("{n:032x}");
    let sent = |n, text: &str| on.app.send(&token(n), "07700 900 999", text).unwrap();
    assert_eq!(sent(1, "Hi").0, Sent::Sent);
    let count = |on: &Running| {
        let texts = |s: &&Seen| matches!(s, Seen::Asked(ids::SEND_TEXT, _));
        on.seen().iter().filter(texts).count()
    };
    assert_eq!(sent(1, "Hi").0, Sent::Sent);
    assert_eq!(count(&on), 1);
    assert!(on.app.send(&token(1), "07700900999", "Other").is_err());
    phone.world.lock().unwrap().text_cause = 28;
    assert_eq!(sent(2, "Hi").0, Sent::Failed);
    assert_eq!(on.app.outcome(&token(2)).unwrap().0, Sent::Failed);
    assert_eq!(on.app.outcome(&token(3)).unwrap().0, Sent::Unknown);
    phone.world.lock().unwrap().text_cause = 0;
    assert_eq!(sent(4, &"long ".repeat(60)).0, Sent::Sent);
    assert_eq!(count(&on), 4);
}

#[test]
fn a_call_goes_through_its_states_with_sound() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    let id = on.app.dial("07700 900 999").unwrap();
    let state = |s: &Status| s.calls.iter().find(|c| c.id == id).map(|c| c.state);
    let set = |calls: Vec<Vec<u8>>| {
        let mut w = phone.world.lock().unwrap();
        w.calls = calls;
        w.news(ids::CALL_CHANGED, &[]);
    };
    assert_eq!(state(&on.status()), Some(CallState::Dialling));
    for (raw, want) in [
        (2, CallState::Dialling),
        (3, CallState::Calling),
        (0, CallState::Active),
    ] {
        set(vec![a_call(raw, 1, false, "07700900999")]);
        on.wait_status("the next state", |s| state(s) == Some(want));
    }
    on.wait_status("sound", |s| s.sound.running);
    let public = phone.path("run/state.json");
    wait_until("the public file", || {
        fs::read_to_string(&public).is_ok_and(|t| t.contains("\"active\""))
    });
    let text = fs::read_to_string(&public).unwrap();
    assert!(!text.contains("7700900999"));
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&public).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o644);
    // The way the phone's volume buttons look for a call
    let calls = text.replace('{', "\n");
    let mut calls = calls.lines().filter(|l| l.contains("\"direction\""));
    assert!(calls.any(|l| !l.contains("terminated")));
    let seen = on.seen();
    let dialled = at(&seen, |s| *s == Seen::Typed("ATD07700900999;".into())).unwrap();
    let sound = at(&seen, |s| *s == Seen::Sound("start 100".into())).unwrap();
    assert!(
        dialled < sound,
        "the call goes out before its sound is set up"
    );
    let s = on.status().sound;
    assert!(s.can_mute && s.can_speaker && s.can_record && !s.speaker && !s.recording);

    on.app.mute(true).unwrap();
    on.app.speaker(true).unwrap();
    let s = on.status().sound;
    assert!(s.muted && s.speaker);
    on.app.speaker(false).unwrap();
    assert!(!on.status().sound.speaker);
    on.app.tones(&id, "123*#").unwrap();
    assert!(on.app.dial("123").is_err());
    on.app.hang_up(&id).unwrap();
    on.wait_status("the end", |s| state(s) == Some(CallState::Ended));
    on.wait_status("silence", |s| !s.sound.running && !s.sound.muted);
    assert_eq!(
        on.typed(),
        [
            "ATD07700900999;",
            "AT+VTS=\"1\",2",
            "AT+VTS=\"2\",2",
            "AT+VTS=\"3\",2",
            "AT+VTS=\"*\",2",
            "AT+VTS=\"#\",2",
            "AT+CHUP",
        ]
    );
    on.app.forget(&id).unwrap();
    assert_eq!(on.status().calls, []);
}

#[test]
fn the_call_volume_is_kept_and_lost_sound_comes_back_as_it_was() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.app.volume(40).unwrap(); // with no call
    on.stop();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    phone.world.lock().unwrap().calls = vec![a_call(0, 1, false, FRIEND)];
    on.app.dial(FRIEND).unwrap();
    on.wait_status("sound", |s| s.sound.running);
    on.app.speaker(true).unwrap();
    on.app.volume(70).unwrap();
    on.app.mute(true).unwrap();
    phone.world.lock().unwrap().unprotected = true;
    on.wait_status("the loss", |s| !s.sound.running);
    phone.world.lock().unwrap().unprotected = false;
    let s = on.wait_status("its return", |s| s.sound.running);
    assert!(s.sound.muted && s.sound.speaker);
    let sounds = |s| match s {
        Seen::Sound(s) => Some(s),
        _ => None,
    };
    let sounds: Vec<String> = on.seen().into_iter().filter_map(sounds).collect();
    let want = [
        "start 40", "loud 40", "loud 70", "mute", "end", "start 70", "mute", "loud 70",
    ];
    assert_eq!(sounds, want);
    let mut line = UnixStream::connect(phone.path("run/socket")).unwrap();
    writeln!(
        line,
        "{{\"action\":\"audio\",\"what\":\"volume\",\"value\":101}}"
    )
    .unwrap();
    let mut reply = String::new();
    line.read_to_string(&mut reply).unwrap();
    assert!(reply.contains("\"ok\":false"));
}

#[test]
fn the_last_try_at_a_pin_is_only_made_when_asked_for() {
    let phone = Phone::new();
    phone.world.lock().unwrap().sim = 2;
    let on = phone.start();
    on.wait_status("the lock", |s| s.sim == SimWord::NeedsPin);
    let left = |on: &Running| on.world.lock().unwrap().tries;
    assert!(on.service.unlock("12", false).is_err());
    assert_eq!(left(&on), 3);
    let said = on.service.unlock("1111", false).unwrap_err().to_string();
    assert!(said.contains("left: 2") && !said.contains("1111"));
    assert!(on.service.unlock("1111", false).is_err());
    assert_eq!(left(&on), 1);
    assert!(on.service.unlock("4321", false).is_err());
    assert_eq!(left(&on), 1);
    on.service.unlock("4321", true).unwrap();
    on.ready();
    assert!(on.service.unlock("4321", true).is_err()); // nothing to unlock any more
}

#[test]
fn a_ringing_call_is_answered_and_another_can_wait() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    let set = |calls: Vec<Vec<u8>>| {
        let mut w = phone.world.lock().unwrap();
        w.calls = calls;
        w.news(ids::CALL_RING, &[]);
    };
    set(vec![a_call(4, 1, true, FRIEND)]);
    let s = on.wait_status("ringing", |s| s.calls.len() == 1);
    let first = s.calls[0].id.clone();
    assert!(s.calls[0].incoming && s.calls[0].number == FRIEND && !s.sound.running);
    on.app.accept(&first).unwrap();
    set(vec![a_call(0, 1, true, FRIEND), a_call(5, 2, true, "")]);
    let s = on.wait_status("waiting", |s| s.calls.len() == 2 && s.sound.running);
    let second = s
        .calls
        .iter()
        .find(|c| c.state == CallState::Waiting)
        .unwrap()
        .id
        .clone();
    on.app.hang_up(&second).unwrap(); // must not end the first
    assert_eq!(on.typed(), ["ATA", "AT+CHLD=0"]);
}

#[test]
fn a_call_survives_a_restart_of_the_service() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    phone.world.lock().unwrap().calls = vec![a_call(4, 1, true, FRIEND)];
    phone.world.lock().unwrap().news(ids::CALL_RING, &[]);
    let id = on.wait_status("ringing", |s| !s.calls.is_empty()).calls[0]
        .id
        .clone();
    on.stop();
    let on = phone.start();
    let s = on.wait_status("ringing again", |s| {
        s.calls
            .first()
            .is_some_and(|c| c.state == CallState::Ringing)
    });
    assert_eq!((s.calls.len(), &s.calls[0].id), (1, &id));
}

#[test]
fn a_call_just_dialled_survives_a_restart_too() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let id = on.app.dial("07700900999").unwrap();
    on.stop();
    phone.world.lock().unwrap().calls = vec![a_call(0, 1, false, "07700900999")];
    let on = phone.start();
    let s = on.wait_status("the call", |s| {
        let first = s.calls.first();
        first.is_some_and(|c| c.state == CallState::Active) && s.sound.running
    });
    assert_eq!((s.calls.len(), &s.calls[0].id), (1, &id));
}

#[test]
fn emergency_numbers_are_dialled_with_no_sim_and_no_network() {
    for number in ["999", "112"] {
        let phone = Phone::new();
        phone.world.lock().unwrap().sim = 0;
        let on = phone.start();
        on.wait_status("no SIM", |s| s.sim == SimWord::Absent);
        assert!(on.app.dial("07700900999").is_err());
        assert_eq!(on.typed(), [""; 0]);
        on.app.dial(number).unwrap();
        assert_eq!(
            on.typed(),
            ["AT+CFUN=1".to_string(), format!("ATD{number};")]
        );
    }
}

#[test]
fn an_ordinary_call_is_dropped_when_nobody_waits_but_an_emergency_is_not() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    assert!(on.service.dial("07700900999", &|| true).is_err());
    assert_eq!(on.typed(), [""; 0]);
    on.service.dial("999", &|| true).unwrap();
    assert_eq!(on.typed(), ["ATD999;"]);
}

#[test]
fn codes_and_unknown_requests_go_nowhere() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    for code in ["*#06#", "**04*1234*0000*0000#", "#31#07700900999", ""] {
        assert!(on.app.dial(code).is_err(), "{code}");
    }
    assert_eq!(on.typed(), [""; 0]);
    for action in ["raw", "radio", "sim-pin", "imei", "nv-write"] {
        let mut line = UnixStream::connect(phone.path("run/socket")).unwrap();
        writeln!(line, "{{\"action\":\"{action}\",\"id\":1025}}").unwrap();
        let mut reply = String::new();
        line.read_to_string(&mut reply).unwrap();
        assert!(reply.contains("\"ok\":false"), "{reply}");
    }
}

#[test]
fn a_refused_call_says_so() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    phone.world.lock().unwrap().typed_no = true;
    assert!(on.app.dial("07700900999").is_err());
    let s = on.status();
    assert!(s.calls[0].failed && s.calls[0].state == CallState::Ended && !s.sound.running);
}

#[test]
fn a_dropped_connection_comes_back() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    on.forget_seen();
    {
        let mut w = phone.world.lock().unwrap();
        w.bearer = None;
        w.refuse.insert(ids::START_DATA, 2); // at first
        w.news(ids::DATA_LIST_CHANGED, &[0]);
    }
    let tries = |on: &Running| {
        let tries = |s: &&Seen| matches!(s, Seen::Asked(ids::START_DATA, _));
        on.seen().iter().filter(tries).count()
    };
    wait_until("another try", || tries(&on) >= 2);
    phone.world.lock().unwrap().refuse.clear();
    on.ready();
    let seen = on.seen();
    assert!(at(&seen, |s| *s == Seen::Route("clear".into())) < asked(&seen, ids::START_DATA));
    assert_eq!(asked(&seen, ids::SET_RADIO), None);
}

#[test]
fn a_locked_or_missing_sim_is_told_and_waited_for() {
    let phone = Phone::new();
    phone.world.lock().unwrap().sim = 2;
    let on = phone.start();
    on.wait_status("the lock", |s| {
        s.sim == SimWord::NeedsPin && s.starting && s.radio_on
    });
    assert_eq!(asked(&on.seen(), ids::ATTACH_APN), None);
    phone.world.lock().unwrap().sim = 5;
    on.ready();
}

#[test]
fn the_app_hears_every_change_and_the_end() {
    let phone = Phone::new();
    let on = phone.start();
    on.ready();
    let app = SocketModem::at(vec![phone.path("run/socket")]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let note = Arc::clone(&heard);
    let follower = thread::spawn(move || {
        app.follow(&mut |s| {
            note.lock().unwrap().push(s.signal);
            true
        })
    });
    wait_until("the first status", || !heard.lock().unwrap().is_empty());
    let mut stronger = vec![0; 198];
    stronger[0] = 4;
    stronger[66] = 44;
    {
        let mut w = phone.world.lock().unwrap();
        w.signal = 44;
        w.news(ids::SIGNAL_CHANGED, &stronger);
    }
    wait_until("the signal", || heard.lock().unwrap().contains(&100));
    on.stop();
    assert!(follower.join().unwrap().is_err());
}
