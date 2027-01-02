//! The pictures that the chip draws and the processor draws too, to compare.

use crate::sys::{self, Gl};

pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub rgba: Vec<u8>,
}

/// From harmless to heavy.
pub const NAMES: [&str; 7] = [
    "triangle",
    "texture",
    "smaller copies",
    "blending",
    "depth",
    "many triangles",
    "whole screen",
];

const PLAIN_VERTEX: &str = "#version 300 es
layout(location = 0) in vec4 at;
void main() { gl_Position = vec4(at.xyz, 1.0); }";
const PLAIN_FRAGMENT: &str = "#version 300 es
precision highp float;
uniform vec4 color;
out vec4 pixel;
void main() { pixel = color; }";
const SHADED_VERTEX: &str = "#version 300 es
layout(location = 0) in vec4 at;
out vec3 shade;
void main() {
  gl_Position = vec4(at.xyz, 1.0);
  shade = vec3(gl_VertexID % 3 == 0, gl_VertexID % 3 == 1, gl_VertexID % 3 == 2);
}";
const SHADED_FRAGMENT: &str = "#version 300 es
precision highp float;
in vec3 shade;
out vec4 pixel;
void main() { pixel = vec4(shade, 1.0); }";
/// One triangle that covers everything, without corners from memory
pub const COVER_VERTEX: &str = "#version 300 es
void main() {
  vec2 at = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
  gl_Position = vec4(at, 0.0, 1.0);
}";
const TEXTURE_FRAGMENT: &str = "#version 300 es
precision highp float;
uniform sampler2D image;
uniform vec4 size_level;
out vec4 pixel;
void main() { pixel = textureLod(image, gl_FragCoord.xy / size_level.xy, size_level.z); }";

/// Two triangles from one corner to the other.
fn rectangle(x0: f32, y0: f32, x1: f32, y1: f32, z0: f32, z1: f32) -> [f32; 18] {
    [
        x0, y0, z0, x1, y0, z1, x1, y1, z1, x0, y0, z0, x1, y1, z1, x0, y1, z0,
    ]
}

/// A test picture with sharp edges, soft colours and some transparency.
fn squares(size: i32) -> Vec<u8> {
    (0..size * size)
        .flat_map(|i| {
            let (x, y) = (i % size, i / size);
            let light = (x / 8 + y / 8) % 2 == 0;
            [
                (x * 255 / size) as u8,
                (y * 255 / size) as u8,
                if light { 230 } else { 20 },
                255,
            ]
        })
        .collect()
}

pub fn draw(gl: &Gl, name: &'static str) -> Result<Picture, String> {
    let (w, h) = if name == "whole screen" {
        (1440, 3120)
    } else {
        (256, 256)
    };
    let target = gl.texture(w, h, None, sys::LINEAR, sys::LINEAR);
    gl.draw_into(target, w, h, name == "depth")?;
    gl.clear([0.1, 0.2, 0.3, 1.0], sys::COLOR | sys::DEPTH);
    match name {
        "triangle" => {
            gl.program(SHADED_VERTEX, SHADED_FRAGMENT)?;
            gl.triangles(
                Some((&[-0.8, -0.8, 0.0, 0.8, -0.7, 0.0, 0.1, 0.9, 0.0], 3)),
                3,
            );
        }
        "texture" | "smaller copies" => {
            let level = if name == "texture" { 0.0 } else { 3.0 };
            let min = if name == "texture" {
                sys::NEAREST_MIPMAP_NEAREST
            } else {
                sys::LINEAR_MIPMAP_NEAREST
            };
            gl.texture(128, 128, Some(&squares(128)), min, sys::LINEAR);
            gl.smaller_copies();
            let p = gl.program(COVER_VERTEX, TEXTURE_FRAGMENT)?;
            gl.set4(p, c"size_level", [w as f32, h as f32, level, 0.0]);
            gl.triangles(None, 3);
        }
        "blending" => {
            let p = gl.program(PLAIN_VERTEX, PLAIN_FRAGMENT)?;
            gl.on(sys::BLEND, true);
            gl.blend_over();
            for i in 0..8 {
                let at = -0.9 + i as f32 * 0.15;
                let alpha = 0.2 + 0.08 * i as f32;
                gl.set4(
                    p,
                    c"color",
                    [
                        (i % 3) as f32 / 2.0,
                        (i % 2) as f32,
                        1.0 - i as f32 / 8.0,
                        alpha,
                    ],
                );
                gl.triangles(
                    Some((&rectangle(at, at, at + 0.8, at + 0.8, 0.0, 0.0), 3)),
                    6,
                );
            }
            gl.on(sys::BLEND, false);
        }
        "depth" => {
            // Two sheets through each other: each is in front on one side
            let p = gl.program(PLAIN_VERTEX, PLAIN_FRAGMENT)?;
            gl.on(sys::DEPTH_TEST, true);
            gl.nearer_wins();
            for (color, z0, z1) in [
                ([1.0, 0.4, 0.0, 1.0], -0.5, 0.5),
                ([0.0, 0.5, 1.0, 1.0], 0.5, -0.5),
            ] {
                gl.set4(p, c"color", color);
                gl.triangles(Some((&rectangle(-0.9, -0.9, 0.9, 0.9, z0, z1), 3)), 6);
            }
            gl.on(sys::DEPTH_TEST, false);
        }
        // Enough corners to make the tiler ask the kernel for more room
        "many triangles" | "whole screen" => {
            let across = if name == "whole screen" { 90 } else { 128 };
            let down = across * h / w;
            let (dx, dy) = (2.0 / across as f32, 2.0 / down as f32);
            let mut corners = Vec::new();
            for i in 0..across * down {
                let (x, y) = (
                    -1.0 + (i % across) as f32 * dx,
                    -1.0 + (i / across) as f32 * dy,
                );
                // A little smaller than its place, so that no edge runs through the middle of a pixel. Who owns
                // such a pixel is up to the chip.
                let (w, h) = (dx * 0.95, dy * 0.95);
                corners.extend([x, y, 0.0, x + w, y, 0.0, x, y + h, 0.0]);
            }
            gl.program(SHADED_VERTEX, SHADED_FRAGMENT)?;
            gl.triangles(Some((&corners, 3)), across * down * 3);
        }
        _ => return Err(format!("there is no picture called {name}")),
    }
    let rgba = gl.read(w, h);
    gl.check(name)?;
    Ok(Picture { w, h, rgba })
}

