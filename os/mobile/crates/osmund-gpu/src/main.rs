//! Tries the phone's graphics chip step by step. Nothing is shown on the screen.

mod chip;
mod scenes;
mod sys;
mod watch;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::{Duration, Instant};

use sys::{Gl, On};
use watch::Log;

const HELP: &str = "osmund-gpu STEP [--on-processor]
Each step stops at the first thing that is wrong. From harmless to heavy:
  look       what the kernel and the graphics library say about the chip. Sends no job
  empty-job  one job that does nothing
  one-number one job that writes one number into memory
  clear      a small picture in one colour
  draw       triangles, textures, blending, depth, and one picture as large as the screen
  moving     60 pictures in a row that change a little
  share      draws into memory of the display, which is not shown
  load [S]   S seconds of hard work (60 if not given), with temperature and clock
Run it as root, as only root can read the kernel's log. --on-processor tries the program itself without the chip.";

type Outcome = Result<(), String>;

struct Run {
    log: Option<Log>,
    on_processor: bool,
    jobs: Option<u64>,
}

impl Run {
    fn new(on_processor: bool) -> Result<Self, String> {
        let log = match Log::new() {
            Ok(log) => Some(log),
            Err(_) if on_processor => None,
            Err(e) => {
                return Err(format!(
                    "the kernel's log can't be read, so a fault would go unseen: {e}"
                ))
            }
        };
        Ok(Self {
            log,
            on_processor,
            jobs: watch::jobs_ended(),
        })
    }

    /// Does one thing, then asks the kernel whether it was all right.
    fn part<T>(&mut self, what: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        say(&format!("  {what} ..."));
        if let Some(log) = &mut self.log {
            log.mark(what);
        }
        let started = Instant::now();
        let result = f();
        let took = started.elapsed();
        // A hung job is only noticed by the kernel after half a second
        thread::sleep(Duration::from_millis(if result.is_ok() {
            100
        } else {
            700
        }));
        self.kernel_is_happy()?;
        let value = result.map_err(|e| format!("{what}: {e}"))?;
        say(&format!(
            "  {what}: good, {:.1} ms",
            took.as_secs_f64() * 1000.0
        ));
        Ok(value)
    }

    fn kernel_is_happy(&mut self) -> Outcome {
        let complaints = self.log.as_mut().map(Log::complaints).unwrap_or_default();
        if complaints.is_empty() {
            return Ok(());
        }
        Err(format!(
            "the kernel complains:\n    {}",
            complaints.join("\n    ")
        ))
    }

    fn gl(&self) -> Result<Gl, String> {
        let gl = open_gl(self.on_processor)?;
        self.right_one(&gl)?;
        Ok(gl)
    }

    fn right_one(&self, gl: &Gl) -> Outcome {
        let name = gl.renderer();
        if name.contains("Mali") == self.on_processor {
            return Err(format!(
                "the wrong one draws: {name}. Is OSmund's Mesa used (with-gpu)?"
            ));
        }
        Ok(())
    }
}

fn say(line: &str) {
    println!("{line}");
    let _ = io::stdout().flush();
}

fn open(path: &str) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("{path}: {e}"))
}

/// The first device whose driver has this name, among those whose file starts like this.
fn find(driver: &str, start: &str) -> Result<(String, File), String> {
    let mut names: Vec<_> = fs::read_dir("/dev/dri")
        .map_err(|e| format!("/dev/dri: {e}"))?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(start))
        .collect();
    names.sort();
    for name in names {
        let path = format!("/dev/dri/{name}");
        let Ok(file) = open(&path) else { continue };
        if start == "card" {
            sys::leave_screen_alone(&file);
        }
        if sys::driver(&file).is_ok_and(|(d, _)| d == driver) {
            return Ok((path, file));
        }
    }
    Err(format!("no {start} device with the driver {driver}"))
}

fn render_device() -> Result<(String, File), String> {
    find("panfrost", "renderD")
}

