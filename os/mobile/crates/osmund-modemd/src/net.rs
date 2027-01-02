//! Mobile data on the Linux side: the address on the modem's network device, a route that Wi-Fi beats
//! while it is there, and the carrier's name servers while nothing else leads out.

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::link::hold;
use crate::wire::Bearer;

/// Wi-Fi's routes have 600; the lower number wins
const METRIC: &str = "700";

pub trait Route: Send + Sync {
    /// Puts the connection in place. Harmless when it is there already.
    fn set(&self, bearer: &Bearer) -> io::Result<()>;
    fn clear(&self);
    /// Looks after it. False when it carries nothing any more.
    fn tend(&self, bearer: &Bearer) -> bool;
}

fn run(program: &str, args: &[&str]) -> io::Result<String> {
    let out = Command::new(program).args(args).output()?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(io::Error::other(format!("{program} failed")))
    }
}

/// The modem gives connection 1 the first device, and so on.
fn device(cid: u8) -> String {
    format!("rmnet{}", cid.saturating_sub(1))
}

pub struct Linux {
    /// Where the name server file from before is kept
    before: PathBuf,
    alone: Mutex<Option<bool>>,
    traffic: Mutex<Option<Traffic>>,
}

struct Traffic {
    received: u64,
    sent: u64,
    since: Instant,
}

const SERVERS: &str = "/etc/resolv.conf";
const OURS: &str = "# OSmund mobile data\n";

/// Whether some other way out exists, from `ip route show default`.
fn other_way_out(routes: &str, device: &str) -> bool {
    routes
        .lines()
        .any(|l| !l.trim().is_empty() && !l.split_whitespace().any(|w| w == device))
}

impl Linux {
    pub fn new(run: &Path) -> Self {
        Self {
            before: run.join("resolv.before"),
            alone: Mutex::default(),
            traffic: Mutex::default(),
        }
    }

    fn resolved() -> bool {
        fs::canonicalize(SERVERS).is_ok_and(|p| p.starts_with("/run/systemd/resolve"))
    }

    fn name_servers(&self, device: &str, servers: &[Ipv4Addr], alone: bool) -> io::Result<()> {
        if Self::resolved() {
            let way = if alone { "yes" } else { "no" };
            return run("resolvectl", &["default-route", device, way]).map(|_| ());
        }
        let now = fs::read_to_string(SERVERS).unwrap_or_default();
        if alone {
            let lines: String = servers
                .iter()
                .map(|s| format!("nameserver {s}\n"))
                .collect();
            let ours = format!("{OURS}{lines}");
            if !now.starts_with(OURS) {
                fs::write(&self.before, now)?;
            }
            fs::write(SERVERS, ours)
        } else if now.starts_with(OURS) {
            fs::write(
                SERVERS,
                fs::read_to_string(&self.before).unwrap_or_default(),
            )
        } else {
            Ok(())
        }
    }

    /// Packets go out for a minute and none come back: a connection the network has forgotten.
    fn stalled(&self, device: &str) -> bool {
        let count = |what: &str| {
            let path = format!("/sys/class/net/{device}/statistics/{what}_packets");
            fs::read_to_string(path)
                .ok()
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(0)
        };
        let (received, sent) = (count("rx"), count("tx"));
        stalled(&mut hold(&self.traffic), received, sent, Instant::now())
    }
}

fn stalled(last: &mut Option<Traffic>, received: u64, sent: u64, now: Instant) -> bool {
    match last {
        Some(t) if t.received == received && sent >= t.sent => {
            sent - t.sent >= 10 && now.duration_since(t.since) >= Duration::from_secs(60)
        }
        _ => {
            *last = Some(Traffic {
                received,
                sent,
                since: now,
            });
            false
        }
    }
}

impl Route for Linux {
    fn set(&self, bearer: &Bearer) -> io::Result<()> {
        let address = bearer
            .address
            .ok_or_else(|| io::Error::other("the network gave no address"))?
            .to_string();
        let device = device(bearer.cid);
        let device = device.as_str();
        let whole = format!("{address}/32");
        run("ip", &["link", "set", "dev", device, "up"])?;
        let has = run("ip", &["-4", "-o", "addr", "show", "dev", device])?;
        if !has.contains(&format!(" {whole} ")) {
            run("ip", &["-4", "addr", "flush", "dev", device])?;
            run("ip", &["addr", "add", &whole, "dev", device])?;
        }
        run(
            "ip",
            &[
                "route", "replace", "default", "dev", device, "src", &address, "metric", METRIC,
            ],
        )?;
        if Self::resolved() {
            let servers: Vec<String> = bearer.servers.iter().map(ToString::to_string).collect();
            let mut args = vec!["dns", device];
            args.extend(servers.iter().map(String::as_str));
            run("resolvectl", &args)?;
        }
        *hold(&self.alone) = None;
        *hold(&self.traffic) = None;
        Ok(())
    }

    fn clear(&self) {
        if !Self::resolved() {
            let _ = self.name_servers("", &[], false);
        }
        for cid in 1..=2 {
            let device = device(cid);
            if Path::new("/sys/class/net").join(&device).exists() {
                let _ = run("ip", &["-4", "addr", "flush", "dev", &device]);
                let _ = run("ip", &["link", "set", "dev", &device, "down"]);
            }
        }
        *hold(&self.alone) = None;
        *hold(&self.traffic) = None;
    }

    fn tend(&self, bearer: &Bearer) -> bool {
        let device = device(bearer.cid);
        if let Ok(routes) = run("ip", &["-4", "route", "show", "default"]) {
            let alone = !other_way_out(&routes, &device);
            let mut last = hold(&self.alone);
            if *last != Some(alone) && self.name_servers(&device, &bearer.servers, alone).is_ok() {
                println!(
                    "modem: the way out is {}",
                    if alone {
                        "mobile data"
                    } else {
                        "Wi-Fi or a cable"
                    }
                );
                *last = Some(alone);
            }
        }
        !self.stalled(&device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_counts_as_another_way_out() {
        let mobile = "default dev rmnet0 scope link src 10.0.0.2 metric 700 \n";
        assert!(!other_way_out(mobile, "rmnet0"));
        assert!(!other_way_out("", "rmnet0"));
        let both = format!("default via 192.168.1.1 dev wlan0 proto dhcp metric 600\n{mobile}");
        assert!(other_way_out(&both, "rmnet0"));
    }

    #[test]
    fn only_a_one_way_minute_counts_as_stalled() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut last = None;
        assert!(!stalled(&mut last, 5, 5, at(0)));
        assert!(!stalled(&mut last, 5, 30, at(30)));
        assert!(stalled(&mut last, 5, 30, at(61)));
        assert!(!stalled(&mut last, 6, 31, at(62)));
        assert!(!stalled(&mut last, 6, 32, at(200))); // hardly anything was sent
    }
}
