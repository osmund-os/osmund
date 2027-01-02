//! The camera path against the kernel's own pretend cameras, vimc and vivid. Run by
//! os/mobile/tests/camera-vm-test.sh as root in a virtual machine, never on a real one.

use osmund_camera::develop::{self, Look};
use osmund_camera::exposure::GainCurve;
use osmund_camera::lens::{self, Lens, LENSES};
use osmund_camera::media::{self, Graph};
use osmund_camera::raw::{Bayer, Packing, Raw};
use osmund_camera::source::{Camera, Source};
use osmund_camera::sys::Device;
use osmund_camera::v4l2::{self, Control, Stream};
use std::path::PathBuf;
use std::time::Duration;

const SIZE: (usize, usize) = (640, 480);
const WAIT: Duration = Duration::from_secs(3);

/// vimc's sensors, wired as the phone's: sensor to video node.
fn pretend(
    sensor: &'static str,
    video: &'static str,
    bus_code: u32,
    fourcc: [u8; 4],
    packing: Packing,
) -> Lens {
    Lens {
        name: "vm",
        driver: "vimc",
        sensor,
        video,
        bayer: Bayer::Rggb,
        packing,
        bus_code,
        fourcc,
        photo: SIZE,
        live: SIZE,
        black: 0,
        turns: 0,
        mirror: false,
        gain: GainCurve::Sony512,
    }
}

/// The eight bars vimc and vivid draw: white, yellow, cyan, green, magenta, red, blue, black.
fn bars(frame: &Raw, what: &str) {
    let look = Look {
        black: 0,
        balance: Some((1.0, 1.0)),
        gain: Some(1.0),
        ..Look::default()
    };
    let p = develop::develop_small(frame, &look, 1);
    let y = p.height * 3 / 4;
    let mut seen = Vec::new();
    for bar in 0..8 {
        let i = (y * p.width + p.width * (2 * bar + 1) / 16) * 3;
        seen.push((p.rgb[i] > 128, p.rgb[i + 1] > 128, p.rgb[i + 2] > 128));
    }
    let on = |n: usize| (n & 2 == 0, n < 4, n & 1 == 0);
    assert_eq!(
        seen,
        (0..8).map(on).collect::<Vec<_>>(),
        "{what}: the bars have the wrong colours"
    );
}

fn found(l: &Lens) -> lens::Found {
    lens::find(l)
        .unwrap()
        .unwrap_or_else(|| panic!("no {} to {}", l.sensor, l.video))
}

fn part(f: &lens::Found, id: u32) -> Device {
    let node = f.graph.part(id).unwrap().node.unwrap();
    Device::open(&media::node_file("/sys".as_ref(), "/dev".as_ref(), node).unwrap()).unwrap()
}

fn vimc() {
    let eight = pretend(
        "Sensor A",
        "Raw Capture 0",
        0x3014,
        *b"RGGB",
        Packing::Eight,
    );
    let words = pretend(
        "Sensor B",
        "Raw Capture 1",
        0x300f,
        *b"RG10",
        Packing::Words,
    );
    for l in [&eight, &words] {
        let f = found(l);
        assert_eq!(f.route.len(), 1);
        // vimc's debayer hangs off every sensor for good and must agree about the picture
        let side = f
            .graph
            .links
            .iter()
            .find(|x| x.from == f.route[0].from && x.to != f.route[0].to)
            .unwrap();
        v4l2::set_pad(&part(&f, side.to.0), side.to.1, SIZE, l.bus_code).unwrap();
        let camera = Camera::open(l, f).unwrap();
        // Three times: everything must be given back each time
        for _ in 0..3 {
            let mut live = camera.begin(SIZE, None, 0.04).unwrap();
            for _ in 0..4 {
                let frame = live.frame().unwrap();
                assert_eq!((frame.width, frame.height), SIZE);
                bars(&frame, l.sensor);
            }
        }
        println!(
            "ok: {} gives whole pictures in the right colours, three starts",
            l.sensor
        );

        let first = camera.begin(SIZE, None, 0.04).unwrap();
        let e = camera
            .begin(SIZE, None, 0.04)
            .err()
            .expect("two owners of one camera");
        println!("ok: a second owner is refused: {e}");
        drop(first);
        let e = camera
            .begin((8, 8), None, 0.04)
            .err()
            .expect("a size it doesn't have");
        println!("ok: a wrong size is refused: {e}");
    }
    let e = Camera::open(
        &Lens {
            fourcc: *b"pRAA",
            ..words.clone()
        },
        found(&words),
    )
    .unwrap();
    println!(
        "ok: a format it doesn't have is refused: {}",
        e.begin(SIZE, None, 0.04).err().expect("pRAA")
    );

    // vimc's sensors read out a fixed rate: 64-bit and 32-bit settings
    let f = found(&eight);
    let node = f.graph.part(f.route[0].from.0).unwrap().node.unwrap();
    let sensor = Device::open(
        &osmund_camera::media::node_file("/sys".as_ref(), "/dev".as_ref(), node).unwrap(),
    )
    .unwrap();
    match v4l2::control(&sensor, v4l2::PIXEL_RATE).unwrap() {
        Some(_) => println!(
            "ok: pixel rate {} a second",
            sensor.wide_value(v4l2::PIXEL_RATE).unwrap()
        ),
        None => println!("skipped: this vimc has no pixel rate"),
    }
    assert_eq!(
        v4l2::control(&sensor, v4l2::ANALOGUE_GAIN).unwrap(),
        None,
        "a setting it doesn't have"
    );

    // Sensor B reaches the scaler only by switching sensor A's branch off
    let scaled = pretend("Sensor B", "RGB/YUV Capture", 0, *b"RGB3", Packing::Eight);
    let f = found(&scaled);
    let device = Device::open(&f.media).unwrap();
    let state = |route: &[_]| {
        let g = Graph::read(&device).unwrap();
        let on = |l: &media::Link| {
            g.links
                .iter()
                .any(|x| (x.from, x.to) == (l.from, l.to) && x.flags & 1 != 0)
        };
        route.iter().filter(|l| on(l)).count()
    };
    let a = found(&pretend(
        "Sensor A",
        "RGB/YUV Capture",
        0,
        *b"RGB3",
        Packing::Eight,
    ));
    let (before_a, before_b) = (state(&a.route), state(&f.route));
    f.graph.connect(&device, &f.route).unwrap();
    assert_eq!((state(&f.route), f.route.len()), (3, 3));
    assert!(state(&a.route) < 3, "both sensors feed one scaler");
    let now = found(&a_lens());
    now.graph.connect(&device, &now.route).unwrap();
    assert_eq!(state(&a.route), 3);
    println!("ok: links switched from {before_a}/{before_b} on to sensor B and back to sensor A");

    assert!(
        lens::find(&LENSES[0]).unwrap().is_none(),
        "the phone's lens in a virtual machine"
    );
}

