//! Reads the patch that came out of the box with git. It is data from a place we don't trust: what is shown to a
//! person and what is applied both come from here, and anything this doesn't fully understand is refused.
//!
//! git is asked for one form only (`--binary --full-index --no-renames`, names not shortened), so that is all
//! there is to know. Lines of a file are counted, so that none can pass for a heading.

use std::collections::BTreeMap;

use osmund_headless::runs;

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: String,
    /// added | modified | deleted
    pub status: &'static str,
    /// None for a binary file
    pub lines: Option<(usize, usize)>,
    /// It can run something, by its name, or as a program or link: [`runs::can_run`]
    pub runs: bool,
    /// Where its part of the patch is
    pub from: usize,
    pub to: usize,
}

struct Reader<'a> {
    all: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<&'a [u8]> {
        let rest = self.all.get(self.at..).filter(|r| !r.is_empty())?;
        Some(&rest[..rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len())])
    }
    fn next(&mut self) -> Option<&'a [u8]> {
        let l = self.peek()?;
        self.at = (self.at + l.len() + 1).min(self.all.len());
        Some(l)
    }
    fn take(&mut self, start: &str) -> Option<&'a [u8]> {
        let l = self.peek()?.strip_prefix(start.as_bytes())?;
        self.next();
        Some(l)
    }
}

/// `"a/caf\303\251"` as git writes names with odd letters.
fn unquote(q: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let mut i = 1;
    loop {
        match *q.get(i)? {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                out.push(match *q.get(i)? {
                    c @ (b'"' | b'\\') => c,
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'a' => 7,
                    b'b' => 8,
                    b'v' => 11,
                    b'f' => 12,
                    b'0'..=b'3' => {
                        let d = q.get(i..i + 3)?;
                        if !d.iter().all(|c| (b'0'..=b'7').contains(c)) {
                            return None;
                        }
                        i += 2;
                        (d[0] - b'0') << 6 | (d[1] - b'0') << 3 | (d[2] - b'0')
                    }
                    _ => return None,
                });
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
}

/// A name after `--- ` or `+++ `. A name with a space in it has a tab after it.
fn name_of(l: &[u8], side: &str) -> Option<Vec<u8>> {
    let name = if l.first() == Some(&b'"') {
        let (n, used) = unquote(l)?;
        if !matches!(&l[used..], b"" | b"\t") {
            return None;
        }
        n
    } else {
        l.strip_suffix(b"\t").unwrap_or(l).to_vec()
    };
    name.strip_prefix(side.as_bytes()).map(<[u8]>::to_vec)
}

/// The two names of `diff --git`, which are the same one because nothing counts as renamed.
fn heading(l: &[u8]) -> Option<Vec<u8>> {
    if l.first() == Some(&b'"') {
        let (a, used) = unquote(l)?;
        let b = l.get(used..)?.strip_prefix(b" ")?;
        let (b, end) = unquote(b).filter(|(_, e)| *e == b.len())?;
        let _ = end;
        let a = a.strip_prefix(b"a/")?;
        return (b.strip_prefix(b"b/")? == a).then(|| a.to_vec());
    }
    let half = l.len().checked_sub(1)? / 2;
    let (a, b) = (l.get(..half)?, l.get(half + 1..)?);
    let (a, b) = (a.strip_prefix(b"a/")?, b.strip_prefix(b"b/")?);
    (l[half] == b' ' && a == b).then(|| a.to_vec())
}

/// Inside the project, and nothing of git's.
fn good_path(p: &[u8]) -> Result<String, String> {
    let shown = String::from_utf8_lossy(p).escape_default().to_string();
    let text = std::str::from_utf8(p).map_err(|_| format!("the name {shown} can't be shown"))?;
    if text.is_empty() || text.len() > 4000 || text.starts_with('/') || text.chars().any(|c| c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c)) {
        return Err(format!("the name {shown} can't be used"));
    }
    for part in text.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("{shown} leads out of the project"));
        }
        if runs::is_git_name(part.as_ref()) {
            return Err(format!("{shown} belongs to git itself"));
        }
    }
    Ok(text.to_string())
}

