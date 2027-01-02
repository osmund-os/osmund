//! The arithmetic. Plain Rust in shapes the compiler turns into vector instructions: built with
//! `-C target-cpu=cortex-a76`, `dot8` becomes the processor's own 8-bit dot product (`sdot`).

/// Numbers in 8 bits come in blocks this long, each with its own step, so that one large number makes only its
/// own block coarse. Rows are filled up with zeros to whole blocks.
pub const BLOCK: usize = 128;

/// One block. Weights are kept as the file's bytes, each one a signed number.
#[inline]
fn dot8(row: &[u8; BLOCK], x: &[i8; BLOCK]) -> i32 {
    let mut sum = 0_i32;
    for i in 0..BLOCK {
        sum += i32::from(row[i].cast_signed()) * i32::from(x[i]);
    }
    sum
}

/// A row of weights times a frame. `steps` and `worth` say what one is worth in each block of them.
#[inline]
#[allow(clippy::cast_precision_loss)]
pub fn dot_blocks(row: &[u8], steps: &[f32], x: &[i8], worth: &[f32]) -> f32 {
    let blocks = row
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(x.as_chunks::<BLOCK>().0);
    blocks
        .zip(steps.iter().zip(worth))
        .map(|((r, x), (s, w))| dot8(r, x) as f32 * (s * w))
        .sum()
}

#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a, a_rest) = a.as_chunks::<16>();
    let (b, b_rest) = b.as_chunks::<16>();
    let mut sums = [0_f32; 16];
    for (a, b) in a.iter().zip(b) {
        for i in 0..16 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().sum::<f32>() + a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum::<f32>()
}

/// `to += by * from`
#[inline]
pub fn add_scaled(to: &mut [f32], by: f32, from: &[f32]) {
    for (t, f) in to.iter_mut().zip(from) {
        *t += by * f;
    }
}

#[inline]
pub fn add(to: &mut [f32], from: &[f32]) {
    for (t, f) in to.iter_mut().zip(from) {
        *t += f;
    }
}

/// e to the x, to about one part in ten million, without a branch.
#[inline]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let n = (x * std::f32::consts::LOG2_E).round_ties_even();
    // ln 2 in two parts, so that nothing is lost in taking it away
    let r = n.mul_add_plain(-0.693_145_75, x);
    let r = n.mul_add_plain(-1.428_606_8e-6, r);
    let p = 1.0
        + r * (1.0
            + r * (0.5 + r * (1.0 / 6.0 + r * (1.0 / 24.0 + r * (1.0 / 120.0 + r / 720.0)))));
    p * f32::from_bits(((n as i32 + 127) << 23) as u32)
}

trait Plain {
    fn mul_add_plain(self, by: f32, and: f32) -> f32;
}
impl Plain for f32 {
    /// `f32::mul_add` calls a slow function on processors without the instruction
    #[inline]
    fn mul_add_plain(self, by: f32, and: f32) -> f32 {
        self * by + and
    }
}

/// ln(1 + e^x), without a branch
#[inline]
fn soft(x: f32) -> f32 {
    // ln(1 + e) for an e from 0 to 1, by the series for the inverse hyperbolic tangent
    let e = exp(-x.abs());
    let s = e / (2.0 + e);
    let q = s * s;
    let ln = 2.0
        * s
        * (1.0 + q * (1.0 / 3.0 + q * (0.2 + q * (1.0 / 7.0 + q * (1.0 / 9.0 + q / 11.0)))));
    x.max(0.0) + ln
}

/// The network's two bends: like a ramp, with a little dip before it
#[inline]
pub fn swoosh_l(x: f32) -> f32 {
    soft(x - 4.0) - 0.08 * x - 0.035
}

#[inline]
pub fn swoosh_r(x: f32) -> f32 {
    soft(x - 1.0) - 0.08 * x - 0.313_261_7
}

/// x · Φ(x), with the error function from Abramowitz and Stegun, 7.1.26 (off by at most 0.00000015)
#[inline]
pub fn gelu(x: f32) -> f32 {
    let z = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let p = t
        * (0.254_829_6
            + t * (-0.284_496_72 + t * (1.421_413_8 + t * (-1.453_152_1 + t * 1.061_405_4))));
    0.5 * x + 0.5 * x.abs() * (1.0 - p * exp(-z * z))
}

