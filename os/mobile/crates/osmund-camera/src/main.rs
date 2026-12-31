//! `osmund-camera`: see `--help`.

use osmund_camera::develop::{self, Look};
use osmund_camera::jpeg;
use osmund_camera::lens::{self, Lens, LENSES};
use osmund_camera::raw::{self, Bayer};
use osmund_camera::serve::{fresh_name, write_whole, Next, Serve};
use osmund_camera::source::{Camera, Saved, Source};
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const HELP: &str = "osmund-camera: photos, video and a live picture from raw sensor frames

  osmund-camera list
  osmund-camera capture [--lens 0.7x] [--out FILE] [--raw FILE] [--ev N]
  osmund-camera serve [--lens 0.7x] [--live DIR] [--photos DIR]
      commands on standard input, events on standard output, one JSON object a line
  osmund-camera develop RAW --size WxH [--stride N] [--bayer rggb] [--frame N]
      [--out FILE] [--black 64] [--gain N] [--corners N] [--turn 0-3] [--small]

  --from RAW --size WxH   use a saved raw frame instead of the camera (capture, serve)
";

struct Args(Vec<String>);

impl Args {
    fn value(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .position(|a| a == name)
            .and_then(|i| self.0.get(i + 1))
            .map(String::as_str)
    }
    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|a| a == name)
    }
    fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        self.value(name)
            .map(|v| {
                v.parse()
                    .map_err(|_| format!("{name}: {v} isn't a number it can use"))
            })
            .transpose()
    }
}

/// The Camera switch in the pull-down. A state file that can't be read counts as off.
fn allowed() -> Result<(), String> {
    let dir =
        std::env::var("OSMUND_PRIVACY_STATE_DIR").unwrap_or_else(|_| "/var/lib/osmund".to_owned());
    let path = Path::new(&dir).join("privacy-switches.json");
    let on = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .is_ok_and(|v| v["camera"].as_bool().unwrap_or(v.is_object())),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if on {
        Ok(())
    } else {
        Err("The camera is switched off. Turn it on in quick settings.".to_owned())
    }
}

fn size(args: &Args) -> Result<(usize, usize), String> {
    let v = args.value("--size").ok_or("--size WxH is missing")?;
    v.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|&(w, h)| (8..=16384).contains(&w) && (8..=16384).contains(&h))
        .ok_or_else(|| format!("--size: {v} isn't WxH"))
}

/// The line length our camera driver uses: whole 64-byte steps.
fn default_stride(width: usize) -> usize {
    raw::packed_line(width).next_multiple_of(64)
}

fn bayer(args: &Args) -> Result<Bayer, String> {
    let v = args.value("--bayer").unwrap_or("rggb");
    Bayer::parse(v).ok_or_else(|| format!("--bayer: {v} isn't rggb, grbg, gbrg or bggr"))
}

fn saved(args: &Args, path: &str) -> Result<Saved, String> {
    let s = size(args)?;
    let stride = args
        .number("--stride")?
        .unwrap_or_else(|| default_stride(s.0));
    Saved::read(Path::new(path), s, stride, bayer(args)?)
}

fn photos_dir(args: &Args) -> PathBuf {
    args.value("--photos")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("OSMUND_CAMERA_DIR").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()))
                .join("Pictures/OSmund")
        })
}

fn nodes(lens: &Lens) -> Option<lens::Nodes> {
    lens::find(Path::new("/sys/class/video4linux"), Path::new("/dev"), lens)
}

fn pick(name: &str) -> Result<(&'static Lens, lens::Nodes), String> {
    let l = LENSES
        .iter()
        .find(|l| l.name == name)
        .ok_or_else(|| format!("Linux has no driver for the {name} lens yet"))?;
    let n = nodes(l)
        .ok_or_else(|| format!("The {name} lens isn't running: its driver isn't loaded"))?;
    Ok((l, n))
}

fn list() -> Value {
    let lenses: Vec<Value> = LENSES
        .iter()
        .map(|l| {
            json!({"lens": l.name, "sensor": l.sensor, "ready": nodes(l).is_some(),
                   "photo": [l.photo.0, l.photo.1], "live": [l.live.0 / 2, l.live.1 / 2]})
        })
        .collect();
    json!({"ok": true, "camera_allowed": allowed().is_ok(), "lenses": lenses})
}

fn look_for(l: &Lens) -> Look {
    Look {
        black: l.black,
        turns: l.turns,
        ..Look::default()
    }
}

/// Lets the exposure settle, then takes the picture. Gives back the light setting it used.
fn photo(
    source: &mut dyn Source,
    look: &Look,
    ev: f32,
    raw_out: Option<&Path>,
    out: &Path,
) -> Result<(f32, f32), String> {
    let mut wait = 3;
    for _ in 0..60 {
        let f = source.frame()?;
        if wait > 0 {
            wait -= 1;
        } else if source.adjust(&develop::meter(&f, look.black), ev)? {
            wait = 6;
        } else {
            break;
        }
    }
    let frame = source.frame()?;
    if let Some(p) = raw_out {
        write_whole(p, &raw::pack10(&frame, default_stride(frame.width)))?;
    }
    write_whole(out, &jpeg::encode(&develop::develop(&frame, look), 92)?)?;
    Ok(source.now())
}