/// Where a new link may lead: further into the project, or up and not past its top.
fn good_link(path: &str, target: &[u8]) -> Result<(), String> {
    let bad = || format!("{} is a link that leads out of the project", path.escape_default());
    let text = std::str::from_utf8(target).map_err(|_| bad())?;
    let mut depth = path.split('/').count() as isize - 1;
    let mut down = false;
    if text.is_empty() || text.starts_with('/') || text.chars().any(char::is_control) {
        return Err(bad());
    }
    for part in text.split('/') {
        match part {
            "" | "." => {}
            // After a name this could step back from wherever that name leads
            ".." if down => return Err(bad()),
            ".." => depth -= 1,
            p if runs::is_git_name(p.as_ref()) => return Err(bad()),
            _ => down = true,
        }
        if depth < 0 {
            return Err(bad());
        }
    }
    Ok(())
}

fn number(b: &[u8]) -> Option<usize> {
    std::str::from_utf8(b).ok().filter(|s| !s.is_empty() && s.len() < 10 && s.bytes().all(|c| c.is_ascii_digit()))?.parse().ok()
}

/// `@@ -1,2 +3,4 @@ ...`: how many lines of each side follow.
fn hunk(l: &[u8]) -> Option<(usize, usize)> {
    let mut w = l.strip_prefix(b"@@ -")?.splitn(4, |b| *b == b' ');
    let count = |r: &[u8]| match r.iter().position(|b| *b == b',') {
        Some(i) => number(&r[..i]).and(number(&r[i + 1..])),
        None => number(r).map(|_| 1),
    };
    let old = count(w.next()?)?;
    let new = count(w.next()?.strip_prefix(b"+")?)?;
    (w.next()? == b"@@").then_some((old, new))
}

const PLAIN: &[u8] = b"100644";
const PROGRAM: &[u8] = b"100755";
const LINK: &[u8] = b"120000";

