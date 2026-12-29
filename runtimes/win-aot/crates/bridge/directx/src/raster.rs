//! Zero-allocation DirectX 11 / DirectX 12 hardware-compatible triangle rasterizer & framebuffer
//! surface (zero external crates, zero `dyn` dispatch).
//!
//! Renders NDC/clip-space vertex & index buffers with incremental edge-function rasterization,
//! perspective-correct barycentric color interpolation, Z-buffer depth testing, viewport & scissor
//! clipping, and RGBA8 output presented directly onto native Wayland surfaces.

#[derive(Clone, Copy, Debug)]
pub struct RasterViewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ScissorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct VertexLayoutDesc {
    pub pos_offset: usize,
    pub pos_floats: u8,
    pub color_offset: Option<usize>,
    pub color_floats: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub pos: [f32; 4],
    pub color: [f32; 4],
}

/// D3D primitive topologies (`D3D_PRIMITIVE_TOPOLOGY_*`).
pub const TOPOLOGY_TRIANGLELIST: u32 = 4;
pub const TOPOLOGY_TRIANGLESTRIP: u32 = 5;

/// Persistent RGBA8 + F32 depth render surface embedded in `SwapChainObj`.
/// Zero per-frame heap allocations after initial sizing.
pub struct RenderSurface {
    pub width: u32,
    pub height: u32,
    pub color_buf: Vec<u8>,
    pub depth_buf: Vec<f32>,
    pub has_drawn: bool,
}

