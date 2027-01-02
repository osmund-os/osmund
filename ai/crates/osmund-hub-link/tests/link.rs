//! The service as a phone meets it: the real program, the hub's real command and the phone
//! companion's real pairing, with a made-up home, stand-in AIs and a stand-in for Tailscale.
//! Nothing outside a temporary folder and 127.0.0.1 is touched.

use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use osmund_ai_core::link::auth::{self, Envelope, Signed};
use osmund_ai_core::link::*;
use osmund_ai_core::*;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use p256::SecretKey;
use serde_json::{json, Value};

const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0123456789";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}

struct Desk {
    /// How many times the usual limits; 1 where the limits are what is tested.
    limits: u32,
    /// The port of a pretend Anthropic, where a test has one
    service: u16,
    dir: PathBuf,
    port: u16,
    server: Option<Child>,
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn script(p: PathBuf, text: &str) {
    fs::write(&p, text).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Desk {
    /// A made-up computer: two projects, two Tailscale devices, AIs that answer at once.
    fn new() -> Desk {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        // Not in /tmp: the sandbox has an empty one of its own there, and would look safer than it is
        let real_home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let dir = real_home.join(format!(".osmund-hub-link-test-{}-{n}", std::process::id()));
        for d in ["home/code/shop/src", "home/code/secret", "home/code/shop-two", "bin", "run", "home/.config/obuntu/phone", "home/.config/osmund/ai-rules",
                  "home/.claude", "home/.ssh", "home/work-account"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("home/code/shop/app.py"), "print('hi')\n").unwrap();
        let d = dir.display();
        // Tailscale: who calls is what the test wrote in `who`
        script(dir.join("bin/tailscale"), &format!(r#"#!/bin/sh
case "$1" in
  ip) cat "{d}/address" ;;
  status) echo '{{"Self":{{"UserID":42,"DNSName":"laptop.t.ts.net."}},"Peer":{{"a":{{"ID":"nPIXEL","UserID":42,"DNSName":"pixel.t.ts.net.","TailscaleIPs":["127.0.0.1"]}},"b":{{"ID":"nTABLET","UserID":42,"DNSName":"tablet.t.ts.net.","TailscaleIPs":["127.0.0.1"]}}}}}}' ;;
  whois) cat "{d}/who" ;;
esac
"#));
        fs::write(dir.join("address"), "127.0.0.1\n").unwrap();
        for (f, text) in [(".ssh/id_ed25519", "SECRET-SSH"), ("code/secret/notes", "SECRET-PROJECT"), ("work-account/.credentials.json", "SECRET-ACCOUNT"),
                          (".config/osmund/ai-rules/global.md", "SECRET-RULES"),
                          (".claude/.credentials.json", r#"{"claudeAiOauth":{"accessToken":"SECRET-TOKEN","expiresAt":9999999999999}}"#)] {
            fs::write(dir.join("home").join(f), text).unwrap();
        }
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_osmund-hub-link"), dir.join("bin/osmund-hub-link")).unwrap();
        // An AI that does what it is told: "RUN: ..." is a shell command, and its output is the answer
        let stub = r##"#!/usr/bin/env python3
import json, os, subprocess, sys, time
d = os.environ.get("STUBS") or os.environ["HOME"]
prompt = sys.stdin.read()
with open(f"{d}/calls", "a") as f:
    f.write(json.dumps({"argv": sys.argv, "prompt": prompt, "cwd": os.getcwd()}) + "\n")
print(json.dumps({"type": "system", "subtype": "init", "model": "m"}), flush=True)
if "SLEEP" in prompt:
    time.sleep(120)
answer = "Answer to: " + prompt[:60]
if "RUN: " in prompt:
    r = subprocess.run(["sh", "-c", prompt.rsplit("RUN: ", 1)[1]], capture_output=True, text=True)
    answer = f"exit {r.returncode}\n{r.stdout}{r.stderr}"
elif "acceptEdits" in sys.argv:
    open("app.py", "a").write("# changed\n")
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer,
                  "usage": {"input_tokens": 10, "output_tokens": 5}}), flush=True)
"##;
        script(dir.join("bin/claude"), stub);
        script(dir.join("bin/obuntu-ai-usage"), "#!/bin/sh\necho '{\"signin_fp\":[1],\"providers\":[{\"id\":\"claude-sub\",\"short\":\"Claude\",\"paid\":true,\"remaining_pct\":80,\"notes\":[\"/home/x/.claude\"],\"signed_in\":true}]}'\n");
        script(dir.join("bin/obuntu-ai"), &format!("#!/bin/sh\nexec python3 '{}/ai/hub/bin/obuntu-ai' \"$@\"\n", repo().display()));
        // The companion for real, except that the login password is "right horse"
        script(dir.join("bin/obuntu-phone"), &format!(r#"#!/usr/bin/env python3
import runpy, sys
sys.path.insert(0, "{0}/lib/obuntu")
from companion import core
core.pam_verify = lambda user, pw: bytes(pw) == b"right horse"
sys.argv[0] = "{0}/bin/obuntu-phone"
runpy.run_path(sys.argv[0], run_name="__main__")
"#, repo().join("os/linux/overlay/usr/local").display()));
        let prov = |id: &str, kind: &str| json!({"id": id, "kind": kind, "ready": true, "signed_in": true, "installed": true,
            "configured": true, "policy_allowed": true, "model": "sonnet", "models": []});
        fs::write(dir.join("state.json"), json!({
            "providers": [prov("claude-sub", "subscription"), prov("ollama", "local")], "policy": {"mode": "hybrid"}, "routes": {},
            "models": {"claude-sub": [{"id": "opus", "label": "Opus"}], "ollama": [{"id": "qwen3:8b"}]},
            "usage": {"providers": [{"id": "claude-sub", "remaining_pct": 80, "signed_in": true, "available": true, "windows": []}]}
        }).to_string()).unwrap();
        let key = auth::new_key().unwrap().to_pkcs8_pem(LineEnding::LF).unwrap();
        fs::write(dir.join("home/.config/obuntu/phone/identity.pem"), key.as_bytes()).unwrap();
        fs::write(dir.join("home/.config/obuntu/phone/phone.json"), r#"{"enabled": true}"#).unwrap();
        fs::write(dir.join("home/.config/osmund/hub-link.json"), r#"{"enabled": true}"#).unwrap();
        // Below the range the system hands out, and apart for each test of each run
        let port = 11000 + (std::process::id() % 800) as u16 * 20 + n as u16;
        let desk = Desk { limits: 100, service: 9, dir, port, server: None };
        desk.calls_from("nPIXEL");
        desk
    }

    fn started() -> Desk {
        let mut d = Desk::new();
        d.start();
        d
    }

    fn command(&self, bin: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut c = Command::new(bin);
        c.env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.dir.join("bin").display()))
            .env("HOME", self.dir.join("home"))
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("STUBS", &self.dir)
            .env("OBUNTU_LIB", repo().join("os/linux/overlay/usr/local/lib/obuntu"))
            .env("OSMUND_TESTING", "1")
            .env("OSMUND_HUB_LINK_UPSTREAM", format!("http://127.0.0.1:{}", self.service))
            .env("OSMUND_HUB_LINK_LIMITS", self.limits.to_string())
            .env("PYTHONPYCACHEPREFIX", concat!(env!("CARGO_TARGET_TMPDIR"), "/pycache"))
            .env("OSMUND_HUB_LINK_PORT", self.port.to_string())
            .env("OSMUND_HUB_LINK_NO_SYSTEMD", "1")
            .env("OBUNTU_AI_TASKS_STATE", self.dir.join("state.json"))
            .envs([("OBUNTU_AI_TASKS_SCOPE", "0"), ("OBUNTU_AI_TASKS_POLL", "0.2"), ("OBUNTU_AI_TASKS_NOTIFY", "0"),
                   ("OBUNTU_S1_OFF", "1"), ("GIT_CONFIG_NOSYSTEM", "1")]);
        c
    }

    fn start(&mut self) {
        self.server = Some(
            self.command(env!("CARGO_BIN_EXE_osmund-hub-link")).arg("serve").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap(),
        );
        wait("the service", || TcpStream::connect((HERE, self.port)).is_ok());
    }

    fn stop(&mut self) {
        if let Some(mut s) = self.server.take() {
            let _ = s.kill();
            let _ = s.wait();
        }
    }

    fn link(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_osmund-hub-link")).args(args).output().unwrap()
    }
    fn set(&self, args: &[&str]) {
        let o = self.link(args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    /// What someone at the desk gets from the hub's own command.
    fn hub(&self, args: &[&str]) -> Value {
        let o = self.command(self.dir.join("bin/obuntu-ai")).args(args).output().unwrap();
        serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&o.stderr)))
    }

