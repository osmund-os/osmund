#![forbid(unsafe_code)]
//! `osmund-update`, which the shell knows as /usr/lib/osmund/updates.

use std::io::{stdin, stdout, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use osmund_update::bundle::{self, Manifest};
use osmund_update::pack::{self, Making};
use osmund_update::place::Places;
use osmund_update::state::seconds;
use osmund_update::work::Worker;
use osmund_update::{disk, phone, said, serve, shell, Problem, Result};

const HELP: &str = "On the phone
  osmund-update ask            one question as JSON on stdin: state, look, install, back, file, how, stop, forget
  osmund-update shell          for the compositor: keeps the shell running, and changes it without closing apps
  osmund-update change-shell   a new shell in this session, locked
For systemd
  osmund-update serve          answers one question on stdin, as root
  osmund-update round          looks for an update, and installs one at night if that was chosen
  osmund-update guard | settle at a start of the phone: takes back what it did not start with, keeps what works
  osmund-update set-up         puts the part that takes updates back in its place
On a computer
  osmund-update make --root DIR --rules FILE --number N --name V --phone ID --from N --notes FILE
                     [--history DIR] --out FILE.update      the key, as openssl makes it, on stdin
  osmund-update public         the public half of the key on stdin
  osmund-update read FILE --keys FILE    checks an update and says what is in it
";

fn input() -> Result<String> {
    let mut text = String::new();
    stdin()
        .take(1 << 20)
        .read_to_string(&mut text)
        .map_err(|e| Problem(e.to_string()))?;
    Ok(text)
}

/// Every key on stdin, one PEM after another: with two, a release is signed by both.
fn input_keys() -> Result<Vec<ed25519_dalek::SigningKey>> {
    let text = input()?;
    let mut out = Vec::new();
    for part in text.split_inclusive("-----END PRIVATE KEY-----") {
        if part.contains("BEGIN") {
            out.push(pack::key(part)?);
        }
    }
    if out.is_empty() {
        return said("There is no key on stdin");
    }
    Ok(out)
}

fn make(args: &[String]) -> Result<()> {
    let get = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let need = |name: &str| get(name).ok_or_else(|| Problem(format!("{name} is missing")));
    let number = |name: &str| {
        need(name)?
            .parse::<u64>()
            .map_err(|_| Problem(format!("{name} must be a number")))
    };
    let rules = std::fs::read_to_string(need("--rules")?)?;
    let rules = serde_json::from_str(&rules).map_err(|e| Problem(format!("The rules: {e}")))?;
    let notes = std::fs::read_to_string(need("--notes")?)?
        .lines()
        .map(|l| l.trim().trim_start_matches("- ").to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let (root, history) = (
        PathBuf::from(need("--root")?),
        get("--history").map(PathBuf::from),
    );
    let m = pack::make(
        &Making {
            root: &root,
            rules: &rules,
            history: history.as_deref(),
            number: number("--number")?,
            name: need("--name")?,
            phones: vec![need("--phone")?],
            from: number("--from")?,
            made: std::env::var("SOURCE_DATE_EPOCH")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(seconds),
            notes,
        },
        &input_keys()?,
        Path::new(&need("--out")?),
    )?;
    tell(&m);
    Ok(())
}

fn tell(m: &Manifest) {
    println!(
        "{} (number {}) for {}, from number {} on: {} files, {} bytes, {} packed",
        m.name,
        m.number,
        m.phones.join(", "),
        m.from,
        m.files.len(),
        m.size(),
        m.packed.size
    );
}

fn work(p: &Places, what: &str) -> Result<()> {
    let Some(mut w) = Worker::take(p)? else {
        return said("An update is being worked on already");
    };
    let again = match what {
        "guard" => w.guard()?,
        "settle" => w.settle()?,
        "set-up" => {
            w.keeper()?;
            w.idle();
            false
        }
        _ => {
            let done = w.round();
            if let Err(e) = done {
                w.end(&e.0, true)?;
            }
            w.idle();
            false
        }
    };
    if again {
        println!("osmund-update: the version before is back. Starting the phone again");
        drop(w);
        phone::run(&["systemctl", "--force", "reboot"]);
    }
    Ok(())
}

fn run(args: &[String]) -> Result<()> {
    let p = Places::from_env();
    match args.first().map_or("--help", String::as_str) {
        "-h" | "--help" | "help" => print!("{HELP}"),
        "ask" => println!("{}", serve::ask(&input()?)),
        "serve" => serve::answer(&p, &mut BufReader::new(stdin()), &mut stdout())?,
        what @ ("guard" | "settle" | "round" | "set-up") => work(&p, what)?,
        "shell" => shell::keep(&p)?,
        "change-shell" => shell::change_mine()?,
        "make" => make(&args[1..])?,
        "public" => {
            for k in input_keys()? {
                println!("{}", disk::hex(k.verifying_key().as_bytes()));
            }
        }
        "read" => {
            let keys_path = args
                .iter()
                .position(|a| a == "--keys")
                .and_then(|i| args.get(i + 1))
                .ok_or_else(|| Problem("--keys is missing".into()))?;
            let keys_text = std::fs::read_to_string(keys_path)?;
            let ed_keys = bundle::keys(&keys_text);
            let pqc_keys = bundle::pqc_keys(&keys_text);
            let file = args.get(1).ok_or_else(|| Problem("Which file?".into()))?;
            let mut b = bundle::check_hybrid(Path::new(file), &ed_keys, &pqc_keys)?;
            b.unpack(pack::through)?;
            tell(&b.manifest);
            for n in &b.manifest.notes {
                println!("  - {n}");
            }
        }
        _ => return said("That is not something this does. See --help"),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "osmund-update: {e}");
            ExitCode::FAILURE
        }
    }
}
