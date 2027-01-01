//! Runs inside the sandbox (and once outside, to show the checks can fail) and says what it can do.
#![allow(unsafe_code)]

use std::fs;
use std::io::{Error, Write};
use std::os::fd::AsRawFd;
use std::process::Command;
use std::time::Duration;

fn say(name: &str, value: impl std::fmt::Display) {
    println!("{name}={value}");
}

fn result(r: i64) -> String {
    if r < 0 {
        format!("no({})", Error::last_os_error().raw_os_error().unwrap_or(0))
    } else {
        "yes".into()
    }
}

macro_rules! call {
    ($name:expr, $($arg:expr),+) => {
        // SAFETY: numbers or valid pointers only; the calls are ones that change nothing.
        say($name, result(unsafe { libc::syscall($($arg),+) } as i64))
    };
}

fn look() {
    say("uid", unsafe { libc::getuid() });
    say("host_secret", fs::read("/home/owner/secret").is_ok());
    say("root_list", {
        let mut n: Vec<_> = fs::read_dir("/")
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n.join(",")
    });
    say(
        "mounts",
        fs::read_to_string("/proc/self/mountinfo")
            .unwrap()
            .lines()
            .count(),
    );
    say(
        "processes",
        fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .bytes()
                    .all(|b| b.is_ascii_digit())
            })
            .count(),
    );
    say(
        "interfaces",
        fs::read_to_string("/proc/net/dev")
            .unwrap()
            .lines()
            .skip(2)
            .map(|l| l.split(':').next().unwrap().trim())
            .collect::<Vec<_>>()
            .join(","),
    );
    say("write_image", fs::write("/system/x", "x").is_ok());
    say("write_data", fs::write("/data/x", "x").is_ok());
    say("see_disks", fs::read_dir("/sys/block").is_ok());
    say("see_cpus", fs::read_dir("/sys/devices/system/cpu").is_ok());
    say("null", fs::write("/dev/null", "x").is_ok());
    let fds: Vec<_> = fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<i32>().ok())
        .collect();
    say("open_files", fds.len() - 1); // one is the listing itself
    let status = fs::read_to_string("/proc/self/status").unwrap();
    for key in ["NoNewPrivs", "Seccomp", "CapBnd"] {
        say(
            key,
            status
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{key}:")))
                .unwrap_or("?")
                .trim(),
        );
    }
    let mut devices: Vec<_> = fs::read_dir("/dev")
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    devices.sort();
    say("devices", devices.join(","));
    say(
        "modem_or_system_bus",
        [
            "/dev/wwan0at0",
            "/dev/umts_ipc0",
            "/run/dbus/system_bus_socket",
        ]
        .iter()
        .any(|p| fs::exists(p).unwrap_or(true)),
    );
    let group = "/sys/fs/cgroup";
    say(
        "own_groups",
        fs::create_dir_all(format!("{group}/apps/uid_10001")).is_ok()
            && fs::write(format!("{group}/apps/uid_10001/cgroup.freeze"), "1").is_ok(),
    );
    say(
        "raise_memory",
        fs::write(format!("{group}/memory.max"), "max").is_ok(),
    );
    say(
        "setting",
        fs::write("/proc/sys/kernel/kptr_restrict", "2").is_ok()
            && fs::read_to_string("/proc/sys/kernel/kptr_restrict")
                .unwrap()
                .trim()
                == "2",
    );
    say(
        "other_setting",
        fs::write("/proc/sys/kernel/panic", "1").is_ok(),
    );
    let zero = 0usize;
    let params = [0u8; 256];
    call!("io_uring", libc::SYS_io_uring_setup, 1, params.as_ptr());
    call!("keyctl", libc::SYS_keyctl, 0, -3, 1); // the session keyring's number, made if missing
    call!("clone3", libc::SYS_clone3, zero, zero);
    let now = [0i64; 2];
    call!("set_clock", libc::SYS_clock_settime, 99, now.as_ptr()); // no such clock, so never set
                                                                   // As Android's init does: up to the ceiling first, then the priority
    let most = libc::rlimit {
        rlim_cur: 40,
        rlim_max: 40,
    };
    unsafe { libc::setrlimit(libc::RLIMIT_NICE, &most) };
    call!("priority", libc::SYS_setpriority, 0, 0, -5);
    call!(
        "socket_inet",
        libc::SYS_socket,
        libc::AF_INET,
        libc::SOCK_STREAM,
        0
    );
    call!(
        "socket_unix",
        libc::SYS_socket,
        libc::AF_UNIX,
        libc::SOCK_STREAM,
        0
    );
    call!(
        "socket_netlink",
        libc::SYS_socket,
        libc::AF_NETLINK,
        libc::SOCK_RAW,
        0
    );
    call!(
        "socket_packet",
        libc::SYS_socket,
        libc::AF_PACKET,
        libc::SOCK_RAW,
        0
    );
    call!("setns", libc::SYS_setns, -1, 0); // allowed through the filter: 9, bad descriptor
    say("change_network", {
        // Brings "lo" up: flags up and running
        let mut r = [0u8; 40];
        r[..2].copy_from_slice(b"lo");
        r[16..18].copy_from_slice(&0x41u16.to_ne_bytes());
        let s = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        // SAFETY: a struct ifreq, by its size.
        result(unsafe { libc::ioctl(s.as_raw_fd(), libc::SIOCSIFFLAGS as _, r.as_ptr()) } as i64)
    });
    // SAFETY: only the child changes, and it leaves at once.
    let child = unsafe { libc::fork() };
    if child == 0 {
        call!("new_user_namespace", libc::SYS_unshare, libc::CLONE_NEWUSER);
        std::process::exit(0);
    }
    unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) };
}

