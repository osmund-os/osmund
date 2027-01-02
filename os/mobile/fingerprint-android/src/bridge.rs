//! fp-bridge: between Google's fingerprint service, which speaks Android's binder, and "osmund-fingerprint
//! reader", which speaks lines of text over a socket. It does what Android itself does for that service:
//! holds its one session, lets the secure world's parts agree their shared key, and gets the proof that
//! adding a finger needs. The touchscreen and the light are the reader's work, not ours.
//!
//!     fp-bridge SOCKET STATE
//!
//! From the reader:  auth | enroll | list | remove ID | unlock | cancel | down X Y | up X Y
//! To the reader:    sensor X Y RADIUS          once, when it connects
//!                   touch CODE DETAIL          how good a touch was (1 is good)
//!                   progress ID LEFT           one touch of an enrolment; LEFT 0 means the finger is added
//!                   match ID | nomatch         a finger was read; auth goes on after nomatch, until cancel
//!                   blocked MS                 too many wrong fingers; -1 until "unlock"
//!                   list ID... | removed ID... | unlocked
//!                   ended CODE                 the operation is over: 5 after cancel, else an error
//!                   failed WORDS               it could not be started
//!
//! Numbers and layouts are those of Android's published interfaces (AOSP hardware/interfaces: fingerprint
//! 3, gatekeeper 1, sharedsecret 1), checked against the libraries in raven's own image.
#![no_std]
#![no_main]
extern crate alloc;

mod binder;
mod c;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use binder::{Binder, RawParcel, Reader, Result, Service, Writer};
use core::ffi::{c_char, c_int, c_void, CStr};
use core::sync::atomic::{AtomicI32, Ordering};

