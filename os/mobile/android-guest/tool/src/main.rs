//! osmund-guest, inside Android's container.
//!   osmund-guest init ARGS...   passes Android's start-up log to our output, then becomes Android's init
//!   osmund-guest apex           puts the unpacked modules in /flat where Android looks for them
//!   osmund-guest modules        tells Android which modules it has, in place of its own module service
//!   osmund-guest network        answers for Android's network service, which the phone does instead
//!   osmund-guest open PACKAGE   opens an app in a window of its own on the phone
//!
//! Android mounts its modules (APEX files) from loop devices, which a container does not get. Our image
//! has them unpacked already.

mod modules;
mod network;
mod tables;

use std::ffi::CString;
use std::fs;
use std::io::{Error, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;

fn text(s: &str) -> CString {
    CString::new(s).expect("no zero byte")
}

fn apex() -> Result<(), Error> {
    // SAFETY: numbers, and C strings that outlive each call.
    unsafe {
        libc::umask(0o022);
        // Android runs early programs in a view of their own. The one that lasts is that of process 1
        let view = fs::File::open("/proc/1/ns/mnt")?;
        if libc::setns(view.as_raw_fd(), 0) != 0 {
            return Err(Error::last_os_error());
        }
    }
    let mut list = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<apex-info-list>\n");
    for e in fs::read_dir("/flat")? {
        let name = e?.file_name().to_string_lossy().into_owned();
        let (from, to) = (format!("/flat/{name}"), format!("/apex/{name}"));
        let _ = fs::create_dir(&to);
        let (a, b) = (text(&from), text(&to));
        // SAFETY: as above.
        let r = unsafe { libc::mount(a.as_ptr(), b.as_ptr(), std::ptr::null(), libc::MS_BIND, std::ptr::null()) };
        if r != 0 {
            return Err(Error::last_os_error());
        }
        let path = modules::file(&name);
        list += &format!(
            "<apex-info moduleName=\"{name}\" modulePath=\"{path}\" preinstalledModulePath=\"{path}\" \
             versionCode=\"360000000\" versionName=\"\" isFactory=\"true\" isActive=\"true\" \
             lastUpdateMillis=\"0\" provideSharedApexLibs=\"false\"/>\n"
        );
    }
    fs::write("/apex/apex-info-list.xml", list + "</apex-info-list>\n")
}

fn init(args: &[String]) -> Result<(), Error> {
    let log = text("/dev/kmsg");
    // SAFETY: as above; the child only reads and writes.
    unsafe {
        if libc::mkfifo(log.as_ptr(), 0o666) != 0 {
            return Err(Error::last_os_error());
        }
        let mut f = fs::File::options().read(true).write(true).open("/dev/kmsg")?;
        if libc::fork() == 0 {
            let mut b = [0; 4096];
            while let Ok(n @ 1..) = f.read(&mut b) {
                let _ = std::io::stdout().write_all(&b[..n]);
            }
            std::process::exit(0);
        }
    }
    tables::write()?;
    Err(Command::new("/init").args(args).exec())
}

/// Asks the agent to open an app, and waits until its window is on the way.
///
/// The agent starts only after Android has said that it is ready, and starts again when Android's system does.
/// So for a while nobody may answer.
fn open(package: &str) -> Result<(), Error> {
    let began = std::time::Instant::now();
    loop {
        let r = open_once(package);
        let Err(e) = &r else { return r };
        let not_there = matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof);
        if !(not_there || e.to_string().contains("DeadSystem")) || began.elapsed().as_secs() >= 90 {
            return r;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

fn open_once(package: &str) -> Result<(), Error> {
    use std::io::{BufRead, BufReader};
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    let mut s = UnixStream::connect_addr(&SocketAddr::from_abstract_name("osmund-agent")?)?;
    writeln!(s, "open {package}")?;
    let mut line = String::new();
    if BufReader::new(s).read_line(&mut line)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    if line.trim() == "ok" { Ok(()) } else { Err(Error::other(line.trim().to_string())) }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("apex") => apex(),
        Some("modules") => modules::serve().map_err(Error::other),
        Some("network") => network::serve().map_err(Error::other),
        Some("open") => open(args.get(1).map_or("", String::as_str)),
        Some("init") => init(&args[1..]),
        _ => Err(Error::other("osmund-guest init|apex|modules|network|open")),
    };
    if let Err(e) = r {
        eprintln!("osmund-guest: {e}");
        std::process::exit(1);
    }
}
