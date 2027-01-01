#![forbid(unsafe_code)]
//! `osmund-speech`. Installed as /usr/lib/osmund/speech/osmund, which makes it a speech engine for the assistant.

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use osmund_speech::names::Names;
use osmund_speech::{bench, hints, listen, serve, wav, Engine, Stop, LEAN};
use serde_json::{json, Value};

const HELP: &str = "osmund-speech: words from speech, on this phone. Nothing is kept and nothing is sent.

  osmund-speech < sound.wav     the words in a recording
  osmund-speech listen          words while they are said: 16-bit sound at 16 kHz on stdin, lines of JSON out
  osmund-speech type [lines]    voice typing from the microphone; `lines` if the box takes more than one
  osmund-speech read FILE...    the words in several files, one line each (no names, for measuring)
  osmund-speech bench [FILE]    how fast it is here

Model: /usr/share/osmund/speech/model, or OSMUND_SPEECH_MODEL. It asks
Contacts for names to expect.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let done = match args.first().map(String::as_str) {
        None if io::stdin().is_terminal() => {
            println!("{HELP}");
            Ok(())
        }
        None => words(),
        Some("listen") => live("listen", false, false),
        Some("type") => live("type", rest.iter().any(|a| a == "lines"), true),
        Some("serve") => serve::serve(),
        Some("read") => read(rest),
        Some("bench") => bench::run(rest.first().map(String::as_str)),
        Some("-h" | "--help" | "help") => {
            println!("{HELP}");
            Ok(())
        }
        Some(_) => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("osmund-speech: {e}");
            ExitCode::FAILURE
        }
    }
}

fn words() -> io::Result<()> {
    let mut b = Vec::new();
    io::stdin().take(200 << 20).read_to_end(&mut b)?;
    let sound = wav::read(&b).map_err(io::Error::other)?;
    let names = hints::all();
    let text = match serve::reach("words", false, &names) {
        Ok(mut to) => {
            #[allow(clippy::cast_possible_truncation)]
            let pcm: Vec<u8> = sound
                .iter()
                .flat_map(|v| ((v * 32768.0) as i16).to_le_bytes())
                .collect();
            serve::send(&mut to, &pcm)?;
            serve::finish(&mut to)?;
            let mut line = String::new();
            BufReader::new(to).read_line(&mut line)?;
            let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            match (v["words"].as_str(), v["problem"].as_str()) {
                (Some(t), _) => t.to_string(),
                (_, p) => {
                    return Err(io::Error::other(
                        p.unwrap_or("the speech program stopped").to_string(),
                    ))
                }
            }
        }
        // No session, or no room for a second program: here, then
        Err(_) => {
            osmund_speech::cores::stay_on_fast();
            let e = Engine::open(&serve::model())?;
            let n = e.names(names.iter().map(String::as_str), serve::HELP);
            listen::whole(&e, &sound, &n, &Stop::default()).unwrap_or_default()
        }
    };
    println!("{text}");
    Ok(())
}

fn read(files: &[String]) -> io::Result<()> {
    let e = Engine::open(&serve::model())?;
    let n = Names::none();
    for f in files {
        let sound = wav::read(&fs::read(f)?).map_err(io::Error::other)?;
        println!(
            "{f}\t{}",
            e.words(&sound, &n, LEAN, &Stop::default())
                .unwrap_or_default()
        );
        io::stdout().flush()?;
    }
    Ok(())
}

/// The last line has been written. Nothing comes after it
static LAST: AtomicBool = AtomicBool::new(false);

fn tell(v: &Value, last: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if LAST.fetch_or(last, Ordering::SeqCst) {
        return Ok(());
    }
    writeln!(out, "{v}")?;
    out.flush()
}

fn microphone() -> io::Result<Child> {
    let state = env::var_os("OSMUND_PRIVACY_STATE_DIR")
        .map_or_else(|| "/var/lib/osmund".into(), PathBuf::from);
    let off = fs::read(state.join("privacy-switches.json"))
        .ok()
        .and_then(|t| serde_json::from_slice::<Value>(&t).ok());
    if off.is_some_and(|v| v["microphone"] == false) {
        return Err(io::Error::other(
            "The microphone is switched off in quick settings",
        ));
    }
    Command::new("pw-record")
        .args([
            "--raw",
            "--rate",
            "16000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--media-role",
            "Communication",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| io::Error::other("The phone can't record sound yet"))
}

/// Sound goes one way and lines of JSON the other. Killing this program is how to cancel: nothing more is said.
fn live(how: &str, lines: bool, mic: bool) -> io::Result<()> {
    let result = flow(how, lines, mic);
    if let (true, Err(e)) = (mic, &result) {
        tell(&json!({"problem": e.to_string()}), true)?;
    }
    result
}

fn flow(how: &str, lines: bool, mic: bool) -> io::Result<()> {
    let mut child = if mic { Some(microphone()?) } else { None };
    let mut from: Box<dyn Read + Send> = match child.as_mut().and_then(|c| c.stdout.take()) {
        Some(out) => Box::new(out),
        None => Box::new(io::stdin()),
    };
    let to = serve::reach(how, lines, &hints::all())?;
    let back = BufReader::new(to.try_clone()?);
    let enough = Arc::new(AtomicBool::new(false));
    if mic {
        let enough = enough.clone();
        thread::spawn(move || {
            // Only the word itself: a closed stdin is how some programs are started
            if io::stdin()
                .lines()
                .map_while(Result::ok)
                .any(|l| l.trim() == "finish")
            {
                enough.store(true, Ordering::Relaxed);
            }
        });
    }
    let end = to.try_clone()?;
    let send = move || -> io::Result<()> {
        let mut to: UnixStream = to;
        // 80 ms at a time
        let mut b = vec![0; listen::BLOCK * 8];
        let mut any = false;
        loop {
            let mut n = 0;
            while n < b.len() {
                match from.read(&mut b[n..])? {
                    0 => break,
                    more => n += more,
                }
            }
            any |= n > 0;
            serve::send(&mut to, &b[..n & !1])?;
            if mic {
                let l = listen::level(&wav::samples(&b[..n]));
                tell(&json!({"level": (l * 1000.0).round() / 1000.0}), false)?;
            }
            if n < b.len() || enough.load(Ordering::Relaxed) {
                serve::finish(&mut to)?;
                return if any {
                    Ok(())
                } else {
                    Err(io::Error::other("The microphone gave no sound"))
                };
            }
        }
    };
    let sender = thread::spawn(move || {
        let r = send();
        if r.is_err() {
            // No sound, or nobody reads what is said: the other side needn't wait for more
            let _ = end.shutdown(std::net::Shutdown::Both);
        }
        r
    });
    let mut fine = false;
    for line in back.lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let last = v["over"] == true || v["words"].is_string() || v["problem"].is_string();
        fine |= last;
        tell(&v, last)?;
    }
    // The microphone is closed before this program says it is done
    if let Some(c) = &mut child {
        let _ = c.kill();
        let _ = c.wait();
    }
    if fine {
        // It may still have been sending: nobody needs that any more
        return Ok(());
    }
    if sender.is_finished() {
        sender.join().unwrap_or(Ok(()))?;
    }
    Err(io::Error::other("The speech program stopped"))
}
