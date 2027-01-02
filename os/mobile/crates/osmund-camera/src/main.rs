//! `osmund-camera`: see `--help`.

use osmund_camera::control;
use osmund_camera::cores;
use osmund_camera::develop::{self, Look};
use osmund_camera::fine;
use osmund_camera::fit;
use osmund_camera::frame::FrameFile;
use osmund_camera::jpeg;
use osmund_camera::lens::{self, Lens, LENSES};
use osmund_camera::raw::{self, Bayer};
use osmund_camera::serve::{fresh_name, single, tidy, write_whole, Next, Serve};
use osmund_camera::shots;
use osmund_camera::source::{Camera, Eye, Saved, Source};
use osmund_camera::torch::Torch;
use osmund_camera::wish::Wish;
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Instant, SystemTime};

const HELP: &str = "osmund-camera: photos, video and a live picture from raw sensor frames

  osmund-camera list
  osmund-camera capture [--lens 0.7x] [--out FILE] [--raw FILE] [--ev N]
  osmund-camera serve [--lens 0.7x] [--live DIR] [--photos DIR] [--sharp] [--control]
      [--live-file FILE [--live-size WxH]] [--with SETTINGS] [--timing]
      commands on standard input, events on standard output, one JSON object a line;
      with --control, commands come through tell instead;
      with --live-file, the live picture goes into that one file (os/mobile/camera/INTERFACE.md),
      not into a new PNG in DIR each time; --live-size crops and scales it to exactly that, up to 1440x1920;
      --with takes what tell can set, all at once: '{\"ratio\":\"16:9\",\"flash\":\"auto\"}';
      --timing says every two seconds how well it keeps up
  osmund-camera tell photo | record | pause | resume | stop | quit | lens NAME | size WxH [--live DIR]
      | pano start | pano stop
      | ev -3..3 | shadow -1..1 | warmth -1..1 | aperture 1.4..16 | zoom 1..4.3
      | ratio 4:3 | 16:9 | 1:1 | flash off | on | auto | torch | torch on | off
      | mode photo | portrait | night | video | panorama | pro
      | film 1080p60 | 1080p30 | 1080p24 | 720p60 | 720p30 | 720p24
      | wb auto | daylight | cloudy | tungsten | fluorescent | shade | 2500..10000
      | iso auto | 100..3200 | shutter auto | 1/4000..1/2 | focus auto | near | mid | far | 0..1
      | metering matrix | centre | spot
      | hdr on | off | raw on | off | motion on | off | eis on | off | scan on | off | level on | off
      | lock on | off | meter X Y (0 to 1 across and down the picture) | meter auto
  osmund-camera check [--lens 0.7x] [--pattern 2] [--seconds 5] [--raw FILE]
      for bringing a camera up: counts the pictures that arrive and keeps the last one raw
  osmund-camera develop RAW --size WxH [--stride N] [--bayer rggb] [--frame N]
      [--out FILE] [--black 64] [--gain N] [--corners N] [--turn 0-3] [--small]

  --from RAW --size WxH   use a saved raw frame instead of the camera (capture, serve)
  --pretend               with --from: as slow as the phone's sensor, and it answers light settings like it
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
    Saved::read(
        Path::new(path),
        s,
        stride,
        bayer(args)?,
        args.has("--pretend"),
    )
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

/// Finds a lens, or says plainly why there is no picture.
fn pick(name: &str) -> Result<(&'static Lens, lens::Found), String> {
    let l = LENSES
        .iter()
        .find(|l| l.name == name)
        .ok_or_else(|| format!("Linux has no driver for the {name} lens yet"))?;
    let found = lens::find(l)?
        .ok_or_else(|| format!("The {name} lens isn't running: its driver isn't loaded"))?;
    Ok((l, found))
}