struct AndroidHeap;
unsafe impl core::alloc::GlobalAlloc for AndroidHeap {
    unsafe fn alloc(&self, l: core::alloc::Layout) -> *mut u8 {
        if l.align() <= 16 {
            c::malloc(l.size()).cast()
        } else {
            c::aligned_alloc(l.align(), l.size().next_multiple_of(l.align())).cast()
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, _: core::alloc::Layout) {
        c::free(p.cast())
    }
}
#[global_allocator]
static HEAP: AndroidHeap = AndroidHeap;

// --- the start of an Android program -------------------------------------------------------------------

#[repr(C)]
struct Structors([usize; 6]);
extern "C" {
    fn __libc_init(
        raw: *mut c_void,
        exit: usize,
        main: extern "C" fn(c_int, *mut *mut c_char, *mut *mut c_char) -> c_int,
        s: *const Structors,
    ) -> !;
}
core::arch::global_asm!(".globl _start", "_start:", "bti j", "mov x29, #0", "mov x30, #0", "mov x0, sp", "b {go}", go = sym go);
extern "C" fn go(raw: *mut c_void) -> ! {
    static NONE: Structors = Structors([0; 6]);
    unsafe { __libc_init(raw, 0, main, &NONE) }
}

/// Named by the ready-made parts of Rust's library. Never called: an error ends this program at once.
#[no_mangle]
extern "C" fn rust_eh_personality() {}

// --- Android's published interfaces --------------------------------------------------------------------

const FINGERPRINT: &CStr = c"android.hardware.biometrics.fingerprint.IFingerprint";
const SESSION: &CStr = c"android.hardware.biometrics.fingerprint.ISession";
const CALLBACK: &CStr = c"android.hardware.biometrics.fingerprint.ISessionCallback";
const CANCEL: &CStr = c"android.hardware.biometrics.common.ICancellationSignal";
const GATEKEEPER: &CStr = c"android.hardware.gatekeeper.IGatekeeper";
const SHARED_SECRET: &CStr = c"android.hardware.security.sharedsecret.ISharedSecret";
const CALLBACK_HASH: &str = "637371b53fb7faf9bd43aa51b72c23852d6e6d96";
const USER: i32 = 0;

/// HardwareAuthToken: Gatekeeper's proof to the fingerprint app that its question was answered.
struct Token {
    challenge: i64,
    user: i64,
    authenticator: i64,
    kind: i32,
    time: i64,
    mac: Vec<u8>,
}

impl Token {
    fn read(r: &Reader) -> Result<Token> {
        r.parcelable(|r| {
            Ok(Token {
                challenge: r.long()?,
                user: r.long()?,
                authenticator: r.long()?,
                kind: r.int()?,
                time: r.parcelable(|r| r.long())?,
                mac: r.bytes()?,
            })
        })
    }
    fn write(&self, w: &mut Writer) {
        w.parcelable(|w| {
            w.long(self.challenge)
                .long(self.user)
                .long(self.authenticator)
                .int(self.kind);
            w.parcelable(|w| {
                w.long(self.time);
            });
            w.bytes(&self.mac);
        });
    }
}

// --- what the fingerprint service tells us --------------------------------------------------------------

/// Binder's own thread writes each event here as a line, and the main loop reads it.
static EVENTS: AtomicI32 = AtomicI32::new(-1);

fn event_line(code: u32, r: &Reader) -> Result<Option<String>> {
    let ids =
        |r: &Reader| -> Result<String> { Ok(r.ints()?.iter().map(|i| format!(" {i}")).collect()) };
    Ok(Some(match code {
        1 => format!("challenge {}", r.long()?),
        3 => format!("touch {} {}", r.int()?, r.int()?),
        4 => format!("ended {} {}", r.int()?, r.int()?),
        5 => format!("progress {} {}", r.int()?, r.int()?),
        6 => format!("match {}", r.int()?),
        7 => String::from("nomatch"),
        8 => format!("blocked {}", r.long()?),
        9 => String::from("blocked -1"),
        10 => String::from("unlocked"),
        12 => format!("list{}", ids(r)?),
        13 => format!("removed{}", ids(r)?),
        16 => String::from("closed"),
        _ => return Ok(None),
    }))
}

extern "C" fn on_event(
    _: *mut Binder,
    code: u32,
    input: *const RawParcel,
    out: *mut RawParcel,
) -> i32 {
    const VERSION: u32 = 0xff_ffff;
    const HASH: u32 = 0xff_fffe;
    match code {
        VERSION => binder::answer_int(out, 3),
        HASH => binder::answer_text(out, CALLBACK_HASH),
        1..=16 => {
            match event_line(code, &Reader::from_call(input)) {
                Ok(Some(line)) => send(EVENTS.load(Ordering::Relaxed), &line),
                Ok(None) => {}
                Err(e) => log(&e),
            }
            binder::answer_ok(out);
        }
        _ => return -74, // STATUS_UNKNOWN_TRANSACTION
    }
    0
}

// --- files, lines and time ------------------------------------------------------------------------------

fn send(fd: c_int, line: &str) {
    let line = format!("{line}\n");
    unsafe { c::write(fd, line.as_ptr().cast(), line.len()) };
}
fn log(line: &str) {
    send(2, &format!("fp-bridge: {line}"));
}
fn stop(why: &str) -> ! {
    log(why);
    unsafe { c::_exit(1) }
}
fn now_ms() -> i64 {
    let mut t = [0i64; 2];
    unsafe { c::clock_gettime(1, &mut t) };
    t[0] * 1000 + t[1] / 1_000_000
}
fn c_text(s: &str) -> Vec<u8> {
    let mut v = Vec::from(s.as_bytes());
    v.push(0);
    v
}

fn load(path: &str) -> Option<Vec<u8>> {
    let mut buf = [0u8; 512];
    unsafe {
        let fd = c::open(c_text(path).as_ptr().cast(), c::O_CLOEXEC);
        if fd < 0 {
            return None;
        }
        let n = c::read(fd, buf.as_mut_ptr().cast(), buf.len());
        c::close(fd);
        (n > 0).then(|| Vec::from(&buf[..n as usize]))
    }
}

/// Whole and on the disk, or not at all.
fn store(path: &str, data: &[u8]) -> Result<()> {
    const O_WRONLY_CREAT_TRUNC: c_int = 0o1 | 0o100 | 0o1000;
    let new = c_text(&format!("{path}.new"));
    unsafe {
        let fd = c::open(
            new.as_ptr().cast(),
            O_WRONLY_CREAT_TRUNC | c::O_CLOEXEC,
            0o600,
        );
        let good = fd >= 0
            && c::write(fd, data.as_ptr().cast(), data.len()) == data.len() as isize
            && c::fsync(fd) == 0;
        if fd >= 0 {
            c::close(fd);
        }
        if good && c::rename(new.as_ptr().cast(), c_text(path).as_ptr().cast()) == 0 {
            return Ok(());
        }
    }
    Err(format!("{path} could not be saved"))
}

/// Lines out of a pipe or socket.
struct Lines {
    fd: c_int,
    buf: Vec<u8>,
}
impl Lines {
    fn new(fd: c_int) -> Lines {
        Lines {
            fd,
            buf: Vec::new(),
        }
    }
    fn ready(&self, ms: i32) -> bool {
        const POLLIN: i16 = 1;
        let mut p = c::PollFd {
            fd: self.fd,
            events: POLLIN,
            revents: 0,
        };
        unsafe { c::poll(&mut p, 1, ms) > 0 }
    }
    /// False when the other end has gone.
    fn fill(&mut self) -> bool {
        let mut b = [0u8; 512];
        let n = unsafe { c::read(self.fd, b.as_mut_ptr().cast(), b.len()) };
        if n > 0 {
            self.buf.extend_from_slice(&b[..n as usize]);
        }
        n > 0 && self.buf.len() < 4096
    }
    fn next(&mut self) -> Option<String> {
        let end = self.buf.iter().position(|b| *b == b'\n')?;
        let line = String::from_utf8_lossy(&self.buf[..end]).into_owned();
        self.buf.drain(..=end);
        Some(line)
    }
}

// --- the bridge -----------------------------------------------------------------------------------------

/// The secure world's fingerprint, KeyMint and Gatekeeper apps share a key only once this has been done
/// after each start. Without it, no proof from Gatekeeper is believed.
fn agree_shared_key() -> Result<()> {
    let s = Service::find(SHARED_SECRET)?;
    let (seed, nonce) = s
        .call("getSharedSecretParameters", 1, |_| {})?
        .parcelable(|r| Ok((r.bytes()?, r.bytes()?)))?;
    s.call("computeSharedSecret", 2, |w| {
        w.int(1).parcelable(|w| {
            w.bytes(&seed).bytes(&nonce);
        });
    })?;
    Ok(())
}

/// Adding a finger needs Gatekeeper's word that the owner is there. The owner's PIN is checked by the
/// reader, before it asks us; Gatekeeper gets a random secret of our own.
struct Keeper {
    service: Service,
    secret_file: String,
    handle_file: String,
}

impl Keeper {
    fn enroll(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut secret = [0u8; 32];
        if unsafe { c::getrandom(secret.as_mut_ptr().cast(), secret.len(), 0) } != 32 {
            return Err(String::from("no random numbers"));
        }
        let r = self.service.call("gatekeeper enroll", 3, |w| {
            // It wants empty arrays here, not missing ones
            w.int(USER).bytes(&[]).bytes(&[]).bytes(&secret);
        })?;
        let (status, handle) = r.parcelable(|r| {
            let status = r.int()?;
            r.int()?;
            r.long()?;
            Ok((status, r.bytes()?))
        })?;
        if status != 0 || handle.is_empty() {
            return Err(format!("gatekeeper enroll: {status}"));
        }
        store(&self.secret_file, &secret)?;
        store(&self.handle_file, &handle)?;
        Ok((Vec::from(secret), handle))
    }