fn look(run: &mut Run) -> Outcome {
    if !run.on_processor {
        let (path, device) = render_device()?;
        let (name, v) = sys::driver(&device).map_err(|e| e.to_string())?;
        say(&format!("  {path}: {name} {}.{}.{}", v[0], v[1], v[2]));
        // Numbers of enum drm_panfrost_param
        let all = [
            ("model", 0),
            ("revision", 1),
            ("cores", 2),
            ("address spaces", 6),
            ("L2", 8),
            ("tiler", 10),
            ("memory", 11),
            ("MMU", 12),
            ("threads per core", 14),
            ("coherency", 17),
            ("thread storage", 39),
            ("AFBC", 40),
        ];
        for (what, param) in all {
            match sys::panfrost_param(&device, param) {
                Ok(v) => say(&format!("  {what}: {v:#x}")),
                Err(e) => say(&format!("  {what}: {e}")),
            }
        }
    }
    let on_processor = run.on_processor;
    let gl = run.part("open the graphics library", || open_gl(on_processor))?;
    say(&format!(
        "  {} | {} | EGL by {}",
        gl.renderer(),
        gl.version(),
        gl.vendor
    ));
    run.right_one(&gl)?;
    drop(gl);
    if let (Some(before), Some(now)) = (run.jobs, watch::jobs_ended()) {
        say(&format!(
            "  jobs the chip ended meanwhile: {}",
            now - before
        ));
    }
    Ok(())
}

fn open_gl(on_processor: bool) -> Result<Gl, String> {
    if on_processor {
        Gl::new(On::Software)
    } else {
        Gl::new(On::Chip(&render_device()?.0))
    }
}

fn clear(run: &mut Run) -> Outcome {
    let gl = run.gl()?;
    for (w, h) in [(16, 16), (64, 64), (300, 200)] {
        run.part(&format!("clear {w} x {h}"), || {
            let t = gl.texture(w, h, None, sys::LINEAR, sys::LINEAR);
            gl.draw_into(t, w, h, false)?;
            gl.clear([0.2, 0.4, 0.6, 1.0], sys::COLOR);
            let pixels = gl.read(w, h);
            gl.check("clear")?;
            match pixels
                .as_chunks::<4>()
                .0
                .iter()
                .position(|p| *p != [51, 102, 153, 255])
            {
                None => Ok(()),
                Some(i) => Err(format!(
                    "pixel {i} is {:?} and not [51, 102, 153, 255]",
                    &pixels[i * 4..i * 4 + 4]
                )),
            }
        })?;
    }
    Ok(())
}

/// Lets the system's own Mesa draw the same pictures on the processor, in a program of its own.
fn references(dir: &Path) -> Outcome {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(me);
    c.arg("pictures").arg(dir);
    for ours in [
        "LD_LIBRARY_PATH",
        "LIBGL_DRIVERS_PATH",
        "GBM_BACKENDS_PATH",
        "__EGL_VENDOR_LIBRARY_FILENAMES",
        "PAN_MESA_DEBUG",
    ] {
        c.env_remove(ours);
    }
    let status = c.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("the processor could not draw the pictures to compare with".into())
    }
}

fn file_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(name.replace(' ', "-")).with_extension("rgba")
}