/// Becomes an app, the way Android's zygote does.
fn app(id: u32) {
    // SAFETY: numbers only.
    let ok = unsafe {
        libc::setgroups(0, std::ptr::null()) == 0
            && libc::setresgid(id, id, id) == 0
            && libc::setresuid(id, id, id) == 0
    };
    assert!(ok, "become {id}: {}", Error::last_os_error());
}

fn apps() {
    for id in [10001u32, 10002, 99999] {
        let dir = format!("/data/app-{id}");
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::chown(&dir, Some(id), Some(id)).unwrap();
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    }
    let me = std::env::args().next().unwrap();
    // As in Android, the first process stays root and the app is another one
    // SAFETY: one thread.
    let child = unsafe { libc::fork() };
    if child != 0 {
        unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) };
        return;
    }
    app(10001);
    say("own_folder", fs::write("/data/app-10001/x", "x").is_ok());
    say("other_folder", fs::read_dir("/data/app-10002").is_ok());
    say("other_processes", fs::read_dir("/proc/1").is_ok());
    say(
        "binder_control",
        fs::File::open("/dev/binderfs/binder-control").is_ok(),
    );
    let out = Command::new(me.replace("probe", "suid-probe"))
        .arg("id")
        .output()
        .unwrap();
    say("suid_file", String::from_utf8_lossy(&out.stdout).trim());
}

mod binder {
    //! Just enough binder to send one message and see who the kernel says sent it.
    use super::*;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Message {
        target: u64,
        cookie: u64,
        code: u32,
        flags: u32,
        pid: i32,
        uid: u32,
        size: u64,
        offsets_size: u64,
        data: u64,
        offsets: u64,
    }
    #[repr(C)]
    struct Exchange {
        write_size: i64,
        write_used: i64,
        write: u64,
        read_size: i64,
        read_used: i64,
        read: u64,
    }
    const WRITE_READ: u32 = 0xC030_6201;
    const BE_MANAGER: u32 = 0x4004_6207;
    const VERSION: u32 = 0xC004_6209;
    const SEND: u32 = 0x4040_6300;
    const REPLY: u32 = 0x4040_6301;
    const ENTER: u32 = 0x630c;
    const GOT_MESSAGE: u32 = 0x8040_7202;
    const GOT_REPLY: u32 = 0x8040_7203;

    pub struct Binder(fs::File);

