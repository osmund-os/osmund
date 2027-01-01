//! Files that go with a question. The person picks them; an AI can't. They are copied into the conversation,
//! made small enough to send, and are information like everything else that others wrote.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use osmund_files::picture;

use crate::keep::{folder, Attachment};
use crate::{one_line, said, Result};

/// As big as Claude looks at without shrinking it again, and well under what one picture may weigh
const SIDE: u32 = 1568;
const SMALL: u32 = 168;
const TEXT: u64 = 400_000;
const PDF: u64 = 20_000_000;
pub const MOST: usize = 6;

fn write(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = fs::remove_file(at);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(at)?
        .write_all(bytes)
}

/// The small PNG that goes with a picture.
pub fn small_name(id: &str) -> String {
    format!("{}-small.png", id.rsplit_once('.').map_or(id, |n| n.0))
}

/// Copies one file into the conversation's folder.
pub fn take(path: &str, into: &Path, id: &str) -> Result<Attachment> {
    let from = Path::new(path);
    let name = one_line(&from.file_name().unwrap_or_default().to_string_lossy(), 120);
    let full =
        |_| crate::Problem("The file could not be copied. The phone's storage may be full".into());
    let Ok(m) = fs::metadata(from) else {
        return said(format!("\u{201c}{name}\u{201d} can't be opened"));
    };
    if !m.is_file() {
        return said("Only files can be attached, not folders");
    }
    folder(into).map_err(full)?;
    let mut start = [0; 16];
    let n = fs::File::open(from)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut start))
        .unwrap_or(0);
    let start = &start[..n];
    let is_picture = start.starts_with(b"\x89PNG")
        || start.starts_with(b"\xff\xd8\xff")
        || start.starts_with(b"GIF8")
        || start.starts_with(b"BM")
        || (start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP"));
    if is_picture {
        let open = picture::Open::read(from).map_err(crate::Problem)?;
        let whole = open.whole(SIDE, SIDE);
        let mut out = Vec::new();
        whole
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, 85))
            .map_err(|_| crate::Problem("This picture can't be sent".into()))?;
        let (file, small) = (format!("{id}.jpg"), small_name(&format!("{id}.jpg")));
        write(&into.join(&file), &out).map_err(full)?;
        let at = into.join(&small);
        write(&at, b"").map_err(full)?;
        picture::write_plain(&open.whole(SMALL, SMALL), &at).map_err(full)?;
        return Ok(Attachment {
            name,
            kind: "picture".into(),
            mime: "image/jpeg".into(),
            size: out.len() as u64,
            id: file,
            ..Attachment::default()
        });
    }
    if start.starts_with(b"%PDF") {
        if m.len() > PDF {
            return said(format!(
                "\u{201c}{name}\u{201d} is too big. A PDF can be up to 20 MB"
            ));
        }
        let file = format!("{id}.pdf");
        let bytes = fs::read(from)
            .map_err(|_| crate::Problem(format!("\u{201c}{name}\u{201d} can't be opened")))?;
        write(&into.join(&file), &bytes).map_err(full)?;
        return Ok(Attachment {
            name,
            kind: "file".into(),
            mime: "application/pdf".into(),
            size: m.len(),
            id: file,
            ..Attachment::default()
        });
    }
    if m.len() > TEXT {
        return said(format!(
            "\u{201c}{name}\u{201d} is too big. A text can be up to 400 KB"
        ));
    }
    match fs::read(from).ok().and_then(|b| String::from_utf8(b).ok()) {
        Some(t) if !t.contains('\0') => {
            let file = format!("{id}.txt");
            write(&into.join(&file), t.as_bytes()).map_err(full)?;
            Ok(Attachment {
                name,
                kind: "file".into(),
                mime: "text/plain".into(),
                size: m.len(),
                id: file,
                ..Attachment::default()
            })
        }
        _ => said(format!(
            "\u{201c}{name}\u{201d} can't be sent. Pictures, PDFs and text files can"
        )),
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(SIGNS[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_as_everyone_has_it() {
        for (a, b) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(super::base64(a.as_bytes()), b);
        }
    }
}
