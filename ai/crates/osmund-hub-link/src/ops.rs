//! What a phone asks for, and whether it may. Every check is here, and every answer is built
//! from types with known fields: what they don't name never leaves the computer.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use osmund_ai_core::link::*;
use osmund_ai_core::*;
use serde::Serialize;
use serde_json::{json, Value};

use crate::hub::{self, failed, Result};
use crate::settings::{self, Phone};

/// On everything that makes an AI do something for a phone: it runs in the sandbox, from then on.
const WALLED: &str = "--walled";

fn no(words: &str) -> LinkError {
    LinkError::new(Code::NotAllowed, words)
}
fn bad(words: &str) -> LinkError {
    LinkError::new(Code::BadRequest, words)
}
fn out(v: impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|_| failed("The answer couldn't be written."))
}

/// A word that goes into a command as it is: an id, a provider, a model.
fn plain_word<'a>(s: &'a str, what: &str) -> Result<&'a str> {
    let ok = s.len() <= 120
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:@/+".contains(&b));
    if ok { Ok(s) } else { Err(bad(&format!("That isn't a {what}."))) }
}

fn thread_id(s: &str) -> Result<&str> {
    let ok = !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(s) } else { Err(gone()) }
}

fn gone() -> LinkError {
    LinkError::new(Code::NotFound, "There is no such thread.")
}

/// Which folders a phone sees. Made once per request or watch: looking up a path is slow.
pub struct Sight<'a> {
    may: &'a Permissions,
    roots: Vec<PathBuf>,
    scratch: PathBuf,
    known: HashMap<String, bool>,
}

impl<'a> Sight<'a> {
    pub fn new(may: &'a Permissions) -> Sight<'a> {
        let real = |p: PathBuf| fs::canonicalize(&p).unwrap_or(p);
        Sight {
            may,
            roots: may.projects.iter().filter_map(|p| fs::canonicalize(p).ok()).collect(),
            scratch: real(settings::home().join("AI Threads")),
            known: HashMap::new(),
        }
    }

    /// The real folder, if this phone may use it: links and `..` are followed first, then it
    /// has to be an allowed folder or lie in one.
    fn folder(&self, path: &str) -> Option<PathBuf> {
        let real = fs::canonicalize(path).ok().filter(|p| p.is_dir())?;
        self.roots.iter().any(|r| real.starts_with(r)).then_some(real)
    }

    fn is_scratch(&self, project: &str) -> bool {
        fs::canonicalize(project).is_ok_and(|p| p != self.scratch && p.starts_with(&self.scratch))
    }

    pub fn sees(&mut self, project: &str) -> bool {
        if let Some(k) = self.known.get(project) {
            return *k;
        }
        let yes = self.folder(project).is_some() || (self.may.no_project && self.is_scratch(project));
        self.known.insert(project.into(), yes);
        yes
    }

    /// What a thread may do, by our own three steps.
    fn level(&self, t: &ThreadSummary) -> Level {
        // "settled": its copy was freed, and it gets a new one if it goes on
        let in_folder = !t.sandbox.is_isolated() && t.sandbox_kind != "settled";
        match (in_folder, t.mode == "plan") {
            // Not every AI tool has a read-only mode, so in the folder itself it isn't relied on
            (true, _) => Level::Direct,
            (false, true) => Level::Read,
            (false, false) => Level::Sandbox,
        }
    }
}

pub struct Ask<'a> {
    pub phone: &'a Phone,
    /// The companion's id for it
    pub id: &'a str,
    pub name: &'a str,
    /// This phone's uploads.
    pub uploads: PathBuf,
}

/// A list row or thread, as the contract has it, minus what we don't name.
fn rows(archived: bool) -> Result<Vec<ThreadSummary>> {
    hub::typed(hub::threads(&["list", "--json"], if archived { vec!["--all".into()] } else { vec![] }, None)?)
}

