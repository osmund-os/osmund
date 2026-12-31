use osmund_camera::avi::Avi;
use osmund_camera::develop::{self, Look};
use osmund_camera::exposure::{self, Exposure, Limits};
use osmund_camera::raw::{self, Bayer};
use osmund_camera::serve::{date, Next, Serve};
use osmund_camera::source::{Saved, Source};
use osmund_camera::{jpeg, lens};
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

#[test]
fn a_lens_is_found_only_with_all_its_parts() {
    let d = folder("sys");
    let (sys, csis) = (d.join("class"), d.join("csis"));
    std::fs::create_dir_all(&csis).unwrap();
    let node = |n: &str, name: &str, parent: &str| {
        std::fs::create_dir_all(sys.join(n)).unwrap();
        std::fs::create_dir_all(d.join(parent)).unwrap();
        std::fs::write(sys.join(n).join("name"), format!("{name}\n")).unwrap();
        std::os::unix::fs::symlink(d.join(parent), sys.join(n).join("device")).unwrap();
    };
    let find = || lens::find(&sys, "/dev".as_ref(), &lens::LENSES[0]);
    node("v4l-subdev4", "imx386 0-001a", "i2c");
    node("v4l-subdev3", "gs201-csis link 1", "csis");
    node("video1", "gs201-csis-wdma0", "another");
    assert!(find().is_none(), "another receiver's video node");
    node("video2", "gs201-csis-wdma0", "csis");
    let n = find().unwrap();
    assert_eq!(
        (n.sensor, n.receiver, n.video),
        (
            "/dev/v4l-subdev4".into(),
            "/dev/v4l-subdev3".into(),
            "/dev/video2".into()
        )
    );
    std::fs::remove_dir_all(d).unwrap();
}

fn pretend_camera() -> Saved {
    let raw = develop::pretend(64, 48, Bayer::Rggb, |x, _| [x as f32 / 64.0, 0.3, 0.2]);
    Saved {
        raw,
        pause: Duration::from_millis(1),
    }
}

fn events(out: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Sends the next command after each `every` frames.
struct Paced<'a> {
    inner: Saved,
    left: Vec<&'a str>,
    send: std::sync::mpsc::Sender<String>,
    n: usize,
}

impl Source for Paced<'_> {
    fn frame(&mut self) -> Result<raw::Raw, String> {
        self.n += 1;
        if self.n.is_multiple_of(5) && !self.left.is_empty() {
            self.send.send(self.left.remove(0).to_owned()).unwrap();
        }
        self.inner.frame()
    }
    fn adjust(&mut self, m: &develop::Meter, ev: f32) -> Result<bool, String> {
        self.inner.adjust(m, ev)
    }
    fn now(&self) -> (f32, f32) {
        self.inner.now()
    }
}

#[test]
fn live_pictures_video_and_commands() {
    let d = folder("serve");
    let (send, commands) = channel();
    let left = vec![
        r#"{"do":"record"}"#,
        r#"{"do":"photo"}"#,
        r#"{"do":"stop"}"#,
        "not json",
        r#"{"do":"photo","path":"/x.jpg"}"#,
    ];
    let mut source = Paced {
        inner: pretend_camera(),
        left,
        send,
        n: 0,
    };
    let mut out = Vec::new();
    let mut s = Serve {
        out: &mut out,
        live: d.clone(),
        photos: d.join("p"),
        ev: 0.0,
        count: 0,
        allowed: || Ok(()),
    };
    let next = s.run(&mut source, &Look::default(), &commands).unwrap();
    assert_eq!(next, Next::Photo(Some("/x.jpg".into())));
    let ev = events(&out);
    let of = |kind: &str| ev.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    assert!(of("frame").len() > 10);
    assert_eq!(
        (of("recording").len(), of("video").len(), of("error").len()),
        (1, 1, 2)
    );
    assert!(of("video")[0]["frames"].as_u64().unwrap() >= 5);
    assert!(std::fs::read(of("video")[0]["path"].as_str().unwrap())
        .unwrap()
        .starts_with(b"RIFF"));
    let live = std::fs::read(of("frame")[0]["path"].as_str().unwrap()).unwrap();
    assert!(live.starts_with(b"P6\n32 24\n255\n") && live.len() == 13 + 32 * 24 * 3);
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
    let mut s = Serve {
        out: &mut out,
        live: d.clone(),
        photos: d.clone(),
        ev: 0.0,
        count: 0,
        allowed,
    };
    assert_eq!(
        s.run(&mut pretend_camera(), &Look::default(), &commands),
        Err("off".to_owned())
    );
    assert!(events(&out)
        .iter()
        .any(|e| e["event"] == "video" && e["frames"] == 16));
    std::fs::remove_dir_all(d).unwrap();
}

