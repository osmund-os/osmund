//! The internet for Android's apps, kept by the phone.
//!
//! Android's container has a network that belongs to the phone's root, so nothing inside can change it. The
//! firewall in it goes by user number, which is the app: an app is in the list or its packets go nowhere.
//! Android's own system has no internet at all. From there only the real internet can be reached: not the phone
//! itself, its tailnet, or other devices at home.

use crate::{problem, Result};
use std::collections::BTreeSet;
use std::io::Write;
use std::net::{ToSocketAddrs, UdpSocket};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const OURS: &str = "10.213.77.1";
const THEIRS: &str = "10.213.77.2";
/// Names are asked for here, and nothing else on the phone answers.
const NAMES: u16 = 5300;

/// Which apps may use the internet, by Android's user numbers.
pub type Allowed = Arc<Mutex<BTreeSet<u32>>>;

fn run(c: &mut Command, input: Option<&str>) -> Result<()> {
    let what = format!("{c:?}");
    let fail = |e: String| crate::Problem {
        error: "failed",
        message: format!("The network for apps: {what}: {e}"),
    };
    c.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| fail(e.to_string()))?;
    if let (Some(mut to), Some(text)) = (child.stdin.take(), input) {
        to.write_all(text.as_bytes())
            .map_err(|e| fail(e.to_string()))?;
    }
    let o = child.wait_with_output().map_err(|e| fail(e.to_string()))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(fail(String::from_utf8_lossy(&o.stderr).trim().into()))
    }
}

fn words(c: &str) -> Command {
    let mut all = c.split_whitespace();
    let mut c = Command::new(all.next().unwrap_or_default());
    c.args(all);
    c
}

/// The phone's side: only the real internet, and only answers come back.
pub fn outside() -> String {
    format!(
        "table inet osmund_android\ndelete table inet osmund_android\ntable inet osmund_android {{\n\
         chain input {{ type filter hook input priority -5; iifname \"osmund-apps\" udp dport {NAMES} accept; iifname \"osmund-apps\" drop; }}\n\
         chain forward {{ type filter hook forward priority -5;\n\
          oifname \"osmund-apps\" ct state established,related accept; oifname \"osmund-apps\" drop;\n\
          iifname \"osmund-apps\" ip daddr {{ 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 224.0.0.0/3 }} drop;\n\
          iifname \"osmund-apps\" ip saddr != {THEIRS} drop; }}\n\
         chain out {{ type nat hook postrouting priority srcnat; ip saddr {THEIRS} oifname != \"osmund-apps\" masquerade; }}\n}}\n"
    )
}

/// The container's side: who may send. It counts for connections that are open already, too.
pub fn inside(base: u32, allowed: &BTreeSet<u32>) -> String {
    let list: Vec<String> = allowed
        .iter()
        .filter(|u| (10_000..100_000).contains(*u))
        .map(|u| (base + u).to_string())
        .collect();
    let may = if list.is_empty() {
        String::new()
    } else {
        format!("meta skuid {{ {} }} accept;", list.join(", "))
    };
    format!(
        "table inet osmund_apps\ndelete table inet osmund_apps\ntable inet osmund_apps {{\n\
         chain out {{ type filter hook output priority 0; policy drop; oifname \"lo\" accept;\n\
          meta skuid {base} ip daddr {OURS} udp dport {NAMES} accept; ip daddr {OURS} drop;\n\
          {may} meta l4proto tcp reject with tcp reset; reject; }}\n\
         chain in {{ type filter hook input priority 0; policy drop; iifname \"lo\" accept; ct state established,related accept; }}\n}}\n"
    )
}

pub fn rules(pid: i32, base: u32, allowed: &BTreeSet<u32>) -> Result<()> {
    run(
        &mut words(&format!("nsenter -t {pid} -n nft -f -")),
        Some(&inside(base, allowed)),
    )
}

/// Connects a container whose first process is `pid`. The firewall is there before the cable.
pub fn connect(pid: i32, base: u32, allowed: &BTreeSet<u32>) -> Result<()> {
    rules(pid, base, allowed)?;
    run(&mut words("nft -f -"), Some(&outside()))?;
    let _ = run(&mut words("ip link del osmund-apps"), None);
    let there = format!("nsenter -t {pid} -n ip");
    for c in [
        format!("ip link add osmund-apps type veth peer name eth0 netns {pid}"),
        format!("ip addr add {OURS}/30 dev osmund-apps"),
        "ip link set osmund-apps up".into(),
        format!("{there} link set lo up"),
        format!("{there} addr add {THEIRS}/30 dev eth0"),
        format!("{there} link set eth0 up"),
        format!("{there} route add default via {OURS}"),
    ] {
        run(&mut words(&c), None)?;
    }
    for f in ["all/forwarding", "osmund-apps/forwarding"] {
        if std::fs::write(format!("/proc/sys/net/ipv4/conf/{f}"), "1").is_err() {
            return problem("failed", "The phone does not pass on traffic for apps.");
        }
    }
    Ok(())
}

/// Answers Android's questions for names: "USER NAME" gives addresses, one on each line. An app without internet
/// gets no answer either, so that names cannot carry anything out.
pub fn names(allowed: Allowed) {
    let s = loop {
        // The address is there once Android has been connected
        if let Ok(s) = UdpSocket::bind((OURS, NAMES)) {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    };
    let mut b = [0; 300];
    while let Ok((n, from)) = s.recv_from(&mut b) {
        let (Ok(t), Ok(s), allowed) = (
            std::str::from_utf8(&b[..n]).map(String::from),
            s.try_clone(),
            allowed.clone(),
        ) else {
            continue;
        };
        // One slow name does not hold up the others
        std::thread::spawn(move || {
            let _ = s.send_to(answer(&t, &allowed).as_bytes(), from);
        });
    }
}

fn answer(t: &str, allowed: &Allowed) -> String {
    let Some((user, name)) = t.trim().split_once(' ') else {
        return String::new();
    };
    let may = user.parse().is_ok_and(|u| {
        allowed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&u)
    });
    let good = name.len() < 254
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    if !may || !good {
        return String::new();
    }
    let all = (name, 0).to_socket_addrs().into_iter().flatten();
    // Only what the firewall lets through: there is no IPv6 here yet
    all.filter(|a| a.is_ipv4())
        .take(8)
        .map(|a| format!("{}\n", a.ip()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_apps_in_the_list_may_send() {
        let r = inside(1_900_000_000, &[10_088, 10_090, 1000, 5].into());
        assert!(
            r.contains("meta skuid { 1900010088, 1900010090 } accept;"),
            "never Android's own system: {r}"
        );
        assert!(!inside(1_900_000_000, &[].into()).contains("} accept"));
        assert!(r.contains("policy drop"));
        for home in ["192.168.0.0/16", "100.64.0.0/10", "127.0.0.0/8"] {
            assert!(outside().contains(home));
        }
    }

    #[test]
    fn names_are_only_for_apps_with_internet() {
        let a: Allowed = Arc::new(Mutex::new([10_088].into()));
        assert_eq!(answer("10088 127.0.0.1", &a), "127.0.0.1\n");
        for no in [
            "10089 127.0.0.1",
            "10088",
            "x y",
            "10088 a b",
            "10088 ../x",
            "",
        ] {
            assert_eq!(answer(no, &a), "", "{no}");
        }
    }
}