fn a_lens() -> Lens {
    pretend("Sensor A", "RGB/YUV Capture", 0, *b"RGB3", Packing::Eight)
}

/// vivid's capture node, found by the driver's name for it.
fn vivid_node() -> PathBuf {
    let mut all: Vec<_> = std::fs::read_dir("/sys/class/video4linux")
        .unwrap()
        .flatten()
        .collect();
    all.sort_by_key(std::fs::DirEntry::file_name);
    let is = |e: &std::fs::DirEntry| {
        std::fs::read_to_string(e.path().join("name")).is_ok_and(|n| n.contains("vid-cap"))
    };
    PathBuf::from("/dev").join(all.iter().find(|e| is(e)).expect("no vivid").file_name())
}

fn vivid() {
    let path = vivid_node();
    let open = || Device::open(&path).unwrap();
    v4l2::check_capture(&open()).unwrap();
    let button = |id: u32| Control { id, min: 0, max: 1 };

    // The "Integer 64 Bits" setting
    let wide = open().wide_value(0x0098_f903).unwrap();
    println!("ok: a 64-bit setting reads {wide}");

    for (fourcc, packing) in [(*b"RGGB", Packing::Eight), (*b"RG10", Packing::Words)] {
        let d = open();
        let shape = v4l2::set_video(&d, SIZE, fourcc).unwrap();
        let mut s = Stream::start(d).unwrap();
        let (mut bytes, mut last) = (Vec::new(), None);
        for _ in 0..10 {
            let n = s.next(WAIT, &mut bytes).unwrap();
            assert!(last.is_none_or(|l| n > l), "picture {n} after {last:?}");
            last = Some(n);
            assert_eq!(bytes.len(), shape.bytes);
        }
        packing
            .unpack(
                Vec::new(),
                &bytes,
                SIZE.0,
                SIZE.1,
                shape.stride,
                Bayer::Rggb,
            )
            .unwrap();

        // Slow reader: it must get the newest picture, not the oldest waiting
        std::thread::sleep(Duration::from_millis(600));
        s.next(WAIT, &mut bytes).unwrap();
        let first = s.next(WAIT, &mut bytes).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let after = s.next(WAIT, &mut bytes).unwrap();
        assert!(
            after >= first + 2,
            "{first} then {after}: that was the oldest one waiting"
        );

        // A picture the driver marks as broken is skipped
        let mut last = s.next(WAIT, &mut bytes).unwrap();
        v4l2::set(&open(), button(0x00f0_f000 + 66), 1).unwrap();
        let mut gaps = 0;
        for _ in 0..5 {
            let n = s.next(WAIT, &mut bytes).unwrap();
            gaps += u32::from(n != last + 1);
            last = n;
        }
        assert_eq!(gaps, 1, "one broken picture, one gap");
        println!(
            "ok: vivid {}: in order, newest first, broken ones skipped",
            String::from_utf8_lossy(&fourcc)
        );
    }
}

fn main() {
    vimc();
    vivid();
    println!("CAMERA-VM-TEST-PASSED");
}