impl RenderSurface {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let pixels = (w as usize).saturating_mul(h as usize);
        Self {
            width: w,
            height: h,
            color_buf: vec![0u8; pixels.saturating_mul(4)],
            depth_buf: vec![1.0f32; pixels],
            has_drawn: false,
        }
    }

    #[inline]
    pub fn ensure_size(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        let pixels = (w as usize).saturating_mul(h as usize);
        let byte_len = pixels.saturating_mul(4);
        if self.width != w || self.height != h || self.color_buf.len() != byte_len {
            self.width = w;
            self.height = h;
            self.color_buf.resize(byte_len, 0);
            self.depth_buf.resize(pixels, 1.0);
        }
    }

    /// Fast 32-bit word fill of the RGBA8 color buffer.
    #[inline]
    pub fn clear_color(&mut self, rgba: [u8; 4]) {
        let pixels = (self.width as usize).saturating_mul(self.height as usize);
        if self.color_buf.len() != pixels * 4 {
            self.color_buf.resize(pixels * 4, 0);
        }
        let word = u32::from_ne_bytes(rgba);
        let words = unsafe {
            std::slice::from_raw_parts_mut(self.color_buf.as_mut_ptr() as *mut u32, pixels)
        };
        words.fill(word);
        self.has_drawn = true;
    }

    #[inline]
    pub fn clear_depth(&mut self, depth: f32) {
        let pixels = (self.width as usize).saturating_mul(self.height as usize);
        if self.depth_buf.len() != pixels {
            self.depth_buf.resize(pixels, depth);
        } else {
            self.depth_buf.fill(depth);
        }
    }

    /// Rasterizes a non-indexed draw call (`Draw` / `DrawInstanced`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_non_indexed(
        &mut self,
        vb: &[u8],
        vb_offset: usize,
        vb_stride: usize,
        layout: Option<VertexLayoutDesc>,
        topology: u32,
        vertex_count: u32,
        start_vertex: u32,
        viewport: Option<RasterViewport>,
        scissor: Option<ScissorRect>,
    ) -> u64 {
        let vp = viewport.unwrap_or(RasterViewport {
            x: 0.0,
            y: 0.0,
            width: self.width as f32,
            height: self.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        let stride = if vb_stride > 0 { vb_stride } else { 28 };
        let count = vertex_count as usize;
        let base = start_vertex as usize;
        let mut pixels_shaded = 0u64;

        match topology {
            TOPOLOGY_TRIANGLESTRIP => {
                if count >= 3 {
                    for i in 0..(count - 2) {
                        let (i0, i1, i2) = if (i & 1) == 0 {
                            (base + i, base + i + 1, base + i + 2)
                        } else {
                            (base + i + 1, base + i, base + i + 2)
                        };
                        if let (Some(v0), Some(v1), Some(v2)) = (
                            fetch_vertex(vb, vb_offset, stride, i0, layout),
                            fetch_vertex(vb, vb_offset, stride, i1, layout),
                            fetch_vertex(vb, vb_offset, stride, i2, layout),
                        ) {
                            pixels_shaded += self.rasterize_triangle(v0, v1, v2, vp, scissor);
                        }
                    }
                }
            }
            _ => {
                let tris = count / 3;
                for t in 0..tris {
                    let i0 = base + t * 3;
                    if let (Some(v0), Some(v1), Some(v2)) = (
                        fetch_vertex(vb, vb_offset, stride, i0, layout),
                        fetch_vertex(vb, vb_offset, stride, i0 + 1, layout),
                        fetch_vertex(vb, vb_offset, stride, i0 + 2, layout),
                    ) {
                        pixels_shaded += self.rasterize_triangle(v0, v1, v2, vp, scissor);
                    }
                }
            }
        }
        if pixels_shaded > 0 {
            self.has_drawn = true;
        }
        pixels_shaded
    }

    /// Rasterizes an indexed draw call (`DrawIndexed` / `DrawIndexedInstanced`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_indexed(
        &mut self,
        vb: &[u8],
        vb_offset: usize,
        vb_stride: usize,
        ib: &[u8],
        ib_offset: usize,
        ib_is_u32: bool,
        layout: Option<VertexLayoutDesc>,
        topology: u32,
        index_count: u32,
        start_index: u32,
        base_vertex: i32,
        viewport: Option<RasterViewport>,
        scissor: Option<ScissorRect>,
    ) -> u64 {
        let vp = viewport.unwrap_or(RasterViewport {
            x: 0.0,
            y: 0.0,
            width: self.width as f32,
            height: self.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        let stride = if vb_stride > 0 { vb_stride } else { 28 };
        let count = index_count as usize;
        let start = start_index as usize;
        let mut pixels_shaded = 0u64;

        let read_idx = |pos: usize| -> Option<usize> {
            let raw = if ib_is_u32 {
                let off = ib_offset.checked_add(pos.checked_mul(4)?)?;
                if off + 4 > ib.len() {
                    return None;
                }
                u32::from_le_bytes(ib[off..off + 4].try_into().ok()?) as i64
            } else {
                let off = ib_offset.checked_add(pos.checked_mul(2)?)?;
                if off + 2 > ib.len() {
                    return None;
                }
                u16::from_le_bytes(ib[off..off + 2].try_into().ok()?) as i64
            };
            let v = raw + (base_vertex as i64);
            if v < 0 { None } else { Some(v as usize) }
        };

        match topology {
            TOPOLOGY_TRIANGLESTRIP => {
                if count >= 3 {
                    for i in 0..(count - 2) {
                        let (p0, p1, p2) = if (i & 1) == 0 {
                            (start + i, start + i + 1, start + i + 2)
                        } else {
                            (start + i + 1, start + i, start + i + 2)
                        };
                        if let (Some(i0), Some(i1), Some(i2)) = (read_idx(p0), read_idx(p1), read_idx(p2)) {
                            if let (Some(v0), Some(v1), Some(v2)) = (
                                fetch_vertex(vb, vb_offset, stride, i0, layout),
                                fetch_vertex(vb, vb_offset, stride, i1, layout),
                                fetch_vertex(vb, vb_offset, stride, i2, layout),
                            ) {
                                pixels_shaded += self.rasterize_triangle(v0, v1, v2, vp, scissor);
                            }
                        }
                    }
                }
            }
            _ => {
                let tris = count / 3;
                for t in 0..tris {
                    let p0 = start + t * 3;
                    if let (Some(i0), Some(i1), Some(i2)) = (read_idx(p0), read_idx(p0 + 1), read_idx(p0 + 2)) {
                        if let (Some(v0), Some(v1), Some(v2)) = (
                            fetch_vertex(vb, vb_offset, stride, i0, layout),
                            fetch_vertex(vb, vb_offset, stride, i1, layout),
                            fetch_vertex(vb, vb_offset, stride, i2, layout),
                        ) {
                            pixels_shaded += self.rasterize_triangle(v0, v1, v2, vp, scissor);
                        }
                    }
                }
            }
        }
        if pixels_shaded > 0 {
            self.has_drawn = true;
        }
        pixels_shaded
    }

    #[inline]
    fn rasterize_triangle(
        &mut self,
        v0: Vertex,
        v1: Vertex,
        v2: Vertex,
        vp: RasterViewport,
        scissor: Option<ScissorRect>,
    ) -> u64 {
        let project = |v: Vertex| -> ([f32; 3], f32) {
            let inv_w = if v.pos[3].abs() > 1e-6 { 1.0 / v.pos[3] } else { 1.0 };
            let nx = v.pos[0] * inv_w;
            let ny = v.pos[1] * inv_w;
            let nz = v.pos[2] * inv_w;
            let sx = vp.x + (nx * 0.5 + 0.5) * vp.width;
            let sy = vp.y + (0.5 - ny * 0.5) * vp.height;
            let sz = vp.min_depth + nz.clamp(0.0, 1.0) * (vp.max_depth - vp.min_depth);
            ([sx, sy, sz], inv_w)
        };

        let (p0, inv_w0) = project(v0);
        let (p1, inv_w1) = project(v1);
        let (p2, inv_w2) = project(v2);

        let mut area = edge_fn(p0[0], p0[1], p1[0], p1[1], p2[0], p2[1]);
        if area.abs() < 1e-5 {
            return 0;
        }

        // Normalize winding so both CW (D3D default) and CCW triangles rasterize cleanly
        let (p0, p1, p2, c0, c1, c2, iw0, iw1, iw2) = if area < 0.0 {
            area = -area;
            (p0, p2, p1, v0.color, v2.color, v1.color, inv_w0, inv_w2, inv_w1)
        } else {
            (p0, p1, p2, v0.color, v1.color, v2.color, inv_w0, inv_w1, inv_w2)
        };
        let inv_area = 1.0 / area;

        let w_i = self.width as i32;
        let h_i = self.height as i32;
        let mut min_x = p0[0].min(p1[0]).min(p2[0]).floor() as i32;
        let mut max_x = p0[0].max(p1[0]).max(p2[0]).ceil() as i32;
        let mut min_y = p0[1].min(p1[1]).min(p2[1]).floor() as i32;
        let mut max_y = p0[1].max(p1[1]).max(p2[1]).ceil() as i32;

        min_x = min_x.max(0);
        min_y = min_y.max(0);
        max_x = max_x.min(w_i - 1);
        max_y = max_y.min(h_i - 1);

        if let Some(sc) = scissor {
            min_x = min_x.max(sc.left);
            min_y = min_y.max(sc.top);
            max_x = max_x.min(sc.right - 1);
            max_y = max_y.min(sc.bottom - 1);
        }

        if min_x > max_x || min_y > max_y {
            return 0;
        }

        // Pre-normalize edge steps by `inv_area` so barycentrics are directly `w0, w1, w2`!
        let db0_dx = (p2[1] - p1[1]) * inv_area;
        let db0_dy = (p1[0] - p2[0]) * inv_area;
        let db1_dx = (p0[1] - p2[1]) * inv_area;
        let db1_dy = (p2[0] - p0[0]) * inv_area;
        let db2_dx = (p1[1] - p0[1]) * inv_area;
        let db2_dy = (p0[0] - p1[0]) * inv_area;

        let start_x = min_x as f32 + 0.5;
        let start_y = min_y as f32 + 0.5;
        let mut row_b0 = edge_fn(p1[0], p1[1], p2[0], p2[1], start_x, start_y) * inv_area;
        let mut row_b1 = edge_fn(p2[0], p2[1], p0[0], p0[1], start_x, start_y) * inv_area;
        let mut row_b2 = edge_fn(p0[0], p0[1], p1[0], p1[1], start_x, start_y) * inv_area;

        let is_affine = (iw0 - 1.0).abs() < 1e-5 && (iw1 - 1.0).abs() < 1e-5 && (iw2 - 1.0).abs() < 1e-5;
        let width_usize = self.width as usize;
        let total_pixels = width_usize * (self.height as usize);
        let color_words = unsafe {
            std::slice::from_raw_parts_mut(self.color_buf.as_mut_ptr() as *mut u32, total_pixels)
        };
        let depth_buf = &mut self.depth_buf[..total_pixels];
        let mut shaded = 0u64;

        if is_affine {
            // Fast incremental affine scanline path: pre-scale vertex colors by 255.0 & step linearly!
            let s0 = [c0[0].clamp(0.0, 1.0) * 255.0, c0[1].clamp(0.0, 1.0) * 255.0, c0[2].clamp(0.0, 1.0) * 255.0, c0[3].clamp(0.0, 1.0) * 255.0];
            let s1 = [c1[0].clamp(0.0, 1.0) * 255.0, c1[1].clamp(0.0, 1.0) * 255.0, c1[2].clamp(0.0, 1.0) * 255.0, c1[3].clamp(0.0, 1.0) * 255.0];
            let s2 = [c2[0].clamp(0.0, 1.0) * 255.0, c2[1].clamp(0.0, 1.0) * 255.0, c2[2].clamp(0.0, 1.0) * 255.0, c2[3].clamp(0.0, 1.0) * 255.0];

            let dz_dx = db0_dx * p0[2] + db1_dx * p1[2] + db2_dx * p2[2];
            let dr_dx = db0_dx * s0[0] + db1_dx * s1[0] + db2_dx * s2[0];
            let dg_dx = db0_dx * s0[1] + db1_dx * s1[1] + db2_dx * s2[1];
            let db_dx = db0_dx * s0[2] + db1_dx * s1[2] + db2_dx * s2[2];
            let da_dx = db0_dx * s0[3] + db1_dx * s1[3] + db2_dx * s2[3];

            for y in min_y..=max_y {
                let mut b0 = row_b0;
                let mut b1 = row_b1;
                let mut b2 = row_b2;
                let row_base = (y as usize) * width_usize;
                let mut z = b0 * p0[2] + b1 * p1[2] + b2 * p2[2];
                let mut r = b0 * s0[0] + b1 * s1[0] + b2 * s2[0];
                let mut g = b0 * s0[1] + b1 * s1[1] + b2 * s2[1];
                let mut b = b0 * s0[2] + b1 * s1[2] + b2 * s2[2];
                let mut a = b0 * s0[3] + b1 * s1[3] + b2 * s2[3];

                let mut hit = false;
                for x in min_x..=max_x {
                    if b0 >= 0.0 && b1 >= 0.0 && b2 >= 0.0 {
                        hit = true;
                        let pidx = row_base + (x as usize);
                        if z <= depth_buf[pidx] {
                            depth_buf[pidx] = z;
                            let px = (r as u32)
                                | ((g as u32) << 8)
                                | ((b as u32) << 16)
                                | ((a as u32) << 24);
                            color_words[pidx] = px;
                            shaded += 1;
                        }
                    } else if hit {
                        // Convex triangle scanline ended — break immediately!
                        break;
                    }
                    b0 += db0_dx;
                    b1 += db1_dx;
                    b2 += db2_dx;
                    z += dz_dx;
                    r += dr_dx;
                    g += dg_dx;
                    b += db_dx;
                    a += da_dx;
                }
                row_b0 += db0_dy;
                row_b1 += db1_dy;
                row_b2 += db2_dy;
            }
        } else {
            for y in min_y..=max_y {
                let mut b0 = row_b0;
                let mut b1 = row_b1;
                let mut b2 = row_b2;
                let row_base = (y as usize) * width_usize;
                let mut hit = false;
                for x in min_x..=max_x {
                    if b0 >= 0.0 && b1 >= 0.0 && b2 >= 0.0 {
                        hit = true;
                        let z = b0 * p0[2] + b1 * p1[2] + b2 * p2[2];
                        let pidx = row_base + (x as usize);
                        if z <= depth_buf[pidx] {
                            depth_buf[pidx] = z;
                            let pw0 = b0 * iw0;
                            let pw1 = b1 * iw1;
                            let pw2 = b2 * iw2;
                            let inv_pw = 255.0 / (pw0 + pw1 + pw2).max(1e-6);
                            let r = ((pw0 * c0[0] + pw1 * c1[0] + pw2 * c2[0]) * inv_pw).clamp(0.0, 255.0) as u32;
                            let g = ((pw0 * c0[1] + pw1 * c1[1] + pw2 * c2[1]) * inv_pw).clamp(0.0, 255.0) as u32;
                            let b = ((pw0 * c0[2] + pw1 * c1[2] + pw2 * c2[2]) * inv_pw).clamp(0.0, 255.0) as u32;
                            let a = ((pw0 * c0[3] + pw1 * c1[3] + pw2 * c2[3]) * inv_pw).clamp(0.0, 255.0) as u32;
                            color_words[pidx] = r | (g << 8) | (b << 16) | (a << 24);
                            shaded += 1;
                        }
                    } else if hit {
                        break;
                    }
                    b0 += db0_dx;
                    b1 += db1_dx;
                    b2 += db2_dx;
                }
                row_b0 += db0_dy;
                row_b1 += db1_dy;
                row_b2 += db2_dy;
            }
        }
        shaded
    }
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

#[inline]
fn read_f32(buf: &[u8], off: usize) -> Option<f32> {
    if off + 4 > buf.len() {
        return None;
    }
    Some(f32::from_le_bytes(buf[off..off + 4].try_into().ok()?))
}

#[inline]
fn default_vertex_color(index: usize) -> [f32; 4] {
    match index % 3 {
        0 => [1.0, 0.2, 0.2, 1.0],
        1 => [0.2, 1.0, 0.2, 1.0],
        _ => [0.2, 0.4, 1.0, 1.0],
    }
}

pub fn fetch_vertex(
    vb: &[u8],
    vb_offset: usize,
    stride: usize,
    index: usize,
    layout: Option<VertexLayoutDesc>,
) -> Option<Vertex> {
    let base = vb_offset.checked_add(index.checked_mul(stride)?)?;
    if base + 8 > vb.len() {
        return None;
    }

    if let Some(l) = layout {
        let po = base + l.pos_offset;
        let x = read_f32(vb, po)?;
        let y = read_f32(vb, po + 4)?;
        let z = if l.pos_floats >= 3 { read_f32(vb, po + 8).unwrap_or(0.0) } else { 0.0 };
        let w = if l.pos_floats >= 4 { read_f32(vb, po + 12).unwrap_or(1.0) } else { 1.0 };
        let color = if let Some(co) = l.color_offset {
            let co = base + co;
            let r = read_f32(vb, co).unwrap_or(1.0);
            let g = read_f32(vb, co + 4).unwrap_or(1.0);
            let b = read_f32(vb, co + 8).unwrap_or(1.0);
            let a = if l.color_floats >= 4 { read_f32(vb, co + 12).unwrap_or(1.0) } else { 1.0 };
            [r, g, b, a]
        } else {
            default_vertex_color(index)
        };
        return Some(Vertex { pos: [x, y, z, w], color });
    }

    // Heuristic inference when no explicit InputLayout was provided
    match stride {
        28 => {
            // float3 pos + float4 color (most common D3D11/D3D12 tutorial/app layout)
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            let z = read_f32(vb, base + 8)?;
            let r = read_f32(vb, base + 12)?;
            let g = read_f32(vb, base + 16)?;
            let b = read_f32(vb, base + 20)?;
            let a = read_f32(vb, base + 24)?;
            Some(Vertex { pos: [x, y, z, 1.0], color: [r, g, b, a] })
        }
        24 => {
            // float3 pos + float3 color
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            let z = read_f32(vb, base + 8)?;
            let r = read_f32(vb, base + 12)?;
            let g = read_f32(vb, base + 16)?;
            let b = read_f32(vb, base + 20)?;
            Some(Vertex { pos: [x, y, z, 1.0], color: [r, g, b, 1.0] })
        }
        32 => {
            // float4 pos + float4 color
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            let z = read_f32(vb, base + 8)?;
            let w = read_f32(vb, base + 12)?;
            let r = read_f32(vb, base + 16)?;
            let g = read_f32(vb, base + 20)?;
            let b = read_f32(vb, base + 24)?;
            let a = read_f32(vb, base + 28)?;
            Some(Vertex { pos: [x, y, z, if w == 0.0 { 1.0 } else { w }], color: [r, g, b, a] })
        }
        20 => {
            // float2 pos + float3 color
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            let r = read_f32(vb, base + 8)?;
            let g = read_f32(vb, base + 12)?;
            let b = read_f32(vb, base + 16)?;
            Some(Vertex { pos: [x, y, 0.0, 1.0], color: [r, g, b, 1.0] })
        }
        _ if stride >= 12 => {
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            let z = read_f32(vb, base + 8)?;
            Some(Vertex { pos: [x, y, z, 1.0], color: default_vertex_color(index) })
        }
        _ => {
            let x = read_f32(vb, base)?;
            let y = read_f32(vb, base + 4)?;
            Some(Vertex { pos: [x, y, 0.0, 1.0], color: default_vertex_color(index) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_rgb_triangle_with_depth_test_and_barycentric_shading() {
        let mut surf = RenderSurface::new(160, 120);
        surf.clear_color([10, 20, 40, 255]);
        surf.clear_depth(1.0);

        // 3 vertices: float3 pos + float4 color (stride 28)
        let verts: [[f32; 7]; 3] = [
            [0.0, 0.7, 0.5, 1.0, 0.0, 0.0, 1.0],   // Top: Red
            [0.7, -0.7, 0.5, 0.0, 1.0, 0.0, 1.0],  // Bottom-right: Green
            [-0.7, -0.7, 0.5, 0.0, 0.0, 1.0, 1.0], // Bottom-left: Blue
        ];
        let vb = unsafe {
            std::slice::from_raw_parts(verts.as_ptr() as *const u8, std::mem::size_of_val(&verts))
        };
        let shaded = surf.draw_non_indexed(vb, 0, 28, None, TOPOLOGY_TRIANGLELIST, 3, 0, None, None);
        assert!(shaded > 3000, "expected >3000 shaded pixels, got {shaded}");

        // Corner (0, 0) must still be clear color
        assert_eq!(&surf.color_buf[0..4], &[10, 20, 40, 255]);

        // Center (80, 60) must be interpolated RGB inside the triangle (not clear color!)
        let center_off = (60 * 160 + 80) * 4;
        let center_px = &surf.color_buf[center_off..center_off + 4];
        assert_ne!(center_px, &[10, 20, 40, 255]);
        assert!(center_px[0] > 60 && center_px[1] > 50 && center_px[2] > 50, "center={center_px:?}");
    }
}
