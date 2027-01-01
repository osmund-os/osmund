//! Sound as it comes in: a WAV file with one channel or more, or plain numbers of 16 bits. 16 kHz is what the
//! phone's programs send. Other rates are brought to it.

pub const RATE: usize = 16_000;
/// Five minutes. Nothing here talks for longer, and a wrong file must not fill the memory
pub const MOST: usize = RATE * 300;

/// 16-bit numbers as they lie in a file
pub fn samples(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect()
}

/// The sound in a WAV file, as one channel at 16 kHz.
pub fn read(b: &[u8]) -> Result<Vec<f32>, &'static str> {
    if b.get(..4) != Some(b"RIFF") || b.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file");
    }
    let short = |at: usize| {
        b.get(at..at + 2)
            .and_then(|b| b.first_chunk())
            .map(|b| u16::from_le_bytes(*b))
    };
    let long = |at: usize| {
        b.get(at..at + 4)
            .and_then(|b| b.first_chunk())
            .map(|b| u32::from_le_bytes(*b) as usize)
    };
    let (mut at, mut form) = (12, None);
    while let (Some(name), Some(size)) = (b.get(at..at + 4), long(at + 4)) {
        at += 8;
        match name {
            b"fmt " => {
                let (kind, channels, rate, bits) =
                    (short(at), short(at + 2), long(at + 4), short(at + 14));
                // 0xfffe: the longer form of the same
                if !matches!(kind, Some(1 | 0xfffe)) || bits != Some(16) {
                    return Err("only 16-bit sound can be read");
                }
                form = channels
                    .zip(rate)
                    .filter(|f| (1..=8).contains(&f.0) && (4000..=192_000).contains(&f.1));
            }
            b"data" => {
                let Some((channels, rate)) = form else {
                    return Err("the WAV file doesn't say what it holds");
                };
                // A program that writes as it goes puts a wrong length here
                let data = &b[at..b.len().min(at.saturating_add(size))];
                let all = samples(data);
                let n = usize::from(channels);
                #[allow(clippy::cast_precision_loss)]
                let one: Vec<f32> = all
                    .chunks_exact(n)
                    .map(|f| f.iter().sum::<f32>() / n as f32)
                    .collect();
                let mut one = to_rate(&one, rate);
                one.truncate(MOST);
                return Ok(one);
            }
            _ => {}
        }
        at = at.saturating_add(size.next_multiple_of(2));
    }
    Err("there is no sound in the WAV file")
}

/// To 16 kHz, with a windowed sinc 16 samples wide on each side.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn to_rate(x: &[f32], rate: usize) -> Vec<f32> {
    if rate == RATE {
        return x.to_vec();
    }
    let step = rate as f64 / RATE as f64;
    // Nothing above what both rates can hold
    let cut = (1.0 / step).min(1.0) * 0.95;
    let wide = (16.0 / cut).ceil();
    (0..(x.len() as f64 / step) as usize)
        .map(|i| {
            let at = i as f64 * step;
            let from = (at - wide).ceil().max(0.0) as usize;
            let to = ((at + wide).floor() as usize + 1).min(x.len());
            x[from..to]
                .iter()
                .enumerate()
                .map(|(k, v)| {
                    let d = (from + k) as f64 - at;
                    let p = std::f64::consts::PI * d;
                    let sinc = if d.abs() < 1e-9 {
                        cut
                    } else {
                        (p * cut).sin() / p
                    };
                    f64::from(*v) * sinc * (0.5 + 0.5 * (p / wide).cos())
                })
                .sum::<f64>() as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, pcm: &[i16]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend(16_u32.to_le_bytes());
        w.extend([1, 0]);
        w.extend(channels.to_le_bytes());
        w.extend(rate.to_le_bytes());
        w.extend([0; 6]);
        w.extend(16_u16.to_le_bytes());
        w.extend(b"data\xff\xff\xff\xff");
        pcm.iter().for_each(|v| w.extend(v.to_le_bytes()));
        w
    }

    #[test]
    fn reads_what_the_phone_sends_and_refuses_the_rest() {
        assert_eq!(
            read(&wav(16_000, 1, &[16384, -16384])).unwrap(),
            [0.5, -0.5]
        );
        assert_eq!(read(&wav(16_000, 2, &[16384, 0])).unwrap(), [0.25]);
        for bad in [
            &b""[..],
            b"RIFF",
            b"RIFF1234WAVE",
            b"RIFF1234WAVEdata\0\0\0\0",
            b"hello there, this is text",
        ] {
            assert!(read(bad).is_err());
        }
    }

    #[test]
    fn another_rate_keeps_its_pitch() {
        let tone = |rate: f32, n: usize| -> Vec<i16> {
            (0..n)
                .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / rate).sin() * 20000.0) as i16)
                .collect()
        };
        let got = read(&wav(48_000, 1, &tone(48_000.0, 4800))).unwrap();
        let want = samples(
            &tone(16_000.0, 1600)
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        assert_eq!(got.len(), 1600);
        for (g, w) in got.iter().zip(&want).skip(50).take(1500) {
            assert!((g - w).abs() < 0.01);
        }
    }
}
