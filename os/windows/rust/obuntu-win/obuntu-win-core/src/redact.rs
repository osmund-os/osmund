//! Local offline secret & PII redactor for OSmund for Windows RAM-only clipboard & MCP.
//! Mirrors OSmund Linux's `obuntu-clipboard` redaction (keys, tokens, Bearer,
//! password= values, emails, and Luhn-valid payment card numbers) with a single-pass
//! bigram pre-filter so clean strings incur zero extra scans or intermediate allocations.

/// Bitmask of potential secret classes discovered in a single upfront byte scan.
const FLAG_SK: u16 = 1 << 0; // sk-ant-, sk-proj-, sk-, sk_live_
const FLAG_GH: u16 = 1 << 1; // ghp_, gho_, ghu_, ghs_, github_pat_
const FLAG_AWS_GOOG: u16 = 1 << 2; // AIza, AKIA, ASIA
const FLAG_XOX: u16 = 1 << 3; // xoxb-, xoxp-
const FLAG_GLPAT: u16 = 1 << 4; // glpat-
const FLAG_RKLIVE: u16 = 1 << 5; // rk_live_
const FLAG_BEARER: u16 = 1 << 6; // Bearer 
const FLAG_EQ: u16 = 1 << 7; // password=/secret=/token=/api_key=
const FLAG_AT: u16 = 1 << 8; // email@domain.tld
const FLAG_CARD: u16 = 1 << 9; // >=13 contiguous digits/spaces/dashes

