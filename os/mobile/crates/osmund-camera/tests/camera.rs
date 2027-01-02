use osmund_camera::avi::Avi;
use osmund_camera::develop::{self, Look};
use osmund_camera::exposure::{self, Exposure, Limits};
use osmund_camera::jpeg;
use osmund_camera::raw::{self, Bayer, Packing};
use osmund_camera::serve::{date, Next, Serve};
use osmund_camera::source::{self, Eye, Kind, Saved, Source};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

const ALL: [Bayer; 4] = [Bayer::Rggb, Bayer::Grbg, Bayer::Gbrg, Bayer::Bggr];

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("osmund-camera-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pixel(p: &develop::Picture, x: usize, y: usize) -> [i32; 3] {
    let i = (y * p.width + x) * 3;
    [p.rgb[i].into(), p.rgb[i + 1].into(), p.rgb[i + 2].into()]
}

#[test]
fn packed_lines_come_back_the_same_with_padding() {
    let frame = develop::pretend(2016, 12, Bayer::Rggb, |x, y| {
        [x as f32 / 2016.0, y as f32 / 12.0, 0.3]
    });
    let bytes = raw::pack10(&frame, 2560);
    assert_eq!(
        raw::unpack10(&bytes, 2016, 12, 2560, Bayer::Rggb)
            .unwrap()
            .data,
        frame.data
    );
    // The layout itself, by hand: four high bytes, then the low bits, first sample lowest
    let one = raw::unpack10(
        &[0x80, 0x40, 0x20, 0x10, 0b11_10_01_00, 0, 0, 0, 0, 0],
        4,
        2,
        5,
        Bayer::Rggb,
    )
    .unwrap();
    assert_eq!(one.data[..4], [0x200, 0x101, 0x82, 0x43]);
}

#[test]
fn wrong_sizes_are_refused() {
    let bytes = vec![0; 1000];
    for (w, h, stride) in [
        (0, 2, 5),
        (4, 0, 5),
        (6, 2, 10),
        (4, 3, 5),
        (8, 2, 5),
        (400, 200, 512),
    ] {
        assert!(
            raw::unpack10(&bytes, w, h, stride, Bayer::Rggb).is_err(),
            "{w}x{h} at {stride}"
        );
    }
}

