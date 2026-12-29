use crate::runtime::{atomic_write_0600, O_NOFOLLOW};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::{ColorType, DynamicImage, GenericImageView, ImageEncoder, ImageFormat};
use std::fs::OpenOptions;
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

fn open_png_nofollow(path: &Path) -> Result<DynamicImage, String> {
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("open png failed: {e}"))?;
    let cap = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
    let mut buf = Vec::with_capacity(cap.min(64 * 1024 * 1024));
    f.read_to_end(&mut buf)
        .map_err(|e| format!("read png failed: {e}"))?;
    image::load(Cursor::new(buf), ImageFormat::Png).map_err(|e| format!("decode png failed: {e}"))
}

#[inline]
fn rgb_luma_u32(r: u8, g: u8, b: u8) -> u32 {
    // Integer BT.601 luma approximation: (77*R + 150*G + 29*B) >> 8
    (77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b)) >> 8
}

/// Computes exact horizontal column spans `[start, end)` matching `(x * 9) / w`.
fn col_spans(w: usize) -> [(usize, usize); 9] {
    let mut spans = [(0usize, 0usize); 9];
    let mut x = 0usize;
    for (col, slot) in spans.iter_mut().enumerate() {
        let start = x;
        while x < w && ((x * 9) / w).min(8) == col {
            x += 1;
        }
        *slot = (start, x);
    }
    spans
}

/// Computes a 64-bit horizontal gradient dHash using single-pass SIMD-friendly
/// contiguous-span integer area-box downsampling directly into 9x8 luma cells.
pub fn compute_dhash(path: &Path) -> Result<String, String> {
    let img = open_png_nofollow(path)?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Ok("0000000000000000".into());
    }

    let mut cell_sum = [0u64; 72];
    let mut cell_cnt = [0u64; 72];
    let w_usize = w as usize;
    let h_usize = h as usize;
    let spans = col_spans(w_usize);

    match &img {
        DynamicImage::ImageRgb8(rgb) => {
            let raw = rgb.as_raw();
            for y in 0..h_usize {
                let row_base = ((y * 8) / h_usize).min(7) * 9;
                let row = &raw[y * w_usize * 3..(y + 1) * w_usize * 3];
                for (col, &(x0, x1)) in spans.iter().enumerate() {
                    let mut sum = 0u64;
                    for px in row[x0 * 3..x1 * 3].chunks_exact(3) {
                        sum += u64::from(rgb_luma_u32(px[0], px[1], px[2]));
                    }
                    cell_sum[row_base + col] += sum;
                    cell_cnt[row_base + col] += (x1 - x0) as u64;
                }
            }
        }
        DynamicImage::ImageRgba8(rgba) => {
            let raw = rgba.as_raw();
            for y in 0..h_usize {
                let row_base = ((y * 8) / h_usize).min(7) * 9;
                let row = &raw[y * w_usize * 4..(y + 1) * w_usize * 4];
                for (col, &(x0, x1)) in spans.iter().enumerate() {
                    let mut sum = 0u64;
                    for px in row[x0 * 4..x1 * 4].chunks_exact(4) {
                        sum += u64::from(rgb_luma_u32(px[0], px[1], px[2]));
                    }
                    cell_sum[row_base + col] += sum;
                    cell_cnt[row_base + col] += (x1 - x0) as u64;
                }
            }
        }
        DynamicImage::ImageLuma8(gray) => {
            let raw = gray.as_raw();
            for y in 0..h_usize {
                let row_base = ((y * 8) / h_usize).min(7) * 9;
                let row = &raw[y * w_usize..(y + 1) * w_usize];
                for (col, &(x0, x1)) in spans.iter().enumerate() {
                    let mut sum = 0u64;
                    for &v in &row[x0..x1] {
                        sum += u64::from(v);
                    }
                    cell_sum[row_base + col] += sum;
                    cell_cnt[row_base + col] += (x1 - x0) as u64;
                }
            }
        }
        other => {
            let rgb = other.to_rgb8();
            let raw = rgb.as_raw();
            for y in 0..h_usize {
                let row_base = ((y * 8) / h_usize).min(7) * 9;
                let row = &raw[y * w_usize * 3..(y + 1) * w_usize * 3];
                for (col, &(x0, x1)) in spans.iter().enumerate() {
                    let mut sum = 0u64;
                    for px in row[x0 * 3..x1 * 3].chunks_exact(3) {
                        sum += u64::from(rgb_luma_u32(px[0], px[1], px[2]));
                    }
                    cell_sum[row_base + col] += sum;
                    cell_cnt[row_base + col] += (x1 - x0) as u64;
                }
            }
        }
    }

    let mut bits: u64 = 0;
    for row in 0..8usize {
        let base = row * 9;
        for col in 0..8usize {
            let l_idx = base + col;
            let r_idx = base + col + 1;
            // Compare cell averages via cross-multiplication to avoid truncation rounding bias
            let left_gt_right = cell_sum[l_idx] * cell_cnt[r_idx].max(1)
                > cell_sum[r_idx] * cell_cnt[l_idx].max(1);
            bits = (bits << 1) | u64::from(left_gt_right);
        }
    }
    Ok(format!("{bits:016x}"))
}