/// Returns `(redacted_text, redaction_count)`.
pub fn redact_secrets(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut flags: u16 = 0;
    let mut prev: u8 = 0;
    let mut digit_count = 0usize;
    let mut cur_card_run_digits = 0usize;

    for &b in bytes {
        match b {
            b'@' => {
                flags |= FLAG_AT;
                cur_card_run_digits = 0;
            }
            b'=' => {
                flags |= FLAG_EQ;
                cur_card_run_digits = 0;
            }
            b'k' => {
                if prev == b's' {
                    flags |= FLAG_SK;
                } else if prev == b'r' {
                    flags |= FLAG_RKLIVE;
                }
                cur_card_run_digits = 0;
            }
            b'h' => {
                if prev == b'g' {
                    flags |= FLAG_GH;
                }
                cur_card_run_digits = 0;
            }
            b'i' => {
                if prev == b'g' {
                    flags |= FLAG_GH;
                }
                cur_card_run_digits = 0;
            }
            b'I' | b'K' | b'S' => {
                if prev == b'A' {
                    flags |= FLAG_AWS_GOOG;
                }
                cur_card_run_digits = 0;
            }
            b'o' => {
                if prev == b'x' {
                    flags |= FLAG_XOX;
                }
                cur_card_run_digits = 0;
            }
            b'l' => {
                if prev == b'g' {
                    flags |= FLAG_GLPAT;
                }
                cur_card_run_digits = 0;
            }
            b'e' => {
                if prev == b'B' {
                    flags |= FLAG_BEARER;
                }
                cur_card_run_digits = 0;
            }
            b'0'..=b'9' => {
                digit_count += 1;
                cur_card_run_digits += 1;
                if cur_card_run_digits >= 13 && digit_count >= 13 {
                    flags |= FLAG_CARD;
                }
            }
            b'-' | b' ' => {}
            _ => {
                cur_card_run_digits = 0;
            }
        }
        prev = b;
    }

    // Ultra-fast clean path: zero regex/prefix/keyword passes!
    if flags == 0 {
        return (input.to_owned(), 0);
    }

    let mut text = std::borrow::Cow::Borrowed(input);
    let mut count = 0usize;

    // 1. Known API key / token prefixes (only check families whose bigram appeared)
    if flags & FLAG_SK != 0 {
        for pfx in ["sk-ant-", "sk-proj-", "sk-", "sk_live_"] {
            if text.contains(pfx) {
                let (next, n) = redact_prefixed_tokens(&text, pfx, "[REDACTED_TOKEN]");
                if n > 0 {
                    text = std::borrow::Cow::Owned(next);
                    count += n;
                }
            }
        }
    }
    if flags & FLAG_GH != 0 {
        for pfx in ["ghp_", "gho_", "ghu_", "ghs_", "github_pat_"] {
            if text.contains(pfx) {
                let (next, n) = redact_prefixed_tokens(&text, pfx, "[REDACTED_TOKEN]");
                if n > 0 {
                    text = std::borrow::Cow::Owned(next);
                    count += n;
                }
            }
        }
    }
    if flags & FLAG_AWS_GOOG != 0 {
        for pfx in ["AIza", "AKIA", "ASIA"] {
            if text.contains(pfx) {
                let (next, n) = redact_prefixed_tokens(&text, pfx, "[REDACTED_TOKEN]");
                if n > 0 {
                    text = std::borrow::Cow::Owned(next);
                    count += n;
                }
            }
        }
    }
    if flags & FLAG_XOX != 0 {
        for pfx in ["xoxb-", "xoxp-"] {
            if text.contains(pfx) {
                let (next, n) = redact_prefixed_tokens(&text, pfx, "[REDACTED_TOKEN]");
                if n > 0 {
                    text = std::borrow::Cow::Owned(next);
                    count += n;
                }
            }
        }
    }
    if flags & FLAG_GLPAT != 0 && text.contains("glpat-") {
        let (next, n) = redact_prefixed_tokens(&text, "glpat-", "[REDACTED_TOKEN]");
        if n > 0 {
            text = std::borrow::Cow::Owned(next);
            count += n;
        }
    }
    if flags & FLAG_RKLIVE != 0 && text.contains("rk_live_") {
        let (next, n) = redact_prefixed_tokens(&text, "rk_live_", "[REDACTED_TOKEN]");
        if n > 0 {
            text = std::borrow::Cow::Owned(next);
            count += n;
        }
    }

    // 2. Bearer auth tokens
    if flags & FLAG_BEARER != 0 && text.contains("Bearer ") {
        let (next, n) = redact_after_keyword(&text, "Bearer ", "[REDACTED_TOKEN]");
        if n > 0 {
            text = std::borrow::Cow::Owned(next);
            count += n;
        }
    }

    // 3. password= / secret= / api_key= / token= assignments
    if flags & FLAG_EQ != 0 {
        for kw in ["password=", "passwd=", "secret=", "api_key=", "apikey=", "token="] {
            let (next, n) = redact_after_keyword_ci(&text, kw, "[REDACTED]");
            if n > 0 {
                text = std::borrow::Cow::Owned(next);
                count += n;
            }
        }
    }

    // 4. Emails
    if flags & FLAG_AT != 0 {
        let (next, n) = redact_emails(&text);
        if n > 0 {
            text = std::borrow::Cow::Owned(next);
            count += n;
        }
    }

    // 5. Luhn-valid payment cards (13-19 digits, allowing spaces/dashes)
    if flags & FLAG_CARD != 0 {
        let (next, n) = redact_luhn_cards(&text);
        if n > 0 {
            text = std::borrow::Cow::Owned(next);
            count += n;
        }
    }

    (text.into_owned(), count)
}

#[inline]
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=')
}

fn redact_prefixed_tokens(input: &str, prefix: &str, replacement: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut count = 0usize;
    while let Some(pos) = rest.find(prefix) {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let tok_len = tail
            .char_indices()
            .take_while(|&(_, c)| is_token_char(c))
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(prefix.len());
        if tok_len >= prefix.len() + 8 {
            out.push_str(replacement);
            count += 1;
        } else {
            out.push_str(&tail[..tok_len]);
        }
        rest = &tail[tok_len..];
    }
    out.push_str(rest);
    (out, count)
}