#[inline]
pub fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

#[inline]
pub fn elu(x: f32) -> f32 {
    if x > 0.0 {
        x
    } else {
        exp(x) - 1.0
    }
}

#[inline]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + exp(-x))
}

#[inline]
pub fn tanh(x: f32) -> f32 {
    2.0 * sigmoid(2.0 * x) - 1.0
}

pub fn softmax(x: &mut [f32]) {
    let top = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for v in x.iter_mut() {
        *v = exp(*v - top);
        sum += *v;
    }
    for v in x.iter_mut() {
        *v /= sum;
    }
}

/// Turns scores into the logarithms of probabilities.
pub fn log_softmax(x: &mut [f32]) {
    let top = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = x
        .chunks(256)
        .map(|c| c.iter().map(|v| exp(v - top)).sum::<f32>())
        .sum();
    let less = top + sum.ln();
    for v in x.iter_mut() {
        *v -= less;
    }
}

/// One row or frame in 8 bits, filled up to whole blocks, and what one is worth in each.
#[allow(clippy::cast_possible_truncation)]
pub fn to_8_bits(x: &[f32], out: &mut Vec<i8>, worth: &mut Vec<f32>) {
    for b in x.chunks(BLOCK) {
        let most = b.iter().fold(0_f32, |m, v| m.max(v.abs()));
        let step = most / 127.0;
        let by = if step > 0.0 { 1.0 / step } else { 0.0 };
        out.extend(b.iter().map(|v| (v * by).round_ties_even() as i8));
        worth.push(step);
    }
    out.resize(out.len().next_multiple_of(BLOCK), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_to_the_real_functions() {
        let mut x = -20.0_f32;
        while x < 20.0 {
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-6, "exp {x}");
            let d = f64::from(x);
            let near = |got: f32, want: f64| {
                assert!(
                    (f64::from(got) - want).abs() < 2e-6 * (1.0 + d.abs()),
                    "{d}: {got} {want}"
                )
            };
            near(swoosh_l(x), (d - 4.0).exp().ln_1p() - 0.08 * d - 0.035);
            near(
                swoosh_r(x),
                (d - 1.0).exp().ln_1p() - 0.08 * d - 0.313_261_687,
            );
            near(tanh(x), d.tanh());
            near(sigmoid(x), 1.0 / (1.0 + (-d).exp()));
            near(silu(x), d / (1.0 + (-d).exp()));
            near(elu(x), if d > 0.0 { d } else { d.exp_m1() });
            x += 0.013;
        }
        // From tables
        for (x, y) in [
            (-1.0, -0.158_655_25),
            (0.0, 0.0),
            (0.5, 0.345_731_23),
            (2.0, 1.954_499_7),
        ] {
            assert!((gelu(x) - y).abs() < 1e-6, "gelu {x}: {}", gelu(x));
        }
    }

    #[test]
    fn dots_add_up() {
        let x: Vec<f32> = (0..300).map(|i| ((i * 37) % 101) as f32 - 50.0).collect();
        let (mut small, mut steps) = (Vec::new(), Vec::new());
        to_8_bits(&x, &mut small, &mut steps);
        assert_eq!((small.len(), steps.len()), (384, 3));
        let row: Vec<u8> = small.iter().map(|v| v.cast_unsigned()).collect();
        let slow: f32 = x.iter().map(|v| v * v).sum();
        let fast = dot_blocks(&row, &steps, &small, &steps);
        assert!((fast / slow - 1.0).abs() < 0.003, "{fast} {slow}");
        let a: Vec<f32> = (0..37).map(|i| i as f32 * 0.5).collect();
        let slow: f32 = a.iter().map(|v| v * v).sum();
        assert!((dot(&a, &a) - slow).abs() < 1e-2);
    }

    #[test]
    fn a_large_number_makes_only_its_own_block_coarse() {
        let mut x = vec![0.01; 200];
        x[3] = 100.0;
        let (mut small, mut steps) = (Vec::new(), Vec::new());
        to_8_bits(&x, &mut small, &mut steps);
        assert_eq!(
            (small[3], small[4], small[150], small[200]),
            (127, 0, 127, 0)
        );
        to_8_bits(&[0.0; 4], &mut small, &mut steps);
        assert!(steps[2] < 1e-30 && small[256..].iter().all(|v| *v == 0));
    }
}
