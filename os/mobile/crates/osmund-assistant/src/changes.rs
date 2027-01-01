//! What a thread on the computer changed: looked at here, and then taken into the project or thrown away.
//!
//! The words of a patch are whoever's wrote the files. They are only ever lines to look at: cut to the width of the
//! page here, with what a screen would hide or turn round spelled out, and never kept on disk. What is applied is
//! what was shown: the page gives back the id of what it shows, this compares it with what it gave the page, and the
//! computer compares it once more. Nothing can be applied that did not arrive whole or could not be shown.

use std::sync::Arc;
use std::thread;

use osmund_ai_core::link::{Client, Code, LinkError, Request};
use osmund_ai_core::{project_name, Diff, DiffFile};
use serde_json::{json, Value};

use crate::service::Service;
use crate::{one_line, said, Result};

/// Lines sent to the page at a time
const BLOCK: usize = 300;

/// What the page is looking at.
#[derive(Default)]
pub struct Looked {
    pub thread: String,
    diff: Diff,
    /// loading, ready, busy, cant, or doing
    step: &'static str,
    /// What went wrong, or what to know
    note: String,
    /// The file that is open, cut to the page's width
    file: Option<usize>,
    columns: usize,
    lines: Vec<Line>,
}

// ---- Words that are someone else's

/// Whether a screen leaves this out, turns what is beside it round, or shows it as something it isn't.
fn is_odd(c: char) -> bool {
    (c.is_control() && c != '\t')
        || crate::is_hidden(c)
        || matches!(c,
            '\u{a0}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{1680}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{206a}'..='\u{206f}' | '\u{2800}' | '\u{3000}' | '\u{3164}' | '\u{ffa0}'
            // Accents that pile up over the lines around them
            | '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{fff0}'..='\u{ffff}' | '\u{e000}'..='\u{f8ff}' | '\u{e0000}'..='\u{10ffff}')
}

/// How many columns a letter takes: two for all that may be wider than one, so that no line runs off the page.
fn wide(c: char) -> usize {
    if (c as u32) < 0x250 {
        1
    } else {
        2
    }
}

/// A line cut into pieces that fit, and whether there was something odd in it. A tab is an arrow and goes to the next
/// fourth column; spaces at the end are dots.
pub fn cut(text: &str, columns: usize) -> (Vec<String>, bool) {
    let columns = columns.max(12);
    let end = text.trim_end_matches(' ').len();
    let (mut out, mut at, mut odd) = (vec![String::new()], 0, false);
    for (i, c) in text.char_indices() {
        let (piece, n) = if c == '\t' {
            let n = 4 - at % 4;
            (format!("\u{2192}{}", " ".repeat(n - 1)), n)
        } else if c == '\r' && i + 1 == text.len() {
            // How Windows ends a line
            ("\u{240d}".into(), 2)
        } else if is_odd(c) {
            odd = true;
            let t = format!("\u{27e8}U+{:04X}\u{27e9}", c as u32);
            let n = t.chars().map(wide).sum();
            (t, n)
        } else if c == ' ' && i >= end {
            ("\u{b7}".into(), 1)
        } else {
            (c.to_string(), wide(c))
        };
        if at + n > columns {
            out.push(String::new());
            at = 0;
        }
        if let Some(l) = out.last_mut() {
            l.push_str(&piece);
        }
        at += n;
    }
    (out, odd)
}

// ---- A patch as lines

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Its number in the file, 0 for none
    n: usize,
    /// '+', '-', ' ', '@' for a heading, '!' for what git says about the file
    k: char,
    t: String,
    odd: bool,
    /// The line goes on from the one before
    more: bool,
}

struct Read {
    lines: Vec<(usize, char, String)>,
    added: usize,
    removed: usize,
    /// Why it can't be looked at here
    cant: &'static str,
}