/// How many of a hundred pixels differ by more than rounding. The two may put the edge of a triangle one pixel apart.
pub fn difference(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 100.0;
    }
    let pixels = |p| <[u8]>::as_chunks::<4>(p).0.iter();
    let off = pixels(a)
        .zip(pixels(b))
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 4))
        .count();
    off as f64 * 400.0 / a.len() as f64
}

/// What may differ, in percent: a few edges.
pub const ALLOWED: f64 = 1.0;

/// A square that moves over the same picture, as text does on a screen. Finds tiles that stay as they were.
/// What each pixel has to be is known, so nothing has to be compared with the processor's picture.
pub fn moving(
    gl: &Gl,
    frames: i32,
    mut each: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    const SIZE: i32 = 512;
    let target = gl.texture(SIZE, SIZE, None, sys::LINEAR, sys::LINEAR);
    gl.draw_into(target, SIZE, SIZE, false)?;
    let p = gl.program(COVER_VERTEX, PLAIN_FRAGMENT)?;
    for i in 0..frames {
        gl.clear([0.0, 0.0, 1.0, 1.0], sys::COLOR);
        let (x, y) = (i * 37 % (SIZE - 40), i * 53 % (SIZE - 40));
        gl.on(sys::SCISSOR, true);
        gl.scissor(x, y, 40, 40);
        gl.set4(p, c"color", [1.0, (i % 2) as f32, 0.0, 1.0]);
        gl.triangles(None, 3);
        gl.on(sys::SCISSOR, false);
        let pixels = gl.read(SIZE, SIZE);
        gl.check("moving square")?;
        for (n, got) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (px, py) = (n as i32 % SIZE, n as i32 / SIZE);
            let inside = (x..x + 40).contains(&px) && (y..y + 40).contains(&py);
            let want = if inside {
                [255, (i % 2) as u8 * 255, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            if *got != want {
                return Err(format!(
                    "frame {i}: the pixel at {px},{py} is {got:?} and not {want:?}"
                ));
            }
        }
        each()?;
    }
    Ok(())
}

/// Work with an exact answer: each pixel goes through `rounds` rounds of whole-number arithmetic.
pub const WORK_FRAGMENT: &str = "#version 300 es
precision highp float;
precision highp int;
uniform uint rounds;
out vec4 pixel;
void main() {
  uint n = uint(gl_FragCoord.x) + uint(gl_FragCoord.y) * 65536u;
  for (uint i = 0u; i < rounds; i++) n = (n ^ (n >> 15u)) * 1664525u + 1013904223u;
  pixel = vec4(uvec4(n, n >> 8u, n >> 16u, n >> 24u) & 255u) / 255.0;
}";

pub fn work(x: u32, y: u32, rounds: u32) -> [u8; 4] {
    let mut n = x + y * 65536;
    for _ in 0..rounds {
        n = (n ^ (n >> 15))
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
    }
    n.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_no_difference() {
        assert_eq!(difference(&[10, 20, 30, 255], &[12, 18, 34, 255]), 0.0);
        assert_eq!(
            difference(
                &[10, 20, 30, 255, 0, 0, 0, 0],
                &[10, 20, 30, 255, 0, 5, 0, 0]
            ),
            50.0
        );
        assert_eq!(difference(&[1, 2, 3, 4], &[]), 100.0);
    }

    #[test]
    fn work_changes_every_pixel() {
        assert_eq!(work(3, 0, 0), [3, 0, 0, 0]);
        assert_ne!(work(3, 7, 9), work(4, 7, 9));
    }
}