fn capture(args: &Args) -> Result<Value, String> {
    allowed()?;
    let started = Instant::now();
    let ev = args.number("--ev")?.unwrap_or(0.0);
    let out = match args.value("--out") {
        Some(p) => PathBuf::from(p),
        None => fresh_name(&photos_dir(args), "IMG", "jpg")?,
    };
    let raw_out = args.value("--raw").map(Path::new);
    let light = if let Some(from) = args.value("--from") {
        photo(&mut saved(args, from)?, &Look::default(), ev, raw_out, &out)?
    } else {
        let (l, n) = pick(args.value("--lens").unwrap_or("0.7x"))?;
        let camera = Camera::new(l, &n);
        let mut live = camera.start(l.photo, None, 0.125)?;
        photo(&mut live, &look_for(l), ev, raw_out, &out)?
    };
    Ok(
        json!({"ok": true, "path": out, "seconds_of_light": light.0, "amplification": light.1,
              "took_ms": started.elapsed().as_millis() as u64}),
    )
}

fn develop_file(args: &Args) -> Result<Value, String> {
    let path = args
        .0
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .ok_or("which raw file?")?;
    let s = size(args)?;
    let stride = args
        .number("--stride")?
        .unwrap_or_else(|| default_stride(s.0));
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let skip = args
        .number::<usize>("--frame")?
        .unwrap_or(0)
        .checked_mul(stride * s.1)
        .ok_or("--frame is too big")?;
    let frame = raw::unpack10(
        bytes.get(skip..).unwrap_or_default(),
        s.0,
        s.1,
        stride,
        bayer(args)?,
    )?;
    let look = Look {
        black: args.number("--black")?.unwrap_or(64).min(1000),
        balance: None,
        gain: args.number("--gain")?,
        corners: args.number("--corners")?.unwrap_or(0.0),
        turns: args.number("--turn")?.unwrap_or(0),
    };
    let m = develop::meter(&frame, look.black);
    let p = if args.has("--small") {
        develop::develop_small(&frame, &look, 1)
    } else {
        develop::develop(&frame, &look)
    };
    let out = args
        .value("--out")
        .map_or_else(|| Path::new(path).with_extension("jpg"), PathBuf::from);
    write_whole(&out, &jpeg::encode(&p, 92)?)?;
    Ok(
        json!({"ok": true, "path": out, "width": p.width, "height": p.height, "mean": m.mean, "bright": m.bright,
              "clipped": m.clipped, "red_gain": m.red_gain, "blue_gain": m.blue_gain}),
    )
}

fn serve(args: &Args) -> Result<(), String> {
    let live = match args.value("--live") {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("--live DIR is missing")?)
            .join("osmund-camera"),
    };
    std::fs::create_dir_all(&live).map_err(|e| format!("{}: {e}", live.display()))?;
    let (send, commands) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout();
    let mut s = Serve {
        out: &mut out,
        live,
        photos: photos_dir(args),
        ev: 0.0,
        count: 0,
        allowed,
    };

    let result = (|| {
        if let Some(from) = args.value("--from") {
            let mut source = saved(args, from)?;
            let look = Look::default();
            s.say(&json!({"event": "ready", "lens": "0.7x"}))?;
            loop {
                match s.run(&mut source, &look, &commands)? {
                    Next::Quit => return Ok(()),
                    Next::Lens(name) => s.say(&json!({"event": "ready", "lens": name}))?,
                    Next::Photo(path) => {
                        let path = path.map_or_else(|| fresh_name(&s.photos, "IMG", "jpg"), Ok)?;
                        photo(&mut source, &look, s.ev, None, &path)?;
                        s.say(&json!({"event": "photo", "path": path}))?;
                    }
                }
            }
        }
        let mut name = args.value("--lens").unwrap_or("0.7x").to_owned();
        let mut light = None;
        'lens: loop {
            allowed()?;
            let (l, n) = pick(&name)?;
            let (camera, look) = (Camera::new(l, &n), look_for(l));
            s.say(&json!({"event": "ready", "lens": l.name}))?;
            loop {
                let mut source = camera.start(l.live, light, 1.0 / 24.0)?;
                let next = s.run(&mut source, &look, &commands)?;
                light = Some(source.now());
                drop(source);
                match next {
                    Next::Quit => return Ok(()),
                    Next::Lens(want) => match pick(&want) {
                        Ok(_) => {
                            (name, light) = (want, None);
                            continue 'lens;
                        }
                        // The lens on screen keeps running
                        Err(e) => s.say(&json!({"event": "error", "message": e}))?,
                    },
                    Next::Photo(path) => {
                        allowed()?;
                        let path = path.map_or_else(|| fresh_name(&s.photos, "IMG", "jpg"), Ok)?;
                        let mut full = camera.start(l.photo, light, 0.125)?;
                        light = Some(photo(&mut full, &look, s.ev, None, &path)?);
                        s.say(&json!({"event": "photo", "path": path}))?;
                    }
                }
            }
        }
    })();
    for i in 0..3 {
        let _ = std::fs::remove_file(s.live.join(format!("live-{i}.ppm")));
    }
    if let Err(e) = &result {
        let _ = s.say(&json!({"event": "error", "message": e, "stopped": true}));
    }
    result
}

fn main() -> ExitCode {
    let args = Args(std::env::args().skip(1).collect());
    let answer = match args.0.first().map(String::as_str) {
        Some("list") => Ok(list()),
        Some("capture") => capture(&args),
        Some("develop") => develop_file(&args),
        Some("serve") => {
            return if serve(&args).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match answer {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            ExitCode::FAILURE
        }
    }
}
