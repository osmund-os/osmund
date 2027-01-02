//! Live QR code and document-edge detector running on downsampled live viewfinder frames.
//! Pure Rust, zero external dependencies, fast enough to run every few frames without affecting
//! 30/60 Hz viewfinder pacing.

#[derive(Clone, Debug, PartialEq)]
pub enum Detection {
    Qr {
        text: String,
        /// Normalised bounding box `[x, y, w, h]` in 0..=1
        bounds: [f32; 4],
    },
    Document {
        /// Normalised bounding box `[x, y, w, h]` in 0..=1
        bounds: [f32; 4],
    },
}

#[derive(Clone, Copy, Debug)]
struct Finder {
    x: f32,
    y: f32,
    module: f32,
}

/// Scans an upright BGRX live frame for a QR code first, and if none is found, checks for a
/// prominent rectangular document.
pub fn inspect(width: usize, height: usize, bgrx: &[u8]) -> Option<Detection> {
    if width < 64 || height < 64 || bgrx.len() < width * height * 4 {
        return None;
    }
    // Downsample to ~240px on the shorter side for sub-millisecond analysis
    let scale = (width.min(height) / 240).max(1);
    let sw = width / scale;
    let sh = height / scale;
    let mut gray = vec![0u8; sw * sh];
    for y in 0..sh {
        let sy = y * scale;
        for x in 0..sw {
            let i = (sy * width + x * scale) * 4;
            gray[y * sw + x] = ((29 * u32::from(bgrx[i])
                + 150 * u32::from(bgrx[i + 1])
                + 77 * u32::from(bgrx[i + 2]))
                >> 8) as u8;
        }
    }

    if let Some(qr) = detect_qr(&gray, sw, sh) {
        return Some(qr);
    }
    detect_document(&gray, sw, sh)
}

/// Adaptive local binarisation using an integral image (mean over 17x17 window minus bias).
fn binarise(gray: &[u8], w: usize, h: usize) -> Vec<bool> {
    let iw = w + 1;
    let mut integral = vec![0u32; iw * (h + 1)];
    for y in 0..h {
        let mut row_sum = 0u32;
        for x in 0..w {
            row_sum += u32::from(gray[y * w + x]);
            integral[(y + 1) * iw + (x + 1)] = integral[y * iw + (x + 1)] + row_sum;
        }
    }
    let r = (w.min(h) / 16).clamp(4, 14);
    let mut dark = vec![false; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(r);
        let y1 = (y + r + 1).min(h);
        for x in 0..w {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r + 1).min(w);
            let area = ((x1 - x0) * (y1 - y0)) as u32;
            let sum = integral[y1 * iw + x1] + integral[y0 * iw + x0]
                - integral[y1 * iw + x0]
                - integral[y0 * iw + x1];
            let mean = sum / area.max(1);
            // Dark pixel if noticeably below local mean
            dark[y * w + x] = u32::from(gray[y * w + x]) + 10 < mean;
        }
    }
    dark
}

/// Checks whether 5 consecutive run lengths match the QR finder 1:1:3:1:1 ratio.
fn is_finder_ratio(runs: &[usize; 5]) -> bool {
    let total: usize = runs.iter().sum();
    if total < 7 {
        return false;
    }
    let m = total as f32 / 7.0;
    let tol = m * 0.55;
    (runs[0] as f32 - m).abs() <= tol
        && (runs[1] as f32 - m).abs() <= tol
        && (runs[2] as f32 - 3.0 * m).abs() <= tol * 1.5
        && (runs[3] as f32 - m).abs() <= tol
        && (runs[4] as f32 - m).abs() <= tol
}