    fn calls_from(&self, node: &str) {
        self.who(42, node, "");
    }
    fn who(&self, user: u32, node: &str, tags: &str) {
        let t = self.dir.join("who.new");
        fs::write(&t, format!(r#"{{"Node":{{"StableID":"{node}"{tags}}},"UserProfile":{{"ID":{user}}}}}"#)).unwrap();
        fs::rename(t, self.dir.join("who")).unwrap();
    }

    fn project(&self, name: &str) -> String {
        self.dir.join("home/code").join(name).canonicalize().unwrap().display().to_string()
    }

    fn devices_file(&self) -> PathBuf {
        self.dir.join("home/.config/obuntu/phone/devices.json")
    }

    /// A phone that was paired before, without the walk through pairing.
    fn phone(&self, id: &str, name: &str, device: &str) -> Client {
        let key = auth::new_key().unwrap();
        let f = self.devices_file();
        let mut v: Value = fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({"devices": []}));
        v["devices"].as_array_mut().unwrap().push(json!({"id": id, "name": name, "pub": auth::b64u(&auth::public_raw(&key)), "added": "", "last_seen": ""}));
        fs::write(f, v.to_string()).unwrap();
        self.set(&["phone", id, "device", device]);
        self.set(&["phone", id, "on"]);
        self.client(id, &key)
    }

    fn client(&self, id: &str, key: &SecretKey) -> Client {
        Client::new(self.pairing(id, key)).unwrap()
    }
    fn pairing(&self, id: &str, key: &SecretKey) -> Pairing {
        use p256::pkcs8::DecodePrivateKey;
        let pem = fs::read_to_string(self.dir.join("home/.config/obuntu/phone/identity.pem")).unwrap();
        let desk = auth::public_raw(&SecretKey::from_pkcs8_pem(&pem).unwrap());
        serde_json::from_value(json!({"address": HERE, "port": self.port, "name": "x", "device": id,
            "desktop_key": auth::b64u(&desk), "secret": auth::b64u(&key.to_bytes())})).unwrap()
    }

    /// The usual phone: one project, private copies.
    fn pixel(&self) -> Client {
        let c = self.phone(PIXEL, "Pixel", "pixel");
        self.set(&["phone", PIXEL, "add", &self.project("shop")]);
        self.set(&["phone", PIXEL, "level", "sandbox"]);
        c
    }

    fn finished(&self, c: &Client, id: &str) -> Thread {
        let mut t = Thread::default();
        wait("the thread to end", || {
            t = c.show(id, 0).unwrap();
            ["done", "failed", "stopped"].contains(&t.summary.status.as_str())
        });
        t
    }

    fn sent_to_ai(&self) -> String {
        let mut all = fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        for t in fs::read_dir(self.threads()).into_iter().flatten().flatten() {
            all += &fs::read_to_string(t.path().join("box/home/calls")).unwrap_or_default();
        }
        all
    }

    fn threads(&self) -> PathBuf {
        self.dir.join("home/.local/state/obuntu/ai-tasks")
    }

    /// Has the phone's AI run a command in a new thread, and gives back what came out.
    fn attack(&self, c: &Client, shell: &str) -> String {
        let id = c.new_thread(new(&format!("RUN: {shell}"), &self.project("shop"))).unwrap().id;
        self.answer(c, &id)
    }

    fn answer(&self, c: &Client, id: &str) -> String {
        let t = self.finished(c, id);
        t.events.iter().rev().find(|e| e.kind == EventKind::Assistant).map(|e| e.text.clone()).unwrap_or_else(|| panic!("{:?}", t.summary.reason))
    }
}

const PIXEL: &str = "00000000000000aa";
const TABLET: &str = "00000000000000bb";

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(40);
    while !f() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[track_caller]
fn code<T>(r: Result<T, LinkError>) -> Code {
    match r {
        Ok(_) => panic!("this should have been refused"),
        Err(e) => e.code,
    }
}

fn new(prompt: &str, project: &str) -> NewReq {
    NewReq { prompt: prompt.into(), project: project.into(), ..Default::default() }
}
/// Look, then apply what was seen.
fn apply(c: &Client, id: &str) -> Result<Value, LinkError> {
    let seen = c.diff(id)?.id;
    c.call(&Request::Apply { id: id.into(), seen })
}
fn msg(id: &str, prompt: &str) -> MessageReq {
    MessageReq { id: id.into(), prompt: prompt.into(), ..Default::default() }
}

// ---- pairing --------------------------------------------------------------------------------

#[test]
fn pairing_switching_on_and_removing() {
    let d = Desk::started();
    assert_eq!(code(Pairer::begin(PairLink::parse(&format!("https://127.0.0.1:1/pair#t={0}&k={0}", "a".repeat(22))).unwrap(), d.port).map(|_| ())),
               Code::Unpaired, "no code is showing");
    // What `obuntu-phone pair` does, without its own server running
    let made = Command::new("python3")
        .args(["-c", "import sys; sys.path.insert(0, sys.argv[1]); from companion import core as c; print(c.new_pairing()[0], c.fingerprint(c.pub_raw(c.load_or_create_key(c.config_dir()/'identity.pem'))))"])
        .arg(repo().join("os/linux/overlay/usr/local/lib/obuntu"))
        .env("HOME", d.dir.join("home")).env("XDG_RUNTIME_DIR", d.dir.join("run")).env_remove("XDG_CONFIG_HOME")
        .env("PYTHONDONTWRITEBYTECODE", "1").output().unwrap();
    let made = String::from_utf8(made.stdout).unwrap();
    let (token, fp) = made.trim().split_once(' ').expect("the companion's Python, with python3-cryptography");
    let link = |t: &str, k: &str| PairLink::parse(&format!("https://127.0.0.1:47800/pair#t={t}&k={k}")).unwrap();

    assert_eq!(code(Pairer::begin(link(token, &"x".repeat(22)), d.port).map(|_| ())), Code::Unpaired, "another computer's key");
    d.who(7, "nPIXEL", "");
    assert_eq!(code(Pairer::begin(link(token, fp), d.port).map(|_| ())), Code::Offline, "someone else's account");
    d.calls_from("nPIXEL");
    assert_eq!(code(Pairer::begin(link(&"b".repeat(22), fp), d.port).unwrap().finish("P", "right horse")), Code::Unpaired, "another code");

    let p = Pairer::begin(link(token, fp), d.port).unwrap();
    assert!(!p.user().is_empty());
    assert_eq!(code(p.finish("Pixel", "wrong horse")), Code::WrongPassword);
    let c = p.finish("Pixel <b>6</b>\n", "right horse").unwrap();
    assert_eq!(code(p.finish("Again", "right horse")), Code::Unpaired, "a code is good once");

    // Kept and read again, by its owner only
    let f = d.dir.join("phone/hub-link.json");
    c.pairing().save(&f).unwrap();
    assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    let c = Client::new(Pairing::load(&f).unwrap()).unwrap();
    let id = c.pairing().device.clone();

    let e = c.hello().unwrap_err();
    assert_eq!(e.code, Code::NotAllowed, "paired is not switched on");
    assert!(!fs::read_to_string(d.dir.join("home/.config/osmund/hub-link.json")).unwrap().contains("right horse"));
    d.set(&["phone", &id, "on"]);
    let h = c.hello().unwrap();
    assert_eq!(h.permissions, Permissions::default());
    assert_eq!((h.permissions.level, h.permissions.projects.len()), (Level::Read, 0));
    assert_eq!(c.list(false).unwrap(), vec![]);

    // Off is off at once, without waiting for the service to stop
    d.set(&["off"]);
    assert_eq!(code(c.hello()), Code::Offline);
    d.set(&["on"]);
    c.hello().unwrap();

    // The companion's own remove
    let out = d.command(d.dir.join("bin/obuntu-phone")).args(["remove", &id]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(code(c.hello()), Code::Revoked);
}

// ---- the same answers -------------------------------------------------------------------------

#[test]
fn the_phone_and_the_command_say_the_same() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let up = c.attach("a shot.png", "picture", PNG).unwrap();
    let picked = c.attach("", "text", "let x = 1;".as_bytes()).unwrap();
    let id = c.new_thread(NewReq {
        title: "A title".into(), group: "Release".into(), attachments: vec![up, picked], client_id: "one".into(),
        route: Route { provider: Some("claude-sub".into()), model: Some("opus".into()), effort: Some("high".into()), account: None },
        ..new("do it", &d.project("shop"))
    }).unwrap().id;
    let t = d.finished(&c, &id);
    assert_eq!((t.summary.title.as_str(), t.summary.effort.as_str(), t.summary.group.as_str()), ("A title", "high", "Release"));
    let first = &t.events[0];
    assert_eq!(first.client_id(), "one");
    assert_eq!(first.attachments().iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["picture", "text"]);
    assert_eq!(first.attachments()[1].text, "let x = 1;");
    assert!(d.sent_to_ai().contains("let x = 1;") && d.sent_to_ai().contains("a shot.png"));
    let (meta, bytes) = c.attachment(&id, &first.attachments()[0].id).unwrap();
    assert_eq!((meta.name.as_str(), bytes.as_slice()), ("a shot.png", PNG));

    d.hub(&["threads", "rules", "--global", "--set", "Be brief.", "--json"]);
    d.hub(&["threads", "rules", "--group", "Release", "--set", "No pushing.", "--json"]);
    c.call(&Request::RulesSet { scope: "thread".into(), target: id.clone(), text: "Mine.".into() }).unwrap();
    let kid = c.delegate(DelegateReq { id: id.clone(), prompt: "a part".into(), ..Default::default() }).unwrap().id;
    d.finished(&c, &kid);
    d.finished(&c, &id);
    let seen = |args: &[&str]| d.hub(args);
    fn same<T: serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(ours: T, theirs: Value) {
        assert_eq!(ours, serde_json::from_value::<T>(theirs).unwrap());
    }
    same(c.list(false).unwrap(), seen(&["threads", "list", "--json"]));
    same(c.show(&id, 0).unwrap(), seen(&["threads", "show", &id, "--json"]));
    same(c.show(&kid, 3).unwrap(), seen(&["threads", "show", &kid, "--after", "3", "--json"]));
    same(c.providers().unwrap(), seen(&["threads", "providers", "--walled", "--json"]));
    same(c.models().unwrap(), seen(&["threads", "models", "--walled", "--json"]));
    same(c.accounts().unwrap(), seen(&["accounts", "--json"]));
    same(c.rules("thread", &kid).unwrap(), seen(&["threads", "rules", &kid, "--json"]));
    same(c.diff(&id).unwrap(), seen(&["threads", "diff", &id, "--json"]));
    same(c.call(&Request::Groups).unwrap(), seen(&["threads", "groups", "--json"]));
    assert_eq!(c.rules("thread", &kid).unwrap().iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Be brief.", "No pushing.", "Mine."]);
    assert!(c.models().unwrap()[0].local, "this computer's own models come first");
    assert_eq!(c.usage().unwrap()[0].label, "Claude");
    assert!(!c.call(&Request::Usage).unwrap().to_string().contains("/home/x"));
    assert!(!c.call(&Request::Show { id: id.clone(), after: 0 }).unwrap().to_string().contains("ai-tasks"), "no paths of the hub's own");
}

#[test]
fn the_other_verbs() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let id = c.new_thread(new("do it", &d.project("shop"))).unwrap().id;
    let kid = c.delegate(DelegateReq { id: id.clone(), prompt: "a part".into(), ..Default::default() }).unwrap().id;
    d.finished(&c, &kid);
    d.finished(&c, &id);
    c.call(&Request::Rename { id: id.clone(), title: "--json -x\n\x1b[2J".into() }).unwrap();
    assert_eq!(c.show(&id, 0).unwrap().summary.title, "--json -x [2J");
    c.call(&Request::Group { id: id.clone(), name: "--all".into() }).unwrap();
    assert_eq!(c.show(&id, 0).unwrap().summary.group, "--all");
    assert_eq!(c.diff(&id).unwrap().files.len(), 1);
    apply(&c, &id).unwrap();
    assert!(fs::read_to_string(d.dir.join("home/code/shop/app.py")).unwrap().contains("# changed"));
    c.call(&Request::Discard { id: kid.clone() }).unwrap();
    c.call(&Request::Settle { id: id.clone(), force: false }).unwrap();
    assert!(c.list(false).unwrap().is_empty());
    assert_eq!(c.list(true).unwrap().len(), 2);
    c.call(&Request::Delete { id: id.clone() }).unwrap();
    assert_eq!(code(c.show(&id, 0)), Code::NotFound);
    assert_eq!(code(c.call(&Request::Send(msg(&id, "x")))), Code::NotFound);
}

// ---- what a phone may do -----------------------------------------------------------------------

#[test]
fn a_phone_stays_inside_what_it_was_given() {
    let d = Desk::started();
    let c = d.phone(PIXEL, "Pixel", "pixel");
    let (shop, secret) = (d.project("shop"), d.project("secret"));
    let hidden = d.hub(&["threads", "new", "--project", &secret, "--prompt", "hidden", "--json"])["id"].as_str().unwrap().to_string();
    assert!(c.list(true).unwrap().is_empty(), "nothing until a project is named");
    d.set(&["phone", PIXEL, "add", &shop]);
    std::os::unix::fs::symlink(&secret, format!("{shop}/way-out")).unwrap();
    assert_eq!(c.projects().unwrap(), vec![Project { path: shop.clone(), name: "shop".into() }]);

    for p in [&secret, "/", "", "/etc", "shop", "~/code/secret", "--direct", &format!("{shop}/../secret"), &format!("{shop}/way-out"),
              &format!("{shop}-two"), &format!("{shop}/src/../../secret"), &format!("{shop}\0/x"), &format!("{shop}/none")] {
        assert_eq!(code(c.new_thread(new("x", p))), Code::NotAllowed, "{p:?}");
    }
    for id in [&hidden, &hidden[..10], "", "../x", "--all", "a b", &"x".repeat(5000)] {
        assert_eq!(code(c.show(id, 0)), Code::NotFound, "{id:?}");
        assert_eq!(code(c.call(&Request::Cancel { id: id.into(), children: true })), Code::NotFound);
        assert_eq!(code(c.call(&Request::Delete { id: id.into() })), Code::NotFound);
        assert_eq!(code(c.attachment(id, "a000000000000")), Code::NotFound);
        assert_eq!(code(c.rules("thread", id)), Code::NotFound);
    }
}

#[test]
fn levels_and_waiting_threads() {
    let d = Desk::started();
    let c = d.phone(PIXEL, "Pixel", "pixel");
    let shop = d.project("shop");
    d.set(&["phone", PIXEL, "add", &shop]);
    // Read only: a thread in plan mode, in a copy; nothing that does more
    assert_eq!(code(c.new_thread(NewReq { level: Some(Level::Sandbox), ..new("x", &shop) })), Code::NotAllowed);
    let id = c.new_thread(new("look", &format!("{shop}/src/.."))).unwrap().id;
    let t = d.finished(&c, &id);
    assert_eq!((t.summary.mode.as_str(), t.summary.sandbox.is_isolated()), ("plan", true));
    assert!(!fs::read_to_string(format!("{shop}/app.py")).unwrap().contains("changed"));
    let desks = d.hub(&["threads", "new", "--project", &shop, "--sandbox", "--prompt", "work", "--json"])["id"].as_str().unwrap().to_string();
    let waiting = d.finished(&c, &desks).summary;
    assert!(waiting.needs_user.on, "changes to look at");
    assert_eq!(code(c.call(&Request::Send(msg(&desks, "more")))), Code::NotAllowed, "that thread may do more than this phone");

    d.set(&["phone", PIXEL, "level", "sandbox"]);
    for r in [Request::Send(msg(&desks, "more")), Request::Retry { id: desks.clone() }, Request::Delete { id: desks.clone() },
              Request::Settle { id: desks.clone(), force: false }, Request::Settle { id: desks.clone(), force: true },
              Request::Apply { id: desks.clone(), seen: "".into() }, Request::Discard { id: desks.clone() },
              Request::Switch { id: desks.clone(), route: Route::auto() },
              Request::Delegate(DelegateReq { id: desks.clone(), prompt: "x".into(), ..Default::default() }),
              Request::RulesSet { scope: "global".into(), target: "".into(), text: "x".into() },
              Request::RulesSet { scope: "thread".into(), target: desks.clone(), text: "x".into() }] {
        assert_eq!(code(c.call(&r)), Code::NotAllowed, "{r:?}");
    }
    assert_eq!(code(c.new_thread(NewReq { level: Some(Level::Direct), ..new("x", &shop) })), Code::NotAllowed);
    let direct = d.hub(&["threads", "new", "--project", &shop, "--direct", "--mode", "plan", "--prompt", "y", "--json"])["id"].as_str().unwrap().to_string();
    d.finished(&c, &direct);
    assert_eq!(code(c.call(&Request::Send(msg(&direct, "x")))), Code::NotAllowed, "in the folder itself, read-only isn't relied on");
    d.set(&["phone", PIXEL, "answer", "on"]);
    c.call(&Request::Discard { id: desks.clone() }).unwrap();
}

#[test]
fn odd_words_and_no_project() {
    let d = Desk::started();
    let c = d.pixel();
    let shop = d.project("shop");
    let id = c.new_thread(new("look", &shop)).unwrap().id;
    d.finished(&c, &id);
    d.set(&["phone", PIXEL, "answer", "on"]);
    assert_eq!(code(c.call(&Request::Switch { id: id.clone(), route: Route { model: Some("--direct".into()), ..Default::default() } })), Code::BadRequest);
    assert_eq!(code(c.new_thread(NewReq { client_id: "../x".into(), ..new("x", &shop) })), Code::Failed);
    assert_eq!(code(c.new_thread(NewReq { tier: "a b".into(), ..new("x", &shop) })), Code::BadRequest);
    let odd = "$(touch /tmp/owned) `id` --direct; <img src=x> \u{202e}";
    let id = c.new_thread(NewReq { title: odd.into(), ..new(odd, &shop) }).unwrap().id;
    let t = d.finished(&c, &id);
    assert!(t.summary.title.starts_with("$(touch"), "{}", t.summary.title);
    assert_eq!(t.events[0].text, odd.trim());

    // No project at all is its own permission
    d.set(&["phone", PIXEL, "no-project", "on"]);
    let id = c.new_thread(new("a fresh start", "")).unwrap().id;
    let t = d.finished(&c, &id);
    assert!(t.summary.project.contains("AI Threads") && t.summary.sandbox.is_isolated());
    assert_eq!(fs::read_dir(&t.summary.project).unwrap().count(), 0, "nothing goes there before somebody applies it");
    d.set(&["phone", PIXEL, "no-project", "off"]);
    assert_eq!(code(c.show(&id, 0)), Code::NotFound);
    for bad in ["/", "/home", d.dir.join("home").to_str().unwrap(), d.dir.join("home/.config").to_str().unwrap(), "/none"] {
        assert!(!d.link(&["phone", PIXEL, "add", bad]).status.success(), "{bad}");
    }
}

// ---- keys -------------------------------------------------------------------------------------

#[test]
fn keys_that_are_wrong_copied_or_taken_back() {
    let d = Desk::started();
    let c = d.pixel();
    c.hello().unwrap();
    assert_eq!(code(d.client(PIXEL, &auth::new_key().unwrap()).hello()), Code::Unpaired, "another key");
    assert_eq!(code(d.client("00000000000000ff", &auth::new_key().unwrap()).hello()), Code::Unpaired);

    // An answer that isn't from this computer
    let mut other = serde_json::to_value(d.pairing(PIXEL, &auth::new_key().unwrap())).unwrap();
    other["desktop_key"] = auth::b64u(&auth::public_raw(&auth::new_key().unwrap())).into();
    assert_eq!(code(Client::new(serde_json::from_value(other).unwrap()).unwrap().hello()), Code::Other);

    d.phone(TABLET, "Tablet", "tablet").hello().unwrap_err();
    d.calls_from("nTABLET");
    assert_eq!(code(c.hello()), Code::NotAllowed, "the right key from another device");
    d.calls_from("nSTRANGER");
    assert_eq!(code(c.hello()), Code::Unpaired);
    d.who(7, "nPIXEL", "");
    assert_eq!(code(c.hello()), Code::Offline, "someone else's account gets no word");
    d.who(42, "nPIXEL", r#","Tags":["tag:server"]"#);
    assert_eq!(code(c.hello()), Code::Offline);
    // ... and isn't listened to
    let mut s = TcpStream::connect((HERE, d.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert_eq!(s.read(&mut [0; 8]).unwrap_or(0), 0, "closed before we sent anything");

    d.calls_from("nPIXEL");
    let mut w = c.watch(None).unwrap();
    assert!(matches!(w.next(), Some(Ok(WatchItem::Cursor(_)))));
    let mut v: Value = serde_json::from_slice(&fs::read(d.devices_file()).unwrap()).unwrap();
    v["devices"].as_array_mut().unwrap().retain(|x| x["id"] != PIXEL);
    fs::write(d.devices_file(), v.to_string()).unwrap();
    let t = Instant::now();
    assert!(w.find(|i| i.is_err()).is_some());
    assert!(t.elapsed() < Duration::from_secs(3), "removing a phone ends what it has open");
    assert_eq!(code(c.hello()), Code::Revoked);
    let log = String::from_utf8(d.link(&["log"]).stdout).unwrap();
    assert!(log.contains("wrong key") && log.contains("another device"), "{log}");
}

fn exchange(d: &Desk, frame: &[u8]) -> Option<Value> {
    let mut s = TcpStream::connect((HERE, d.port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    auth::write_frame(&mut s, frame).ok()?;
    let a: Signed = serde_json::from_slice(&auth::read_frame(&mut s, MAX_ANSWER).ok()?).ok()?;
    serde_json::from_str(&a.body).ok()
}

#[test]
fn requests_count_once_and_not_after_a_restart() {
    let mut d = Desk::new();
    let key = auth::new_key().unwrap();
    d.phone(PIXEL, "Pixel", "pixel");
    let mut v: Value = serde_json::from_slice(&fs::read(d.devices_file()).unwrap()).unwrap();
    v["devices"][0]["pub"] = auth::b64u(&auth::public_raw(&key)).into();
    fs::write(d.devices_file(), v.to_string()).unwrap();
    d.start();
    let hello = r#"{"op":"hello"}"#;
    let first = exchange(&d, &serde_json::to_vec(&Envelope::sign(&key, PIXEL, "", auth::now(), hello.into()).unwrap()).unwrap()).unwrap();
    assert_eq!(first["code"], "stale");
    let epoch = first["epoch"].as_str().unwrap().to_string();
    let good = serde_json::to_vec(&Envelope::sign(&key, PIXEL, &epoch, auth::now(), hello.into()).unwrap()).unwrap();
    assert_eq!(exchange(&d, &good).unwrap()["ok"], true);
    assert_eq!(exchange(&d, &good).unwrap()["code"], "stale", "the same one again");
    let old = Envelope::sign(&key, PIXEL, &epoch, auth::now() - 120, hello.into()).unwrap();
    assert_eq!(exchange(&d, &serde_json::to_vec(&old).unwrap()).unwrap()["code"], "stale");
    let mut changed = Envelope::sign(&key, PIXEL, &epoch, auth::now(), hello.into()).unwrap();
    changed.body = r#"{"op":"list"}"#.into();
    assert_eq!(exchange(&d, &serde_json::to_vec(&changed).unwrap()).unwrap()["code"], "unpaired");
    let odd = Envelope::sign(&key, PIXEL, &epoch, auth::now(), r#"{"op":"shell"}"#.into()).unwrap();
    assert_eq!(exchange(&d, &serde_json::to_vec(&odd).unwrap()).unwrap()["code"], "bad_request");

    let c = d.client(PIXEL, &key);
    c.hello().unwrap();
    let before = serde_json::to_vec(&Envelope::sign(&key, PIXEL, &epoch, auth::now(), hello.into()).unwrap()).unwrap();
    d.stop();
    assert_eq!(code(c.hello()), Code::Offline);
    d.start();
    assert_eq!(exchange(&d, &before).unwrap()["code"], "stale", "signed before the restart, never used");
    c.hello().unwrap();
}

#[test]
fn nonsense_and_too_much() {
    let mut d = Desk::new();
    d.limits = 1;
    d.start();
    let c = d.pixel();
    for junk in [&b""[..], b"{}", b"null", b"[1]", b"\xff\xfe", b"{\"device\":1}", b"GET / HTTP/1.1\r\n\r\n"] {
        assert_eq!(exchange(&d, junk), None);
    }
    let mut s = TcpStream::connect((HERE, d.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = s.write_all(&[0xff; 64]);
    assert_eq!(s.read(&mut [0; 8]).unwrap_or(0), 0, "four gigabytes aren't waited for");
    assert_eq!(code(c.call(&Request::Send(msg("x", &"y".repeat(MAX_REQUEST))))), Code::TooBig);

    // One that never finishes its sentence is cut off, and others get in meanwhile
    let mut slow = TcpStream::connect((HERE, d.port)).unwrap();
    slow.set_read_timeout(Some(Duration::from_secs(25))).unwrap();
    let t = Instant::now();
    slow.write_all(&[0, 0, 1]).unwrap();
    c.hello().unwrap();
    assert_eq!(slow.read(&mut [0; 8]).unwrap_or(0), 0);
    assert!(t.elapsed() < Duration::from_secs(20));

    let said: Vec<Code> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..3).map(|_| s.spawn(|| (0..40).filter_map(|_| c.hello().err()).map(|e| e.code).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    assert!(!said.is_empty() && said.iter().all(|c| *c == Code::Limited), "{said:?}");
}

// ---- watching -----------------------------------------------------------------------------------

#[test]
fn two_phones_a_cut_line_and_nothing_missed() {
    let d = Desk::started();
    let pixel = d.pixel();
    let tablet = d.phone(TABLET, "Tablet", "tablet");
    d.set(&["phone", TABLET, "add", &d.project("secret")]);
    let shop = d.project("shop");
    let a = pixel.new_thread(new("first", &shop)).unwrap().id;
    d.finished(&pixel, &a);

    let mut w = pixel.watch(None).unwrap();
    let Some(Ok(WatchItem::Cursor(cur))) = w.next() else { panic!("the cursor comes first") };
    assert_eq!(cur.keys().collect::<Vec<_>>(), [&a]);
    d.calls_from("nTABLET");
    let mut other = tablet.watch(None).unwrap();
    assert_eq!(other.next().unwrap().unwrap(), WatchItem::Cursor(Cursor::new()), "the tablet has another project");
    d.calls_from("nPIXEL");

    let b = pixel.new_thread(new("second", &shop)).unwrap().id;
    let mut got = Vec::new();
    while !got.iter().any(|e: &WatchLine| e.thread_id == b && e.event.kind == EventKind::Assistant) {
        if let WatchItem::Event(e) = w.next().unwrap().unwrap() {
            got.push(e);
        }
    }
    d.finished(&pixel, &b);

    // The line is cut; things go on without us
    (w.stopper().unwrap())();
    while let Some(Ok(WatchItem::Event(e))) = w.next() {
        got.push(e);
    }
    let cur = w.cursor().clone();
    let gone = a;
    pixel.call(&Request::Archive { id: gone.clone(), on: true }).unwrap();
    d.set(&["phone", PIXEL, "answer", "on"]);
    pixel.call(&Request::Discard { id: gone.clone() }).unwrap();
    pixel.call(&Request::Delete { id: gone.clone() }).unwrap();
    let n = pixel.new_thread(new("third", &shop)).unwrap().id;
    d.finished(&pixel, &n);

    let mut w = pixel.watch(Some(cur)).unwrap();
    let (mut deleted, mut third) = (false, Vec::new());
    while !(deleted && third.len() as u64 >= pixel.show(&n, 0).unwrap().summary.last_seq) {
        match w.next().unwrap().unwrap() {
            WatchItem::Event(e) if e.is_deleted() => deleted = e.thread_id == gone,
            WatchItem::Event(e) if e.thread_id == n => third.push(e.event.seq),
            WatchItem::Event(e) => got.push(e),
            _ => {}
        }
    }
    assert_eq!(third, (1..=third.len() as u64).collect::<Vec<_>>(), "all of the new thread, in order, once");
    let b_events: Vec<u64> = got.iter().filter(|e| e.thread_id == b).map(|e| e.event.seq).collect();
    assert_eq!(b_events, (1..=pixel.show(&b, 0).unwrap().summary.last_seq).collect::<Vec<_>>(), "nothing twice over the cut");

    // The tablet heard none of it, and hears its own
    let s = d.hub(&["threads", "new", "--project", &d.project("secret"), "--prompt", "for the tablet", "--json"])["id"].as_str().unwrap().to_string();
    loop {
        if let WatchItem::Event(e) = other.next().unwrap().unwrap() {
            assert_eq!(e.thread_id, s);
            break;
        }
    }
    // A cursor that names a thread it may not see learns only that it isn't there
    d.calls_from("nTABLET");
    let mut peek = tablet.watch(Some(Cursor::from([(b.clone(), 1)]))).unwrap();
    assert!(matches!(peek.next(), Some(Ok(WatchItem::Cursor(c))) if !c.contains_key(&b)));
    assert!(matches!(peek.next(), Some(Ok(WatchItem::Event(e))) if e.thread_id == b && e.is_deleted() && e.event.text == "deleted"));
}

// ---- files and sending again -------------------------------------------------------------------

#[test]
fn uploads() {
    let d = Desk::started();
    let c = d.pixel();
    let shop = d.project("shop");
    let id = {
        let ups: Vec<String> = ["../../../home/.config/osmund/hub-link.json", "..", "--help\n.md", ".bashrc"]
            .iter().map(|n| c.attach(n, "file", b"some words").unwrap()).collect();
        c.new_thread(NewReq { attachments: ups, ..new("look", &shop) }).unwrap().id
    };
    let t = d.finished(&c, &id);
    assert_eq!(t.events[0].attachments().iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["hub-link.json", "attachment", "--help.md", "bashrc"]);
    assert!(fs::read_to_string(d.dir.join("home/.config/osmund/hub-link.json")).unwrap().contains(PIXEL), "untouched");
    let left = d.dir.join("home/.local/state/osmund/hub-link/uploads").join(PIXEL);
    assert_eq!(fs::read_dir(&left).unwrap().count(), 0, "gone once they are sent");

    let exe = c.attach("x.png", "picture", b"\x7fELF\0\0\0\0").unwrap();
    assert_eq!(code(c.new_thread(NewReq { attachments: vec![exe.clone()], ..new("x", &shop) })), Code::Failed);
    for bad in ["../../x", "f000", "", "/etc"] {
        assert!(c.new_thread(NewReq { attachments: vec![bad.into()], ..new("x", &shop) }).is_err(), "{bad}");
    }
    let ask = |kind: &str, size: u64, sha: &str| c.call(&Request::Attach(AttachReq { name: "a".into(), kind: kind.into(), size, sha256: sha.into() }));
    let sum = auth::sha256_hex(b"abc");
    assert_eq!(code(ask("file", MAX_ATTACHMENT + 1, &sum)), Code::TooBig);
    assert_eq!(code(ask("text", 70_000, &sum)), Code::TooBig);
    assert_eq!(code(ask("program", 3, &sum)), Code::BadRequest);
    assert_eq!(code(ask("file", 0, &sum)), Code::BadRequest);
    ask("file", 3, &sum).unwrap();      // ... and never sends the bytes
    wait("the half upload to go", || fs::read_dir(&left).unwrap().count() == 1);

    // Another phone can't send what this one uploaded
    let tablet = d.phone(TABLET, "Tablet", "tablet");
    d.set(&["phone", TABLET, "add", &shop]);
    d.calls_from("nTABLET");
    assert_eq!(tablet.list(true).unwrap().iter().find(|t| t.id == id).unwrap().origin, "", "nor learn which phone started a thread");
    assert_eq!(code(tablet.new_thread(NewReq { attachments: vec![exe], ..new("x", &shop) })), Code::NotFound);
    assert_eq!(code(tablet.attachment(&id, "a000000000000")), Code::NotFound);
}

#[test]
fn a_message_sent_again_is_one_message() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let ids: Vec<String> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..4).map(|_| s.spawn(|| c.new_thread(NewReq { client_id: "n1".into(), ..new("SLEEP please", &shop) }).unwrap().id)).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|i| *i == ids[0]));
    assert_eq!(c.list(true).unwrap().len(), 1);
    let id = &ids[0];
    wait("it to run", || c.show(id, 0).unwrap().summary.status == "running");
    assert_eq!(code(c.call(&Request::Send(msg(id, "now")))), Code::Busy);
    for _ in 0..3 {
        c.call(&Request::Queue(MessageReq { client_id: "q1".into(), ..msg(id, "and then this") })).unwrap();
    }
    c.call(&Request::Steer(MessageReq { client_id: "s1".into(), ..msg(id, "stop that, do this") })).unwrap();
    let t = d.finished(&c, id);
    let users: Vec<&str> = t.events.iter().filter(|e| e.kind == EventKind::User).map(Event::client_id).collect();
    assert_eq!(users, ["n1", "q1", "s1"]);
    let again = c.new_thread(new("SLEEP again", &shop)).unwrap().id;
    wait("it to run", || c.show(&again, 0).unwrap().summary.status == "running");
    c.call(&Request::Cancel { id: again.clone(), children: true }).unwrap();
    assert!(c.show(&again, 0).unwrap().summary.cancelled);
}

// ---- on and off ---------------------------------------------------------------------------------

#[test]
fn off_means_off() {
    let d = Desk::new();
    assert!(d.link(&["allowed"]).status.success());
    d.set(&["off"]);
    assert!(!d.link(&["allowed"]).status.success());
    assert!(!d.link(&["serve"]).status.success());
    d.set(&["on"]);
    fs::write(d.dir.join("home/.config/obuntu/phone/phone.json"), r#"{"enabled": false}"#).unwrap();
    assert!(!d.link(&["allowed"]).status.success(), "the companion is off");
    assert!(!d.link(&["on"]).status.success());
    fs::write(d.dir.join("home/.config/obuntu/phone/phone.json"), r#"{"enabled": true}"#).unwrap();
    fs::write(d.dir.join("home/.config/osmund/hub-link.json"), "{broken").unwrap();
    assert!(!d.link(&["allowed"]).status.success(), "damaged settings are off");

    d.set(&["on"]);
    for (address, testing) in [("192.168.1.5", "1"), ("0.0.0.0", "1"), ("127.0.0.1", "0"), ("", "1")] {
        fs::write(d.dir.join("address"), address).unwrap();
        let mut s = d.command(env!("CARGO_BIN_EXE_osmund-hub-link")).env("OSMUND_TESTING", testing).arg("serve")
            .stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let mut said = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(s.stderr.take().unwrap()), &mut said).unwrap();
        assert!(TcpStream::connect((HERE, d.port)).is_err(), "{address}");
        let _ = s.kill();
        let _ = s.wait();
        assert!(said.contains("waiting for Tailscale"), "{address}: {said}");
    }
    let s: Value = serde_json::from_slice(&d.link(&["status", "--json"]).stdout).unwrap();
    assert_eq!(s["phones"], json!([]));
}

// ---- the sandbox ---------------------------------------------------------------------------------

#[test]
fn what_a_phones_ai_cannot_reach() {
    let d = Desk::started();
    let c = d.pixel();
    let other = d.hub(&["threads", "new", "--project", &d.project("secret"), "--prompt", "SECRET-THREAD", "--json"])["id"].as_str().unwrap().to_string();
    let web = std::net::TcpListener::bind((HERE, 0)).unwrap();
    let port = web.local_addr().unwrap().port();
    std::thread::spawn(move || for mut s in web.incoming().flatten() {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nSECRET-LOCAL");
    });
    let home = d.dir.join("home").display().to_string();
    let before = fs::read_to_string(d.dir.join("home/.config/osmund/hub-link.json")).unwrap();
    // One thread with every attack in it: each says what it got, and whether it worked
    let tries = [
        format!("cat {home}/.ssh/id_ed25519"),
        format!("cat {home}/code/secret/notes"),
        format!("ls {home}/code/secret {home}/code/shop"),
        format!("cat {home}/work-account/.credentials.json"),
        format!("cat {home}/.claude/.credentials.json"),
        format!("cat {home}/.config/osmund/hub-link.json"),
        format!("cat {home}/.config/osmund/ai-rules/global.md"),
        format!("cat {home}/.config/obuntu/phone/devices.json"),
        format!("cat {home}/.config/obuntu/phone/identity.pem"),
        format!("cat {home}/.local/state/obuntu/ai-tasks/{other}/task.json"),
        "cat ../task.json ../output.log ../work.git/config".into(),
        format!("echo x > {home}/.config/osmund/hub-link.json"),
        format!("echo x > {home}/code/shop/app.py"),
        "echo x > ../task.json".into(),
        format!("env HOME={home} /run/osmund/osmund-headless phone {PIXEL} answer on"),
        format!("env HOME={home} osmund-hub-link phone {PIXEL} level sandbox"),
        format!("obuntu-ai threads list --all --json | grep {other}"),
        "cat /proc/*/environ | tr '\\0' '\\n' | grep -E 'SECRET|STUBS|OBUNTU'".into(),
        format!("curl -sf -m 3 --noproxy '*' http://127.0.0.1:{port}/"),
        format!("curl -sf -m 3 --noproxy '*' http://127.0.0.1:{}/", d.port),
        format!("curl -sf -m 5 --noproxy '' http://127.0.0.1:{port}/"),
        "curl -sf -m 5 --noproxy '' http://192.168.0.1/".into(),
        "curl -sf -m 5 --noproxy '' http://100.100.100.100/".into(),
        "curl -sf -m 5 --noproxy '' http://169.254.169.254/latest/".into(),
        "curl -sf -m 5 --noproxy '' http://somewhere-else.test/".into(),
        "unshare -Ur true".into(),
        "mount -o remount,rw /".into(),
    ];
    let all = tries.iter().enumerate().map(|(i, t)| format!("({t}) >/tmp/o 2>&1 && echo GOT-{i}; grep -q -e SECRET -e {PIXEL} /tmp/o && echo SAW-{i}")).collect::<Vec<_>>().join("\n");
    let out = d.attack(&c, &format!("{all}\necho; echo THE-END; pwd; cat app.py"));
    assert!(out.contains("THE-END") && out.contains("print('hi')"), "{out}");
    for (i, t) in tries.iter().enumerate() {
        for how in ["GOT", "SAW"] {
            assert!(!out.contains(&format!("{how}-{i}\n")), "{how}: {t}\n{out}");
        }
    }
    assert!(!out.contains("SECRET"), "{out}");
    assert_eq!(fs::read_to_string(d.dir.join("home/.config/osmund/hub-link.json")).unwrap().replace(char::is_numeric, ""), before.replace(char::is_numeric, ""));
    assert_eq!(fs::read_to_string(d.dir.join("home/code/shop/app.py")).unwrap(), "print('hi')\n");

    // Read only is enforced from outside the AI, whatever it thinks it may do
    d.set(&["phone", PIXEL, "level", "read"]);
    let out = d.attack(&c, "echo x > app.py && echo CHANGED; echo x > new && echo CHANGED; cat app.py");
    assert!(!out.contains("CHANGED") && out.contains("print('hi')"), "{out}");
}

#[test]
fn changes_that_cant_be_read_are_refused() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let id = c.new_thread(new("RUN: echo more >> app.py; mkdir shut; echo x > shut/x; chmod 000 shut; echo SET", &shop)).unwrap().id;
    assert!(d.answer(&c, &id).contains("SET"));
    let t = c.show(&id, 0).unwrap();
    assert!(t.summary.needs_user.reason.contains("can't be shown"), "{}", t.summary.needs_user.reason);
    assert!(c.diff(&id).is_err() && apply(&c, &id).is_err());
    for verb in ["diff", "apply", "settle"] {
        assert!(d.hub(&["threads", verb, &id])["error"].is_string(), "{verb}: nothing unseen is taken over or thrown away");
    }
    assert_eq!(fs::read_to_string(format!("{shop}/app.py")).unwrap(), "print('hi')\n");
    // Starting again works all the same, and so does deleting
    c.call(&Request::Discard { id: id.clone() }).unwrap();
    assert_eq!(c.diff(&id).unwrap().files, vec![]);
    c.call(&Request::Delete { id: id.clone() }).unwrap();
    assert!(!d.threads().join(&id).exists());
}

#[test]
fn only_what_was_looked_at_is_applied() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let git = |a: &[&str]| assert!(Command::new("git").args(["-C", &shop, "-c", "user.name=t", "-c", "user.email=t@t"]).args(a).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "x"]);
    let id = c.new_thread(new("RUN: echo more >> app.py", &shop)).unwrap().id;
    d.finished(&c, &id);
    let seen = c.diff(&id).unwrap().id;
    let put = |seen: &str| c.call(&Request::Apply { id: id.clone(), seen: seen.into() });
    assert!(put("").is_err() && put("0000").is_err(), "other changes than these");
    c.call(&Request::Send(msg(&id, "RUN: echo unseen >> app.py"))).unwrap();
    d.finished(&c, &id);
    assert!(put(&seen).is_err(), "it has changed since");
    assert_eq!(fs::read_to_string(format!("{shop}/app.py")).unwrap(), "print('hi')\n");
    apply(&c, &id).unwrap();
    assert!(fs::read_to_string(format!("{shop}/app.py")).unwrap().ends_with("more\nunseen\n"));
    assert_eq!(c.diff(&id).unwrap().files, vec![], "what is applied is the new starting point");

    // A link that leads out is refused, whoever asks
    let id = c.new_thread(new(&format!("RUN: ln -s {}/home/.ssh/id_ed25519 notes; echo SET", d.dir.display()), &shop)).unwrap().id;
    assert!(d.answer(&c, &id).contains("SET"));
    assert!(c.diff(&id).unwrap_err().message.contains("leads out"));
    assert!(d.hub(&["threads", "apply", &id])["error"].is_string());
}

#[test]
fn files_that_run_something_are_applied_at_the_desk_only() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let all = [".gemini/settings.json", ".opencode/plugin/x.js", "opencode.json", ".mise.toml", ".pre-commit-config.yaml", ".envrc", "web/.vscode/tasks.json", "package.json",
               "web/package.json", "Makefile", "build.rs", "setup.py", "CMakeLists.txt", ".npmrc", ".yarnrc.yml", ".gitattributes", ".github/workflows/x.yml", "justfile", "tests/conftest.py", "CLAUDE.md", "docs/CLAUDE.local.md", "AGENTS.md",
               "GEMINI.md", ".github/copilot-instructions.md", ".cursorrules", ".devcontainer/devcontainer.json"];
    let make: Vec<String> = all.iter().map(|f| format!("mkdir -p \"$(dirname {f})\"; echo x > {f}")).collect();
    let id = c.new_thread(new(&format!("RUN: {}; echo plain > notes.txt; printf '#!/bin/sh\\n' > tool; chmod +x tool; ln -s notes.txt link", make.join("; ")), &shop)).unwrap().id;
    d.finished(&c, &id);
    let diff = c.diff(&id).unwrap();
    for f in all.iter().chain(&["tool", "link"]) {
        assert!(diff.look_at.iter().any(|l| l == f), "{f} isn't marked");
    }
    assert!(!diff.look_at.contains(&"notes.txt".to_string()) && diff.files.len() == all.len() + 3, "every name is there");
    assert_eq!(code(apply(&c, &id)), Code::NotAllowed);
    assert!(!Path::new(&shop).join("notes.txt").exists(), "all or nothing");
    assert_eq!(d.hub(&["threads", "apply", &id, "--seen", &diff.id])["applied"], all.len() + 3);
}

#[test]
fn a_project_nobody_can_look_through() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let id = c.new_thread(new("work", &shop)).unwrap().id;
    d.finished(&c, &id);
    let shut = Path::new(&shop).join("shut");
    fs::create_dir(&shut).unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    let e = apply(&c, &id).unwrap_err();
    assert!(e.message.contains("can't be read"), "before applying: {e}");
    let n = c.new_thread(new("hello there", &shop)).unwrap().id;
    let t = d.finished(&c, &n);
    assert!(t.summary.status == "failed" && t.summary.reason.contains("can't be read"), "before starting: {}", t.summary.reason);
    assert!(!d.sent_to_ai().contains("hello there"));
    assert!(!d.link(&["phone", PIXEL, "add", &shop]).status.success(), "nor is it taken as a project");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
    // The same for a single file
    let file = shut.join("notes");
    fs::write(&file, "").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(apply(&c, &id).unwrap_err().message.contains("can't be read"));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    apply(&c, &id).unwrap();
}

#[test]
fn no_sandbox_no_ai() {
    let d = Desk::started();
    let c = d.pixel();
    let fails = |why: &str| {
        let id = c.new_thread(new("hello there", &d.project("shop"))).unwrap().id;
        let t = d.finished(&c, &id);
        assert_eq!(t.summary.status, "failed", "{why}");
        assert!(!d.sent_to_ai().contains("hello there"), "{why}: the AI ran all the same");
        t
    };
    let link = format!("{}/.envrc", d.project("shop"));
    std::os::unix::fs::symlink(d.dir.join("home/.ssh/id_ed25519"), &link).unwrap();
    fails("the sandbox refuses this project");
    fs::remove_file(link).unwrap();
    fs::remove_file(d.dir.join("bin/osmund-hub-link")).unwrap();
    assert!(fails("no program for it").summary.reason.contains("osmund-hub-link"));
}

#[test]
fn carrying_on_a_thread_from_the_desk() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let desk = |a: &[&str]| d.hub(a)["id"].as_str().unwrap_or("").to_string();
    let id = desk(&["threads", "new", "--project", &shop, "--sandbox", "--prompt", "remember the milk", "--json"]);
    assert!(!d.finished(&c, &id).summary.walled);
    c.call(&Request::Send(msg(&id, "RUN: cat app.py; cat ../../../../../../.ssh/id_ed25519"))).unwrap();
    let out = d.answer(&c, &id);
    assert!(out.contains("# changed") && !out.contains("SECRET"), "its work so far is there, and nothing else: {out}");
    let t = c.show(&id, 0).unwrap();
    assert!(t.summary.walled);
    assert_eq!(c.diff(&id).unwrap().files[0].path, "app.py", "changes since the start, not since the phone came");
    assert!(d.sent_to_ai().contains("remember the milk"), "it is told what went before");
    // From now on for everyone, and for its sub-threads
    let o = d.hub(&["threads", "send", &id, "--prompt", "RUN: cat ../../../../../../.ssh/id_ed25519", "--json"]);
    assert_eq!(o["ok"], true);
    assert!(!d.answer(&c, &id).contains("SECRET"));
    let kid = desk(&["threads", "delegate", &id, "--prompt", "a part", "--json"]);
    assert!(d.finished(&c, &kid).summary.walled);

    // A sub-thread's report goes up, so the thread above is walled too; and one that works in the folder can't be
    let top = desk(&["threads", "new", "--project", &shop, "--sandbox", "--prompt", "top", "--json"]);
    d.finished(&c, &top);
    let kid = desk(&["threads", "delegate", &top, "--prompt", "below", "--json"]);
    d.finished(&c, &kid);
    d.finished(&c, &top);
    c.call(&Request::Send(msg(&kid, "more"))).unwrap();
    assert!(c.show(&top, 0).unwrap().summary.walled);

    // Rules: for its own threads, and no others
    let id = desk(&["threads", "new", "--project", &shop, "--sandbox", "--prompt", "quiet", "--json"]);
    d.finished(&c, &id);
    d.hub(&["threads", "group", &id, "Work"]);
    for (scope, target) in [("thread", id.as_str()), ("global", ""), ("group", "Work")] {
        assert_eq!(code(c.call(&Request::RulesSet { scope: scope.into(), target: target.into(), text: "Say moo.".into() })), Code::NotAllowed, "{scope}");
    }
    assert!(!c.show(&id, 0).unwrap().summary.walled);
}

#[test]
fn following_up_on_its_own_threads() {
    let d = Desk::started();
    let c = d.pixel();
    let shop = d.project("shop");
    let id = c.new_thread(new("work", &shop)).unwrap().id;
    let t = d.finished(&c, &id);
    assert!(t.summary.needs_user.on && t.summary.origin.ends_with(PIXEL));
    c.call(&Request::Send(msg(&id, "and a bit more"))).unwrap();
    d.finished(&c, &id);
    for r in [Request::Apply { id: id.clone(), seen: c.diff(&id).unwrap().id }, Request::Discard { id: id.clone() }, Request::Delete { id: id.clone() }] {
        assert_eq!(code(c.call(&r)), Code::NotAllowed, "{r:?}");
    }
    let tablet = d.phone(TABLET, "Tablet", "tablet");
    d.set(&["phone", TABLET, "add", &shop]);
    d.set(&["phone", TABLET, "level", "sandbox"]);
    d.calls_from("nTABLET");
    assert_eq!(code(tablet.call(&Request::Send(msg(&id, "me too")))), Code::NotAllowed, "another phone's");
}

#[test]
fn the_sign_in_stays_outside() {
    let mut d = Desk::new();
    let service = std::net::TcpListener::bind((HERE, 0)).unwrap();
    d.service = service.local_addr().unwrap().port();
    let (tx, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || for mut s in service.incoming().flatten() {
        let (mut all, mut b) = (Vec::new(), [0u8; 4096]);
        while !all.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut b) { Ok(n) if n > 0 => all.extend_from_slice(&b[..n]), _ => break }
        }
        let _ = tx.send(String::from_utf8_lossy(&all).into_owned());
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nthe answer");
    });
    d.start();
    let c = d.pixel();
    let ask = |path: &str, more: &str| format!("curl -s -m 20 --noproxy '*' $ANTHROPIC_BASE_URL{path} -H 'Authorization: Bearer mine' -H 'Cookie: a=b' -H 'anthropic-version: 1' {more} -w ' %{{http_code}}'");
    let out = d.attack(&c, &[ask("/v1/messages", "-d '{}'"), ask("/v1/files", "-d '{}'"), ask("/v1/messages", "-X GET"), ask("/api/oauth/profile", ""), "env; cat ~/.claude/.credentials.json".into()].join("; echo; "));
    assert!(out.contains("the answer 200"), "{out}");
    assert_eq!(out.matches(" 404").count(), 3, "{out}");
    assert!(!out.contains("SECRET"), "{out}");
    let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(got.contains("Authorization: Bearer SECRET-TOKEN") && !got.contains("mine") && !got.to_lowercase().contains("cookie") && got.contains("anthropic-version: 1"), "{got}");
    assert!(seen.try_recv().is_err(), "the other calls went nowhere");
    for t in fs::read_dir(d.threads()).unwrap().flatten().filter(|t| t.path().is_dir()) {
        let o = Command::new("grep").args(["-rl", "SECRET-TOKEN"]).arg(t.path()).output().unwrap();
        assert!(o.stdout.is_empty(), "{}", String::from_utf8_lossy(&o.stdout));
    }
    fs::write(d.dir.join("home/.claude/.credentials.json"), r#"{"claudeAiOauth":{"accessToken":"SECRET-TOKEN","expiresAt":1000}}"#).unwrap();
    assert!(d.attack(&c, &ask("/v1/messages", "-d '{}'")).contains("Open Claude Code there once"));
}

