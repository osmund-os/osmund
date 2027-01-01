//! An answer's Markdown as plain pieces that the page can draw: no HTML, nothing fetched, and never more
//! than a screen or two in one piece, so that a long answer costs what is in sight. Every piece is a row:
//!
//!   { k: "p" | "h" | "li" | "quote" | "code" | "rule" | "table", runs: [ { t, f, u } ], ... }
//!
//! `f` is the face: r plain, b bold, s a little bolder (the shell can't slant letters), m code. `u` is where a link goes. Offsets are not given,
//! because programs don't agree on how to count letters.

use serde_json::{json, Value};

/// Letters in one piece of text, about a screen
const PIECE: usize = 1200;
/// Lines of code in one piece
const LINES: usize = 24;
/// How deep a list is shown
const DEEP: usize = 4;

/// `open` is an answer that is still being written: what was begun at its end counts as finished.
pub fn read(text: &str, open: bool) -> Vec<Value> {
    let clean: String = text
        .chars()
        .filter(|c| !crate::is_hidden(*c) || *c == '\u{200d}')
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let lines: Vec<&str> = clean
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    let mut out = Vec::new();
    let mut said: Vec<String> = Vec::new();
    let mut codes = 0;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let bare = line.trim();
        if let Some((mark, lang)) = fence(line) {
            flush(&mut out, &mut said);
            let inset = line.len() - line.trim_start().len();
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !closes(lines[i], &mark) {
                code.push(unindent(lines[i], inset));
                i += 1;
            }
            // The mark that ends it is still coming in
            if open
                && i >= lines.len()
                && code
                    .last()
                    .is_some_and(|l| !l.is_empty() && mark.starts_with(l.trim()))
            {
                code.pop();
            }
            i += 1;
            put_code(&mut out, &code, &lang, codes);
            codes += 1;
            continue;
        }
        if bare.is_empty() {
            flush(&mut out, &mut said);
            i += 1;
            continue;
        }
        if let Some((level, words)) = heading(bare) {
            flush(&mut out, &mut said);
            out.push(json!({"k": "h", "n": level, "runs": inline(words, open)}));
            i += 1;
            continue;
        }
        if is_rule(bare) {
            flush(&mut out, &mut said);
            out.push(json!({"k": "rule"}));
            i += 1;
            continue;
        }
        if bare.starts_with('>') {
            flush(&mut out, &mut said);
            let mut words = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                words.push(lines[i].trim().trim_start_matches(['>', ' ']).to_string());
                i += 1;
            }
            for part in words.split(String::is_empty).filter(|p| !p.is_empty()) {
                for p in pieces(&part.join("\n")) {
                    out.push(json!({"k": "quote", "runs": inline(&p, open)}));
                }
            }
            continue;
        }
        if bare.contains('|') && i + 1 < lines.len() && is_table_line(lines[i + 1]) {
            flush(&mut out, &mut said);
            let head = cells(bare);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(cells(lines[i].trim()));
                i += 1;
            }
            put_table(&mut out, &head, &rows, open);
            continue;
        }
        if let Some((deep, mark, words)) = point(line) {
            flush(&mut out, &mut said);
            let mut words = vec![words.to_string()];
            i += 1;
            // Lines that belong to it: further in, and no point or block of their own
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty()
                    || point(l).is_some()
                    || fence(l).is_some()
                    || heading(l.trim()).is_some()
                    || !l.starts_with([' ', '\t'])
                {
                    break;
                }
                words.push(l.trim().to_string());
                i += 1;
            }
            for (n, p) in pieces(&words.join("\n")).iter().enumerate() {
                out.push(json!({"k": "li", "n": deep, "mark": if n == 0 { mark.as_str() } else { "" }, "runs": inline(p, open)}));
            }
            continue;
        }
        said.push(
            line.trim_start()
                .trim_end_matches('\\')
                .trim_end()
                .to_string(),
        );
        i += 1;
    }
    flush_open(&mut out, &mut said, open);
    out
}

fn flush(out: &mut Vec<Value>, said: &mut Vec<String>) {
    flush_open(out, said, false);
}

fn flush_open(out: &mut Vec<Value>, said: &mut Vec<String>, open: bool) {
    if said.is_empty() {
        return;
    }
    for p in pieces(&said.join("\n")) {
        out.push(json!({"k": "p", "runs": inline(&p, open)}));
    }
    said.clear();
}