fn list() -> Value {
    let (discovered, trouble) = lens::discover();
    let lenses: Vec<Value> = discovered
        .into_iter()
        .map(|d| {
            let l = d.lens;
            json!({"lens": l.name, "sensor": l.sensor, "facing": lens::facing(l),
                   "ready": d.found.is_some(),
                   "photo": [l.photo.0, l.photo.1], "live": [l.live.0 / 2, l.live.1 / 2]})
        })
        .collect();
    json!({"ok": true, "camera_allowed": allowed().is_ok(), "lenses": lenses, "error": trouble})
}

/// A lens, or the saved frame that stands in for it.
fn open(args: &Args, name: &str) -> Result<Box<dyn Eye>, String> {
    if let Some(from) = args.value("--from") {
        let mirror = lens::by_name(name).map_or(name == "front", |l| l.mirror);
        return Ok(Box::new(saved(args, from)?.with_lens(name, mirror)));
    }
    let (l, found) = pick(name)?;
    Ok(Box::new(Camera::open(l, found)?))
}

fn capture(args: &Args) -> Result<Value, String> {
    allowed()?;
    let started = Instant::now();
    let wish = Wish {
        ev: args.number("--ev")?.unwrap_or(0.0),
        ..Wish::default()
    };
    let out = match args.value("--out") {
        Some(p) => PathBuf::from(p),
        None => fresh_name(&photos_dir(args), "IMG", "jpg", SystemTime::now())?,
    };
    let eye = open(args, args.value("--lens").unwrap_or("0.7x"))?;
    let (frame, meter, light) = single(&*eye, &wish)?;
    let caught = started.elapsed();
    if let Some(p) = args.value("--raw") {
        write_whole(
            Path::new(p),
            &raw::pack10(&frame, default_stride(frame.width)),
        )?;
    }
    let look = Look {
        gain: Some(develop::lift(&meter, wish.ev, false)),
        ..eye.look()
    };
    save(&frame, &look, &meter, &out)?;
    Ok(
        json!({"ok": true, "path": out, "seconds_of_light": light.0, "amplification": light.1,
              "caught_ms": caught.as_millis() as u64, "took_ms": started.elapsed().as_millis() as u64}),
    )
}

/// Develops a frame in full and writes it as JPEG.
fn save(
    frame: &raw::Raw,
    look: &Look,
    m: &develop::Meter,
    out: &Path,
) -> Result<(usize, usize), String> {
    let (size, threads) = (fine::size(frame, look.turns), cores::threads(8));
    let (mut room, mut pixels) = (Vec::new(), vec![[0; 4]; size.0 * size.1]);
    fine::develop(frame, look, m, &mut room, &mut pixels, threads);
    write_whole(out, &jpeg::encode_screen(size, &pixels, 93, threads)?)?;
    Ok(size)
}

fn check(args: &Args) -> Result<Value, String> {
    allowed()?;
    let (l, found) = pick(args.value("--lens").unwrap_or("0.7x"))?;
    let mut camera = Camera::open(l, found)?;
    camera.pattern = args.number("--pattern")?.unwrap_or(0);
    let seconds: f32 = args.number("--seconds")?.unwrap_or(5.0f32).clamp(1.0, 60.0);
    let mut live = camera.begin(l.live, None, 1.0 / 30.0)?;
    let started = Instant::now();
    let (mut count, mut last, mut trouble) = (0u32, None, None);
    while started.elapsed().as_secs_f32() < seconds {
        match live.frame() {
            Ok(f) => {
                count += 1;
                last = Some(f);
            }
            Err(e) => {
                trouble = Some(e);
                break;
            }
        }
    }
    let took = started.elapsed().as_secs_f32();
    drop(live);
    let meter = last.as_ref().map(|f| develop::meter(f, l.black));
    if let (Some(f), Some(p)) = (&last, args.value("--raw")) {
        write_whole(Path::new(p), &raw::pack10(f, default_stride(f.width)))?;
    }
    Ok(
        json!({"ok": trouble.is_none(), "pictures": count, "seconds": took, "error": trouble,
              "width": l.live.0, "height": l.live.1, "mean": meter.map(|m| m.mean), "clipped": meter.map(|m| m.clipped)}),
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
        ..Look::default()
    };
    let m = develop::meter(&frame, look.black);
    let out = args
        .value("--out")
        .map_or_else(|| Path::new(path).with_extension("jpg"), PathBuf::from);
    let (width, height) = if args.has("--small") {
        let p = develop::develop_small(&frame, &look, 1);
        write_whole(&out, &jpeg::encode(&p, 92)?)?;
        (p.width, p.height)
    } else {
        save(&frame, &look, &m, &out)?
    };
    Ok(
        json!({"ok": true, "path": out, "width": width, "height": height, "mean": m.mean, "bright": m.bright,
              "clipped": m.clipped, "red_gain": m.red_gain, "blue_gain": m.blue_gain}),
    )
}

