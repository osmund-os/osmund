//! How loud it sounds and what it costs in heat. Loudness as broadcasters measure it (ITU-R BS.1770, in LUFS),
//! once as it is and once as a small speaker would let it through.

use std::fs;

use osmund_limiter::tune::tune;
use osmund_limiter::{Limiter, Loud, Settings};

const RATE: f64 = 48_000.0;
type Sound = Vec<[f32; 2]>;

/// What the phone plays with today, measured as safe at 757/17
const TODAY: (f32, f32) = (3.5, -3.0);
/// As in 60-osmund-limiter.conf
const NEW: Settings = Settings {
    make_up: 9.0,
    ceiling: -3.0,
    low_cut: 250.0,
    presence: 6.0,
    budget: -13.0,
};

struct Filter([f64; 3], [f64; 2], [[f64; 2]; 2]);

impl Filter {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self(b, a, [[0.0; 2]; 2])
    }
    fn high_pass(hertz: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * hertz / RATE;
        let al = w.sin() / (2.0 * q);
        let (h, n) = (f64::midpoint(1.0, w.cos()), 1.0 + al);
        Self::new(
            [h / n, -2.0 * h / n, h / n],
            [-2.0 * w.cos() / n, (1.0 - al) / n],
        )
    }
    fn run(&mut self, s: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let one = |x: f64, z: &mut [f64; 2], b: &[f64; 3], a: &[f64; 2]| {
            let y = b[0] * x + z[0];
            z[0] = b[1] * x - a[0] * y + z[1];
            z[1] = b[2] * x - a[1] * y;
            y
        };
        s.iter()
            .map(|v| [0, 1].map(|i| one(v[i], &mut self.2[i], &self.0, &self.1)))
            .collect()
    }
}

fn wide(s: &[[f32; 2]]) -> Vec<[f64; 2]> {
    s.iter().map(|v| v.map(f64::from)).collect()
}

fn mean(s: &[[f64; 2]]) -> f64 {
    s.iter().map(|v| v[0] * v[0] + v[1] * v[1]).sum::<f64>() / s.len() as f64
}

/// Integrated loudness with both gates. The numbers are the standard's own, for 48 kHz.
fn lufs(s: &[[f64; 2]]) -> f64 {
    let shelf = Filter::new(
        [
            1.535_124_859_586_97,
            -2.691_696_189_406_38,
            1.198_392_810_852_85,
        ],
        [-1.690_659_293_182_41, 0.732_480_774_215_85],
    )
    .run(s);
    let k = Filter::new(
        [1.0, -2.0, 1.0],
        [-1.990_047_454_833_98, 0.990_072_250_366_21],
    )
    .run(&shelf);
    let level = |p: f64| -0.691 + 10.0 * p.max(1e-12).log10();
    let blocks: Vec<f64> = k
        .windows(19_200)
        .step_by(4_800)
        .map(mean)
        .filter(|p| level(*p) > -70.0)
        .collect();
    let average = |b: &[f64]| b.iter().sum::<f64>() / b.len().max(1) as f64;
    let gate = level(average(&blocks)) - 10.0;
    let loud: Vec<f64> = blocks.into_iter().filter(|p| level(*p) > gate).collect();
    level(average(&loud))
}

/// What a phone speaker makes of it: next to nothing below its resonance at some 800 Hz.
fn heard(s: &[[f32; 2]]) -> f64 {
    lufs(&Filter::high_pass(800.0, 0.9).run(&wide(s)))
}

/// Power into the coils in dB; the protection firmware itself takes out what is below 100 Hz.
fn heat(s: &[[f32; 2]]) -> f64 {
    10.0 * (mean(&Filter::high_pass(100.0, 0.707).run(&wide(s))) / 2.0)
        .max(1e-12)
        .log10()
}

fn peak(s: &[[f32; 2]]) -> f64 {
    20.0 * f64::from(s.iter().flatten().fold(1e-9_f32, |m, v| m.max(v.abs()))).log10()
}