fn redact_after_keyword(input: &str, kw: &str, replacement: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut count = 0usize;
    while let Some(pos) = rest.find(kw) {
        out.push_str(&rest[..pos + kw.len()]);
        let after = &rest[pos + kw.len()..];
        let tok_len = after
            .char_indices()
            .take_while(|&(_, c)| is_token_char(c))
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        if tok_len >= 8 {
            out.push_str(replacement);
            count += 1;
        } else {
            out.push_str(&after[..tok_len]);
        }
        rest = &after[tok_len..];
    }
    out.push_str(rest);
    (out, count)
}

#[inline]
fn find_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    let nlen = needle_lower.len();
    if nlen == 0 || nlen > haystack.len() {
        return None;
    }
    let first = needle_lower[0];
    let last = needle_lower[nlen - 1];
    let last_idx = nlen - 1;
    let limit = haystack.len() - nlen;
    let mut i = 0;
    while i <= limit {
        if haystack[i].to_ascii_lowercase() == first
            && haystack[i + last_idx].to_ascii_lowercase() == last
        {
            let mut matched = true;
            let mut j = 1;
            while j < last_idx {
                if haystack[i + j].to_ascii_lowercase() != needle_lower[j] {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn redact_after_keyword_ci(input: &str, kw_lower: &str, replacement: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let kw_bytes = kw_lower.as_bytes();
    let Some(first_rel) = find_ascii_ci(bytes, kw_bytes) else {
        return (String::new(), 0);
    };
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    let mut count = 0usize;
    let mut next_match = Some(first_rel);
    while let Some(rel) = next_match {
        let pos = idx + rel;
        let val_start = pos + kw_bytes.len();
        out.push_str(&input[idx..val_start]);
        let after = &input[val_start..];
        let val_len = after
            .char_indices()
            .take_while(|&(_, c)| {
                !c.is_whitespace() && !matches!(c, '&' | ';' | '"' | '\'' | ')')
            })
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        if val_len >= 4 && &after[..val_len] != replacement {
            out.push_str(replacement);
            count += 1;
        } else {
            out.push_str(&after[..val_len]);
        }
        idx = val_start + val_len;
        next_match = find_ascii_ci(&bytes[idx..], kw_bytes);
    }
    out.push_str(&input[idx..]);
    (out, count)
}

fn redact_emails(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    for word in input.split_inclusive(|c: char| c.is_whitespace()) {
        if word.contains('@') {
            let trimmed = word.trim_end_matches(|c: char| {
                c.is_whitespace() || matches!(c, ',' | ';' | ')' | '>')
            });
            let core = trimmed.trim_start_matches(['(', '<']);
            if let Some((user, dom)) = core.split_once('@') {
                if !user.is_empty()
                    && dom.contains('.')
                    && dom.len() >= 4
                    && user
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
                    && dom
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
                {
                    if let Some(off) = word.find(core) {
                        out.push_str(&word[..off]);
                        out.push_str("[REDACTED_EMAIL]");
                        out.push_str(&word[off + core.len()..]);
                        count += 1;
                        continue;
                    }
                }
            }
        }
        out.push_str(word);
    }
    (out, count)
}

fn luhn_valid(digits: &[u8]) -> bool {
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let mut sum = 0u32;
    for (i, &d) in digits.iter().rev().enumerate() {
        let mut v = d as u32;
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

fn redact_luhn_cards(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut count = 0usize;
    let mut digits = [0u8; 24];
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut dlen = 0usize;
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'-' || bytes[end] == b' ')
            {
                if bytes[end].is_ascii_digit() {
                    if dlen < digits.len() {
                        digits[dlen] = bytes[end] - b'0';
                    }
                    dlen += 1;
                }
                end += 1;
            }
            while end > start && !bytes[end - 1].is_ascii_digit() {
                end -= 1;
            }
            if dlen <= 19 && luhn_valid(&digits[..dlen]) {
                out.push_str("[REDACTED_CARD]");
                count += 1;
                i = end;
                continue;
            }
            out.push_str(&input[start..end]);
            i = end;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, count)
}