    fn verify(&self, challenge: i64, secret: &[u8], handle: &[u8]) -> Result<Token> {
        let r = self.service.call("gatekeeper verify", 4, |w| {
            w.int(USER).long(challenge).bytes(handle).bytes(secret);
        })?;
        r.parcelable(|r| {
            let (status, wait) = (r.int()?, r.int()?);
            if status < 0 {
                return Err(format!("gatekeeper verify: {status}, wait {wait} ms"));
            }
            Token::read(r)
        })
    }

    fn token(&self, challenge: i64) -> Result<Token> {
        if let (Some(secret), Some(handle)) = (load(&self.secret_file), load(&self.handle_file)) {
            return self.verify(challenge, &secret, &handle);
        }
        let (secret, handle) = self.enroll()?;
        self.verify(challenge, &secret, &handle)
    }
}

struct Bridge {
    session: Service,
    keeper: Keeper,
    events: Lines,
    sensor: [i32; 3],
    /// Stops the running auth or enroll.
    running: Option<Service>,
    challenge: Option<i64>,
    down_since: i64,
}

fn sensor_props(f: &Service) -> Result<(i32, [i32; 3])> {
    let r = f.call("getSensorProps", 1, |_| {})?;
    if r.int()? < 1 {
        return Err(String::from("the service has no sensor"));
    }
    r.parcelable(|r| {
        let id = r.parcelable(|r| r.int())?;
        r.int()?; // the kind of sensor
        let places = r.int()?;
        let mut first = None;
        for _ in 0..places {
            let p = r.parcelable(|r| {
                r.int()?;
                Ok([r.int()?, r.int()?, r.int()?])
            })?;
            first = first.or(Some(p));
        }
        let (_navigation, _detect, own_touch, own_light) = (r.int()?, r.int()?, r.int()?, r.int()?);
        log(&format!("sensor {id} at {first:?}; reads touches itself: {own_touch}, lights itself: {own_light}"));
        Ok((id, first.ok_or("the sensor has no place")?))
    })
}

impl Bridge {
    fn start(state: &str) -> Result<Bridge> {
        let mut fds = [0; 2];
        if unsafe { c::pipe2(fds.as_mut_ptr(), c::O_CLOEXEC) } != 0 {
            return Err(String::from("no pipe"));
        }
        EVENTS.store(fds[1], Ordering::Relaxed);
        unsafe {
            binder::ABinderProcess_setThreadPoolMaxThreadCount(1);
            binder::ABinderProcess_startThreadPool();
        }
        agree_shared_key()?;
        log("the secure apps agreed their key");
        let keeper = Keeper {
            service: Service::find(GATEKEEPER)?,
            secret_file: format!("{state}/secret"),
            handle_file: format!("{state}/handle"),
        };
        let fingerprint = Service::find(FINGERPRINT)?;
        let (id, sensor) = sensor_props(&fingerprint)?;
        let callback = Service::ours(CALLBACK, on_event);
        let session = fingerprint
            .call("createSession", 2, |w| {
                w.int(id).int(USER).object(callback);
            })?
            .object(SESSION)?;
        Ok(Bridge {
            session,
            keeper,
            events: Lines::new(fds[0]),
            sensor,
            running: None,
            challenge: None,
            down_since: 0,
        })
    }