/// `@@ -a,b +c,d @@`: where it begins and how long it is, in the old file and in the new.
fn hunk(line: &str) -> Option<[usize; 4]> {
    let mut w = line.strip_prefix("@@ -")?.split(' ');
    let pair = |t: &str| -> Option<(usize, usize)> {
        let (a, b) = t.split_once(',').unwrap_or((t, "1"));
        Some((a.parse().ok()?, b.parse().ok()?))
    };
    let (a, b) = pair(w.next()?)?;
    let (c, d) = pair(w.next()?.strip_prefix('+')?)?;
    w.next().filter(|t| *t == "@@").map(|_| [a, b, c, d])
}

/// Reads a patch by the lengths its headings give, so a line of a file can't pass for a heading. What isn't
/// understood is shown as it is, and then the file counts as one that can't be looked at.
fn read(patch: &str) -> Read {
    let mut r = Read {
        lines: Vec::new(),
        added: 0,
        removed: 0,
        cant: "",
    };
    if patch.trim().is_empty() {
        r.cant = "What changed in it can't be shown here";
        return r;
    }
    let (mut old, mut new, mut left, mut begun) = (0, 0, (0, 0), false);
    for line in patch.strip_suffix('\n').unwrap_or(patch).split('\n') {
        if left != (0, 0) {
            let k = line.chars().next().unwrap_or(' ');
            let t = line.get(1..).unwrap_or("").to_string();
            match k {
                '+' if left.1 > 0 => {
                    r.lines.push((new, '+', t));
                    new += 1;
                    left.1 -= 1;
                    r.added += 1;
                    continue;
                }
                '-' if left.0 > 0 => {
                    r.lines.push((old, '-', t));
                    old += 1;
                    left.0 -= 1;
                    r.removed += 1;
                    continue;
                }
                ' ' if left.0 > 0 && left.1 > 0 => {
                    r.lines.push((new, ' ', t));
                    old += 1;
                    new += 1;
                    left.0 -= 1;
                    left.1 -= 1;
                    continue;
                }
                '\\' => {
                    r.lines.push((0, '!', t.trim().into()));
                    continue;
                }
                _ => r.cant = "Part of it isn't understood here",
            }
            r.lines.push((0, '!', line.into()));
            continue;
        }
        if let Some([a, b, c, d]) = hunk(line) {
            (old, new, left, begun) = (a, c, (b, d), true);
            r.lines.push((
                0,
                '@',
                if b == 0 || d == 0 {
                    format!("Line {}", a.max(c))
                } else {
                    format!("From line {c}")
                },
            ));
            continue;
        }
        if line.starts_with("Binary files ") || line == "GIT binary patch" {
            r.cant = "It isn't text, so it can't be shown here";
            break;
        }
        let head = !begun
            && ["diff --git ", "index ", "--- ", "+++ "]
                .iter()
                .any(|h| line.starts_with(h));
        if head {
            continue;
        }
        let words = [
            ("new file mode ", "New file, mode "),
            ("deleted file mode ", "Deleted file, mode "),
            ("old mode ", "Mode before: "),
            ("new mode ", "Mode now: "),
        ];
        if let Some((h, w)) = words.iter().find(|w| !begun && line.starts_with(w.0)) {
            r.lines.push((0, '!', format!("{w}{}", &line[h.len()..])));
        } else if let Some(t) = line.strip_prefix("\\ ") {
            r.lines.push((0, '!', t.into()));
        } else {
            r.cant = "Part of it isn't understood here";
            r.lines.push((0, '!', line.into()));
        }
    }
    if left != (0, 0) && r.cant.is_empty() {
        r.cant = "Not all of it has arrived";
    }
    r
}

fn read_file(f: &DiffFile) -> Read {
    let mut r = read(&f.patch);
    let told = (f.add.unwrap_or(r.added), f.del.unwrap_or(r.removed));
    if r.cant.is_empty() && told != (r.added, r.removed) {
        r.cant = "Not all of it has arrived";
    }
    r
}