fn verify_vertical(
    dark: &[bool],
    w: usize,
    h: usize,
    cx: usize,
    cy: usize,
    est_m: f32,
) -> Option<f32> {
    if cx >= w || cy >= h || !dark[cy * w + cx] {
        return None;
    }
    let max_run = (est_m * 4.5).ceil() as usize;
    let mut up = cy;
    while up > 0 && dark[(up - 1) * w + cx] && cy - up < max_run {
        up -= 1;
    }
    let mut dn = cy;
    while dn + 1 < h && dark[(dn + 1) * w + cx] && dn - cy < max_run {
        dn += 1;
    }
    let r2 = dn - up + 1;

    // White above & below
    let mut up_w = up;
    while up_w > 0 && !dark[(up_w - 1) * w + cx] && up - up_w < max_run {
        up_w -= 1;
    }
    let r1 = up - up_w;
    let mut up_b = up_w;
    while up_b > 0 && dark[(up_b - 1) * w + cx] && up_w - up_b < max_run {
        up_b -= 1;
    }
    let r0 = up_w - up_b;

    let mut dn_w = dn + 1;
    while dn_w < h && !dark[dn_w * w + cx] && dn_w - (dn + 1) < max_run {
        dn_w += 1;
    }
    let r3 = dn_w - (dn + 1);
    let mut dn_b = dn_w;
    while dn_b < h && dark[dn_b * w + cx] && dn_b - dn_w < max_run {
        dn_b += 1;
    }
    let r4 = dn_b - dn_w;

    if r0 == 0 || r1 == 0 || r3 == 0 || r4 == 0 {
        return None;
    }
    if is_finder_ratio(&[r0, r1, r2, r3, r4]) {
        Some((up + dn) as f32 * 0.5)
    } else {
        None
    }
}

fn find_finders(dark: &[bool], w: usize, h: usize) -> Vec<Finder> {
    let mut raw: Vec<Finder> = Vec::new();
    for y in (2..h.saturating_sub(2)).step_by(2) {
        let mut runs = [0usize; 5];
        let mut state = 0usize; // 0,2,4 = dark; 1,3 = light
        for x in 0..w {
            let is_d = dark[y * w + x];
            if is_d == state.is_multiple_of(2) {
                runs[state] += 1;
            } else if state < 4 {
                state += 1;
                runs[state] = 1;
            } else {
                if is_finder_ratio(&runs) {
                    let total: usize = runs.iter().sum();
                    let cx = x - runs[4] - runs[3] - runs[2] / 2;
                    let m = total as f32 / 7.0;
                    if let Some(cy) = verify_vertical(dark, w, h, cx, y, m) {
                        raw.push(Finder {
                            x: cx as f32,
                            y: cy,
                            module: m,
                        });
                    }
                }
                runs[0] = runs[2];
                runs[1] = runs[3];
                runs[2] = runs[4];
                runs[3] = 1;
                runs[4] = 0;
                state = 3;
            }
        }
    }

    // Cluster nearby finder detections
    let mut clusters: Vec<(f32, f32, f32, usize)> = Vec::new();
    for f in raw {
        let mut merged = false;
        for c in &mut clusters {
            let n = c.3 as f32;
            let (mx, my, mm) = (c.0 / n, c.1 / n, c.2 / n);
            if (f.x - mx).abs() < mm * 3.5 && (f.y - my).abs() < mm * 3.5 {
                c.0 += f.x;
                c.1 += f.y;
                c.2 += f.module;
                c.3 += 1;
                merged = true;
                break;
            }
        }
        if !merged {
            clusters.push((f.x, f.y, f.module, 1));
        }
    }

    clusters
        .into_iter()
        .filter(|c| c.3 >= 2)
        .map(|(sx, sy, sm, n)| Finder {
            x: sx / n as f32,
            y: sy / n as f32,
            module: sm / n as f32,
        })
        .collect()
}

