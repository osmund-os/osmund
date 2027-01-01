//! Text, broken into lines that fit, so that the page only draws the ones in view.

use std::fs::File;
use std::io::Read;
use std::path::Path;

const MOST: u64 = 2_000_000;

pub struct Text {
    pub lines: Vec<String>,
    /// The file goes on after this
    pub cut: bool,
}

/// Whether a file with an ending nobody knows is text after all.
pub fn looks_like(path: &Path) -> bool {
    let mut front = Vec::new();
    let read = File::open(path).and_then(|f| f.take(4096).read_to_end(&mut front));
    if read.is_err() || front.is_empty() || front.contains(&0) {
        return false;
    }
    match std::str::from_utf8(&front) {
        Ok(_) => true,
        // A letter cut in half by our own limit
        Err(e) => e.error_len().is_none(),
    }
}

pub fn read(path: &Path, columns: usize) -> Result<Text, String> {
    let file = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            "You don't have permission to read this".to_string()
        }
        _ => "This file can't be opened".to_string(),
    })?;
    let long = file.metadata().is_ok_and(|m| m.len() > MOST);
    let mut raw = Vec::new();
    file.take(MOST)
        .read_to_end(&mut raw)
        .map_err(|_| "This file can't be read".to_string())?;
    if raw.contains(&0) {
        return Err("This isn't text".into());
    }
    let text = String::from_utf8_lossy(&raw);
    Ok(Text {
        lines: text
            .lines()
            .flat_map(|l| wrap(l, columns.max(10)))
            .collect(),
        cut: long,
    })
}

fn wrap(line: &str, columns: usize) -> Vec<String> {
    let line: String = line
        .replace('\t', "    ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let letters: Vec<char> = line.chars().collect();
    let (mut out, mut from) = (Vec::new(), 0);
    while letters.len() - from > columns {
        let gap = letters[from..=from + columns]
            .iter()
            .rposition(|c| *c == ' ')
            .filter(|g| *g > 0);
        let to = from + gap.unwrap_or(columns);
        out.push(letters[from..to].iter().collect());
        from = to + usize::from(gap.is_some());
    }
    out.push(letters[from..].iter().collect());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_at_words() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
        assert_eq!(wrap("", 5), [""]);
        assert_eq!(wrap("é😀é😀é😀", 4), ["é😀é😀", "é😀"]);
        assert_eq!(wrap("12345 789", 5), ["12345", "789"]);
    }

    #[test]
    fn only_text_is_text() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f");
        std::fs::write(&f, "é".repeat(4000)).unwrap();
        assert!(looks_like(&f));
        std::fs::write(&f, [1, 0, 2]).unwrap();
        assert!(!looks_like(&f) && read(&f, 40).is_err());
        std::fs::write(&f, [0xff, 0xfe, 0x41]).unwrap();
        assert!(!looks_like(&f));
    }
}
