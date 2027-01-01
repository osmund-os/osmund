//! Finding a model on the owner's own computers: asks Tailscale which of them are awake, and each of those
//! what models it serves. Only computers of the same owner are asked, and only for that list.

use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::mind::curl;
use crate::run::{run, Work};
use crate::store::own_computer;

/// Where such servers listen: obuntu-llm and llama.cpp, Ollama, vLLM, LM Studio
const PORTS: [u16; 4] = [8080, 11434, 8000, 1234];

/// The models a server has, or none if there is no such server.
pub fn models(base: &str, work: &Work) -> Option<Vec<String>> {
    let base = own_computer(base).ok()?;
    let (status, out) = curl(&format!("{base}/v1/models"), &[], 4, work).ok()?;
    let v: Value = serde_json::from_slice(&out).ok()?;
    if status != 200 {
        return None;
    }
    Some(
        v["data"]
            .as_array()?
            .iter()
            .filter_map(|m| m["id"].as_str())
            .map(|m| crate::one_line(m, 120))
            .take(40)
            .collect(),
    )
}

/// `{ on, computers: [ { name, address, models } ], asleep: [ names ] }`
pub fn computers(work: &Work) -> Value {
    let mut c = Command::new("tailscale");
    c.args(["status", "--json"]);
    let v = run(c, Vec::new(), Duration::from_secs(10), work, 4_000_000)
        .ok()
        .and_then(|r| serde_json::from_slice::<Value>(&r.out).ok())
        .unwrap_or(Value::Null);
    if v["BackendState"] != "Running" {
        return json!({"on": false, "computers": [], "asleep": []});
    }
    let ports: Vec<u16> = std::env::var("OSMUND_AI_PORTS").map_or_else(
        |_| PORTS.to_vec(),
        |p| p.split(',').filter_map(|n| n.parse().ok()).collect(),
    );
    let (mut asked, mut asleep) = (Vec::new(), Vec::new());
    for peer in v["Peer"].as_object().into_iter().flat_map(|p| p.values()) {
        let os = peer["OS"].as_str().unwrap_or("").to_lowercase();
        if peer["UserID"] != v["Self"]["UserID"]
            || ["ios", "android", "tvos"].contains(&os.as_str())
        {
            continue;
        }
        let name = crate::one_line(peer["HostName"].as_str().unwrap_or("A computer"), 60);
        if peer["Online"] != true {
            asleep.push(name);
            continue;
        }
        let Some(ip) = peer["TailscaleIPs"][0].as_str().map(String::from) else {
            continue;
        };
        for port in &ports {
            let (name, work) = (name.clone(), work.clone());
            let address = if ip.contains(':') {
                format!("[{ip}]:{port}")
            } else {
                format!("{ip}:{port}")
            };
            // A few at a time is plenty for one person's computers
            if asked.len() < 64 {
                asked.push(thread::spawn(move || {
                    models(&address, &work)
                        .map(|m| json!({"name": name, "address": address, "models": m}))
                }));
            }
        }
    }
    let found: Vec<Value> = asked
        .into_iter()
        .filter_map(|t| t.join().ok().flatten())
        .collect();
    asleep.sort();
    json!({"on": true, "computers": found, "asleep": asleep})
}