/// A long text in parts, cut at the end of a line, a sentence or a word.
pub(crate) fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut left = text;
    while left.chars().nth(PIECE).is_some() {
        let most = left.char_indices().nth(PIECE).map_or(left.len(), |c| c.0);
        let part = &left[..most];
        let cut = part
            .rfind('\n')
            .filter(|n| *n > most / 2)
            .or_else(|| part.rfind(". ").map(|n| n + 1).filter(|n| *n > most / 2))
            .or_else(|| part.rfind(' ').filter(|n| *n > 0))
            .unwrap_or(most);
        out.push(left[..cut].trim_end().to_string());
        left = left[cut..].trim_start();
    }
    if !left.is_empty() || out.is_empty() {
        out.push(left.to_string());
    }
    out
}

// ---- Blocks

/// The mark that opens a code block, and its language.
fn fence(line: &str) -> Option<(String, String)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    let rest = t[n..].trim();
    if n < 3 || (c == '`' && rest.contains('`')) {
        return None;
    }
    let lang: String = rest
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .take(24)
        .collect();
    Some((c.to_string().repeat(n), lang))
}

fn closes(line: &str, mark: &str) -> bool {
    let t = line.trim();
    t.starts_with(mark) && t.chars().all(|c| mark.starts_with(c))
}

fn unindent(line: &str, by: usize) -> String {
    let n = line.chars().take(by).take_while(|c| *c == ' ').count();
    line[n..].replace('\t', "    ")
}