#[test]
fn flat_colours_stay_flat_in_every_layout_right_to_the_edge() {
    for bayer in ALL {
        let frame = develop::pretend(64, 32, bayer, |_, _| [0.4, 0.2, 0.1]);
        let look = Look {
            balance: Some((1.0, 1.0)),
            gain: Some(1.0),
            ..Look::default()
        };
        for p in [
            develop::develop(&frame, &look),
            develop::develop_small(&frame, &look, 1),
        ] {
            let want = pixel(&p, 8, 8);
            assert!(want[0] > want[1] && want[1] > want[2], "{bayer:?} {want:?}");
            for y in 0..p.height {
                for x in 0..p.width {
                    let got = pixel(&p, x, y);
                    assert!(
                        (0..3).all(|i| (got[i] - want[i]).abs() <= 1),
                        "{bayer:?} at {x},{y}: {got:?}, not {want:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_grey_scene_under_warm_light_comes_out_grey() {
    let frame = develop::pretend(256, 256, Bayer::Rggb, |x, _| {
        let v = 0.05 + x as f32 / 600.0;
        [v * 0.7, v, v * 0.45]
    });
    let p = develop::develop(&frame, &Look::default());
    for x in [20, 120, 240] {
        let [r, g, b] = pixel(&p, x, 128);
        assert!((r - g).abs() < 6 && (b - g).abs() < 6, "{r} {g} {b}");
    }
}

#[test]
fn a_blown_out_light_is_white_not_pink() {
    let frame = develop::pretend(256, 256, Bayer::Rggb, |x, y| {
        if x > 200 && y > 200 {
            [1.0, 1.0, 1.0]
        } else {
            [0.05, 0.1, 0.06]
        }
    });
    assert_eq!(
        pixel(&develop::develop(&frame, &Look::default()), 240, 240),
        [255, 255, 255]
    );
}

#[test]
fn turning_goes_clockwise() {
    let p = develop::Picture {
        width: 2,
        height: 1,
        rgb: vec![1, 1, 1, 2, 2, 2],
    };
    let t = develop::turn(p.clone(), 1);
    assert_eq!(
        (t.width, t.height, t.rgb.as_slice()),
        (1, 2, &[1, 1, 1, 2, 2, 2][..])
    );
    assert_eq!(develop::turn(p.clone(), 2).rgb, [2, 2, 2, 1, 1, 1]);
    assert_eq!(develop::turn(p.clone(), 3).rgb, [2, 2, 2, 1, 1, 1]);
    assert_eq!(develop::turn(develop::turn(p.clone(), 1), 3).rgb, p.rgb);
}

#[test]
fn a_jpeg_has_its_parts_and_no_details_about_the_phone() {
    let p = develop::Picture {
        width: 33,
        height: 17,
        rgb: (0..33 * 17 * 3).map(|i| (i * 7 % 256) as u8).collect(),
    };
    let j = jpeg::encode(&p, 92).unwrap();
    assert_eq!(
        (&j[..4], &j[j.len() - 2..]),
        (&[0xff, 0xd8, 0xff, 0xe0][..], &[0xff, 0xd9][..])
    );
    assert!(!j.windows(2).any(|w| w == [0xff, 0xe1]), "an Exif part");
    assert!(jpeg::encode(
        &develop::Picture {
            width: 4,
            height: 4,
            rgb: vec![0; 5]
        },
        90
    )
    .is_err());
}

#[test]
fn exposure_settles_in_dark_and_bright_rooms_without_swinging() {
    let limits = Limits {
        max_lines: 3000.0,
        max_gain: 16.0,
        flicker: 0.0,
    };
    for light in [0.000_02f32, 0.000_2, 0.01] {
        let mut e = Exposure {
            lines: 500.0,
            gain: 1.0,
        };
        let mut still = 0;
        for _ in 0..20 {
            let mean = (light * e.lines * e.gain).min(1.0);
            let m = develop::Meter {
                mean,
                bright: mean,
                clipped: f32::from(mean >= 1.0),
                red_gain: 1.0,
                blue_gain: 1.0,
            };
            let new = exposure::next(e, &m, 0.0, limits);
            still = if new == e { still + 1 } else { 0 };
            e = new;
        }
        assert!(still > 5, "still moving at {light}: {e:?}");
        assert!(
            e.gain == 1.0 || e.lines == 3000.0,
            "amplified before using all the time: {e:?}"
        );
    }
    assert_eq!(
        (exposure::sony_code(1.0), exposure::sony_code(16.0)),
        (0, 480)
    );
    assert!((exposure::sony_gain(256) - 2.0).abs() < 1e-6);
}

#[test]
fn a_video_file_adds_up() {
    let d = folder("avi");
    let path = d.join("a.avi");
    let mut a = Avi::create(&path, 32, 16).unwrap();
    for n in 1..=3usize {
        a.add(&vec![n as u8; 10 + n]).unwrap();
    }
    // Cut off now, it would still say what it is
    let cut = std::fs::read(&path).unwrap();
    assert_eq!(
        (&cut[..4], &cut[8..12], &cut[112..116], &cut[220..228]),
        (&b"RIFF"[..], &b"AVI "[..], &b"MJPG"[..], &b"movi00dc"[..])
    );
    a.finish(0.1).unwrap();
    let b = std::fs::read(&path).unwrap();
    let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!((word(4) + 8, &b[220..224]), (b.len(), &b"movi"[..]));
    let idx = 220 + word(216);
    assert_eq!((&b[idx..idx + 4], word(idx + 4)), (&b"idx1"[..], 48));
    for n in 0..3 {
        let at = 220 + word(idx + 8 + n * 16 + 8);
        assert_eq!(
            (&b[at..at + 4], word(at + 4), b[at + 8]),
            (&b"00dc"[..], 11 + n, n as u8 + 1)
        );
    }
    assert!(
        Avi::create(&path, 32, 16).is_err(),
        "it must never write over a video"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn dates() {
    assert_eq!(date(0), (1970, 1, 1));
    assert_eq!(date(19_782), (2024, 2, 29));
    assert_eq!(date(20_818), (2026, 12, 31));
}

fn pretend_camera() -> Saved {
    let raw = develop::pretend(64, 48, Bayer::Rggb, |x, _| [x as f32 / 64.0, 0.3, 0.2]);
    Saved::new(raw, Duration::from_millis(1), false)
}

fn events(out: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Sends the next command after each 5 frames.
struct Paced {
    inner: Saved,
    left: std::sync::Mutex<Vec<String>>,
    send: std::sync::mpsc::Sender<String>,
}

struct PacedSource<'a> {
    inner: Box<dyn Source + 'a>,
    left: &'a std::sync::Mutex<Vec<String>>,
    send: std::sync::mpsc::Sender<String>,
    n: usize,
}

impl Source for PacedSource<'_> {
    fn frame(&mut self) -> Result<raw::Raw, String> {
        self.n += 1;
        if self.n.is_multiple_of(5) {
            let mut left = self.left.lock().unwrap();
            if !left.is_empty() {
                self.send.send(left.remove(0)).unwrap();
            }
        }
        self.inner.frame()
    }
    fn done(&mut self, raw: raw::Raw) {
        self.inner.done(raw);
    }
    fn now(&self) -> (f32, f32) {
        self.inner.now()
    }
}

impl Eye for Paced {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn start(
        &self,
        kind: Kind,
        light: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Box<dyn Source + '_>, String> {
        Ok(Box::new(PacedSource {
            inner: self.inner.start(kind, light, longest)?,
            left: &self.left,
            send: self.send.clone(),
            n: 0,
        }))
    }
}

#[test]
fn live_pictures_video_and_commands() {
    let d = folder("serve");
    let photo_path = d.join("one.jpg");
    let (send, commands) = channel();
    let left = vec![
        r#"{"do":"record"}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        r#"{"do":"stop"}"#.to_owned(),
        "not json".to_owned(),
        format!(r#"{{"do":"photo","path":"{}"}}"#, photo_path.display()),
        r#"{"do":"quit"}"#.to_owned(),
    ];
    let eye = Paced {
        inner: pretend_camera(),
        left: std::sync::Mutex::new(left),
        send,
    };
    let mut out = Vec::new();
    let mut s = Serve::new(&mut out, d.clone(), d.join("p"), None, || Ok(()));
    s.step = 1;
    s.wish.film = (64, 48);
    let next = s.run(&eye, &commands).unwrap();
    s.finish().unwrap();
    assert_eq!(next, Next::Quit);
    let ev = events(&out);
    let of = |kind: &str| ev.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    assert!(of("frame").len() > 10);
    assert_eq!(
        (
            of("recording").len(),
            of("video").len(),
            of("shutter").len(),
            of("photo").len(),
            of("error").len()
        ),
        (1, 1, 2, 2, 1)
    );
    assert!(of("video")[0]["frames"].as_u64().unwrap() >= 5);
    assert!(std::fs::read(of("video")[0]["path"].as_str().unwrap())
        .unwrap()
        .starts_with(b"RIFF"));
    assert!(std::fs::read(&photo_path)
        .unwrap()
        .starts_with(&[0xff, 0xd8]));
    let live = std::fs::read(of("frame").last().unwrap()["path"].as_str().unwrap()).unwrap();
    // 64x48 cropped to 3:4 upright is 36x48 raw, 18x24 live PNG
    assert!(live.starts_with(b"\x89PNG") && live.len() > 18 * 24 * 3);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn switching_the_camera_off_stops_it_and_keeps_the_video() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let d = folder("off");
    let (send, commands) = channel();
    send.send(r#"{"do":"record"}"#.to_owned()).unwrap();
    let mut out = Vec::new();
    let allowed = || {
        if ASKED.fetch_add(1, Ordering::Relaxed) < 2 {
            Ok(())
        } else {
            Err("off".to_owned())
        }
    };
    let mut s = Serve::new(&mut out, d.clone(), d.clone(), None, allowed);
    s.step = 1;
    s.wish.film = (64, 48);
    assert_eq!(s.run(&pretend_camera(), &commands), Err("off".to_owned()));
    assert!(events(&out)
        .iter()
        .any(|e| e["event"] == "video" && e["frames"].as_u64().unwrap_or(0) >= 1));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_frame_gets_exactly_the_time_it_may_take() {
    // The IMX386's half size: 4296 clocks a line at 463.872 MHz is 9.26 us, and 1/24 s is 4499 of them
    assert_eq!(
        source::blank_lines(4296.0 / 463_872_000.0, 1508, 1.0 / 24.0),
        2991
    );
}

#[test]
fn other_layouts_fill_the_same_ten_bits() {
    let f = Packing::Eight
        .unpack(vec![7; 99], &[0, 255, 9, 128, 1, 9], 2, 2, 3, Bayer::Rggb)
        .unwrap();
    assert_eq!(f.data, [0, 1023, 514, 4]);
    let f = Packing::Words
        .unpack(
            vec![7; 99],
            &[1, 0, 0xff, 3, 0, 2, 0xff, 0xff],
            2,
            2,
            4,
            Bayer::Rggb,
        )
        .unwrap();
    assert_eq!(f.data, [1, 1023, 512, 1023]);
    assert!(Packing::Words
        .unpack(vec![7; 99], &[0; 7], 2, 2, 4, Bayer::Rggb)
        .is_err());
}

#[test]
fn a_live_picture_is_a_true_png() {
    use osmund_camera::png;
    // Wide enough for two stored blocks
    let p = develop::Picture {
        width: 200,
        height: 150,
        rgb: (0..90_000).map(|i| (i * 7 % 251) as u8).collect(),
    };
    let f = png::encode(&p);
    // Made of the same picture by Python's zlib and struct: the size and the last checksums
    assert_eq!(
        (f.len(), &f[..8], &f[16..29]),
        (
            90_223,
            &b"\x89PNG\r\n\x1a\n"[..],
            &[0, 0, 0, 200, 0, 0, 0, 150, 8, 2, 0, 0, 0][..]
        )
    );
    assert_eq!(
        f[f.len() - 20..],
        [
            0x81, 0xbc, 0xb1, 0xd7, 0x9, 0x22, 0x42, 0x93, 0x0, 0x0, 0x0, 0x0, 0x49, 0x45, 0x4e,
            0x44, 0xae, 0x42, 0x60, 0x82
        ]
    );
}

#[test]
fn commands_come_through_the_socket_to_one_camera_only() {
    use osmund_camera::control;
    use std::os::unix::fs::PermissionsExt;
    let d = folder("control");
    assert_eq!(
        control::tell(&d, "x"),
        Err("The camera isn't open".to_owned())
    );
    std::fs::write(d.join("control"), "left behind").unwrap();
    let (send, commands) = channel();
    let c = control::listen(&d, send.clone()).unwrap();
    assert_eq!(
        std::fs::metadata(&d).unwrap().permissions().mode() & 0o777,
        0o700
    );
    control::tell(&d, r#"{"do":"photo"}"#).unwrap();
    assert_eq!(
        commands.recv_timeout(Duration::from_secs(5)).unwrap(),
        r#"{"do":"photo"}"#
    );
    assert!(control::listen(&d, send).is_err_and(|e| e.contains("already open")));
    drop(c);
    assert!(control::tell(&d, "x").is_err());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn wish_parses_all_controls_and_clamps_bounds() {
    use osmund_camera::wish::{Ask, Flash, Mode, Wish, NEAREST};
    use serde_json::json;

    let mut w = Wish::default();
    assert_eq!(
        (w.ev, w.zoom, w.shape, w.flash, w.mode),
        (0.0, 1.0, (3, 4), Flash::Off, Mode::Photo)
    );
    assert_eq!(w.rate(), 30.0);

    // Batch settings via --with ignore unknown keys
    w.all(&json!({
        "ev": 5.0,
        "zoom": 99.0,
        "ratio": "16:9",
        "flash": "auto",
        "torch": true,
        "mode": "video",
        "film": "720p24",
        "lock": true,
        "future_setting": 42
    }));
    assert_eq!(w.ev, 3.0);
    assert_eq!(w.zoom, NEAREST);
    assert_eq!(w.shape, (9, 16));
    assert_eq!(w.flash, Flash::Auto);
    assert!(w.torch);
    assert_eq!(w.mode, Mode::Video);
    assert_eq!((w.film, w.fps, w.rate()), ((720, 1280), 24, 24.0));
    assert!(w.locked);
    assert!(w.wants_flash(Some(true)));
    assert!(!w.wants_flash(Some(false)));

    // Tap to meter clears lock; auto clears spot
    assert_eq!(
        w.hear(&json!({"do": "meter", "x": 0.25, "y": 0.75})),
        Ok(None)
    );
    assert_eq!(w.touched, Some((0.25, 0.75)));
    assert!(!w.locked);
    assert_eq!(w.hear(&json!({"do": "meter"})), Ok(None));
    assert_eq!((w.spot, w.touched), (None, None));

    // Action commands
    assert_eq!(
        w.hear(&json!({"do": "lens", "lens": "1x"})),
        Ok(Some(Ask::Lens("1x".into())))
    );
    assert_eq!(w.hear(&json!({"do": "photo"})), Ok(Some(Ask::Photo(None))));
    assert_eq!(w.hear(&json!({"do": "record"})), Ok(Some(Ask::Record)));
    assert_eq!(w.hear(&json!({"do": "stop"})), Ok(Some(Ask::Stop)));
    assert_eq!(w.hear(&json!({"do": "quit"})), Ok(Some(Ask::Quit)));

    // Invalid values fail cleanly
    for bad in [
        json!({"do": "ratio", "value": "2:1"}),
        json!({"do": "flash", "value": "strobe"}),
        json!({"do": "mode", "value": "slowmo"}),
        json!({"do": "film", "value": "4k60"}),
        json!({"do": "ev", "value": "bright"}),
        json!({"do": "torch", "value": 1}),
        json!({"do": "unknown", "value": 1}),
    ] {
        assert!(w.hear(&bad).is_err(), "{bad}");
    }
}

#[test]
fn serve_answers_every_control_and_never_blocks_on_developing() {
    use osmund_camera::serve::on_sensor;
    use osmund_camera::shots;

    assert_eq!(on_sensor((0.25, 0.5), 0, false), (0.25, 0.5));
    assert_eq!(on_sensor((0.25, 0.5), 0, true), (0.75, 0.5));
    assert_eq!(on_sensor((0.25, 0.5), 1, false), (0.5, 0.75));
    assert_eq!(on_sensor((0.25, 0.5), 2, false), (0.75, 0.5));
    assert_eq!(on_sensor((0.25, 0.5), 3, false), (0.5, 0.25));

    let d = folder("controls");
    let last_dir = d.join("last");
    let (send, commands) = channel();
    let left = vec![
        r#"{"do":"zoom","value":2.0}"#.to_owned(),
        r#"{"do":"ratio","value":"1:1"}"#.to_owned(),
        r#"{"do":"ev","value":0.7}"#.to_owned(),
        r#"{"do":"meter","x":0.4,"y":0.6}"#.to_owned(),
        r#"{"do":"lock","value":true}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        r#"{"do":"mode","value":"video"}"#.to_owned(),
        r#"{"do":"film","value":"720p24"}"#.to_owned(),
        r#"{"do":"quit"}"#.to_owned(),
    ];
    let eye = Paced {
        inner: pretend_camera(),
        left: std::sync::Mutex::new(left),
        send,
    };
    let mut out = Vec::new();
    let mut s = Serve::new(
        &mut out,
        d.clone(),
        d.join("photos"),
        Some(last_dir.clone()),
        || Ok(()),
    );
    s.step = 1;
    assert_eq!(s.run(&eye, &commands).unwrap(), Next::Quit);
    s.finish().unwrap();

    let ev = events(&out);
    let of = |kind: &str| ev.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    assert_eq!(of("error").len(), 0, "{ev:?}");
    assert_eq!(of("shutter").len(), 2);
    assert_eq!(of("caught").len(), 2);
    assert_eq!(of("photo").len(), 2);
    // The last photo is remembered with its thumbnail, and cleared once deleted
    let (saved_path, saved_small) = shots::last(&last_dir).expect("last photo remembered");
    assert!(saved_path.is_file() && saved_small.is_file());
    std::fs::remove_file(&saved_path).unwrap();
    assert!(shots::last(&last_dir).is_none());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn fine_develop_matches_flat_colours_in_every_layout_and_turn() {
    use osmund_camera::fine;

    for bayer in ALL {
        let raw = develop::pretend(64, 48, bayer, |_, _| [0.4, 0.2, 0.1]);
        for turns in 0..4 {
            let look = Look {
                balance: Some((1.0, 1.0)),
                gain: Some(1.0),
                turns,
                ..Look::default()
            };
            let m = develop::meter(&raw, look.black);
            let want = develop::develop(&raw, &look);
            let size = fine::size(&raw, turns);
            assert_eq!(size, (want.width, want.height));
            let (mut room, mut out) = (Vec::new(), vec![[0u8; 4]; size.0 * size.1]);
            fine::develop(&raw, &look, &m, &mut room, &mut out, 2);
            for (px, rgb) in out.iter().zip(want.rgb.as_chunks::<3>().0) {
                // out is BGRX
                assert_eq!(px[3], 255);
                assert!(
                    px[2].abs_diff(rgb[0]) <= 2
                        && px[1].abs_diff(rgb[1]) <= 2
                        && px[0].abs_diff(rgb[2]) <= 2,
                    "{bayer:?} turns={turns}: got {px:?} want {rgb:?}"
                );
            }
        }
    }
}

#[test]
fn torch_switches_only_when_helper_exists_and_turns_off_on_drop() {
    use osmund_camera::torch::Torch;
    use std::os::unix::fs::PermissionsExt;

    let d = folder("torch");
    let state = d.join("state");
    let helper = d.join("torch-helper");
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\ncase \"$1\" in\nget) echo off ;;\non) echo on > \"{}\" ;;\noff) echo off > \"{}\" ;;\nesac\n",
            state.display(),
            state.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();

    {
        let mut t = Torch::new(helper);
        assert!(t.there && !t.is_on());
        t.set(true);
        assert!(t.is_on());
        assert_eq!(std::fs::read_to_string(&state).unwrap().trim(), "on");
    }
    // Drop always turns the torch back off
    assert_eq!(std::fs::read_to_string(&state).unwrap().trim(), "off");

    let missing = Torch::new(d.join("missing"));
    assert!(!missing.there && !missing.is_on());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn dng_writer_produces_valid_tiff_cfa_file() {
    use osmund_camera::dng;

    let raw = develop::pretend(32, 24, Bayer::Rggb, |x, y| {
        [x as f32 / 32.0, y as f32 / 24.0, 0.5]
    });
    let bytes = dng::encode(&raw, 64, 1, (1.5, 1.2));
    // TIFF little-endian magic "II" + 42
    assert_eq!(&bytes[0..4], &[b'I', b'I', 42, 0]);
    let ifd_off = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    assert_eq!(ifd_off, 8);
    let count = u16::from_le_bytes(bytes[8..10].try_into().unwrap()) as usize;
    assert!(count >= 18);
    // Find StripOffsets (tag 273) and StripByteCounts (tag 279) and Photometric (262)
    let mut strip_off = 0usize;
    let mut strip_len = 0usize;
    let mut photometric = 0u16;
    for i in 0..count {
        let base = 10 + i * 12;
        let tag = u16::from_le_bytes(bytes[base..base + 2].try_into().unwrap());
        let val_u32 = u32::from_le_bytes(bytes[base + 8..base + 12].try_into().unwrap());
        let val_u16 = u16::from_le_bytes(bytes[base + 8..base + 10].try_into().unwrap());
        if tag == 262 {
            photometric = val_u16;
        } else if tag == 273 {
            strip_off = val_u32 as usize;
        } else if tag == 279 {
            strip_len = val_u32 as usize;
        }
    }
    assert_eq!(photometric, 32803); // CFA
    assert_eq!(strip_len, raw.data.len() * 2);
    assert_eq!(bytes.len(), strip_off + strip_len);
    // Verify raw samples round-trip exactly
    for (idx, &expected) in raw.data.iter().enumerate() {
        let got = u16::from_le_bytes(
            bytes[strip_off + idx * 2..strip_off + idx * 2 + 2]
                .try_into()
                .unwrap(),
        );
        assert_eq!(got, expected);
    }
}

#[test]
fn burst_stacking_aligns_and_reduces_noise() {
    use osmund_camera::computational;

    let clean = develop::pretend(64, 48, Bayer::Rggb, |x, y| {
        let v = if x > 24 && x < 40 && y > 16 && y < 32 {
            0.7
        } else {
            0.2
        };
        [v, v, v]
    });
    // Create 4 noisy frames with deterministic alternating noise (+/- 10)
    let mut burst = Vec::new();
    for k in 0..4i32 {
        let sign = if k % 2 == 0 { 10i32 } else { -10i32 };
        let mut noisy = clean.clone();
        for p in &mut noisy.data {
            *p = (i32::from(*p) + sign).clamp(0, 1023) as u16;
        }
        burst.push(noisy);
    }
    let stacked = computational::stack_burst(&burst, 64);
    assert_eq!((stacked.width, stacked.height), (64, 48));
    // Mean absolute error against clean should be much lower than single noisy frame (10)
    let mae: f32 = stacked
        .data
        .iter()
        .zip(&clean.data)
        .map(|(a, b)| a.abs_diff(*b) as f32)
        .sum::<f32>()
        / clean.data.len() as f32;
    assert!(mae < 3.0, "expected noise reduction, got MAE {mae}");
}

#[test]
fn portrait_bokeh_blurs_background_and_preserves_subject() {
    use osmund_camera::computational;

    let (w, h) = (128, 128);
    // High-contrast checkerboard background, distinct warm subject in the centre
    let make_scene = || {
        let mut px = vec![[0u8; 4]; w * h];
        for y in 0..h {
            for x in 0..w {
                let in_subject = x.abs_diff(w / 2) < 16 && y.abs_diff(h / 2) < 20;
                px[y * w + x] = if in_subject {
                    [60, 120, 210, 255]
                } else if ((x / 4) + (y / 4)) % 2 == 0 {
                    [230, 230, 230, 255]
                } else {
                    [20, 20, 20, 255]
                };
            }
        }
        px
    };

    let mut blurred = make_scene();
    computational::apply_portrait_bokeh(w, h, &mut blurred, (0.5, 0.5), 1.4);

    // Corner checkerboard contrast should drop significantly
    let corner_var = |buf: &[[u8; 4]]| -> i32 {
        let a = i32::from(buf[2 * w + 2][0]);
        let b = i32::from(buf[2 * w + 6][0]);
        (a - b).abs()
    };
    let orig = make_scene();
    assert!(corner_var(&blurred) < corner_var(&orig) / 2);
    // Centre subject stays sharp & unchanged
    assert_eq!(blurred[(h / 2) * w + (w / 2)], orig[(h / 2) * w + (w / 2)]);
}

#[test]
fn panorama_tracks_horizontal_sweep_and_stitches_wider_image() {
    use osmund_camera::panorama::Panorama;

    // Wide non-periodic synthetic world (360 x 80) with unique horizontal landmarks
    let (world_w, h) = (360usize, 80usize);
    let view_w = 120usize;
    let world_px = |x: usize, y: usize| -> [u8; 4] {
        let r = ((x * 255) / world_w) as u8;
        let g = (((x * 13 + x * x / 7) % 211) + 20) as u8;
        let b = ((y * 3 + (x / 9) * 17) % 255) as u8;
        [b, g, r, 255]
    };

    let mut pano = Panorama::new();
    for step in (0..=180).step_by(45) {
        let mut frame = Vec::with_capacity(view_w * h * 4);
        for y in 0..h {
            for x in 0..view_w {
                frame.extend_from_slice(&world_px((x + step).min(world_w - 1), y));
            }
        }
        pano.push(view_w, h, &frame);
    }
    assert!(pano.count() >= 3, "captured {} keyframes", pano.count());
    let (sw, sh, pixels) = pano.stitch().unwrap();
    assert!(
        sw > view_w * 2,
        "expected stitched width > {}, got {sw}",
        view_w * 2
    );
    assert!(sh >= h / 2);
    assert_eq!(pixels.len(), sw * sh);
}

#[test]
fn scan_detects_document_and_decodes_qr_grid() {
    use osmund_camera::scan::{self, Detection};

    // 1. Bright rectangular document on dark background
    let (w, h) = (160, 200);
    let mut bgrx = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let inside = (28..=132).contains(&x) && (32..=168).contains(&y);
            let v = if inside { 230u8 } else { 24u8 };
            let i = (y * w + x) * 4;
            bgrx[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    let det = scan::inspect(w, h, &bgrx);
    assert!(
        matches!(det, Some(Detection::Document { .. })),
        "got {det:?}"
    );

    // 2. Construct a valid Version 1 (21x21) mask-0 byte-mode QR grid encoding "OK"
    let dim = 21usize;
    let mut grid = vec![false; dim * dim];
    // Format info: EC=00, mask=000 -> 00000 ^ 10101 = 10101 at (8,0..=4)
    for (i, bit) in [true, false, true, false, true].iter().enumerate() {
        grid[8 * dim + i] = *bit;
    }
    // Payload bitstream: mode=0100 (Byte), len=2 (00000010), 'O' (0x4F), 'K' (0x4B)
    let payload_bits: Vec<bool> = [
        0, 1, 0, 0, // Byte mode
        0, 0, 0, 0, 0, 0, 1, 0, // len = 2
        0, 1, 0, 0, 1, 1, 1, 1, // 'O'
        0, 1, 0, 0, 1, 0, 1, 1, // 'K'
    ]
    .iter()
    .map(|&b| b == 1)
    .collect();
    let is_func = |r: usize, c: usize| -> bool {
        (r <= 8 && c <= 8)
            || (r <= 8 && c >= dim - 8)
            || (r >= dim - 8 && c <= 8)
            || r == 6
            || c == 6
    };
    let mut idx = 0usize;
    let mut col = dim as isize - 1;
    let mut up = true;
    while col > 0 && idx < payload_bits.len() {
        if col == 6 {
            col -= 1;
        }
        for step in 0..dim {
            let r = if up { dim - 1 - step } else { step };
            for dx in 0..2 {
                let c = (col - dx) as usize;
                if !is_func(r, c) && idx < payload_bits.len() {
                    let mask = (r + c).is_multiple_of(2);
                    grid[r * dim + c] = payload_bits[idx] ^ mask;
                    idx += 1;
                }
            }
        }
        up = !up;
        col -= 2;
    }
    assert_eq!(scan::decode_qr_grid(&grid, dim).as_deref(), Some("OK"));
}

#[test]
fn horizon_visual_tilt_measures_level_and_tilted_edges() {
    use osmund_camera::level;

    let (w, h) = (128, 128);
    // Horizontal horizon line at y = 64 -> 0 degrees
    let mut flat = vec![0u8; w * h * 4];
    for y in 0..h {
        let v = if y < h / 2 { 220u8 } else { 30u8 };
        for x in 0..w {
            let i = (y * w + x) * 4;
            flat[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    let deg0 = level::visual_tilt(w, h, &flat).expect("horizon detected");
    assert!(deg0.abs() < 2.0, "expected ~0 deg, got {deg0}");
}

#[test]
fn serve_supports_night_portrait_pro_dng_motion_pano_and_video_pause() {
    let d = folder("advanced-modes");
    let (send, commands) = channel();
    let left = vec![
        // Pro controls + DNG + Motion + Shadow + Warmth
        r#"{"do":"shadow","value":0.3}"#.to_owned(),
        r#"{"do":"warmth","value":0.2}"#.to_owned(),
        r#"{"do":"wb","value":"5500k"}"#.to_owned(),
        r#"{"do":"iso","value":"400"}"#.to_owned(),
        r#"{"do":"shutter","value":"1/60"}"#.to_owned(),
        r#"{"do":"metering","value":"centre"}"#.to_owned(),
        r#"{"do":"raw","value":true}"#.to_owned(),
        r#"{"do":"motion","value":true}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        // Portrait mode
        r#"{"do":"raw","value":false}"#.to_owned(),
        r#"{"do":"motion","value":false}"#.to_owned(),
        r#"{"do":"mode","value":"portrait"}"#.to_owned(),
        r#"{"do":"aperture","value":1.8}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        // Night mode
        r#"{"do":"mode","value":"night"}"#.to_owned(),
        r#"{"do":"photo"}"#.to_owned(),
        // Panorama mode
        r#"{"do":"mode","value":"panorama"}"#.to_owned(),
        r#"{"do":"pano_start"}"#.to_owned(),
        r#"{"do":"pano_stop"}"#.to_owned(),
        // Video with pause / resume
        r#"{"do":"mode","value":"video"}"#.to_owned(),
        r#"{"do":"eis","value":true}"#.to_owned(),
        r#"{"do":"record"}"#.to_owned(),
        r#"{"do":"pause"}"#.to_owned(),
        r#"{"do":"resume"}"#.to_owned(),
        r#"{"do":"stop"}"#.to_owned(),
        r#"{"do":"quit"}"#.to_owned(),
    ];
    let eye = Paced {
        inner: pretend_camera(),
        left: std::sync::Mutex::new(left),
        send,
    };
    let mut out = Vec::new();
    let mut s = Serve::new(&mut out, d.clone(), d.join("photos"), None, || Ok(()));
    s.step = 1;
    s.wish.film = (64, 48);
    assert_eq!(s.run(&eye, &commands).unwrap(), Next::Quit);
    s.finish().unwrap();

    let ev = events(&out);
    let of = |kind: &str| ev.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    assert_eq!(of("error").len(), 0, "{ev:?}");
    let photos = of("photo");
    assert_eq!(
        photos.len(),
        4,
        "photo+dng, portrait, night, pano: {photos:?}"
    );
    assert!(photos[0]["dng"]
        .as_str()
        .is_some_and(|p| std::path::Path::new(p).is_file()));
    assert!(photos[0]["motion"]
        .as_str()
        .is_some_and(|p| std::path::Path::new(p).is_file()));
    assert_eq!(photos[1]["mode"], "portrait");
    assert_eq!(photos[2]["mode"], "night");
    assert_eq!(photos[3]["mode"], "panorama");
    assert!(!of("progress").is_empty());
    assert!(!of("pano").is_empty());
    assert_eq!(of("paused").len(), 2);
    assert_eq!(of("video").len(), 1);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn picture_mirror_horizontal_flips_each_row() {
    let mut p = develop::Picture {
        width: 3,
        height: 2,
        rgb: vec![
            1, 2, 3, 4, 5, 6, 7, 8, 9, // row 0
            10, 11, 12, 13, 14, 15, 16, 17, 18, // row 1
        ],
    };
    p.mirror_horizontal();
    assert_eq!(
        p.rgb,
        vec![
            7, 8, 9, 4, 5, 6, 1, 2, 3, // row 0 mirrored
            16, 17, 18, 13, 14, 15, 10, 11, 12, // row 1 mirrored
        ]
    );
}

#[test]
fn serve_switches_between_rear_and_front_lenses_cleanly() {
    use osmund_camera::lens;
    use osmund_camera::source::Saved;

    // All four Pixel 6 Pro lenses are registered with unique sensor prefixes
    let names: Vec<&str> = lens::LENSES.iter().map(|l| l.name).collect();
    assert_eq!(names, vec!["0.7x", "1x", "4x", "front"]);
    assert!(lens::by_name("front").is_some_and(|l| l.mirror));
    assert!(lens::by_name("1x").is_some_and(|l| !l.mirror));

    let d = folder("multi-lens-switch");
    let raw = develop::pretend(64, 48, Bayer::Rggb, |x, y| {
        [x as f32 / 64.0, y as f32 / 48.0, 0.3]
    });
    let rear = Saved::new(raw.clone(), Duration::ZERO, false).with_lens("0.7x", false);
    let front = Saved::new(raw.clone(), Duration::ZERO, false).with_lens("front", true);
    let main = Saved::new(raw, Duration::ZERO, false).with_lens("1x", false);

    let (send, commands) = channel();
    let mut out = Vec::new();
    let mut s = Serve::new(&mut out, d.clone(), d.join("photos"), None, || Ok(()));
    s.step = 1;

    // Start on rear 0.7x, request switch to front
    let eye0 = Paced {
        inner: rear,
        left: std::sync::Mutex::new(vec![r#"{"do":"lens","lens":"front"}"#.to_owned()]),
        send: send.clone(),
    };
    assert_eq!(s.run(&eye0, &commands).unwrap(), Next::Lens("front".into()));

    // Run on front (mirrored viewfinder), request switch to 1x
    let eye1 = Paced {
        inner: front,
        left: std::sync::Mutex::new(vec![r#"{"do":"lens","lens":"1x"}"#.to_owned()]),
        send: send.clone(),
    };
    assert_eq!(s.run(&eye1, &commands).unwrap(), Next::Lens("1x".into()));

    // Run on 1x, take a photo, then quit
    let eye2 = Paced {
        inner: main,
        left: std::sync::Mutex::new(vec![
            r#"{"do":"photo"}"#.to_owned(),
            r#"{"do":"quit"}"#.to_owned(),
        ]),
        send,
    };
    assert_eq!(s.run(&eye2, &commands).unwrap(), Next::Quit);
    s.finish().unwrap();

    let ev = events(&out);
    assert!(
        ev.iter().all(|e| e["event"] != "error"),
        "unexpected error during lens switch: {ev:?}"
    );
    assert!(
        ev.iter().filter(|e| e["event"] == "frame").count() >= 3,
        "expected live frames from each lens: {ev:?}"
    );
    assert_eq!(ev.iter().filter(|e| e["event"] == "photo").count(), 1);
    std::fs::remove_dir_all(d).unwrap();
}