fn today(s: &[[f32; 2]]) -> Sound {
    let mut out = s.to_vec();
    let mut l = Limiter::new(48_000);
    out.chunks_mut(256)
        .for_each(|b| l.process(b, TODAY.0, TODAY.1));
    out
}

fn new(s: &[[f32; 2]], set: Settings) -> Sound {
    let mut out = s.to_vec();
    let mut l = Loud::new(48_000, set);
    out.chunks_mut(256).for_each(|b| l.process(b, set));
    out
}

/// A song as it leaves a studio: dense, and its peaks at full scale.
fn song(level: f64) -> Sound {
    let mut s = tune(12, level);
    Limiter::new(48_000).process(&mut s, 0.0, -0.3);
    s
}

/// Speech from the computer's own sound test, if it is there: "front center, front left, …".
fn speech() -> Option<Sound> {
    let mut all = Vec::new();
    for name in [
        "Front_Center",
        "Front_Left",
        "Rear_Right",
        "Side_Left",
        "Front_Right",
    ] {
        let raw = fs::read(format!("/usr/share/sounds/alsa/{name}.wav")).ok()?;
        let at = raw.windows(4).position(|w| w == b"data")? + 8;
        all.extend(
            raw[at..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| [f32::from(i16::from_le_bytes(*b)) / 32768.0; 2]),
        );
    }
    Some(all)
}

#[test]
fn the_meter_reads_what_the_standard_says() {
    // A 997 Hz sine at full scale on one side is -3.01 LUFS
    let sine: Vec<[f64; 2]> = (0..96_000)
        .map(|i| {
            [
                (std::f64::consts::TAU * 997.0 * f64::from(i) / RATE).sin(),
                0.0,
            ]
        })
        .collect();
    assert!((lufs(&sine) + 3.01).abs() < 0.05);
}

#[test]
fn it_sounds_much_louder_for_no_more_heat() {
    let mut sounds = vec![
        ("song, dense", song(-9.0)),
        ("song, as streamed", song(-14.0)),
        ("song, quiet", song(-20.0)),
    ];
    sounds.extend(speech().map(|s| ("speech", s)));
    println!(
        "{:18} {:>21} {:>21} {:>21} {:>15}",
        "", "heard LUFS now/new", "LUFS now/new", "heat dB now/new", "peak now/new"
    );
    for (name, s) in &sounds {
        let (a, b) = (today(s), new(s, NEW));
        let (gain, warmer) = (heard(&b) - heard(&a), heat(&b) - heat(&a));
        println!(
            "{name:18} {:6.1} {:6.1} {gain:+6.1} {:8.1} {:6.1} {:+6.1} {:8.1} {:6.1} {warmer:+6.1} {:7.1} {:6.1}",
            heard(&a), heard(&b), lufs(&wide(&a)), lufs(&wide(&b)), lufs(&wide(&b)) - lufs(&wide(&a)), heat(&a), heat(&b), peak(&a), peak(&b)
        );
        assert!(
            peak(&b) <= f64::from(NEW.ceiling) + 0.01 && warmer < 1.0,
            "{name}"
        );
        let want = match *name {
            "speech" => 1.5,
            _ => 4.0,
        };
        assert!(gain > want, "{name}: {gain:.1} dB");
    }
}

/// What the amplifiers' level adds, with a budget that keeps the heat where it is.
#[test]
fn louder_amplifiers_with_the_same_heat() {
    let mut sounds = vec![
        ("song, dense", song(-9.0)),
        ("song, as streamed", song(-14.0)),
        ("song, quiet", song(-20.0)),
    ];
    sounds.extend(speech().map(|s| ("speech", s)));
    println!("against today, heard/heat in dB:   757/17        777/17        797/17        817/17        797 warm      817 warm");
    for (name, s) in &sounds {
        // From three seconds on, when the governor has settled
        let late = |s: Sound| s[(3 * 48_000).min(s.len() / 2)..].to_vec();
        let a = late(today(s));
        let (loud, warm) = (heard(&a), heat(&a));
        let mut line = format!("{name:30}");
        for up in [0.0, 2.5, 5.0, 7.5] {
            let set = Settings {
                budget: NEW.budget - up as f32,
                ..NEW
            };
            let b = late(new(s, set));
            let (louder, warmer) = (heard(&b) + up - loud, heat(&b) + up - warm);
            line += &format!("  {louder:+5.1}/{warmer:+5.1} ");
            // Never past what loud music has always been allowed
            // but for the first seconds, which may be 2 dB over
            assert!(
                heat(&b) + up < f64::from(NEW.budget) + 2.0,
                "{name} at +{up}"
            );
        }
        // And with twice the power
        for up in [5.0, 7.5] {
            let set = Settings {
                budget: NEW.budget + 3.0 - up as f32,
                ..NEW
            };
            let b = late(new(s, set));
            line += &format!(
                "  {:+5.1}/{:+5.1} ",
                heard(&b) + up - loud,
                heat(&b) + up - warm
            );
        }
        println!("{line}");
    }
}