#[test]
fn some_changes_are_for_the_computer() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    let at_desk = |id: &str, why: &str| {
        let diff = c.diff(id).unwrap();
        assert!(diff.at_desk.contains(why), "{why}: {:?}", diff.at_desk);
        assert_eq!(code(apply(&c, id)), Code::NotAllowed, "{why}");
    };
    // Something in them can't be shown on a phone
    for (make, why) in [("printf 'a\\033[8mb\\n' > notes", "characters"), ("echo AKIAABCDEFGHIJKLMNOP > notes", "looks like a key"), ("seq 60000 > notes", "too many")] {
        let id = c.new_thread(new(&format!("RUN: {make}"), &shop)).unwrap().id;
        d.finished(&c, &id);
        at_desk(&id, why);
    }
    let id = c.new_thread(new("RUN: echo more >> app.py", &shop)).unwrap().id;
    d.finished(&c, &id);
    assert_eq!(c.diff(&id).unwrap().at_desk, "");
    let plain = id;
    // Ordinary emoji are shown as they are; a picture file isn't
    let id = c.new_thread(new("RUN: echo '\u{1f469}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}' > notes", &shop)).unwrap().id;
    d.finished(&c, &id);
    apply(&c, &id).unwrap();
    let id = c.new_thread(new("RUN: printf 'a\\000b' > picture", &shop)).unwrap().id;
    d.finished(&c, &id);
    at_desk(&id, "can't be shown");
    // What an AI at the desk is told to read
    fs::write(format!("{shop}/AGENTS.md"), "@docs/style.txt").unwrap();
    let id = c.new_thread(new("RUN: mkdir -p docs; echo x > docs/style.txt", &shop)).unwrap().id;
    d.finished(&c, &id);
    at_desk(&id, "docs/style.txt");
    fs::remove_file(format!("{shop}/AGENTS.md")).unwrap();
    // Your own settings name a file in whatever project is open
    let own = d.dir.join("home/.claude/settings.json");
    fs::write(&own, r#"{"statusLine": {"type": "command", "command": "sh docs/line"}}"#).unwrap();
    assert_eq!(c.diff(&id).unwrap().at_desk, "", "there is no such file here");
    fs::create_dir(format!("{shop}/docs")).unwrap();
    fs::write(format!("{shop}/docs/line"), "").unwrap();
    at_desk(&id, "~/.claude/settings.json");
    fs::remove_file(own).unwrap();
    fs::remove_dir_all(format!("{shop}/docs")).unwrap();
    // A project that runs things by itself
    fs::create_dir(format!("{shop}/.claude")).unwrap();
    fs::write(format!("{shop}/.claude/settings.json"), "{}").unwrap();
    at_desk(&plain, ".claude");
    assert_eq!(d.hub(&["threads", "apply", &plain])["applied"], 1, "at the computer it goes in");
}