fn laid(f: &DiffFile, columns: usize) -> Vec<Line> {
    let mut out = Vec::new();
    for (n, k, t) in read_file(f).lines {
        let (pieces, odd) = cut(&t, columns);
        for (i, t) in pieces.into_iter().enumerate() {
            out.push(Line {
                n: if i == 0 { n } else { 0 },
                k,
                t,
                odd,
                more: i > 0,
            });
        }
    }
    out
}

/// Why these changes can't be applied from here, in words, or nothing when they can. The computer's own reasons
/// come first, and the phone has its own: it says yes only to what it really showed.
fn refusal(d: &Diff) -> String {
    const DESK: &str = "so they can be applied at the computer only.";
    if !d.at_desk.trim().is_empty() {
        return one_line(&d.at_desk, 400);
    }
    if d.truncated {
        return format!("There are too many changes to show here, {DESK}");
    }
    if let Some(f) = d
        .files
        .iter()
        .find(|f| f.runs || d.look_at.contains(&f.path))
    {
        return format!(
            "{} can run something on the computer, {DESK}",
            name(&f.path)
        );
    }
    if !d.look_at.is_empty() {
        return format!("Something in the changes can run on the computer, {DESK}");
    }
    if let Some(f) = d.files.iter().find(|f| !read_file(f).cant.is_empty()) {
        return format!("{} can't be looked at on this phone, {DESK}", name(&f.path));
    }
    if d.id.trim().is_empty() {
        return format!("The computer didn't say which changes these are, {DESK}");
    }
    String::new()
}

/// A name from the computer in one line, with nothing hidden in it.
fn name(path: &str) -> String {
    let (all, _) = cut(path, usize::MAX);
    all.concat()
}

// ---- What the page shows

impl Looked {
    /// Marked files first, and then by name.
    fn order(&self) -> Vec<usize> {
        let d = &self.diff;
        let mut all: Vec<usize> = (0..d.files.len()).collect();
        all.sort_by_key(|i| (!marked(d, *i), d.files[*i].path.clone()));
        all
    }

    pub fn picture(&self, may: bool, project: &str) -> Value {
        let d = &self.diff;
        let columns = self.columns.saturating_sub(4);
        let files: Vec<Value> = self
            .order()
            .into_iter()
            .map(|i| {
                let f = &d.files[i];
                let (dir, file) = f.path.rsplit_once('/').map_or(("", f.path.as_str()), |(d, n)| (d, n));
                let ((title, odd), (folder, odd2)) = (cut(file, columns), cut(dir, columns));
                let (add, del) = f.counts();
                json!({"i": i, "title": title, "folder": if dir.is_empty() { Vec::new() } else { folder }, "odd": odd || odd2, "runs": marked(d, i), "add": add, "del": del,
                    "how": match f.status.as_str() { "added" => "New", "deleted" => "Deleted", "modified" | "" => "Changed", o => o }, "cant": read_file(f).cant})
            })
            .collect();
        let ready = self.step == "ready";
        let why = if !may {
            LOOK_ONLY.to_string()
        } else if ready && !files.is_empty() {
            refusal(d)
        } else {
            String::new()
        };
        json!({"e": "changes", "thread": self.thread, "step": self.step, "note": self.note, "files": files, "id": d.id, "why": why, "project": project,
            "apply": ready && may && why.is_empty() && !files.is_empty(), "discard": may && matches!(self.step, "ready" | "cant")})
    }

    fn block(&self, from: usize) -> Value {
        let f = self.file.and_then(|i| self.diff.files.get(i));
        let lines: Vec<Value> = self
            .lines
            .iter()
            .skip(from)
            .take(BLOCK)
            .map(|l| {
                json!([
                    if l.n == 0 {
                        String::new()
                    } else {
                        l.n.to_string()
                    },
                    if l.more { "".into() } else { l.k.to_string() },
                    l.t,
                    l.k.to_string(),
                    l.odd
                ])
            })
            .collect();
        json!({"e": "lines", "thread": self.thread, "id": self.diff.id, "file": self.file, "title": f.map_or(String::new(), |f| name(&f.path)), "from": from, "count": self.lines.len(), "lines": lines,
            "cant": f.map_or("", |f| read_file(f).cant)})
    }
}