fn sine(hertz: f64, level: f64, seconds: f64) -> Sound {
    let a = 10.0_f64.powf(level / 20.0);
    (0..(seconds * RATE) as usize)
        .map(|i| [(a * (std::f64::consts::TAU * hertz * i as f64 / RATE).sin()) as f32; 2])
        .collect()
}

#[test]
fn a_tone_stays_a_tone() {
    for hertz in [300.0, 1000.0, 3000.0] {
        for level in [-30.0, -12.0, -3.0] {
            let out = new(&sine(hertz, level, 12.0), NEW);
            // What is left when the tone itself is taken out of the last half second, when all gains have settled
            let part = &out[552_000..];
            let (mut re, mut im, mut all) = (0.0, 0.0, 0.0);
            for (i, v) in part.iter().enumerate() {
                let (w, v) = (
                    std::f64::consts::TAU * hertz * i as f64 / RATE,
                    f64::from(v[0]),
                );
                re += v * w.cos();
                im += v * w.sin();
                all += v * v;
            }
            let tone = 2.0 * (re * re + im * im) / part.len() as f64;
            let rest = ((all - tone).max(0.0) / all).sqrt() * 100.0;
            println!("{hertz} Hz at {level} dBFS: {rest:.2} % distortion");
            assert!(rest < 1.0, "{hertz} Hz at {level}: {rest:.2} %");
        }
    }
}

#[test]
fn the_budget_holds_whatever_plays() {
    // The hardest case: a tone in the band that is lifted, at full scale, without end
    for budget in [-13.0, -18.0] {
        let set = Settings { budget, ..NEW };
        for s in [sine(2600.0, 0.0, 25.0), song(-9.0).repeat(2)] {
            let out = new(&s, set);
            let late = heat(&out[12 * 48_000..]);
            println!("budget {budget}: {late:.1} dB in the end");
            assert!(late < f64::from(budget) + 0.5, "{late}");
            // And no second is ever much hotter than that
            let hottest = out[4 * 48_000..]
                .chunks(48_000)
                .map(heat)
                .fold(-99.0, f64::max);
            assert!(hottest < f64::from(budget) + 3.0, "{hottest}");
        }
    }
}

#[test]
fn it_is_safe_with_rubbish_and_new_settings() {
    let mut s = song(-9.0);
    s[1000] = [f32::NAN, f32::INFINITY];
    let mut l = Loud::new(48_000, NEW);
    let odd = Settings {
        make_up: f32::NAN,
        ceiling: f32::INFINITY,
        low_cut: -5.0,
        presence: 99.0,
        budget: f32::NAN,
    };
    for (i, b) in s.chunks_mut(256).enumerate() {
        l.process(b, if i % 100 < 50 { NEW } else { odd });
        assert!(b.iter().flatten().all(|v| v.is_finite() && v.abs() <= 1.0));
    }
    assert!(l.latency() <= 240);
}

/// `cargo test --release -p osmund-limiter --test loudness -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn how_much_of_a_processor_it_takes() {
    let s = song(-9.0);
    let start = std::time::Instant::now();
    let out = new(&s, NEW);
    println!(
        "{:.2} % of one core",
        start.elapsed().as_secs_f64() / 12.0 * 100.0
    );
    assert!(peak(&out) < 0.0);
}