pub fn read(all: &[u8]) -> Result<Vec<Change>, String> {
    let mut r = Reader { all, at: 0 };
    let mut out: Vec<Change> = Vec::new();
    let mut seen: BTreeMap<String, &'static str> = BTreeMap::new();
    let odd = |r: &Reader, what: &str| {
        let l = r.peek().unwrap_or(b"");
        format!("the changes aren't understood ({what}: {})", String::from_utf8_lossy(&l[..l.len().min(80)]).escape_default())
    };
    while r.peek().is_some() {
        let from = r.at;
        let Some(name) = r.peek().and_then(|l| l.strip_prefix(b"diff --git ")).and_then(heading) else { return Err(odd(&r, "heading")) };
        r.next();
        let path = good_path(&name)?;
        let (mut before, mut after) = (None, None);
        let mut status = "modified";
        if let Some(m) = r.take("old mode ") {
            before = Some(m);
            after = Some(r.take("new mode ").ok_or_else(|| odd(&r, "mode"))?);
        } else if let Some(m) = r.take("new file mode ") {
            (after, status) = (Some(m), "added");
        } else if let Some(m) = r.take("deleted file mode ") {
            (before, status) = (Some(m), "deleted");
        }
        let mut same_content = true;
        if let Some(l) = r.take("index ") {
            same_content = false;
            let mut w = l.split(|b| *b == b' ');
            let sums = w.next().unwrap_or(b"");
            if !sums.iter().all(|b| b.is_ascii_hexdigit() || *b == b'.') {
                return Err(odd(&r, "index"));
            }
            if let Some(m) = w.next() {
                (before, after) = (before.or(Some(m)), after.or(Some(m)));
            }
        }
        for m in [before, after].into_iter().flatten() {
            if ![PLAIN, PROGRAM, LINK].contains(&m) {
                return Err(format!("{} is a repository of its own, or something else that isn't a file", path.escape_default()));
            }
        }
        if status == "modified" && (before.is_none() || after.is_none() || (before == Some(LINK)) != (after == Some(LINK))) {
            return Err(odd(&r, "kind"));
        }
        let (mut added, mut gone, mut binary) = (0, 0, false);
        let mut target: Vec<u8> = Vec::new();
        if r.take("GIT binary patch").is_some() {
            binary = true;
            // The new content and the old, each ending in an empty line
            for _ in 0..2 {
                let l = r.next().ok_or_else(|| odd(&r, "binary"))?;
                if l.strip_prefix(b"literal ").or(l.strip_prefix(b"delta ")).and_then(number).is_none() {
                    return Err(odd(&r, "binary"));
                }
                loop {
                    match r.next() {
                        Some(b"") => break,
                        Some(l) if l.len() > 5 && l.len() < 70 && l.iter().all(u8::is_ascii_graphic) => {}
                        _ => return Err(odd(&r, "binary")),
                    }
                }
            }
        } else if let Some(l) = r.take("--- ") {
            let none = |l: &[u8]| l == b"/dev/null";
            let right = |l: &[u8], side| name_of(l, side).is_some_and(|n| n == name);
            let new = r.take("+++ ").ok_or_else(|| odd(&r, "names"))?;
            let fine = match status {
                "added" => none(l) && right(new, "b/"),
                "deleted" => right(l, "a/") && none(new),
                _ => right(l, "a/") && right(new, "b/"),
            };
            if !fine {
                return Err(odd(&r, "names"));
            }
            let mut any = false;
            while let Some((mut old, mut new)) = r.peek().and_then(hunk) {
                any = true;
                r.next();
                while old > 0 || new > 0 {
                    let l = r.next().ok_or_else(|| odd(&r, "lines"))?;
                    let (o, n) = match l.first() {
                        Some(b' ') => (1, 1),
                        Some(b'-') => (1, 0),
                        Some(b'+') => (0, 1),
                        Some(b'\\') => (0, 0),
                        _ => return Err(odd(&r, "lines")),
                    };
                    if o > old || n > new {
                        return Err(odd(&r, "lines"));
                    }
                    (old, new) = (old - o, new - n);
                    added += usize::from((o, n) == (0, 1));
                    gone += usize::from((o, n) == (1, 0));
                    if (o, n) == (0, 1) && after == Some(LINK) {
                        target.extend_from_slice(&l[1..]);
                    }
                }
                r.take("\\ No newline at end of file");
            }
            if !any {
                return Err(odd(&r, "lines"));
            }
        } else if !same_content && status == "modified" {
            return Err(odd(&r, "content"));
        }
        if after == Some(LINK) {
            if binary || (added != 1 && !same_content) {
                return Err(format!("{} is a link that can't be read", path.escape_default()));
            }
            if !same_content {
                good_link(&path, &target)?;
            }
        }
        // A file may turn into a link or back: then it is taken away once and comes back once
        match seen.insert(path.clone(), status) {
            None => {}
            Some("deleted") if status == "added" => {}
            Some(_) => return Err(format!("{} is in there twice", path.escape_default())),
        }
        let runs = runs::can_run(&path) || (status != "deleted" && (after == Some(LINK) || after == Some(PROGRAM)));
        out.push(Change { path, status, lines: (!binary).then_some((added, gone)), runs, from, to: r.at });
    }
    // A file can't be put below something that is a file or link in the same changes
    for c in out.iter().filter(|c| c.status != "deleted") {
        let mut up = c.path.as_str();
        while let Some((dir, _)) = up.rsplit_once('/') {
            if seen.get(dir).is_some_and(|s| *s != "deleted") {
                return Err(format!("{} lies below something that isn't a folder", c.path.escape_default()));
            }
            up = dir;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &str = "index 0000000000000000000000000000000000000000..1111111111111111111111111111111111111111";

    fn add(path: &str, mode: &str, line: &str) -> String {
        format!("diff --git a/{path} b/{path}\nnew file mode {mode}\n{SUMS}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+{line}\n\\ No newline at end of file\n")
    }

    #[test]
    fn what_git_writes() {
        let p = format!("{}diff --git a/a b.txt b/a b.txt\nindex 1..2 100644\n--- a/a b.txt\t\n+++ b/a b.txt\t\n@@ -1,2 +1,2 @@ fn x\n-one\n+--- a/fake\n two\n\
                         diff --git \"a/caf\\303\\251\" \"b/caf\\303\\251\"\ndeleted file mode 100644\nindex 1..0\n--- \"a/caf\\303\\251\"\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
                         diff --git a/run b/run\nold mode 100644\nnew mode 100755\n\
                         diff --git a/p.png b/p.png\nnew file mode 100644\n{SUMS}\nGIT binary patch\nliteral 3\nKcmZ?wbhEHb\n\nliteral 0\nHcmV?d00001\n\n\
                         diff --git a/e b/e\nnew file mode 100644\n{SUMS}\n", add("src/new.rs", "100644", "x"));
        let c = read(p.as_bytes()).unwrap();
        let short: Vec<_> = c.iter().map(|c| (c.path.as_str(), c.status, c.lines, c.runs)).collect();
        assert_eq!(short, [("src/new.rs", "added", Some((1, 0)), false), ("a b.txt", "modified", Some((1, 1)), false), ("café", "deleted", Some((0, 1)), false),
                           ("run", "modified", Some((0, 0)), true), ("p.png", "added", None, false), ("e", "added", Some((0, 0)), false)]);
        assert_eq!(&p.as_bytes()[c[0].from..c[0].to], add("src/new.rs", "100644", "x").as_bytes());
        assert_eq!(read(b""), Ok(vec![]));
    }

    #[test]
    fn paths_that_lead_elsewhere() {
        for bad in ["../x", "a/../../x", "/etc/passwd", "a//b", "./x", ".git/config", "a/.git/hooks/x", "a/.GIT/x", ".git./x", "git~1/x", "a\tb", "a\u{202e}b", "a/."] {
            assert!(read(add(bad, "100644", "x").as_bytes()).is_err(), "{bad:?}");
        }
        assert!(read(b"diff --git \"a/x\\ny\" \"b/x\\ny\"\nold mode 100644\nnew mode 100755\n").is_err());
    }

    #[test]
    fn links() {
        for ok in ["b", "../b", "./x/y", "../other/z"] {
            let c = read(add("dir/l", "120000", ok).as_bytes()).unwrap();
            assert!(c[0].runs, "a link is always looked at");
        }
        for bad in ["/etc/passwd", "../../x", "../../../home", "x/../../../y", "x/..", "../.git/config", ".GIT", ""] {
            assert!(read(add("dir/l", "120000", bad).as_bytes()).is_err(), "{bad}");
        }
        let two = add("l", "120000", "b") + &add("l/x", "100644", "y");
        assert!(read(two.as_bytes()).is_err(), "through a new link");
        assert!(read(add("sub", "160000", "Subproject commit 1").as_bytes()).is_err(), "a repository of its own");
        assert!(read(add("dev", "020000", "x").as_bytes()).is_err());
    }

    #[test]
    fn nothing_hides_in_what_is_not_understood() {
        let good = add("a", "100644", "x");
        for (from, to) in [("+++ b/a", "+++ b/../../x"), ("+++ b/a", "+++ b/.bashrc"), ("--- /dev/null", "--- a/b"), ("@@ -0,0 +1 @@", "@@ -0,0 +1,2 @@"),
                           ("@@ -0,0 +1 @@", "@@ -0,0 +0,0 @@"), ("b/a\nnew", "b/b\nnew"), ("new file mode 100644\n", "new file mode 100644\nrename from x\nrename to ../y\n"),
                           ("new file mode 100644\n", "similarity index 100%\ncopy from a\ncopy to b\n"), ("index 0", "indax 0")] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good);
            assert!(read(bad.as_bytes()).is_err(), "{to}");
        }
        for extra in ["rubbish\n", "--- a/x\n+++ b/../x\n@@ -1 +1 @@\n-a\n+b\n", "+more\n", "\n"] {
            assert!(read((good.clone() + extra).as_bytes()).is_err(), "{extra}");
            assert!(read((extra.to_string() + &good).as_bytes()).is_err(), "{extra} first");
        }
        assert!(read((good.clone() + &good).as_bytes()).is_err(), "twice");
        for n in 1..good.len() {
            let _ = read(&good.as_bytes()[..n]);
        }
    }
}
