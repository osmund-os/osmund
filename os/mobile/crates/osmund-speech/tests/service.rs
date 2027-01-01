//! The program as others use it, with the tiny random model: what it says makes no sense, but how it behaves does.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("osp-{name}-{}", std::process::id()));
        fs::create_dir_all(d.join("bin")).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        let made = Command::new(env!("CARGO_BIN_EXE_osmund-speech-convert"))
            .arg(data)
            .arg(d.join("model"))
            .status();
        assert!(made.unwrap().success());
        Self(d)
    }
    fn run(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-speech"));
        c.args(args)
            .env("XDG_RUNTIME_DIR", &self.0)
            .env("HOME", &self.0)
            .env("OSMUND_PRIVACY_STATE_DIR", &self.0)
            .env("OSMUND_SPEECH_MODEL", self.0.join("model"))
            .env("OSMUND_SPEECH_IDLE", "2")
            .env("OSMUND_HELPERS", &self.0)
            .env("PATH", self.0.join("bin"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    fn socket(&self) -> PathBuf {
        self.0.join("speech.sock")
    }
    /// A microphone that plays `pcm` and then silence, for ever
    fn microphone(&self, pcm: &[u8]) {
        fs::write(self.0.join("pcm"), pcm).unwrap();
        let text = format!(
            "#!/bin/sh\necho $$ > {0}/mic\n/bin/cat {0}/pcm\nexec /bin/cat /dev/zero\n",
            self.0.display()
        );
        let p = self.0.join("bin/pw-record");
        fs::write(&p, text).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn gone(&self) -> bool {
        until(|| !self.socket().exists())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.gone();
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn until(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

fn pcm() -> Vec<u8> {
    fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sound")).unwrap()
}

fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data"
        .to_vec();
    w.extend(u32::try_from(pcm.len()).unwrap().to_le_bytes());
    w.extend(pcm);
    w
}

fn give(mut c: Child, b: &[u8]) -> (bool, String) {
    c.stdin.take().unwrap().write_all(b).unwrap();
    let o = c.wait_with_output().unwrap();
    (o.status.success(), String::from_utf8(o.stdout).unwrap())
}

#[test]
fn a_recording_becomes_one_line_and_the_memory_is_given_back() {
    let h = Home::new("words");
    let (fine, text) = give(h.run(&[]).spawn().unwrap(), &wav(&pcm()));
    assert!(fine);
    assert_eq!(text.lines().count(), 1);
    assert!(text.len() > 1);
    // Only the owner can reach it
    assert_eq!(
        fs::metadata(h.socket()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // The same again from the one that is running; silence is no words; a bad file is an error
    assert_eq!(
        give(h.run(&[]).spawn().unwrap(), &wav(&pcm())),
        (true, text)
    );
    assert_eq!(
        give(h.run(&[]).spawn().unwrap(), &wav(&vec![0; 32_000])),
        (true, "\n".into())
    );
    assert!(!give(h.run(&[]).spawn().unwrap(), b"not sound").0);
    assert!(h.gone(), "it should end when nobody needs it");
    // Nothing was left behind but the empty lock
    let left: Vec<_> = fs::read_dir(&h.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        left.iter()
            .all(|f| ["bin", "model", "speech.lock"].contains(&f.as_str())),
        "{left:?}"
    );
}

#[test]
fn live_sound_ends_by_itself() {
    let h = Home::new("live");
    let mut sound = vec![0; 16_000];
    sound.extend(pcm());
    sound.extend(vec![0; 64_000]);
    let (fine, out) = give(h.run(&["listen"]).spawn().unwrap(), &sound);
    assert!(fine, "{out}");
    let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert!(last["words"].is_string(), "{out}");
}

#[test]
fn killing_the_one_who_asked_stops_the_work() {
    let h = Home::new("kill");
    let mut c = h.run(&["listen"]).spawn().unwrap();
    c.stdin.as_mut().unwrap().write_all(&pcm()).unwrap();
    assert!(until(|| h.socket().exists()));
    c.kill().unwrap();
    c.wait().unwrap();
    // It only ends when nothing is being worked on
    assert!(h.gone());
}

#[test]
fn nonsense_on_the_socket_does_no_harm() {
    let h = Home::new("nonsense");
    give(h.run(&[]).spawn().unwrap(), &wav(&pcm()));
    for bad in [
        &b"\n"[..],
        b"{\"how\":\"words\"}\n\xff\xff\xff\xffabc",
        b"{\"how\":\"listen\",\"names\":[1,null]}\n\x03\0\0\0abc",
        &[0; 64],
    ] {
        let mut s = UnixStream::connect(h.socket()).unwrap();
        let _ = s.write_all(bad);
    }
    assert!(give(h.run(&[]).spawn().unwrap(), &wav(&pcm())).0);
}

#[test]
fn voice_typing_closes_the_microphone_and_minds_the_switch() {
    let h = Home::new("type");
    h.microphone(&[pcm(), vec![0; 50_000], pcm(), vec![0; 50_000]].concat());
    let mut c = h.run(&["type", "lines"]).spawn().unwrap();
    let mut lines = BufReader::new(c.stdout.take().unwrap())
        .lines()
        .map(|l| l.unwrap());
    let put = lines.by_ref().find(|l| l.contains("\"put\""));
    assert!(put.is_some());
    writeln!(c.stdin.as_mut().unwrap(), "finish").unwrap();
    assert_eq!(lines.last().unwrap(), "{\"over\":true}");
    assert!(c.wait().unwrap().success());
    let mic = fs::read_to_string(h.0.join("mic")).unwrap();
    assert!(
        until(|| !Path::new("/proc").join(mic.trim()).exists()),
        "the microphone is still open"
    );

    // Nobody says anything: it ends by itself, and that is not a problem
    h.microphone(&[]);
    let (fine, out) = give(h.run(&["type"]).spawn().unwrap(), b"");
    assert!(
        fine && out.ends_with("{\"over\":true}\n") && !out.contains("problem"),
        "{out}"
    );

    fs::remove_file(h.0.join("mic")).unwrap();
    fs::write(h.0.join("privacy-switches.json"), "{\"microphone\": false}").unwrap();
    let (fine, out) = give(h.run(&["type"]).spawn().unwrap(), b"");
    assert!(!fine && out.contains("switched off"), "{out}");
    assert!(!h.0.join("mic").exists(), "it was opened all the same");
}