impl Ask<'_> {
    fn may(&self) -> &Permissions {
        &self.phone.permissions
    }

    fn list(&self, archived: bool) -> Result<Vec<ThreadSummary>> {
        let mut sight = Sight::new(self.may());
        Ok(rows(archived)?.into_iter().filter(|t| sight.sees(&t.project)).map(|t| self.ours(t)).collect())
    }

    fn me(&self) -> String {
        format!("phone:{}", self.id)
    }

    /// Which other phone started a thread is not this one's business.
    fn ours(&self, mut t: ThreadSummary) -> ThreadSummary {
        if t.origin != self.me() {
            t.origin.clear();
        }
        t
    }

    /// A thread this phone may see. One it may not see doesn't exist.
    fn thread(&self, id: &str, after: u64) -> Result<Thread> {
        let mut t: Thread = hub::typed(hub::threads(&["show", thread_id(id)?, "--json"], vec![format!("--after={after}")], None)?)?;
        // The command takes part of an id too; we don't
        if t.summary.id != id || !Sight::new(self.may()).sees(&t.summary.project) {
            return Err(gone());
        }
        t.summary = self.ours(t.summary);
        Ok(t)
    }

    fn head(&self, id: &str) -> Result<ThreadSummary> {
        // JSON numbers the command can hold; no thread has so many events
        self.thread(id, i64::MAX as u64).map(|t| t.summary)
    }

    /// A thread this phone may see and make do things.
    fn mine(&self, id: &str) -> Result<ThreadSummary> {
        self.may_change(self.head(id)?)
    }

    fn may_change(&self, t: ThreadSummary) -> Result<ThreadSummary> {
        if Sight::new(self.may()).level(&t) > self.may().level {
            return Err(no("This thread may do more than this phone is allowed to. It can be changed on the computer."));
        }
        if t.needs_user.on && !self.may().answer {
            return Err(no("This thread is waiting for a person, and this phone isn't allowed to answer. Answer it on the computer."));
        }
        Ok(t)
    }

    /// More work on a finished thread this phone asked for is no approval of it.
    fn follow_up(&self, mut t: ThreadSummary) -> ThreadSummary {
        if t.status == "done" && t.origin == self.me() {
            t.needs_user.on = false;
        }
        t
    }

    /// The changes as this phone sees them. Where it can't be shown all of them, it can't apply them.
    fn diff(&self, id: &str) -> Result<Diff> {
        let mut d: Diff = hub::typed(self.verb("diff", id, vec!["--marks".into()])?)?;
        if d.at_desk.is_empty() {
            d.at_desk = hidden(&d).unwrap_or_default();
        }
        Ok(d)
    }

    fn answerer(&self) -> Result<()> {
        if self.may().answer { Ok(()) } else { Err(no("This phone isn't allowed to apply or throw away changes.")) }
    }

    /// Ending a thread takes its sub-threads along, so nothing among them may wait for a person either.
    fn whole_family(&self, id: &str) -> Result<()> {
        self.mine(id)?;
        if self.may().answer {
            return Ok(());
        }
        let all = rows(true)?;
        let mut family = vec![id.to_string()];
        let mut i = 0;
        while i < family.len() {
            for t in all.iter().filter(|t| t.parent == family[i] && !family.contains(&t.id)).collect::<Vec<_>>() {
                if t.needs_user.on {
                    return Err(no("One of its sub-threads is waiting for a person. Answer it on the computer first."));
                }
                family.push(t.id.clone());
            }
            i += 1;
        }
        Ok(())
    }

    fn route(r: &Route) -> Result<Vec<String>> {
        let mut a = Vec::new();
        for (flag, v) in [("provider", &r.provider), ("account", &r.account), ("model", &r.model), ("effort", &r.effort)] {
            if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                a.push(format!("--{flag}={}", plain_word(v, flag)?));
            }
        }
        Ok(a)
    }

    /// The flags for a message: what is attached, and the phone's own id for it.
    fn message(&self, prompt: &str, attachments: &[String], client_id: &str) -> Result<Vec<String>> {
        if prompt.len() > MAX_PROMPT {
            return Err(LinkError::new(Code::TooBig, "That message is too long."));
        }
        if attachments.len() > MAX_ATTACHMENTS {
            return Err(LinkError::new(Code::TooBig, format!("{MAX_ATTACHMENTS} attachments on a message at most.")));
        }
        let mut a = vec!["--prompt=-".to_string(), "--json".into()];
        for id in attachments {
            let dir = self.uploads.join(thread_id(id).map_err(|_| bad("That isn't an upload."))?);
            let file = fs::read_dir(&dir).ok().and_then(|mut d| d.next()).and_then(std::result::Result::ok);
            let Some(file) = file else {
                return Err(LinkError::new(Code::NotFound, "An attachment is gone: attach it again."));
            };
            // `serve` names uploads of selected text with an s
            let flag = if id.starts_with('s') { "selection-file" } else { "attach" };
            a.push(format!("--{flag}={}", file.path().display()));
        }
        if !client_id.is_empty() {
            a.push(format!("--client-id={client_id}"));
        }
        Ok(a)
    }

    fn sent(&self, attachments: &[String]) {
        for id in attachments {
            let _ = fs::remove_dir_all(self.uploads.join(id));
        }
    }

    fn say(&self, verb: &str, m: &MessageReq) -> Result<Value> {
        self.may_change(self.follow_up(self.head(&m.id)?))?;
        let v = hub::threads(&[verb, &m.id, WALLED], self.message(&m.prompt, &m.attachments, &m.client_id)?, Some(&m.prompt))?;
        self.sent(&m.attachments);
        Ok(v)
    }

    fn new_thread(&self, r: &NewReq) -> Result<Value> {
        let level = r.level.unwrap_or_else(|| self.may().level.min(Level::Sandbox));
        if level > self.may().level {
            return Err(no("This phone isn't allowed to start threads that do that much. It can be changed on the computer."));
        }
        let mut a = self.message(&r.prompt, &r.attachments, &r.client_id)?;
        if r.project.is_empty() {
            if !self.may().no_project {
                return Err(no("This phone has to pick one of its projects."));
            }
        } else {
            let dir = Sight::new(self.may()).folder(&r.project).ok_or_else(|| no("This phone isn't allowed in that folder."))?;
            a.push(format!("--project={}", dir.display()));
            a.push("--sandbox".into());
        }
        a.push(format!("--mode={}", if level == Level::Read { "plan" } else { "edit" }));
        a.extend(Self::route(&r.route)?);
        if r.pin {
            a.push("--pin".into());
        }
        for (flag, v) in [("title", &r.title), ("group", &r.group)] {
            if !v.trim().is_empty() {
                a.push(format!("--{flag}={}", one_line(v)));
            }
        }
        if !r.tier.is_empty() {
            a.push(format!("--tier={}", plain_word(&r.tier, "size")?));
        }
        a.push(format!("--origin={}", self.me()));
        let v = hub::threads(&["new", WALLED], a, Some(&r.prompt))?;
        self.sent(&r.attachments);
        Ok(v)
    }

    fn rules(&self, scope: &str, target: &str, set: Option<&str>) -> Result<Value> {
        let writing = set.is_some();
        if set.is_some_and(|t| t.len() > MAX_RULE) {
            return Err(LinkError::new(Code::TooBig, "Rules can be 16 KB at most."));
        }
        if writing && scope != "thread" {
            return Err(no("Rules for everything and for groups are set on the computer."));
        }
        let mut a = match scope {
            "global" => vec!["--global".to_string()],
            "group" => {
                if !self.list(true)?.iter().any(|t| t.group == target) {
                    return Err(LinkError::new(Code::NotFound, "There is no such group."));
                }
                vec![format!("--group={}", one_line(target))]
            }
            "thread" => {
                let t = self.head(target)?;
                if writing {
                    if t.origin != self.me() {
                        return Err(no("This phone can set rules for threads it started itself. Others are set on the computer."));
                    }
                    self.may_change(self.follow_up(t))?;
                }
                vec![target.to_string()]
            }
            _ => return Err(bad("Rules are for a thread, a group or everything.")),
        };
        if writing {
            a.push("--set=-".into());
            a.push(WALLED.into());
        }
        out(hub::typed::<Vec<Rule>>(hub::threads(&["rules", "--json"], a, set)?)?)
    }

    fn verb(&self, verb: &str, id: &str, more: Vec<String>) -> Result<Value> {
        hub::threads(&[verb, id, "--json"], more, None)
    }

    /// Everything with one JSON answer. Watching and files are in `serve`.
    pub fn answer(&self, req: &Request) -> Result<Value> {
        match req {
            Request::Hello => out(Hello {
                desktop: computer_name(),
                version: VERSION,
                device: self.name.into(),
                permissions: self.may().clone(),
                max_attachment: MAX_ATTACHMENT,
                max_attachments: MAX_ATTACHMENTS,
                now: auth::now(),
            }),
            Request::List { archived } => out(self.list(*archived)?),
            Request::Show { id, after } => out(self.thread(id, *after)?),
            Request::New(r) => self.new_thread(r),
            Request::Send(m) => self.say("send", m),
            Request::Queue(m) => self.say("queue", m),
            Request::Steer(m) => self.say("steer", m),
            Request::Delegate(r) => {
                self.mine(&r.id)?;
                let mut a = self.message(&r.prompt, &r.attachments, &r.client_id)?;
                a.extend(Self::route(&r.route)?);
                if !r.title.trim().is_empty() {
                    a.push(format!("--title={}", one_line(&r.title)));
                }
                if !r.tier.is_empty() {
                    a.push(format!("--tier={}", plain_word(&r.tier, "size")?));
                }
                a.push(format!("--origin={}", self.me()));
                let v = hub::threads(&["delegate", &r.id, WALLED], a, Some(&r.prompt))?;
                self.sent(&r.attachments);
                Ok(v)
            }
            Request::Switch { id, route } => {
                self.mine(id)?;
                let mut a = Self::route(route)?;
                a.push(WALLED.into());
                self.verb("switch", id, a)
            }
            Request::Cancel { id, children } => {
                // Stopping is always allowed for a thread you can see
                self.head(id)?;
                self.verb("cancel", id, if *children { vec![] } else { vec!["--no-children".into()] })
            }
            Request::Retry { id } => {
                self.mine(id)?;
                self.verb("retry", id, vec![WALLED.into()])
            }
            Request::Settle { id, force } => {
                if *force {
                    self.answerer()?;
                }
                self.whole_family(id)?;
                self.verb("settle", id, if *force { vec!["--force".into()] } else { vec![] })
            }
            Request::Archive { id, on } => {
                self.head(id)?;
                self.verb(if *on { "archive" } else { "unarchive" }, id, vec![])
            }
            Request::Delete { id } => {
                self.whole_family(id)?;
                self.verb("delete", id, vec![])
            }
            Request::Group { id, name } => {
                // A group brings its rules with it
                self.mine(id)?;
                self.verb("group", id, vec!["--".into(), one_line(name)])
            }
            Request::Rename { id, title } => {
                self.head(id)?;
                self.verb("rename", id, vec![format!("--origin={}", self.me()), "--".into(), one_line(title)])
            }
            Request::Diff { id } => {
                self.head(id)?;
                out(self.diff(id)?)
            }
            Request::Apply { id, seen } => {
                self.answerer()?;
                self.mine(id)?;
                // What this phone was shown, once more: the id stands for exactly these changes, and the hub compares it again
                let d = self.diff(id)?;
                if seen.is_empty() || *seen != d.id {
                    return Err(failed("These aren't the changes you looked at. Look again, then apply."));
                }
                if !d.at_desk.is_empty() {
                    return Err(no(&d.at_desk));
                }
                self.verb("apply", id, vec![WALLED.into(), format!("--seen={}", plain_word(seen, "diff")?)])
            }
            Request::Discard { id } => {
                self.answerer()?;
                self.mine(id)?;
                self.verb("discard", id, vec![WALLED.into()])
            }
            Request::Groups => self.groups(),
            Request::Projects => out(
                self.may()
                    .projects
                    .iter()
                    .filter(|p| Path::new(p).is_dir())
                    .map(|p| Project { path: p.clone(), name: project_name(p).into() })
                    .collect::<Vec<_>>(),
            ),
            Request::Providers => out(hub::typed::<Vec<ProviderChoice>>(hub::threads(&["providers", WALLED, "--json"], vec![], None)?)?),
            Request::Models => out(hub::typed::<Vec<ModelChoice>>(hub::threads(&["models", WALLED, "--json"], vec![], None)?)?),
            Request::Accounts => {
                out(hub::typed::<Vec<Account>>(hub::json(&hub::ai(), &["accounts".into(), "--json".into()], None)?)?)
            }
            Request::Usage => Ok(usage_rows(&hub::json(&hub::usage(), &["--json".into(), "--paid".into()], None)?)),
            Request::RulesGet { scope, target } => self.rules(scope, target, None),
            Request::RulesSet { scope, target, text } => self.rules(scope, target, Some(text)),
            Request::Watch { .. } | Request::Attach(_) | Request::Attachment { .. } => Err(bad("Not asked that way.")),
        }
    }

    /// The groups with threads this phone sees, counting only those.
    fn groups(&self) -> Result<Value> {
        let mine = self.list(false)?;
        let all = hub::threads(&["groups", "--json"], vec![], None)?;
        let mut kept = Vec::new();
        for g in all.as_array().into_iter().flatten() {
            let name = g.get("name").and_then(Value::as_str).unwrap_or("");
            let ts: Vec<&ThreadSummary> = mine.iter().filter(|t| t.group == name).collect();
            if ts.is_empty() {
                continue;
            }
            let n = |s: &str| ts.iter().filter(|t| t.state == s).count();
            let ids: Vec<&str> = ts.iter().map(|t| t.id.as_str()).collect();
            kept.push(json!({"name": name, "threads": ids, "running": n("running"), "waiting": n("waiting"),
                             "failed": n("failed"), "done": n("done")}));
        }
        Ok(Value::Array(kept))
    }

    /// An attachment's description and its bytes.
    pub fn attachment(&self, id: &str, attachment: &str) -> Result<(Value, Vec<u8>)> {
        self.head(id)?;
        let all: Vec<Attachment> = hub::typed(self.verb("attachments", id, vec![])?)?;
        let none = || LinkError::new(Code::NotFound, "There is no such attachment.");
        let a = all.into_iter().find(|a| a.id == attachment).ok_or_else(none)?;
        let args = ["threads", "attachment", id, &a.id, "--out=-"].map(String::from);
        let (ok, bytes) = hub::run(&hub::ai(), &args, None)?;
        if !ok || bytes.len() as u64 != a.size {
            return Err(none());
        }
        let mut v = out(a)?;
        v["sha256"] = auth::sha256_hex(&bytes).into();
        Ok((v, bytes))
    }
}