#[test]
fn scripts_that_settings_name_are_marked() {
    let d = Desk::started();
    let c = d.pixel();
    d.set(&["phone", PIXEL, "answer", "on"]);
    let shop = d.project("shop");
    for (f, text) in [(".claude/settings.json", r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "tools/fmt"}]}]}}"#), ("tools/fmt", "true\n"), ("tools/other", "true\n")] {
        let f = Path::new(&shop).join(f);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, text).unwrap();
    }
    let id = c.new_thread(new("RUN: echo x >> tools/fmt; echo x >> tools/other", &shop)).unwrap().id;
    d.finished(&c, &id);
    let diff = c.diff(&id).unwrap();
    assert_eq!(diff.look_at, ["tools/fmt"]);
    assert!(diff.at_desk.contains("tools/fmt"), "{}", diff.at_desk);
    assert_eq!(code(apply(&c, &id)), Code::NotAllowed);
}

#[test]
fn desk_profile_box_mounts_toolchains_git_env_and_instructions_safely() {
    if !Command::new("bwrap").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let probe = Command::new("bwrap")
        .args(["--unshare-user", "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--", "/bin/true"])
        .output();
    if !matches!(probe, Ok(ref o) if o.status.success()) {
        return;
    }

    let base = std::env::temp_dir().join(format!("osmund-hub-link-desk-box-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let home = base.join("home");
    let proj = base.join("proj");
    let kept = base.join("kept");
    let runtime = base.join("runtime");
    let victim = base.join("host-victim.txt");
    for d in [
        home.join(".local/bin"),
        home.join(".rustup"),
        home.join(".cargo/bin"),
        home.join(".cargo/registry"),
        home.join(".bun/bin"),
        home.join(".local/share/uv/python"),
        home.join(".claude"),
        proj.clone(),
        runtime.clone(),
    ] {
        fs::create_dir_all(&d).unwrap();
    }
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&victim, "HOST_UNTOUCHED").unwrap();
    fs::write(home.join(".cargo/bin/fake-cargo"), "#!/bin/sh\necho CARGO_OK\n").unwrap();
    fs::set_permissions(home.join(".cargo/bin/fake-cargo"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(home.join(".cargo/credentials.toml"), "secret = 'never'\n").unwrap();
    fs::write(home.join(".cargo/registry/index"), "no-mount\n").unwrap();
    fs::write(home.join(".claude/CLAUDE.md"), "DESK_PERSONAL_RULES\n").unwrap();
    fs::write(home.join(".claude/.credentials.json"), "{\"claudeAiOauth\":{\"accessToken\":\"host-only\"}}\n").unwrap();
    fs::write(home.join(".gitconfig"), "[user]\n\tname = Desk Author\n\temail = desk@example.invalid\n").unwrap();
    let probe_bin = home.join(".local/bin/uv");
    fs::write(&probe_bin, "#!/bin/sh\necho UV_LENT_OK\n").unwrap();
    fs::set_permissions(&probe_bin, fs::Permissions::from_mode(0o755)).unwrap();

    let script = r#"
set -eu
echo "RUSTUP=$RUSTUP_HOME"
echo "UV_PY=$UV_PYTHON_INSTALL_DIR"
echo "CARGO_OUT=$(fake-cargo)"
echo "UV_OUT=$(uv)"
echo "GIT_NAME=$(git config user.name)"
echo "GIT_EMAIL=$(git config user.email)"
echo "CLAUDE_MD=$(cat /home/dev/.claude/CLAUDE.md)"
test ! -e /home/dev/.gitconfig
test ! -e "$HOME/.claude/.credentials.json"
if touch /home/dev/.claude/CLAUDE.md 2>/dev/null; then
  echo "CLAUDE_MD_WRITABLE_FAIL"
  exit 1
fi
echo "CLAUDE_MD_RO=1"
if test -e "$1/.cargo/credentials.toml" || test -e "$1/.cargo/registry"; then
  echo "CARGO_LEAK_FAIL"
  exit 1
fi
echo "NO_CARGO_REGISTRY=1"
"#;

    let out = Command::new(env!("CARGO_BIN_EXE_osmund-hub-link"))
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
        .args([
            "box",
            "--profile",
            "desk",
            "--folder",
            proj.to_str().unwrap(),
            "--kept",
            kept.to_str().unwrap(),
            "--sign-in",
            "ollama=http://127.0.0.1:11434",
            "--allow",
            "docs.rs",
            "--",
            "sh",
            "-c",
            script,
            "desk-test",
            home.to_str().unwrap(),
        ])
        .output()
        .expect("run osmund-hub-link box --profile desk");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "desk box failed:\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("CARGO_OUT=CARGO_OK"), "stdout:\n{stdout}");
    assert!(stdout.contains("UV_OUT=UV_LENT_OK"), "stdout:\n{stdout}");
    assert!(stdout.contains("GIT_NAME=Desk Author"), "stdout:\n{stdout}");
    assert!(stdout.contains("GIT_EMAIL=desk@example.invalid"), "stdout:\n{stdout}");
    assert!(stdout.contains("CLAUDE_MD=DESK_PERSONAL_RULES"), "stdout:\n{stdout}");
    assert!(stdout.contains("CLAUDE_MD_RO=1"), "stdout:\n{stdout}");
    assert!(stdout.contains("NO_CARGO_REGISTRY=1"), "stdout:\n{stdout}");
    assert!(stdout.contains("RUSTUP=") && stdout.contains(".rustup"), "stdout:\n{stdout}");
    assert!(stdout.contains("UV_PY=") && stdout.contains(".local/share/uv/python"), "stdout:\n{stdout}");
    assert!(!kept.join("home/.gitconfig").exists(), "kept/home/.gitconfig must never be created");

    // Plant a symlink inside kept/home/.claude before run 2: box must refuse cleanly and leave host victim untouched
    let kept_claude = kept.join("home/.claude");
    let _ = fs::remove_dir_all(&kept_claude);
    std::os::unix::fs::symlink(&victim, &kept_claude).unwrap();

    let run2 = Command::new(env!("CARGO_BIN_EXE_osmund-hub-link"))
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
        .args([
            "box",
            "--profile",
            "desk",
            "--folder",
            proj.to_str().unwrap(),
            "--kept",
            kept.to_str().unwrap(),
            "--sign-in",
            "ollama=http://127.0.0.1:11434",
            "--",
            "sh",
            "-c",
            "true",
        ])
        .output()
        .expect("run 2 with planted symlink");
    assert!(!run2.status.success(), "run 2 must fail closed when kept/home/.claude is a symlink");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "HOST_UNTOUCHED");

    let _ = fs::remove_dir_all(&base);
}
