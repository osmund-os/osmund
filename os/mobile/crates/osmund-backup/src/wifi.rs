//! Wi-Fi networks and their passwords, by way of NetworkManager. No password is ever in a command.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn nmcli(args: &[&str], say: &str) -> Option<String> {
    let mut c = Command::new("nmcli")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let _ = c.stdin.take()?.write_all(say.as_bytes());
    let out = c.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn names() -> Vec<String> {
    nmcli(
        &["-t", "-e", "no", "-f", "TYPE,UUID", "connection", "show"],
        "",
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|l| l.strip_prefix("802-11-wireless:").map(str::to_string))
    .collect()
}

fn one(uuid: &str, field: &str) -> String {
    nmcli(
        &["-s", "-e", "no", "-g", field, "connection", "show", uuid],
        "",
    )
    .unwrap_or_default()
    .trim_end_matches('\n')
    .to_string()
}

/// Networks with one password or none. Those of a workplace, with a name and a certificate, aren't copied.
pub fn all() -> Vec<Value> {
    names()
        .iter()
        .filter_map(|u| {
            let how = one(u, "802-11-wireless-security.key-mgmt");
            let ours = one(u, "802-11-wireless.mode") == "ap";
            if ours || !["", "wpa-psk", "sae"].contains(&how.as_str()) {
                return None;
            }
            Some(json!({"ssid": one(u, "802-11-wireless.ssid"), "how": how, "password": one(u, "802-11-wireless-security.psk"), "hidden": one(u, "802-11-wireless.hidden") == "yes"}))
        })
        .collect()
}

/// Adds those the phone doesn't know yet. Says how many.
pub fn add(list: &[Value]) -> u64 {
    let have: Vec<String> = names()
        .iter()
        .map(|u| one(u, "802-11-wireless.ssid"))
        .collect();
    let mut n = 0;
    for w in list.iter().take(500) {
        let word = |k: &str| w[k].as_str().unwrap_or("").to_string();
        let (ssid, how, password) = (word("ssid"), word("how"), word("password"));
        // These lines go to nmcli one by one, so nothing may be in them that ends a line
        let plain = |s: &str| !s.chars().any(char::is_control);
        let sizes = (1..=32).contains(&ssid.len())
            && (how.is_empty() || (8..=64).contains(&password.len()));
        if !plain(&ssid)
            || !plain(&password)
            || !sizes
            || !["", "wpa-psk", "sae"].contains(&how.as_str())
            || have.contains(&ssid)
        {
            continue;
        }
        let mut say = format!("set 802-11-wireless.ssid {ssid}\n");
        if w["hidden"] == true {
            say += "set 802-11-wireless.hidden yes\n";
        }
        if !how.is_empty() {
            say += &format!("set 802-11-wireless-security.key-mgmt {how}\nset 802-11-wireless-security.psk {password}\n");
        }
        say += "save persistent\nquit\n";
        if nmcli(
            &["connection", "edit", "type", "wifi", "con-name", &ssid],
            &say,
        )
        .is_some()
        {
            n += 1;
        }
    }
    n
}