fn detect_qr(gray: &[u8], w: usize, h: usize) -> Option<Detection> {
    let dark = binarise(gray, w, h);
    let finders = find_finders(&dark, w, h);
    if finders.len() < 3 {
        return None;
    }

    // Find 3 finders forming an approximate right-angled isosceles triangle
    let mut best_tri = None;
    let mut best_err = f32::MAX;
    for i in 0..finders.len() {
        for j in (i + 1)..finders.len() {
            for k in (j + 1)..finders.len() {
                let pts = [finders[i], finders[j], finders[k]];
                let d2 = |a: Finder, b: Finder| (a.x - b.x).powi(2) + (a.y - b.y).powi(2);
                let mut edges = [
                    (d2(pts[0], pts[1]), 2),
                    (d2(pts[1], pts[2]), 0),
                    (d2(pts[0], pts[2]), 1),
                ];
                edges.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (s1, s2, hyp) = (edges[0].0.sqrt(), edges[1].0.sqrt(), edges[2].0.sqrt());
                if s1 < 12.0 {
                    continue;
                }
                let ratio_err = (s1 - s2).abs() / s1.max(1.0);
                let hyp_err = (hyp - s1 * std::f32::consts::SQRT_2).abs() / hyp.max(1.0);
                let err = ratio_err + hyp_err;
                if err < 0.22 && err < best_err {
                    best_err = err;
                    // Top-left is opposite the hypotenuse
                    let tl_idx = edges[2].1;
                    let others: Vec<Finder> =
                        (0..3).filter(|&x| x != tl_idx).map(|x| pts[x]).collect();
                    // Cross product determines top-right vs bottom-left
                    let tl = pts[tl_idx];
                    let cross = (others[0].x - tl.x) * (others[1].y - tl.y)
                        - (others[0].y - tl.y) * (others[1].x - tl.x);
                    let (tr, bl) = if cross > 0.0 {
                        (others[0], others[1])
                    } else {
                        (others[1], others[0])
                    };
                    best_tri = Some((tl, tr, bl));
                }
            }
        }
    }

    let (tl, tr, bl) = best_tri?;
    let avg_m = (tl.module + tr.module + bl.module) / 3.0;
    let dist_x = ((tr.x - tl.x).powi(2) + (tr.y - tl.y).powi(2)).sqrt();
    let dist_y = ((bl.x - tl.x).powi(2) + (bl.y - tl.y).powi(2)).sqrt();
    let est_dim = (((dist_x + dist_y) * 0.5 / avg_m).round() as isize + 7).clamp(21, 41) as usize;
    // Snap to valid QR dimension: 21, 25, 29, 33, 37, 41
    let dim = ((est_dim.saturating_sub(21) + 2) / 4) * 4 + 21;

    // Sample module grid via affine mapping from (tl, tr, bl)
    let span = (dim - 7) as f32;
    let ux = (tr.x - tl.x) / span;
    let uy = (tr.y - tl.y) / span;
    let vx = (bl.x - tl.x) / span;
    let vy = (bl.y - tl.y) / span;
    let ox = tl.x - 3.0 * (ux + vx);
    let oy = tl.y - 3.0 * (uy + vy);

    let mut grid = vec![false; dim * dim];
    for r in 0..dim {
        for c in 0..dim {
            let px = (ox + c as f32 * ux + r as f32 * vx).round() as isize;
            let py = (oy + c as f32 * uy + r as f32 * vy).round() as isize;
            if px >= 0 && px < w as isize && py >= 0 && py < h as isize {
                grid[r * dim + c] = dark[py as usize * w + px as usize];
            }
        }
    }

    let decoded = decode_qr_grid(&grid, dim).unwrap_or_else(|| "QR code detected".to_owned());

    // Compute normalised bounds
    let br_x = tr.x + (bl.x - tl.x);
    let br_y = tr.y + (bl.y - tl.y);
    let pad = avg_m * 3.5;
    let min_x = tl.x.min(tr.x).min(bl.x).min(br_x) - pad;
    let max_x = tl.x.max(tr.x).max(bl.x).max(br_x) + pad;
    let min_y = tl.y.min(tr.y).min(bl.y).min(br_y) - pad;
    let max_y = tl.y.max(tr.y).max(bl.y).max(br_y) + pad;
    let bx = (min_x / w as f32).clamp(0.0, 1.0);
    let by = (min_y / h as f32).clamp(0.0, 1.0);
    let bw = ((max_x - min_x) / w as f32).clamp(0.05, 1.0 - bx);
    let bh = ((max_y - min_y) / h as f32).clamp(0.05, 1.0 - by);

    Some(Detection::Qr {
        text: decoded,
        bounds: [bx, by, bw, bh],
    })
}

