//! Answers for `netd`, the service through which Android sets up addresses, routes and its firewall. In
//! our container the phone does that from outside, so everything here is accepted and nothing is done.

use osmund_driver_host::binder::{Binder, VERSION, WHAT};
use osmund_driver_host::parcel::Parcel;
use osmund_android_sandbox::sys;
use osmund_driver_host::{manager, Result};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

const SERVICES: [(&str, &str); 3] = [
    ("netd", "android.net.INetd"),
    ("dnsresolver", "android.net.IDnsResolver"),
    ("mdns", "android.net.mdns.aidl.IMDns"),
];
const ALIVE: u32 = 1;

/// Where the phone answers for names.
const PHONE: &str = "10.213.77.1:5300";

/// Android's C library asks for every name here, in its own way: one line of words that ends in zero.
fn names() -> std::io::Result<()> {
    let door = "/dev/socket/dnsproxyd";
    let _ = std::fs::remove_file(door);
    let l = UnixListener::bind(door)?;
    std::fs::set_permissions(door, std::os::unix::fs::PermissionsExt::from_mode(0o666))?;
    for s in l.incoming().flatten() {
        std::thread::spawn(move || {
            let _ = name(s);
        });
    }
    Ok(())
}

fn name(mut s: UnixStream) -> std::io::Result<()> {
    let user = sys::peer_user(&s)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let (mut b, mut n) = ([0; 1024], 0);
    while n < b.len() && !b[..n].contains(&0) {
        match s.read(&mut b[n..])? {
            0 => break,
            m => n += m,
        }
    }
    let t = String::from_utf8_lossy(&b[..n]).into_owned();
    let w: Vec<&str> = t.trim_end_matches('\0').split(' ').collect();
    // getaddrinfo NAME SERVICE FLAGS FAMILY SOCKTYPE PROTOCOL NETWORK
    let ["getaddrinfo", name, service, _flags, family, kind, protocol, ..] = w[..] else {
        return s.write_all(b"500\0");
    };
    let u = UdpSocket::bind("0.0.0.0:0")?;
    u.set_read_timeout(Some(Duration::from_secs(8)))?;
    u.send_to(format!("{user} {name}").as_bytes(), PHONE)?;
    let mut b = [0; 1024];
    let n = u.recv(&mut b).unwrap_or(0);
    let found: Vec<Ipv4Addr> = String::from_utf8_lossy(&b[..n]).lines().filter_map(|l| l.parse().ok()).collect();
    if found.is_empty() || family == "10" {
        return s.write_all(b"401\0");
    }
    let kinds: &[(u32, u32)] = match (kind, protocol) {
        ("1", _) | (_, "6") => &[(1, 6)],
        ("2", _) | (_, "17") => &[(2, 17)],
        _ => &[(1, 6), (2, 17)],
    };
    let port = match service {
        "http" => 80,
        "https" => 443,
        other => other.parse::<u16>().unwrap_or(0),
    };
    let mut out = b"222\0".to_vec();
    for a in found {
        for (kind, protocol) in kinds {
            for n in [1, 0, 2, *kind, *protocol, 16] {
                out.extend(u32::to_be_bytes(n));
            }
            // struct sockaddr_in
            out.extend(2u16.to_ne_bytes());
            out.extend(port.to_be_bytes());
            out.extend(a.octets());
            out.extend([0; 8]);
            out.extend(0u32.to_be_bytes()); // no other name for it
        }
    }
    out.extend(0u32.to_be_bytes());
    s.write_all(&out)
}

pub fn serve() -> Result<()> {
    std::thread::spawn(names);
    let b = Binder::open()?;
    for (i, (name, _)) in SERVICES.iter().enumerate() {
        while manager::add_local(&b, name, i as u64 + 1).is_err() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    b.serve(|l| {
        let (_, interface) = SERVICES.get((l.target as usize).wrapping_sub(1))?;
        Some(match l.code {
            WHAT => Parcel::default().text(interface),
            VERSION => Parcel::fine().i32(15),
            n if n == VERSION - 1 => Parcel::fine().text("ours"),
            ALIVE => Parcel::fine().flag(true),
            // "Good", and then nothing: no, 0, an empty list or an empty text, whichever is read
            _ => (0..16).fold(Parcel::fine(), |p, _| p.i32(0)),
        })
    })
}