fn put_code(out: &mut Vec<Value>, code: &[String], lang: &str, number: usize) {
    // One line without an end is as long as any other text
    let mut lines = Vec::new();
    for l in code {
        if l.chars().count() > PIECE {
            let all: Vec<char> = l.chars().collect();
            lines.extend(
                all.chunks(PIECE)
                    .map(|c| (c.iter().collect::<String>(), false)),
            );
            if let Some(last) = lines.last_mut() {
                last.1 = true;
            }
        } else {
            lines.push((l.clone(), true));
        }
    }
    if lines.is_empty() {
        lines.push((String::new(), true));
    }
    let mut parts: Vec<Vec<(String, bool)>> = vec![Vec::new()];
    let mut size = 0;
    for l in lines {
        let n = l.0.chars().count();
        let full = parts
            .last()
            .is_some_and(|p| p.len() >= LINES || (size + n > PIECE && !p.is_empty()));
        if full {
            parts.push(Vec::new());
            size = 0;
        }
        size += n;
        if let Some(p) = parts.last_mut() {
            p.push(l);
        }
    }
    let many = parts.len();
    for (i, p) in parts.iter().enumerate() {
        let text = p
            .iter()
            .map(|l| l.0.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        // `glue`: this part ends in the middle of a line, so copying puts no break there
        let glue = p.last().is_some_and(|l| !l.1);
        out.push(json!({"k": "code", "code": number, "lang": lang, "first": i == 0, "last": i + 1 == many, "glue": glue, "runs": [{"t": text, "f": "m"}]}));
    }
}

fn heading(t: &str) -> Option<(usize, &str)> {
    let n = t.chars().take_while(|c| *c == '#').count();
    let rest = &t[n..];
    ((1..=6).contains(&n) && rest.starts_with(' '))
        .then(|| (n.min(3), rest.trim().trim_end_matches('#').trim_end()))
}

fn is_rule(t: &str) -> bool {
    let mut c = t.chars().filter(|c| !c.is_whitespace());
    let Some(first) = c.next().filter(|c| "-*_".contains(*c)) else {
        return false;
    };
    let rest: Vec<char> = c.collect();
    rest.len() >= 2 && rest.iter().all(|x| *x == first)
}

/// A point of a list: how deep, its mark, and its words.
fn point(line: &str) -> Option<(usize, String, &str)> {
    let t = line.trim_start();
    let inset: usize = line[..line.len() - t.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let deep = (inset / 2).min(DEEP);
    let c = t.chars().next()?;
    if "-*+".contains(c) {
        let rest = t[1..].strip_prefix([' ', '\t'])?.trim_start();
        for (box_, sign) in [
            ("[ ] ", "\u{2610}"),
            ("[x] ", "\u{2611}"),
            ("[X] ", "\u{2611}"),
        ] {
            if let Some(r) = rest.strip_prefix(box_) {
                return Some((deep, sign.into(), r));
            }
        }
        return Some((deep, "\u{2022}".into(), rest));
    }
    let n = t.chars().take_while(char::is_ascii_digit).count();
    if n == 0 || n > 6 {
        return None;
    }
    let rest = t[n..].strip_prefix(['.', ')'])?.strip_prefix([' ', '\t'])?;
    Some((deep, format!("{}.", &t[..n]), rest.trim_start()))
}

fn is_table_line(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.contains('|') && t.chars().all(|c| "|-: \t".contains(c))
}

fn cells(line: &str) -> Vec<String> {
    let t = line.strip_prefix('|').unwrap_or(line);
    let mut out = vec![String::new()];
    let mut skip = false;
    for c in t.chars() {
        if c == '|' && !skip {
            out.push(String::new());
        } else if let Some(l) = out.last_mut() {
            if c == '|' {
                l.pop();
            }
            l.push(c);
        }
        skip = c == '\\' && !skip;
    }
    if out.last().is_some_and(|l| l.trim().is_empty()) && out.len() > 1 {
        out.pop();
    }
    out.iter()
        .map(|c| c.trim().replace("<br>", "\n").replace("<br/>", "\n"))
        .collect()
}

/// Up to three columns fit side by side on a phone. A wider table is told row by row.
fn put_table(out: &mut Vec<Value>, head: &[String], rows: &[Vec<String>], open: bool) {
    let none = String::new();
    if head.len() <= 3 {
        let line = |r: &[String]| -> Value {
            (0..head.len())
                .map(|c| inline(r.get(c).unwrap_or(&none), open))
                .collect()
        };
        out.push(json!({"k": "table", "head": true, "cells": line(head)}));
        for r in rows {
            out.push(json!({"k": "table", "head": false, "cells": line(r)}));
        }
        return;
    }
    for r in rows {
        let first = r.first().unwrap_or(&none);
        out.push(json!({"k": "h", "n": 3, "runs": inline(if first.is_empty() { "\u{2013}" } else { first }, open)}));
        for (c, name) in head.iter().enumerate().skip(1) {
            let mut runs = vec![json!({"t": format!("{}: ", plain(name)), "f": "b"})];
            if let Value::Array(a) = inline(r.get(c).unwrap_or(&none), open) {
                runs.extend(a);
            }
            out.push(json!({"k": "li", "n": 0, "mark": "\u{2022}", "runs": runs}));
        }
    }
}

// ---- Within a line

/// The words without their marks.
pub fn plain(text: &str) -> String {
    let runs = inline(text, true);
    runs.as_array()
        .map(|a| a.iter().filter_map(|r| r["t"].as_str()).collect())
        .unwrap_or_default()
}

struct Runs {
    out: Vec<(String, char, String)>,
}

impl Runs {
    fn put(&mut self, t: &str, face: char, url: &str) {
        if t.is_empty() {
            return;
        }
        if let Some(l) = self.out.last_mut().filter(|l| l.1 == face && l.2 == url) {
            l.0 += t;
        } else {
            self.out.push((t.into(), face, url.into()));
        }
    }
}

fn inline(text: &str, open: bool) -> Value {
    let mut runs = Runs { out: Vec::new() };
    walk(text, 'r', "", open, 0, &mut runs);
    runs.out
        .iter()
        .map(|(t, f, u)| {
            if u.is_empty() {
                json!({"t": t, "f": f.to_string()})
            } else {
                json!({"t": t, "f": f.to_string(), "u": u})
            }
        })
        .collect()
}

/// Where only these may go. Anything else stays the words it is.
fn address(u: &str) -> Option<String> {
    let u = u.trim().trim_matches(['<', '>']);
    let u = u.split_whitespace().next().unwrap_or("");
    let l = u.to_ascii_lowercase();
    (["https://", "http://", "mailto:", "tel:"]
        .iter()
        .any(|p| l.starts_with(p))
        && u.len() < 2000)
        .then(|| u.to_string())
}

const NAMED: [(&str, &str); 8] = [
    ("&amp;", "&"),
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&apos;", "'"),
    ("&nbsp;", " "),
    ("<br>", "\n"),
];

fn walk(text: &str, face: char, url: &str, open: bool, depth: usize, out: &mut Runs) {
    let mut i = 0;
    let mut from = 0;
    // Marks that nothing further on closes
    let mut dead: Vec<(char, usize)> = Vec::new();
    let mut before = ' ';
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        // What the mark here covers: the words inside, how they look, where they go, and what comes after
        let mut found: Option<(&str, char, String, usize)> = None;
        let mut literal: Option<(String, usize)> = None;
        match c {
            '\\' => {
                if let Some(n) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
                    literal = Some((n.to_string(), 2));
                }
            }
            '`' => {
                let n = rest.chars().take_while(|x| *x == '`').count();
                let mark = &rest[..n];
                if let Some(end) = code_end(&rest[n..], n) {
                    let inside = &rest[n..n + end];
                    let trimmed = inside
                        .strip_prefix(' ')
                        .and_then(|s| s.strip_suffix(' '))
                        .filter(|s| !s.trim().is_empty());
                    found = Some((trimmed.unwrap_or(inside), 'm', url.into(), n + end + n));
                } else if open && n == 1 && rest.len() > 1 && !rest.contains('\n') {
                    found = Some((&rest[1..], 'm', url.into(), rest.len()));
                } else {
                    literal = Some((mark.into(), n));
                }
            }
            '*' | '_' if depth < 6 => {
                let n = rest.chars().take_while(|x| *x == c).count();
                let next = rest[n..].chars().next().unwrap_or(' ');
                // snake_case is a word, and 2 * 3 is a sum
                let begins = !next.is_whitespace() && (c == '*' || !before.is_alphanumeric());
                let size = n.min(3);
                if begins && n <= 3 {
                    let mark = &rest[..size];
                    let end = if dead.contains(&(c, size)) {
                        None
                    } else {
                        mark_end(&rest[size..], mark, c)
                    };
                    if end.is_none() {
                        dead.push((c, size));
                    }
                    let look = if size == 1 && face != 'b' { 's' } else { 'b' };
                    if let Some(end) = end {
                        found =
                            Some((&rest[size..size + end], look, url.into(), size + end + size));
                    } else if open && rest.len() > size {
                        found = Some((
                            rest[size..].trim_end_matches(c),
                            look,
                            url.into(),
                            rest.len(),
                        ));
                    }
                }
                if found.is_none() {
                    literal = Some((rest[..n].into(), n));
                }
            }
            '~' if rest.starts_with("~~") => {
                if let Some(end) = rest[2..].find("~~").filter(|e| *e > 0) {
                    found = Some((&rest[2..2 + end], face, url.into(), end + 4));
                }
            }
            '!' if rest.starts_with("![") && url.is_empty() => {
                // A picture on the web is never fetched. Where it is can be opened
                if let Some((words, to, end)) = link(&rest[1..]) {
                    let name = if words.is_empty() { "Picture" } else { words };
                    if let Some(to) = address(to) {
                        found = Some((name, face, to, end + 1));
                    } else {
                        literal = Some((name.into(), end + 1));
                    }
                }
            }
            '[' if url.is_empty() && depth < 6 => {
                if let Some((words, to, end)) = link(rest) {
                    match address(to) {
                        Some(to) => found = Some((words, face, to, end)),
                        None => found = Some((words, face, String::new(), end)),
                    }
                }
            }
            '<' if url.is_empty() => {
                if let Some(end) = rest.find('>') {
                    if let Some(to) = address(&rest[1..end]).filter(|_| !rest[1..end].contains(' '))
                    {
                        found = Some((&rest[1..end], face, to, end + 1));
                    }
                }
            }
            // An address without any marks
            'h' if url.is_empty()
                && !before.is_alphanumeric()
                && (rest.starts_with("https://") || rest.starts_with("http://")) =>
            {
                let end = rest
                    .find(|c: char| c.is_whitespace() || "<>\"`|*".contains(c))
                    .unwrap_or(rest.len());
                let mut it = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
                if it.ends_with(')') && !it.contains('(') {
                    it = it.trim_end_matches(')');
                }
                if it.len() > 8 {
                    out.put(&text[from..i], face, url);
                    out.put(it, face, it);
                    i += it.len();
                    from = i;
                    before = 'x';
                    continue;
                }
            }
            _ => {}
        }
        if literal.is_none() && found.is_none() && matches!(c, '&' | '<') {
            literal = NAMED
                .iter()
                .find(|n| rest.starts_with(n.0))
                .map(|n| (n.1.to_string(), n.0.len()));
        }
        if let Some((inside, look, to, len)) = found {
            out.put(&text[from..i], face, url);
            if look == 'm' {
                out.put(inside, 'm', &to);
            } else {
                walk(
                    inside,
                    look,
                    &to,
                    open && i + len == text.len(),
                    depth + 1,
                    out,
                );
            }
            i += len;
            from = i;
            before = 'x';
        } else if let Some((words, len)) = literal {
            out.put(&text[from..i], face, url);
            out.put(&words, face, url);
            before = words.chars().last().unwrap_or(' ');
            i += len;
            from = i;
        } else {
            before = c;
            i += c.len_utf8();
        }
    }
    out.put(&text[from..], face, url);
}

