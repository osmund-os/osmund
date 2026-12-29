#![forbid(unsafe_code)]
//! Minimal zero-dependency RFC 8259 JSON string escaping utilities shared across OSmund Core crates.
//!
//! Uses a chunked byte-scanning fast path that bulk-copies clean UTF-8 spans with a single
//! `push_str` memcpy instead of decoding and re-encoding every character individually.

/// Appends `input` as a properly quoted RFC 8259 JSON string onto `out`.
#[inline]
pub fn push_json_string(out: &mut String, input: &str) {
    out.push('"');
    let bytes = input.as_bytes();
    let mut seg_start = 0usize;

    for (i, &b) in bytes.iter().enumerate() {
        if b >= 0x20 && b != b'"' && b != b'\\' {
            continue;
        }
        if i > seg_start {
            out.push_str(&input[seg_start..i]);
        }
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            c => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(HEX[((c >> 4) & 0x0f) as usize] as char);
                out.push(HEX[(c & 0x0f) as usize] as char);
            }
        }
        seg_start = i + 1;
    }

    if seg_start < bytes.len() {
        out.push_str(&input[seg_start..]);
    }
    out.push('"');
}

/// Returns `input` encoded as a quoted RFC 8259 JSON string literal.
#[inline]
pub fn encode_json_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    push_json_string(&mut out, input);
    out
}
