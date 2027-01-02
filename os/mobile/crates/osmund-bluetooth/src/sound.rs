//! Where sound can go, from PipeWire, and sending it there.

use std::process::{Command, Stdio};

use serde_json::Value;

use crate::names;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub id: u64,
    /// PipeWire's name for it
    pub node: String,
    pub label: String,
    /// The Bluetooth address, if it is one
    pub address: String,
    pub current: bool,
}

impl Output {
    /// The phone's own speakers.
    pub fn is_phone(&self) -> bool {
        self.address.is_empty() && self.label == "Phone speakers"
    }
}

/// Never waits long: a sound server that hangs must not hold up a question about pairing.
fn run(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("timeout")
        .args(["3", program])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn outputs() -> Vec<Output> {
    run("pw-dump", &["-N"])
        .and_then(|t| serde_json::from_slice(&t).ok())
        .map_or_else(Vec::new, |v| read(&v))
}

pub fn choose(id: u64) -> bool {
    run("wpctl", &["set-default", &id.to_string()]).is_some()
}

fn read(all: &Value) -> Vec<Output> {
    let all = all.as_array().map_or(&[][..], Vec::as_slice);
    let now = all
        .iter()
        .filter(|o| o["props"]["metadata.name"] == "default")
        .filter_map(|o| o["metadata"].as_array())
        .flatten()
        .find(|m| m["key"] == "default.audio.sink")
        .and_then(|m| m["value"]["name"].as_str())
        .unwrap_or("");
    all.iter()
        .filter_map(|o| {
            let p = &o["info"]["props"];
            let text = |k: &str| p[k].as_str().unwrap_or("");
            let yes = |k: &str| p[k] == true || p[k] == "true";
            // The program that makes the speakers louder stands in front of them, and isn't a place of its own
            if text("media.class") != "Audio/Sink" || yes("filter.smart") {
                return None;
            }
            let label = if yes("osmund.phone-speakers") {
                "Phone speakers".into()
            } else {
                names::device(text("node.description"))
            };
            Some(Output {
                id: o["id"].as_u64()?,
                node: text("node.name").into(),
                label,
                address: text("api.bluez5.address").into(),
                current: text("node.name") == now,
            })
        })
        .take(12)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn places_for_sound() {
        let node = |id: u64, props: Value| json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"props": props}});
        let v = json!([
            {"id": 33, "props": {"metadata.name": "default"}, "metadata": [{"key": "default.audio.sink", "value": {"name": "bluez_output.1"}}]},
            node(40, json!({"media.class": "Audio/Sink", "node.name": "osmund_limiter", "filter.smart": true})),
            node(41, json!({"media.class": "Audio/Sink", "node.name": "alsa_output.x", "osmund.phone-speakers": "true"})),
            node(42, json!({"media.class": "Audio/Sink", "node.name": "bluez_output.1", "node.description": "Bu\u{202e}ds", "api.bluez5.address": "00:00:00:00:00:01"})),
            node(43, json!({"media.class": "Audio/Source", "node.name": "mic"})),
        ]);
        let o = read(&v);
        assert_eq!(
            o.iter()
                .map(|o| (o.id, o.label.as_str(), o.current))
                .collect::<Vec<_>>(),
            [(41, "Phone speakers", false), (42, "Buds", true)]
        );
        assert!(o[0].is_phone() && !o[1].is_phone());
        assert!(read(&json!({"no": "list"})).is_empty());
    }
}