fn code_end(rest: &str, n: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(k) = rest[at..].find('`') {
        let start = at + k;
        let many = rest[start..].chars().take_while(|c| *c == '`').count();
        if many == n {
            return Some(start);
        }
        at = start + many;
    }
    None
}

/// Where the same mark closes: right after a letter, and as long as it was.
fn mark_end(rest: &str, mark: &str, c: char) -> Option<usize> {
    let mut at = 0;
    let mut code = false;
    while let Some(k) = rest[at..].find([c, '`', '\\']) {
        let start = at + k;
        if rest[start..].starts_with('\\') {
            at = start + 1 + rest[start + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if rest[start..].starts_with('`') {
            code = !code;
            at = start + 1;
            continue;
        }
        let many = rest[start..].chars().take_while(|x| *x == c).count();
        let before = rest[..start].chars().last().unwrap_or(' ');
        let after = rest[start + many..].chars().next().unwrap_or(' ');
        let ends = !before.is_whitespace() && (c == '*' || !after.is_alphanumeric());
        if !code && ends && start > 0 && (many == mark.len() || many == 3) && many >= mark.len() {
            return Some(start + many - mark.len());
        }
        at = start + many;
    }
    None
}

/// `[words](where)`: the words, where, and how long it all is.
fn link(rest: &str) -> Option<(&str, &str, usize)> {
    let mut deep = 0;
    let mut end = None;
    for (i, c) in rest.char_indices() {
        match c {
            '[' if deep > 8 => return None,
            '[' => deep += 1,
            ']' => {
                deep -= 1;
                if deep == 0 {
                    end = Some(i);
                    break;
                }
            }
            '\n' if i > 0 && rest[i + 1..].starts_with('\n') => return None,
            _ => {}
        }
    }
    let end = end?;
    let after = rest[end + 1..].strip_prefix('(')?;
    let mut deep = 1;
    for (i, c) in after.char_indices() {
        match c {
            '(' if deep > 8 => return None,
            '(' => deep += 1,
            ')' => {
                deep -= 1;
                if deep == 0 {
                    return Some((&rest[1..end], &after[..i], end + 2 + i + 1));
                }
            }
            '\n' => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(v: &[Value]) -> String {
        v.iter()
            .map(|b| {
                let runs = |r: &Value| -> String {
                    r.as_array().map_or(String::new(), |a| {
                        a.iter()
                            .map(|r| {
                                let (t, f) =
                                    (r["t"].as_str().unwrap_or(""), r["f"].as_str().unwrap_or(""));
                                let u = r["u"].as_str().map_or(String::new(), |u| format!("->{u}"));
                                if f == "r" && u.is_empty() {
                                    t.to_string()
                                } else {
                                    format!("<{f}:{t}{u}>")
                                }
                            })
                            .collect()
                    })
                };
                match b["k"].as_str().unwrap_or("") {
                    "li" => format!(
                        "li{}{} {}",
                        b["n"],
                        b["mark"].as_str().unwrap_or(""),
                        runs(&b["runs"])
                    ),
                    "table" => format!(
                        "table {}",
                        b["cells"].as_array().map_or(String::new(), |c| c
                            .iter()
                            .map(runs)
                            .collect::<Vec<_>>()
                            .join("|"))
                    ),
                    k => format!("{k} {}", runs(&b["runs"])),
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn what_people_write() {
        let t = "# Title #\nHello **bold** and *slanted*, `code **x**` and snake_case_name.\n\n- one\n  - two *x*\n1. first\n- [x] done\n\n> quoted\n> more\n\n---\n| a | b |\n|---|---|\n| 1 | **2** |\n";
        assert_eq!(
            show(&read(t, false)),
            "h Title\np Hello <b:bold> and <s:slanted>, <m:code **x**> and snake_case_name.\nli0\u{2022} one\nli1\u{2022} two <s:x>\nli01. first\nli0\u{2611} done\nquote quoted\nmore\nrule \ntable a|b\ntable 1|<b:2>"
        );
    }

    #[test]
    fn edges() {
        let one = |t: &str| show(&read(t, false));
        assert_eq!(one("2 * 3 * 4 and a*b*c"), "p 2 * 3 * 4 and a<s:b>c");
        assert_eq!(one("***both*** **a *b* c**"), "p <b:both> <b:a b c>");
        assert_eq!(one("\\*not\\* **unclosed"), "p *not* **unclosed");
        assert_eq!(
            one("a &lt;b&gt; <script>x</script>"),
            "p a <b> <script>x</script>"
        );
        assert_eq!(
            one("[site](https://a.uk/x_(y)) ![cat](https://b.uk/c.png)"),
            "p <r:site->https://a.uk/x_(y)> <r:cat->https://b.uk/c.png>"
        );
        assert_eq!(
            one("[bad](javascript:alert(1)) [f](file:///etc/passwd)"),
            "p bad f"
        );
        assert_eq!(
            one("<https://a.uk> `` a`b ``"),
            "p <r:https://a.uk->https://a.uk> <m:a`b>"
        );
        assert_eq!(
            one("see https://a.uk/b_c_d, or (http://c.uk)."),
            "p see <r:https://a.uk/b_c_d->https://a.uk/b_c_d>, or (<r:http://c.uk->http://c.uk>)."
        );
        assert_eq!(one("__init__ is __bold__"), "p <b:init> is <b:bold>");
        assert_eq!(one("hidden \u{202e}turned\u{200b}"), "p hidden turned");
        assert_eq!(one(""), "");
        assert_eq!(one("```\n```"), "code <m:>");
    }

    #[test]
    fn code_keeps_what_is_in_it() {
        let v = read(
            "Try:\n```rust\nfn main() {\n\n    # not a title\n}\n```\nend",
            false,
        );
        assert_eq!(v[1]["lang"], "rust");
        assert_eq!(v[1]["runs"][0]["t"], "fn main() {\n\n    # not a title\n}");
        assert_eq!(show(&v[2..]), "p end");
        // Unfinished, and longer than a screen
        let long = format!("~~~\n{}", "line\n".repeat(100));
        let v = read(&long, true);
        assert_eq!(v.len(), 5);
        assert!(v[0]["first"] == true && v[0]["last"] == false && v[4]["last"] == true);
        // Whatever is cut comes back whole
        let line = "x".repeat(5000);
        let v = read(&format!("```\n{line}\nz\n```"), false);
        let mut back = String::new();
        for (i, b) in v.iter().enumerate() {
            back += b["runs"][0]["t"].as_str().unwrap_or("");
            if b["glue"] == false && i + 1 < v.len() {
                back.push('\n');
            }
        }
        assert_eq!(back, format!("{line}\nz"));
    }

    #[test]
    fn while_it_is_written() {
        assert_eq!(show(&read("so **bol", true)), "p so <b:bol>");
        assert_eq!(show(&read("so `co", true)), "p so <m:co>");
        assert_eq!(show(&read("```py\nx = 1\n``", true)), "code <m:x = 1>");
    }

    #[test]
    fn wide_tables_and_long_text() {
        let v = read("|n|a|b|c|\n|-|-|-|-|\n|x|1|2|3|", false);
        assert_eq!(
            show(&v),
            "h x\nli0\u{2022} <b:a: >1\nli0\u{2022} <b:b: >2\nli0\u{2022} <b:c: >3"
        );
        let words = "word ".repeat(3000);
        let v = read(&words, false);
        assert!(
            v.len() > 10
                && v.iter().all(|b| b["runs"][0]["t"]
                    .as_str()
                    .is_some_and(|t| t.chars().count() <= PIECE))
        );
    }

    #[test]
    fn nothing_makes_it_slow_or_stop() {
        let began = std::time::Instant::now();
        for t in [
            "[", "*", "`", "_a", "![", "<", "> ", "- ", "|", "\\", "**a ", "[a](", "~~",
        ] {
            let _ = read(&t.repeat(20_000), true);
            let _ = read(&t.repeat(20_000), false);
        }
        let _ = read(&"é😀\u{301}*".repeat(9000), true);
        assert!(began.elapsed().as_secs() < 30, "{:?}", began.elapsed());
    }
}