fn live_dir(args: &Args) -> Result<PathBuf, String> {
    match (args.value("--live"), std::env::var_os("XDG_RUNTIME_DIR")) {
        (Some(d), _) => Ok(d.into()),
        (None, Some(d)) => Ok(PathBuf::from(d).join("osmund-camera")),
        _ => Err("--live DIR is missing".to_owned()),
    }
}

fn tell(args: &Args) -> Result<Value, String> {
    // A brightness of -1 begins like an option, so only whole names of ours end the command
    let words: Vec<&str> = args.0[1..]
        .iter()
        .map(String::as_str)
        .take_while(|a| !a.starts_with("--"))
        .collect();
    let number = |v: &str| {
        v.parse::<f64>()
            .map_err(|_| format!("{v} isn't a number it can use"))
    };
    let command = match *words.as_slice() {
        [c @ ("photo" | "record" | "pause" | "resume" | "stop" | "quit")] => json!({"do": c}),
        ["pano", "start"] => json!({"do": "pano_start"}),
        ["pano", "stop"] => json!({"do": "pano_stop"}),
        ["lens", name] => json!({"do": "lens", "lens": name}),
        ["size", v] => {
            fit::parse(v)?;
            json!({"do": "size", "size": v})
        }
        ["meter", "auto"] => json!({"do": "meter"}),
        ["meter", x, y] => json!({"do": "meter", "x": number(x)?, "y": number(y)?}),
        [c @ ("ev" | "shadow" | "warmth" | "aperture" | "zoom"), v] => {
            json!({"do": c, "value": number(v)?})
        }
        [c @ ("torch" | "lock" | "hdr" | "raw" | "dng" | "motion" | "eis" | "scan" | "level"), v @ ("on" | "off")] =>
        {
            json!({"do": c, "value": v == "on"})
        }
        [c @ ("ratio" | "flash" | "mode" | "film" | "wb" | "iso" | "shutter" | "focus"
        | "metering"), v] => {
            let command = json!({"do": c, "value": v});
            Wish::default().hear(&command)?;
            command
        }
        _ => return Err("osmund-camera --help says what it can be told".to_owned()),
    };
    control::tell(&live_dir(args)?, &command.to_string())?;
    Ok(json!({"ok": true}))
}

/// Where a small picture of the last photo is kept.
fn last_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("osmund/camera"))
}

/// Ends with a plain reason the app can show.
fn stopped(e: String) -> Result<(), String> {
    println!(
        "{}",
        json!({"event": "error", "message": e, "stopped": true})
    );
    Err(e)
}