    /// The next event that starts with `word`; others that come first are only logged.
    fn wait_for(&mut self, word: &str) -> Result<String> {
        let end = now_ms() + 3000;
        loop {
            while let Some(line) = self.events.next() {
                if let Some(rest) = line.strip_prefix(word) {
                    return Ok(String::from(rest.trim()));
                }
                log(&line);
            }
            let left = end - now_ms();
            if left <= 0 || !self.events.ready(left as i32) || !self.events.fill() {
                return Err(format!("no answer: {word}"));
            }
        }
    }

    /// A question from the fingerprint app, answered by Gatekeeper.
    fn proof(&mut self) -> Result<Token> {
        self.session.call("generateChallenge", 1, |_| {})?;
        let challenge = self
            .wait_for("challenge ")?
            .parse()
            .map_err(|_| "a strange challenge")?;
        self.challenge = Some(challenge);
        self.keeper.token(challenge)
    }

    fn drop_challenge(&mut self) {
        if let Some(challenge) = self.challenge.take() {
            let r = self.session.call("revokeChallenge", 2, |w| {
                w.long(challenge);
            });
            if let Err(e) = r {
                log(&e);
            }
        }
    }

    fn enroll(&mut self) -> Result<()> {
        let token = self.proof()?;
        let r = self.session.call("enroll", 3, |w| token.write(w))?;
        self.running = Some(r.object(CANCEL)?);
        Ok(())
    }