/// A stand-in for v4l2-ctl: remembers what was set, answers in its words, and streams one saved frame.
const STAND_IN: &str = r#"#!/bin/sh
dir=$(dirname "$0"); node=$(basename "$2"); shift 2
echo "$node $*" >> "$dir/log"
case "$1" in
--set-subdev-fmt) echo "$2" | tr ',' '\n' > "$dir/$node.pad" ;;
--get-subdev-fmt) . "$dir/$node.pad"
  printf 'ioctl: VIDIOC_SUBDEV_G_FMT (pad=0)\n\tWidth/Height      : %s/%s\n\tMediabus Code     : %s (MEDIA_BUS_FMT_SRGGB10_1X10)\n' "$width" "$height" "$code" ;;
--set-fmt-video) echo "$2" | tr ',' '\n' > "$dir/video.fmt" ;;
--get-fmt-video) . "$dir/video.fmt"
  printf "Format Video Capture:\n\tWidth/Height      : %s/%s\n\tPixel Format      : '%s' (10-bit Bayer RGRG/GBGB Packed)\n\tBytes per Line    : 2560\n\tSize Image        : %s\n" "$width" "$height" "$pixelformat" $((2560 * height)) ;;
--list-ctrls) cat <<X

User Controls

                       exposure 0x00980911 (int)    : min=1 max=3588 step=1 default=1789 value=1789

Image Source Controls

              vertical_blanking 0x009e0901 (int)    : min=291 max=64027 step=1 default=2090 value=2090
            horizontal_blanking 0x009e0902 (int)    : min=2280 max=2280 step=1 default=2280 value=2280 flags=read-only
                  analogue_gain 0x009e0903 (int)    : min=0 max=480 step=1 default=0 value=0

Image Processing Controls

                     pixel_rate 0x009f0902 (int64)  : min=1 max=2147483647 step=1 default=463872000 value=463872000 flags=read-only
                   test_pattern 0x009f0903 (menu)   : min=0 max=4 default=0 value=2 (Colour Bars)
X
  ;;
--set-ctrl) ;;
--stream-mmap=4) while cat "$dir/frame.raw"; do sleep 0.01; done ;;
*) echo "unknown option" >&2; exit 1 ;;
esac
"#;

#[test]
fn the_whole_camera_path_against_a_stand_in_driver() {
    use osmund_camera::source::Camera;
    use std::os::unix::fs::PermissionsExt;
    let d = folder("standin");
    let tool = d.join("v4l2-ctl");
    std::fs::write(&tool, STAND_IN).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let scene = develop::pretend(2016, 1508, Bayer::Rggb, |x, _| {
        [0.02, 0.02 + (x / 1008) as f32 * 0.02, 0.02]
    });
    std::fs::write(d.join("frame.raw"), raw::pack10(&scene, 2560)).unwrap();

    let nodes = lens::Nodes {
        sensor: "/dev/s".into(),
        receiver: "/dev/r".into(),
        video: "/dev/v".into(),
    };
    let camera = Camera::with_tool(&lens::LENSES[0], &nodes, &tool);
    let mut live = camera.start((2016, 1508), None, 1.0 / 24.0).unwrap();
    for _ in 0..3 {
        assert_eq!(live.frame().unwrap().data, scene.data);
    }
    let before = live.now();
    assert!(
        live.adjust(&develop::meter(&scene, 64), 0.0).unwrap(),
        "a dark room needs more light"
    );
    let after = live.now();
    assert!(
        after.0 * after.1 > before.0 * before.1 * 3.0,
        "{before:?} {after:?}"
    );
    drop(live);

    let log = std::fs::read_to_string(d.join("log")).unwrap();
    // 24 frames a second at 9.26 us a line is 4499 lines: 2991 of them blank. Colour bars off.
    assert!(
        log.contains("s --set-ctrl vertical_blanking=2991,test_pattern=0"),
        "{log}"
    );
    assert!(log.contains("s --set-subdev-fmt pad=0,width=2016,height=1508,code=0x300f"));
    let (gain, stream) = (
        log.find("analogue_gain=").unwrap(),
        log.find("--stream-mmap").unwrap(),
    );
    assert!(
        gain < stream,
        "the exposure is set before the first picture"
    );

    // No program, no driver: a plain reason, not a crash
    let e = Camera::with_tool(&lens::LENSES[0], &nodes, &d.join("none"))
        .start((2016, 1508), None, 0.04)
        .err()
        .unwrap();
    assert!(e.contains("v4l-utils"), "{e}");
    std::fs::write(
        &tool,
        "#!/bin/sh\necho 'VIDIOC_SUBDEV_S_FMT: failed: Broken pipe' >&2\nexit 1\n",
    )
    .unwrap();
    let e = camera.start((2016, 1508), None, 0.04).err().unwrap();
    assert!(e.contains("Broken pipe"), "{e}");
    std::fs::remove_dir_all(d).unwrap();
}