fn serve(args: &Args) -> Result<(), String> {
    let began = Instant::now();
    let mut wish = Wish::default();
    if let Some(text) = args.value("--with") {
        match serde_json::from_str(text) {
            Ok(v) => wish.all(&v),
            Err(_) => return stopped("--with isn't JSON".to_owned()),
        }
    }
    // First of all what there is, so that the app can draw itself
    let torch = Torch::new(
        std::env::var_os("OSMUND_TORCH_HELPER")
            .map_or_else(|| "/usr/lib/osmund/torch".into(), PathBuf::from),
    );
    let mut there = list();
    if args.value("--from").is_some() {
        if let Some(arr) = there["lenses"].as_array_mut() {
            for entry in arr {
                entry["ready"] = true.into();
            }
        }
        there["error"] = Value::Null;
    }
    there["event"] = "lenses".into();
    there["torch"] = torch.there.into();
    if let Some((path, small)) = last_dir().and_then(|d| shots::last(&d)) {
        there["last"] = json!({"path": path, "small": small});
    }
    println!("{there}");
    if let Err(e) = allowed() {
        return stopped(e);
    }
    let ready = |name: &str| {
        there["lenses"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|l| l["lens"] == name && l["ready"] == true)
    };
    let mut name = args.value("--lens").unwrap_or_default().to_owned();
    if !ready(&name) {
        match LENSES.iter().find(|l| ready(l.name)) {
            Some(l) => name = l.name.to_owned(),
            // Not a fault: the app says so in its own words
            None => return Ok(()),
        }
    }

    let live = match live_dir(args) {
        Ok(d) => d,
        Err(e) => return stopped(e),
    };
    let fit = match args.value("--live-size").map(fit::parse).transpose() {
        Ok(f) => f,
        Err(e) => return stopped(e),
    };
    if let Err(e) = std::fs::create_dir_all(&live) {
        return stopped(format!("{}: {e}", live.display()));
    }
    let (send, commands) = std::sync::mpsc::channel();
    let control = if args.has("--control") {
        match control::listen(&live, send) {
            Ok(c) => Some(c),
            Err(e) => return stopped(e),
        }
    } else {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        None
    };
    tidy(&live);
    let frame = match args
        .value("--live-file")
        .map(|p| FrameFile::open(Path::new(p)))
        .transpose()
    {
        Ok(f) => f,
        Err(e) => return stopped(e),
    };
    let mut out = std::io::stdout();
    let mut s = Serve::new(
        &mut out,
        live.clone(),
        photos_dir(args),
        last_dir(),
        allowed,
    );
    s.frame = frame;
    s.fit = fit;
    s.step = if args.has("--sharp") { 1 } else { 2 };
    s.wish = wish;
    s.torch = torch;
    s.timing = args.has("--timing");
    s.began = began;

    let ready_names: Vec<String> = there["lenses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["ready"] == true)
        .filter_map(|l| l["lens"].as_str().map(str::to_owned))
        .collect();
    let result = (|| {
        let mut eye = open(args, &name)?;
        loop {
            s.say(&json!({"event": "ready", "lens": eye.name()}))?;
            loop {
                match s.run(&*eye, &commands)? {
                    Next::Quit => return Ok(()),
                    Next::Lens(want) => {
                        let target = if want == "flip" {
                            let refs: Vec<&str> = ready_names.iter().map(String::as_str).collect();
                            match lens::flip_target(eye.name(), &refs) {
                                Some(next) => next.to_owned(),
                                None => {
                                    s.say(&json!({"event": "error", "message": "No other lens is ready to switch to"}))?;
                                    continue;
                                }
                            }
                        } else {
                            want
                        };
                        match open(args, &target) {
                            Ok(other) => {
                                eye = other;
                                break;
                            }
                            // The lens on screen keeps running
                            Err(e) => s.say(&json!({"event": "error", "message": e}))?,
                        }
                    }
                }
            }
            allowed()?;
        }
    })();
    // "None yet": the last picture doesn't stay in memory. The camera is free again, and photos are finished
    s.frame = None;
    let _ = s.finish();
    drop(s);
    tidy(&live);
    drop(control);
    result.or_else(stopped)
}

fn main() -> ExitCode {
    let args = Args(std::env::args().skip(1).collect());
    cores::stay_on_fast();
    let answer = match args.0.first().map(String::as_str) {
        Some("list") => Ok(list()),
        Some("capture") => capture(&args),
        Some("develop") => develop_file(&args),
        Some("tell") => tell(&args),
        Some("check") => check(&args),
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