/// Why a phone doesn't show all of these changes.
fn hidden(d: &Diff) -> Option<String> {
    let at = "so they can be applied at the computer only.";
    if d.truncated {
        return Some(format!("There are too many changes to show here, {at}"));
    }
    for f in &d.files {
        let mut v = json!([f.path, f.patch]);
        crate::guard::blank_secrets(&mut v);
        if v != json!([f.path, f.patch]) {
            return Some(format!("{} has something that looks like a key, which isn't shown on a phone. The changes aren't all here, {at}", f.path));
        }
        // What a screen leaves out, turns round or shows as something else
        let odd = |c: char| (c.is_control() && !matches!(c, '\n' | '\t' | '\r')) || matches!(c, '\u{fffd}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
        if f.patch.contains(odd) || f.patch.replace("\r\n", "\n").contains('\r') {
            return Some(format!("{} has characters that a screen doesn't show as they are, {at}", f.path));
        }
    }
    None
}

/// Words for a title or a group: one line, nothing that isn't text.
fn one_line(s: &str) -> String {
    let words: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

fn computer_name() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Usage has free notes, paths and token tables in it. These fields and no others.
fn usage_rows(v: &Value) -> Value {
    const KEEP: [&str; 15] = [
        "id", "label", "short", "kind", "paid", "unlimited", "available", "signed_in", "level", "remaining_pct", "resets_in",
        "resets_at", "exact", "tightest", "plan_label",
    ];
    let pick = |r: &Value, keys: &[&str]| -> Value {
        keys.iter().filter_map(|k| r.get(*k).map(|v| (k.to_string(), v.clone()))).collect::<serde_json::Map<_, _>>().into()
    };
    let rows = v.get("providers").and_then(Value::as_array).into_iter().flatten().map(|r| {
        let mut row = pick(r, &KEEP);
        for (k, keys) in [("account", &["id", "label", "default"][..]), ("rate_limited", &["until", "reason", "resets_in"][..])] {
            if let Some(x) = r.get(k).filter(|x| x.is_object()) {
                row[k] = pick(x, keys);
            }
        }
        row
    });
    json!({ "providers": rows.collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_go_into_a_command() {
        for ok in ["claude-sub", "claude@work", "qwen3:8b", "hf.co/org/Repo-GGUF:Q4_K_M"] {
            assert!(plain_word(ok, "x").is_ok(), "{ok}");
        }
        for no in ["", "-x", "--direct", "a b", "a\nb", "$(id)", "a;b", "../x"] {
            assert!(plain_word(no, "x").is_err(), "{no}");
        }
        for no in ["", "-x", "../x", "a/b", "a.b", "a b", "é"] {
            assert!(thread_id(no).is_err(), "{no}");
        }
        assert_eq!(one_line("  a\n\x1b[2J b\t"), "a [2J b");
    }

    #[test]
    fn usage_keeps_known_fields_only() {
        let v = json!({"signin_fp": [1], "providers": [{"id": "claude-sub", "remaining_pct": 5, "notes": ["/home/me/x"],
            "account": {"id": "claude", "label": "Work", "dir": "/secret"}, "rate_limited": null}]});
        assert_eq!(
            usage_rows(&v),
            json!({"providers": [{"id": "claude-sub", "remaining_pct": 5, "account": {"id": "claude", "label": "Work"}}]})
        );
    }

    #[test]
    fn folders() {
        let t = std::env::temp_dir().join(format!("hub-link-sight-{}", std::process::id()));
        fs::create_dir_all(t.join("shop/src")).unwrap();
        fs::create_dir_all(t.join("shop-secret")).unwrap();
        std::os::unix::fs::symlink(t.join("shop-secret"), t.join("shop/way-out")).unwrap();
        let p = |s: &str| t.join(s).display().to_string();
        let may = Permissions { projects: vec![p("shop")], ..Default::default() };
        let mut s = Sight::new(&may);
        for (path, yes) in [("shop", true), ("shop/src", true), ("shop/", true), ("shop/src/..", true), ("shop-secret", false),
                            ("shop/../shop-secret", false), ("shop/way-out", false), ("shop/none", false), ("", false)] {
            assert_eq!(s.sees(&p(path)), yes, "{path}");
        }
        assert!(!s.sees("") && !s.sees("/") && !s.sees("shop"));
        fs::remove_dir_all(t).unwrap();
    }
}