fn pictures(dir: &Path) -> Outcome {
    let gl = Gl::new(On::Software)?;
    for name in scenes::NAMES {
        fs::write(file_of(dir, name), scenes::draw(&gl, name)?.rgba).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn draw(run: &mut Run) -> Outcome {
    let dir = std::env::temp_dir().join(format!("osmund-gpu-{}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let result = draw_all(run, &dir);
    if result.is_ok() {
        let _ = fs::remove_dir_all(&dir);
    } else {
        say(&format!("  the pictures are in {}", dir.display()));
    }
    result
}

fn draw_all(run: &mut Run, dir: &Path) -> Outcome {
    references(dir)?;
    let gl = run.gl()?;
    for name in scenes::NAMES {
        let want = fs::read(file_of(dir, name)).map_err(|e| e.to_string())?;
        run.part(name, || {
            let got = scenes::draw(&gl, name)?;
            let off = scenes::difference(&got.rgba, &want);
            if off > scenes::ALLOWED {
                let own = dir.join(format!("chip-{}.rgba", name.replace(' ', "-")));
                let _ = fs::write(own, &got.rgba);
                return Err(format!(
                    "{off:.2} % of the {} x {} pixels differ from the processor's",
                    got.w, got.h
                ));
            }
            say(&format!(
                "    {off:.3} % of the pixels differ from the processor's"
            ));
            Ok(())
        })?;
    }
    Ok(())
}

fn moving(run: &mut Run) -> Outcome {
    let gl = run.gl()?;
    run.part("60 pictures in a row", || {
        scenes::moving(&gl, 60, || Ok(()))
    })
}

/// Draws into shared memory and looks at it with the processor. XRGB: the fourth byte means nothing.
fn share_one(gl: &Gl, fd: &std::os::fd::OwnedFd, pitch: u32) -> Outcome {
    const SIZE: i32 = 256;
    let t = gl.import(fd, SIZE, SIZE, pitch)?;
    gl.draw_into(t, SIZE, SIZE, false)?;
    gl.clear([1.0, 0.4, 0.2, 1.0], sys::COLOR);
    gl.on(sys::SCISSOR, true);
    gl.scissor(0, 0, 100, 50);
    gl.clear([0.0, 0.2, 1.0, 1.0], sys::COLOR);
    gl.on(sys::SCISSOR, false);
    gl.finish();
    gl.check("drawing into shared memory")?;
    let pixels = sys::look_at(fd, pitch as usize * SIZE as usize).map_err(|e| e.to_string())?;
    for y in 0..SIZE as usize {
        for x in 0..SIZE as usize {
            let want = if x < 100 && y < 50 {
                0x0033ff
            } else {
                0xff6633
            };
            let got = pixels[y * pitch as usize / 4 + x] & 0xff_ffff;
            if got != want {
                return Err(format!(
                    "the pixel at {x},{y} is {got:06x} and not {want:06x}"
                ));
            }
        }
    }
    Ok(())
}

fn share(run: &mut Run) -> Outcome {
    if run.on_processor {
        return Err("this step needs the phone's display driver".into());
    }
    let (path, card) = find("gs-decon", "card")?;
    say(&format!("  the display is {path}. Nothing is shown on it"));
    let gl = run.gl()?;
    run.part("draw into the display's memory", || {
        let picture = sys::Scanout::new(&card, 256, 256)
            .map_err(|e| format!("no memory from the display: {e}"))?;
        // Clean first, or an old picture could pass for a new one
        let mut words = picture.words().map_err(|e| e.to_string())?;
        for i in 0..words.len() {
            words.set(i, 0);
        }
        drop(words);
        share_one(
            &gl,
            &picture.share().map_err(|e| e.to_string())?,
            picture.pitch,
        )
    })?;
    drop(gl);
    run.part("the same, asked for as a compositor does", || {
        let gl = Gl::new(On::Display(&card))?;
        if !gl.renderer().contains("Mali") {
            return Err(format!("the wrong one draws: {}", gl.renderer()));
        }
        let (fd, pitch) = gl.screen_picture(256, 256)?;
        share_one(&gl, &fd, pitch)
    })
}

fn load(run: &mut Run, seconds: u64) -> Outcome {
    const W: i32 = 720;
    const H: i32 = 1560;
    let gl = run.gl()?;
    let t = gl.texture(W, H, None, sys::LINEAR, sys::LINEAR);
    gl.draw_into(t, W, H, false)?;
    let p = gl.program(scenes::COVER_VERTEX, scenes::WORK_FRAGMENT)?;
    let picture = |rounds: u32| {
        gl.set_count(p, c"rounds", rounds);
        gl.triangles(None, 3);
        gl.finish();
    };
    // The kernel ends a job after 500 ms, and the clock may drop to a fifth when it gets warm
    const LONGEST: Duration = Duration::from_millis(40);
    let mut rounds = 4;
    run.part("find out how much work is 40 ms", || {
        while rounds < 1 << 16 {
            let started = Instant::now();
            picture(rounds * 2);
            if started.elapsed() > LONGEST / 2 {
                break;
            }
            rounds *= 2;
        }
        gl.check("work")
    })?;
    say(&format!("  {rounds} rounds for each pixel"));
    if let Some(log) = &mut run.log {
        log.mark("load");
    }
    let started = Instant::now();
    let mut last = started;
    let (mut drawn, mut before) = (0u32, 0u32);
    while started.elapsed() < Duration::from_secs(seconds) {
        let one = Instant::now();
        let used = rounds;
        picture(used);
        drawn += 1;
        if one.elapsed() > 2 * LONGEST && rounds > 4 {
            rounds /= 2;
        }
        if last.elapsed() < Duration::from_secs(1) {
            continue;
        }
        let pixels = gl.read(W, H);
        gl.check("load")?;
        run.kernel_is_happy()?;
        for i in (0..(W * H) as usize).step_by(997) {
            let (x, y) = (i as u32 % W as u32, i as u32 / W as u32);
            if pixels[i * 4..i * 4 + 4] != scenes::work(x, y, used) {
                return Err(format!(
                    "wrong result at {x},{y} after {} s",
                    started.elapsed().as_secs()
                ));
            }
        }
        let all = watch::temperatures();
        let shown: Vec<_> = all
            .iter()
            .filter(|(n, _)| {
                ["gpu", "battery", "big", "skin"]
                    .iter()
                    .any(|w| n.contains(w))
            })
            .map(|(n, t)| format!("{n} {t:.0}"))
            .collect();
        let clock = watch::clock().map_or("?".into(), |c| c.to_string());
        let rate = f64::from(drawn - before) / last.elapsed().as_secs_f64();
        say(&format!(
            "  {:3} s  {clock} MHz  {rate:.0} pictures/s  {}",
            started.elapsed().as_secs(),
            shown.join("  ")
        ));
        if let Some(why) = watch::too_warm(&all) {
            return Err(format!("{why}. Stopped before it gets warmer"));
        }
        (last, before) = (Instant::now(), drawn);
    }
    Ok(())
}

fn step(args: &[String]) -> Outcome {
    let on_processor = args.iter().any(|a| a == "--on-processor");
    let args: Vec<_> = args
        .iter()
        .filter(|a| *a != "--on-processor")
        .map(String::as_str)
        .collect();
    let (name, seconds) = match args[..] {
        ["pictures", dir] => return pictures(Path::new(dir)),
        ["load", s] => (
            "load",
            s.parse()
                .ok()
                .filter(|s| (1..=600).contains(s))
                .ok_or("1 to 600 seconds")?,
        ),
        [name] if !name.starts_with('-') => (name, 60),
        _ => return Err(HELP.into()),
    };
    // If a call into the kernel never comes back, this still ends
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(60 + seconds));
        say("STOPPED: no answer for too long");
        std::process::exit(3);
    });
    let mut run = Run::new(on_processor)?;
    say(&format!("{name}:"));
    let job = |run: &mut Run, what, f: fn(&File) -> io::Result<Outcome>| {
        let device = render_device()?.1;
        run.part(what, || f(&device).map_err(|e| e.to_string())?)
    };
    match name {
        "look" => look(&mut run),
        "empty-job" => job(&mut run, "one empty job", chip::nothing),
        "one-number" => job(&mut run, "one number", chip::one_number),
        "clear" => clear(&mut run),
        "draw" => draw(&mut run),
        "moving" => moving(&mut run),
        "share" => share(&mut run),
        "load" => load(&mut run, seconds),
        _ => return Err(HELP.into()),
    }?;
    say(&format!("{name}: PASSED"));
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match step(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            say(&format!("STOPPED: {e}"));
            ExitCode::FAILURE
        }
    }
}