    fn unlock(&mut self) -> Result<()> {
        let token = self.proof()?;
        self.session
            .call("resetLockout", 10, |w| token.write(w))
            .map(|_| ())
    }

    fn pointer(&mut self, down: bool, x: f32, y: f32) -> Result<()> {
        let now = now_ms();
        if down {
            self.down_since = now;
        }
        let since = self.down_since;
        let context = |w: &mut Writer| {
            w.parcelable(|w| {
                // which finger; place; its size, not known; angle; always-on display; now; since when
                w.int(0)
                    .float(x)
                    .float(y)
                    .float(0.0)
                    .float(0.0)
                    .float(0.0)
                    .bool(false)
                    .long(now)
                    .long(since);
            });
        };
        if down {
            self.session.call("onPointerDownWithContext", 18, context)?;
            self.session.call("onUiReady", 14, |_| {})?; // the reader lit the sensor before it told us
        } else {
            self.session.call("onPointerUpWithContext", 19, context)?;
        }
        Ok(())
    }

    fn command(&mut self, line: &str) -> Result<()> {
        let mut words = line.split(' ');
        let what = words.next().unwrap_or("");
        let numbers: Vec<i32> = words.filter_map(|w| w.parse().ok()).collect();
        if self.running.is_some()
            && matches!(what, "auth" | "enroll" | "list" | "remove" | "unlock")
        {
            return Err(String::from("busy"));
        }
        match (what, numbers.as_slice()) {
            ("auth", []) => {
                let r = self.session.call("authenticate", 4, |w| {
                    w.long(0); // no key is waiting for this finger
                })?;
                self.running = Some(r.object(CANCEL)?);
            }
            ("enroll", []) => {
                if let Err(e) = self.enroll() {
                    self.drop_challenge();
                    return Err(e);
                }
            }
            ("unlock", []) => {
                let r = self.unlock();
                self.drop_challenge();
                r?;
            }
            ("list", []) => {
                self.session.call("enumerateEnrollments", 6, |_| {})?;
            }
            ("remove", [id]) => {
                self.session.call("removeEnrollments", 7, |w| {
                    w.ints(&[*id]);
                })?;
            }
            ("down", [x, y]) => self.pointer(true, *x as f32, *y as f32)?,
            ("up", [x, y]) => self.pointer(false, *x as f32, *y as f32)?,
            ("cancel", []) => {
                if let Some(running) = &self.running {
                    running.tell(1);
                }
            }
            _ => return Err(String::from("not understood")),
        }
        Ok(())
    }