const LOOK_ONLY: &str = "This phone may only look. To apply or discard from here, switch on Answer \u{201c}needs you\u{201d} for it in Phone companion, on your computer.";

fn marked(d: &Diff, i: usize) -> bool {
    d.files[i].runs || d.look_at.contains(&d.files[i].path)
}

fn tell(svc: &Service) {
    let mut i = svc.ai.lock();
    let v = i.link.changes_picture();
    i.tell(&v);
}

// ---- Asking the computer

/// Takes over what the computer says, if the page still looks at that thread. Gives the id of the changes.
fn take(
    svc: &Service,
    thread: &str,
    r: std::result::Result<Value, LinkError>,
    note: &str,
) -> Option<String> {
    let mut i = svc.ai.lock();
    let l = &mut i.link.looked;
    if l.thread != thread {
        return None;
    }
    l.file = None;
    l.lines.clear();
    l.note = note.into();
    match r.and_then(|v| {
        serde_json::from_value::<Diff>(v)
            .map_err(|_| LinkError::new(Code::Other, "The computer's answer wasn't understood"))
    }) {
        Ok(d) => {
            l.diff = d;
            l.step = "ready";
        }
        Err(e) => {
            l.diff = Diff::default();
            l.step = match e.code {
                Code::Busy => "busy",
                Code::Offline => "away",
                _ => "cant",
            };
            let words = one_line(&e.message, 400);
            l.note = if note.is_empty() {
                words
            } else {
                format!("{note} {words}")
            };
        }
    }
    Some(l.diff.id.clone())
}

fn look(svc: &Arc<Service>, c: &Client, thread: &str, note: &str) -> Option<String> {
    let r = c.call(&Request::Diff { id: thread.into() });
    let id = take(svc, thread, r, note);
    tell(svc);
    id
}

/// Applies or throws away, and then shows how it is. Nothing is taken for done that the computer didn't say.
fn act(svc: &Arc<Service>, c: &Client, thread: &str, apply: bool, seen: &str) {
    let r = c.call(&if apply {
        Request::Apply {
            id: thread.into(),
            seen: seen.into(),
        }
    } else {
        Request::Discard { id: thread.into() }
    });
    match r {
        Ok(v) => {
            let n = v["applied"].as_u64();
            let words = match (apply, n) {
                (true, Some(1)) => "1 changed file is in the project now".into(),
                (true, Some(n)) => format!("{n} changed files are in the project now"),
                (true, None) => "The changes are in the project now".into(),
                (false, _) => "The changes are gone. The project is as it was".to_string(),
            };
            let open = {
                let mut i = svc.ai.lock();
                let open = i.link.looked.thread == thread;
                if open {
                    i.link.looked = Looked::default();
                }
                i.tell(&json!({"e": "say", "text": words}));
                open
            };
            if open {
                tell(svc);
            }
            crate::link::refresh(svc, c, thread);
        }
        // It may have been done before the line broke
        Err(e) if e.code == Code::Offline => {
            let mut i = svc.ai.lock();
            let l = &mut i.link.looked;
            if l.thread == thread {
                l.diff = Diff::default();
                l.step = "away";
                l.note = "The line to your computer broke, so it isn't known whether that was done. Look again when it is back.".into();
            }
            drop(i);
            tell(svc);
        }
        Err(e) => {
            let words = one_line(&e.message, 400);
            look(svc, c, thread, &words);
            let mut i = svc.ai.lock();
            let l = &mut i.link.looked;
            // Other changes than those that were shown: said plainly, and asked about again
            if l.thread == thread && l.step == "ready" && apply && l.diff.id != seen {
                l.note = "The changes are different now, so nothing was applied. Look at these, then apply.".into();
            }
            drop(i);
            tell(svc);
        }
    }
}