/// Atomically blacks out sensitive/password rectangles in a captured PNG screenshot
/// while strictly preserving 0600 permissions and O_NOFOLLOW safety.
pub fn blackout_rects(
    path: &Path,
    origin: (i32, i32, i32, i32),
    rects: &[(i32, i32, i32, i32)],
) -> Result<(), String> {
    if rects.is_empty() {
        return Ok(());
    }
    let img = open_png_nofollow(path)?;
    let (pw, ph) = img.dimensions();
    let mut rgb = img.to_rgb8();

    let (ox, oy, ow, oh) = origin;
    let sx = (pw as f64) / (ow.max(1) as f64);
    let sy = (ph as f64) / (oh.max(1) as f64);
    let stride = (pw as usize) * 3;
    let raw = rgb.as_mut();

    for &(rx, ry, rw, rh) in rects {
        if rw <= 0 || rh <= 0 {
            continue;
        }
        let x1 = (((rx as i64 - ox as i64) as f64) * sx)
            .floor()
            .clamp(0.0, pw as f64) as usize;
        let y1 = (((ry as i64 - oy as i64) as f64) * sy)
            .floor()
            .clamp(0.0, ph as f64) as usize;
        let x2 = (((rx as i64 + rw as i64 - ox as i64) as f64) * sx)
            .ceil()
            .clamp(0.0, pw as f64) as usize;
        let y2 = (((ry as i64 + rh as i64 - oy as i64) as f64) * sy)
            .ceil()
            .clamp(0.0, ph as f64) as usize;
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        let byte_x1 = x1 * 3;
        let byte_x2 = x2 * 3;
        for y in y1..y2 {
            let row_off = y * stride;
            raw[row_off + byte_x1..row_off + byte_x2].fill(0);
        }
    }

    let mut encoded = Vec::with_capacity((pw as usize * ph as usize) / 4);
    let encoder = PngEncoder::new_with_quality(
        &mut encoded,
        CompressionType::Fast,
        PngFilterType::Sub,
    );
    encoder
        .write_image(rgb.as_raw(), pw, ph, ColorType::Rgb8.into())
        .map_err(|e| format!("encode blackout png failed: {e}"))?;
    atomic_write_0600(path, &encoded).map_err(|e| format!("write blackout png failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!("waypilot-vis-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn dhash_distinguishes_gradients_and_handles_rgba_and_luma() {
        let d = tmp_dir("dhash");
        let dec = d.join("dec.png");
        let inc = d.join("inc.png");
        let rgba = d.join("rgba.png");

        image::RgbImage::from_fn(72, 32, |x, _| {
            let v = (255u32.saturating_sub(x * 3)) as u8;
            image::Rgb([v, v, v])
        })
        .save(&dec)
        .unwrap();
        assert_eq!(compute_dhash(&dec).unwrap(), "ffffffffffffffff");

        image::RgbImage::from_fn(72, 32, |x, _| {
            let v = (x * 3).min(255) as u8;
            image::Rgb([v, v, v])
        })
        .save(&inc)
        .unwrap();
        assert_eq!(compute_dhash(&inc).unwrap(), "0000000000000000");

        image::RgbaImage::from_fn(72, 32, |x, _| {
            let v = (255u32.saturating_sub(x * 3)) as u8;
            image::Rgba([v, v, v, 255])
        })
        .save(&rgba)
        .unwrap();
        assert_eq!(compute_dhash(&rgba).unwrap(), "ffffffffffffffff");

        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn blackout_zeros_target_region_preserves_0600_and_clips_safely() {
        let d = tmp_dir("blackout");
        let p = d.join("frame.png");
        image::RgbImage::from_fn(100, 80, |_, _| image::Rgb([200, 150, 100]))
            .save(&p)
            .unwrap();

        blackout_rects(&p, (0, 0, 100, 80), &[(10, 10, 30, 20), (-50, -50, 10, 10), (500, 500, 20, 20)]).unwrap();
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let after = image::open(&p).unwrap().to_rgb8();
        assert_eq!(*after.get_pixel(15, 15), image::Rgb([0, 0, 0]));
        assert_eq!(*after.get_pixel(5, 5), image::Rgb([200, 150, 100]));
        assert_eq!(*after.get_pixel(60, 60), image::Rgb([200, 150, 100]));

        let _ = fs::remove_dir_all(d);
    }
}