    /// An event for the reader. A few of them also end what is running.
    fn event(&mut self, line: &str) {
        let first = line.split(' ').next().unwrap_or("");
        if first == "closed" {
            stop("the fingerprint service ended the session");
        }
        let over = matches!(first, "match" | "ended" | "blocked")
            || (first == "progress" && line.ends_with(" 0"));
        if over {
            if let Some(running) = self.running.take() {
                running.release();
            }
            self.drop_challenge();
        }
    }
}

fn listen(path: &str) -> Result<c_int> {
    let mut address = [0u8; 110];
    address[0] = 1; // AF_UNIX
    if path.len() > 107 {
        return Err(String::from("the socket's path is too long"));
    }
    address[2..2 + path.len()].copy_from_slice(path.as_bytes());
    unsafe {
        c::unlink(c_text(path).as_ptr().cast());
        let fd = c::socket(1, 1 | c::O_CLOEXEC, 0);
        if fd < 0 || c::bind(fd, address.as_ptr().cast(), 110) != 0 || c::listen(fd, 1) != 0 {
            return Err(format!("{path}: error {}", c::errno()));
        }
        Ok(fd)
    }
}

/// Which of Trusty's own services answer. Connects and hangs up; sends nothing.
fn ports(device: &str, names: &[String]) {
    const TIPC_IOC_CONNECT: u32 = 0x4008_7280; // _IOW('r', 0x80, char *)
    for name in names {
        unsafe {
            let fd = c::open(c_text(device).as_ptr().cast(), c::O_RDWR | c::O_CLOEXEC);
            let answers =
                fd >= 0 && c::ioctl(fd, TIPC_IOC_CONNECT, c_text(name).as_mut_ptr().cast()) == 0;
            let why = c::errno();
            send(
                1,
                &if answers {
                    format!("{name} answers")
                } else {
                    format!("{name} error {why}")
                },
            );
            c::close(fd);
        }
    }
}

fn run(socket: &str, state: &str) -> Result<()> {
    let mut bridge = Bridge::start(state)?;
    let door = listen(socket)?;
    log("ready");
    let mut reader: Option<Lines> = None;
    loop {
        let fds = [door, bridge.events.fd, reader.as_ref().map_or(-1, |r| r.fd)];
        let mut polls = fds.map(|fd| c::PollFd {
            fd,
            events: 1,
            revents: 0,
        });
        unsafe { c::poll(polls.as_mut_ptr(), 3, -1) };
        if polls[1].revents != 0 && !bridge.events.fill() {
            return Err(String::from("lost the fingerprint service"));
        }
        while let Some(line) = bridge.events.next() {
            bridge.event(&line);
            match &reader {
                Some(r) => send(r.fd, &line),
                None => log(&line),
            }
        }
        if polls[2].revents != 0 {
            let r = reader.as_mut().expect("it was polled");
            let there = r.fill();
            while let Some(line) = r.next() {
                if let Err(e) = bridge.command(&line) {
                    log(&e);
                    send(r.fd, &format!("failed {e}"));
                }
            }
            if !there {
                unsafe { c::close(r.fd) };
                reader = None;
                let _ = bridge.command("cancel");
            }
        }
        if polls[0].revents != 0 && reader.is_none() {
            let fd = unsafe {
                c::accept4(
                    door,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    c::O_CLOEXEC,
                )
            };
            if fd >= 0 {
                let [x, y, r] = bridge.sensor;
                send(fd, &format!("sensor {x} {y} {r}"));
                reader = Some(Lines::new(fd));
            }
        } else if polls[0].revents != 0 {
            // One reader at a time. The other waits at the door; don't spin while it does
            unsafe { c::poll(core::ptr::null_mut(), 0, 50) };
        }
    }
}

extern "C" fn main(argc: c_int, argv: *mut *mut c_char, _: *mut *mut c_char) -> c_int {
    let args: Vec<String> = (1..argc as usize)
        .map(|i| String::from_utf8_lossy(c::bytes(unsafe { *argv.add(i) })).into_owned())
        .collect();
    unsafe {
        c::signal(13, 1); // a reader that went away is not our end
        c::umask(0o077);
    }
    match args.as_slice() {
        [what, device, names @ ..] if what == "ports" => ports(device, names),
        [what, names @ ..] if what == "props" => {
            extern "C" {
                fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
            }
            for name in names {
                let mut v = [0; 92];
                unsafe { __system_property_get(c_text(name).as_ptr().cast(), v.as_mut_ptr()) };
                send(
                    1,
                    &format!("{name}={}", String::from_utf8_lossy(c::bytes(v.as_ptr()))),
                );
            }
        }
        [socket, state] => {
            if let Err(e) = run(socket, state) {
                stop(&e);
            }
        }
        _ => {
            log("use: fp-bridge SOCKET STATE | ports DEVICE NAME... | props NAME...");
            return 2;
        }
    }
    0
}