pub fn request(svc: &Arc<Service>, q: &Value) -> Result<Value> {
    let s = |k: &str| q[k].as_str().unwrap_or("").to_string();
    let n = |k: &str| q[k].as_u64().and_then(|n| usize::try_from(n).ok());
    let what = s("do");
    let id = s("id");
    let mut i = svc.ai.lock();
    if what == "changes-close" {
        i.link.looked = Looked::default();
        return Ok(json!({}));
    }
    let columns = n("columns").unwrap_or(0).clamp(12, 400);
    if what == "changes" {
        let Some(c) = i.link.client_on() else {
            return said(
                "Your computer is off or out of reach. Its changes can be seen once it is back",
            );
        };
        i.link.looked = Looked {
            thread: id.clone(),
            step: "loading",
            columns,
            ..Looked::default()
        };
        drop(i);
        tell(svc);
        let svc = svc.clone();
        thread::spawn(move || look(&svc, &c, &id, ""));
        return Ok(json!({}));
    }
    if i.link.looked.thread != id || id.is_empty() {
        return said("Look at the changes again");
    }
    match what.as_str() {
        "changes-file" => {
            let l = &mut i.link.looked;
            let Some(f) = n("file").and_then(|n| l.diff.files.get(n)).cloned() else {
                return said("That file isn't among the changes now");
            };
            l.file = n("file");
            l.columns = columns;
            l.lines = laid(&f, columns);
            let v = l.block(0);
            i.tell(&v);
        }
        "changes-lines" => {
            let v = i.link.looked.block(n("from").unwrap_or(0));
            i.tell(&v);
        }
        "apply" | "discard" => {
            let apply = what == "apply";
            let Some(c) = i.link.client_on() else {
                return said("Your computer is off or out of reach. That works once it is back");
            };
            if !i.link.may_answer() {
                return said(LOOK_ONLY);
            }
            let l = &mut i.link.looked;
            if !(l.step == "ready" || (!apply && l.step == "cant")) {
                return said("One moment, the changes aren't all here");
            }
            let seen = s("seen");
            if apply {
                if seen.is_empty() || seen != l.diff.id {
                    return said("These aren't the changes you looked at. Look again, then apply");
                }
                if l.diff.files.is_empty() {
                    return said("There is nothing to apply");
                }
                let why = refusal(&l.diff);
                if !why.is_empty() {
                    return said(why);
                }
            }
            l.step = "doing";
            l.note = if apply {
                "Applying".into()
            } else {
                "Throwing them away".into()
            };
            drop(i);
            tell(svc);
            let svc = svc.clone();
            thread::spawn(move || act(&svc, &c, &id, apply, &seen));
        }
        _ => return said("That is not something the AI app does"),
    }
    Ok(json!({}))
}