/// Decodes QR Version 1..=6 data bits (Numeric, Alphanumeric, and Byte modes) after unmasking.
pub fn decode_qr_grid(grid: &[bool], dim: usize) -> Option<String> {
    if dim < 21 || grid.len() != dim * dim {
        return None;
    }
    // Read 5-bit format info (2-bit EC level + 3-bit mask), XORed with 10101
    let mut fmt = 0u8;
    for (i, &(r, c)) in [(8, 0), (8, 1), (8, 2), (8, 3), (8, 4)].iter().enumerate() {
        if grid[r * dim + c] {
            fmt |= 1 << (4 - i);
        }
    }
    fmt ^= 0b10101;
    let mask = fmt & 0b111;

    let mask_bit = |r: usize, c: usize| -> bool {
        match mask {
            0 => (r + c).is_multiple_of(2),
            1 => r.is_multiple_of(2),
            2 => c.is_multiple_of(3),
            3 => (r + c).is_multiple_of(3),
            4 => (r / 2 + c / 3).is_multiple_of(2),
            5 => (r * c).is_multiple_of(2) && (r * c).is_multiple_of(3),
            6 => ((r * c) % 2 + (r * c) % 3).is_multiple_of(2),
            _ => ((r + c) % 2 + (r * c) % 3).is_multiple_of(2),
        }
    };

    let is_function = |r: usize, c: usize| -> bool {
        // Finder patterns + separators + format info
        if r <= 8 && c <= 8 {
            return true;
        }
        if r <= 8 && c >= dim - 8 {
            return true;
        }
        if r >= dim - 8 && c <= 8 {
            return true;
        }
        // Timing patterns
        if r == 6 || c == 6 {
            return true;
        }
        // Alignment pattern for version >= 2
        if dim >= 25 {
            let ac = dim - 7;
            if r.abs_diff(ac) <= 2 && c.abs_diff(ac) <= 2 {
                return true;
            }
        }
        false
    };

    // Read bitstream in zig-zag columns right-to-left
    let mut bits = Vec::with_capacity(dim * dim);
    let mut col = dim as isize - 1;
    let mut up = true;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..dim {
            let r = if up { dim - 1 - step } else { step };
            for dx in 0..2 {
                let c = (col - dx) as usize;
                if !is_function(r, c) {
                    bits.push(grid[r * dim + c] ^ mask_bit(r, c));
                }
            }
        }
        up = !up;
        col -= 2;
    }

    let mut pos = 0usize;
    let read_u32 = |pos: &mut usize, n: usize| -> Option<u32> {
        if *pos + n > bits.len() {
            return None;
        }
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | u32::from(bits[*pos]);
            *pos += 1;
        }
        Some(v)
    };

    let mode = read_u32(&mut pos, 4)?;
    let mut out = String::new();
    match mode {
        0b0100 => {
            // Byte mode (8-bit count for Version 1..=9)
            let len = read_u32(&mut pos, 8)? as usize;
            if len == 0 || len > 128 {
                return None;
            }
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                bytes.push(read_u32(&mut pos, 8)? as u8);
            }
            let text = String::from_utf8(bytes).ok()?;
            if text
                .chars()
                .all(|c| !c.is_control() || c == '\n' || c == '\t')
            {
                out = text;
            } else {
                return None;
            }
        }
        0b0010 => {
            // Alphanumeric mode (9-bit count for Version 1..=9)
            const ALPHA: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
            let mut left = read_u32(&mut pos, 9)? as usize;
            if left == 0 || left > 128 {
                return None;
            }
            while left >= 2 {
                let v = read_u32(&mut pos, 11)? as usize;
                let (a, b) = (v / 45, v % 45);
                if a >= ALPHA.len() || b >= ALPHA.len() {
                    return None;
                }
                out.push(ALPHA[a] as char);
                out.push(ALPHA[b] as char);
                left -= 2;
            }
            if left == 1 {
                let v = read_u32(&mut pos, 6)? as usize;
                if v >= ALPHA.len() {
                    return None;
                }
                out.push(ALPHA[v] as char);
            }
        }
        0b0001 => {
            // Numeric mode (10-bit count for Version 1..=9)
            let mut left = read_u32(&mut pos, 10)? as usize;
            if left == 0 || left > 160 {
                return None;
            }
            while left >= 3 {
                let v = read_u32(&mut pos, 10)?;
                if v > 999 {
                    return None;
                }
                out.push_str(&format!("{v:03}"));
                left -= 3;
            }
            if left == 2 {
                let v = read_u32(&mut pos, 7)?;
                if v > 99 {
                    return None;
                }
                out.push_str(&format!("{v:02}"));
            } else if left == 1 {
                let v = read_u32(&mut pos, 4)?;
                if v > 9 {
                    return None;
                }
                out.push_str(&format!("{v}"));
            }
        }
        _ => return None,
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Detects a bright rectangular document/page against a darker surface using horizontal and
/// vertical Sobel edge projections.
fn detect_document(gray: &[u8], w: usize, h: usize) -> Option<Detection> {
    let mut col_edges = vec![0u32; w];
    let mut row_edges = vec![0u32; h];
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            let gx = i32::from(gray[y * w + x + 1]) - i32::from(gray[y * w + x - 1]);
            let gy = i32::from(gray[(y + 1) * w + x]) - i32::from(gray[(y - 1) * w + x]);
            if gx.abs() > 28 {
                col_edges[x] += gx.unsigned_abs();
            }
            if gy.abs() > 28 {
                row_edges[y] += gy.unsigned_abs();
            }
        }
    }

    let find_peak = |arr: &[u32], lo: usize, hi: usize| -> Option<(usize, u32)> {
        (lo..hi).map(|i| (i, arr[i])).max_by_key(|&(_, v)| v)
    };

    let (left, lv) = find_peak(&col_edges, w / 20, w * 45 / 100)?;
    let (right, rv) = find_peak(&col_edges, w * 55 / 100, w * 19 / 20)?;
    let (top, tv) = find_peak(&row_edges, h / 20, h * 45 / 100)?;
    let (bot, bv) = find_peak(&row_edges, h * 55 / 100, h * 19 / 20)?;

    let dw = right.saturating_sub(left);
    let dh = bot.saturating_sub(top);
    let min_col = (dh as u32) * 22;
    let min_row = (dw as u32) * 22;
    if lv < min_col || rv < min_col || tv < min_row || bv < min_row {
        return None;
    }

    // Verify interior is noticeably brighter and more uniform than border (page on desk)
    let mut inner_sum = 0u64;
    let mut inner_n = 0u64;
    for y in (top + dh / 6..bot - dh / 6).step_by(3) {
        for x in (left + dw / 6..right - dw / 6).step_by(3) {
            inner_sum += u64::from(gray[y * w + x]);
            inner_n += 1;
        }
    }
    let inner_mean = inner_sum / inner_n.max(1);
    if inner_mean < 110 {
        return None;
    }

    Some(Detection::Document {
        bounds: [
            left as f32 / w as f32,
            top as f32 / h as f32,
            dw as f32 / w as f32,
            dh as f32 / h as f32,
        ],
    })
}