    impl Binder {
        pub fn open() -> Self {
            let f = fs::File::options()
                .read(true)
                .write(true)
                .open("/dev/binder")
                .expect("open /dev/binder");
            // SAFETY: a fresh read-only mapping that is never touched from here.
            let m = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    65536,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    f.as_raw_fd(),
                    0,
                )
            };
            assert!(
                m != libc::MAP_FAILED,
                "map binder: {}",
                Error::last_os_error()
            );
            Self(f)
        }
        pub fn number(&self, request: u32) -> Result<i32, Error> {
            let mut n = 0i32;
            // SAFETY: both requests used here take a pointer to one i32.
            let r = unsafe { libc::ioctl(self.0.as_raw_fd(), request as _, &mut n) };
            if r < 0 {
                Err(Error::last_os_error())
            } else {
                Ok(n)
            }
        }
        fn send(&self, kind: u32, m: Message) {
            let mut b = kind.to_ne_bytes().to_vec();
            // SAFETY: Message is plain numbers without gaps.
            b.extend(unsafe { std::mem::transmute::<Message, [u8; 64]>(m) });
            self.exchange(&b, &mut []);
        }
        fn exchange(&self, w: &[u8], r: &mut [u8]) -> usize {
            let mut x = Exchange {
                write_size: w.len() as i64,
                write_used: 0,
                write: w.as_ptr() as u64,
                read_size: r.len() as i64,
                read_used: 0,
                read: r.as_mut_ptr() as u64,
            };
            // SAFETY: matches struct binder_write_read; both buffers outlive the call.
            let ok = unsafe { libc::ioctl(self.0.as_raw_fd(), WRITE_READ as _, &mut x) };
            assert!(ok == 0, "binder: {}", Error::last_os_error());
            x.read_used as usize
        }
        fn next(&self, want: u32) -> Message {
            loop {
                let mut b = [0u8; 256];
                let n = self.exchange(&[], &mut b);
                let mut at = 0;
                while at + 4 <= n {
                    let kind = u32::from_ne_bytes(b[at..at + 4].try_into().unwrap());
                    at += 4;
                    if kind == want {
                        // SAFETY: 64 bytes of plain numbers, read unaligned.
                        return unsafe {
                            b[at..at + 64].as_ptr().cast::<Message>().read_unaligned()
                        };
                    }
                    assert!(
                        kind & 0xff != 5 && kind & 0xff != 17,
                        "binder says {kind:#x}"
                    );
                    at += (kind >> 16 & 0x3fff) as usize;
                }
            }
        }
    }

    pub fn check(linger: bool) {
        let b = Binder::open();
        say("binder_version", b.number(VERSION).unwrap());
        say(
            "binder_manager",
            b.number(BE_MANAGER)
                .map_or_else(|e| e.to_string(), |_| "yes".into()),
        );
        // SAFETY: one thread; the child only uses its own new binder.
        let child = unsafe { libc::fork() };
        if child == 0 {
            app(10001);
            let b = Binder::open();
            b.send(
                SEND,
                Message {
                    code: 42,
                    ..Default::default()
                },
            );
            say("binder_reply", b.next(GOT_REPLY).code);
            std::process::exit(0);
        }
        b.exchange(&ENTER.to_ne_bytes(), &mut []);
        let m = b.next(GOT_MESSAGE);
        say("binder_code", m.code);
        say("binder_sender", m.uid);
        b.send(
            REPLY,
            Message {
                code: 43,
                ..Default::default()
            },
        );
        unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) };
        if linger {
            fs::write("/data/ready", "").unwrap();
            std::thread::sleep(Duration::from_secs(60));
        }
    }
}

fn main() {
    let what = std::env::args().nth(1).unwrap_or_default();
    match what.as_str() {
        "look" => look(),
        "apps" => apps(),
        "id" => say("euid", unsafe { libc::geteuid() }),
        "binder" => binder::check(false),
        "binder-linger" => binder::check(true),
        "tick" => {
            for n in 0..u64::MAX {
                fs::write("/data/tick.new", n.to_string()).unwrap();
                fs::rename("/data/tick.new", "/data/tick").unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        "eat" => {
            let mut held = Vec::new();
            for mb in 1..=600 {
                held.push(vec![1u8; 1 << 20]);
                if mb % 50 == 0 {
                    say("held_mb", mb);
                    std::io::stdout().flush().unwrap();
                }
            }
        }
        "window" => {
            let mut s = std::os::unix::net::UnixStream::connect("/dev/osmund-window").unwrap();
            s.write_all(b"hello").unwrap();
        }
        "setuid-file" => {
            fs::copy(std::env::current_exe().unwrap(), "/data/evil").unwrap();
            fs::set_permissions(
                "/data/evil",
                std::os::unix::fs::PermissionsExt::from_mode(0o4755),
            )
            .unwrap();
        }
        _ => panic!("what?"),
    }
}