pub fn project_of(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        name(project_name(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, patch: &str) -> DiffFile {
        DiffFile {
            path: path.into(),
            patch: patch.into(),
            ..DiffFile::default()
        }
    }
    const GOOD: &str = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -3,3 +3,3 @@ fn a\n one\n--- a/looks like a heading\n+++ b/so does this\n two\n";

    #[test]
    fn a_line_cannot_pass_for_a_heading() {
        let r = read(GOOD);
        assert_eq!((r.added, r.removed, r.cant), (1, 1, ""));
        assert_eq!(r.lines[2], (4, '-', "-- a/looks like a heading".into()));
        assert_eq!(r.lines[3], (4, '+', "++ b/so does this".into()));
        // One that hides the rest of a file behind a heading of its own is shown, and isn't understood
        let r = read("@@ -1 +1 @@\n-a\n+b\n+++ b/other\n+hidden\n");
        assert!(!r.cant.is_empty() && r.lines.iter().any(|l| l.2.contains("hidden")));
        assert_eq!(
            read("@@ -1,2 +1,2 @@\n a\n").cant,
            "Not all of it has arrived"
        );
        assert!(
            !read("").cant.is_empty() && !read("Binary files a/x and b/x differ\n").cant.is_empty()
        );
        assert_eq!(
            read("new file mode 100755\n").lines[0].2,
            "New file, mode 100755"
        );
    }

    #[test]
    fn what_a_screen_hides_is_spelled_out() {
        let (t, odd) = cut("if a\u{202e} // \u{200b}ok\u{a0}", 80);
        assert!(odd);
        assert_eq!(
            t,
            ["if a\u{27e8}U+202E\u{27e9} // \u{27e8}U+200B\u{27e9}ok\u{27e8}U+00A0\u{27e9}"]
        );
        assert_eq!(cut("a\tb  ", 80).0, ["a\u{2192}  b\u{b7}\u{b7}"]);
        assert_eq!(
            cut("<b>x</b> [a](b)", 80),
            (vec!["<b>x</b> [a](b)".to_string()], false)
        );
        for c in [
            '\u{2066}',
            '\u{feff}',
            '\r',
            '\u{3164}',
            '\u{e0041}',
            '\u{301}',
            '\u{2028}',
            '\u{fe0f}',
            '\u{fffd}',
            '\u{7f}',
        ] {
            assert!(cut(&format!("x{c}y"), 80).1, "{:04x}", c as u32);
        }
        assert!(name("a\u{202e}gpj.sh").contains("U+202E"));
    }

    #[test]
    fn nothing_runs_off_the_page() {
        let t = format!("{}\u{4e2d}\u{1f600}{}", "x".repeat(37), "y".repeat(200));
        let (all, _) = cut(&t, 40);
        assert!(all.iter().all(|l| l.chars().map(wide).sum::<usize>() <= 40));
        assert_eq!(all.concat(), t, "and nothing is left out");
    }

    #[test]
    fn only_what_was_wholly_seen_can_be_applied() {
        let good = Diff {
            files: vec![file("a/x", GOOD)],
            id: "d1".into(),
            ..Diff::default()
        };
        assert_eq!(refusal(&good), "");
        let with = |f: &dyn Fn(&mut Diff)| {
            let mut d = good.clone();
            f(&mut d);
            refusal(&d)
        };
        assert_eq!(with(&|d| d.at_desk = "Because.".into()), "Because.");
        assert!(with(&|d| d.truncated = true).contains("too many"));
        assert!(with(&|d| d.files[0].runs = true).contains("can run something"));
        assert!(with(&|d| d.look_at = vec!["elsewhere".into()]).contains("can run"));
        assert!(with(&|d| d.files[0].add = Some(9)).contains("can't be looked at"));
        assert!(with(&|d| d.files[0].patch.clear()).contains("can't be looked at"));
        assert!(with(&|d| d.id.clear()).contains("which changes"));
    }

    #[test]
    fn marked_files_come_first() {
        let l = Looked {
            diff: Diff {
                files: vec![file("a", GOOD), file("z/build.rs", GOOD), file("b", GOOD)],
                look_at: vec!["z/build.rs".into()],
                id: "d".into(),
                ..Diff::default()
            },
            step: "ready",
            columns: 50,
            ..Looked::default()
        };
        let v = l.picture(true, "shed");
        assert_eq!(
            v["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["i"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [1, 0, 2]
        );
        assert!(
            v["apply"] == false
                && v["discard"] == true
                && v["why"].as_str().unwrap().contains("build.rs")
        );
        let v = l.picture(false, "shed");
        assert!(
            v["apply"] == false
                && v["discard"] == false
                && v["why"]
                    .as_str()
                    .unwrap()
                    .starts_with("This phone may only look")
        );
    }
}
