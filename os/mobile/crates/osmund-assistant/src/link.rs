//! "My computer": the AI Hub of the desktop, over `osmund-hub-link` (ai/docs/HUB-LINK.md). Its threads live and
//! work there; this keeps a small copy to read while it is off, and a list of messages that wait for it. Each
//! message has an id of its own, so one that was cut off on the way is never done twice.

use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use osmund_ai_core::link::{
    Client, Code, Cursor, DelegateReq, Hello, LinkError, MessageReq, NewReq, PairLink, Pairer,
    Pairing, Project, Request, WatchItem, DEFAULT_PORT,
};
use osmund_ai_core::{Attachment, Event, EventKind, ProviderChoice, Route, Thread, ThreadSummary};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::keep::{chance, folder, gone, seconds, stamp, state_of, title_of, Way};
use crate::page;
use crate::run::{run, Stops};
use crate::service::Service;
use crate::store::{replace, replace_bytes, Places};
use crate::threads::{names_of, tell_ways, way_from};
use crate::{one_line, said, Problem, Result};

/// Threads whose messages are kept to read, and how many messages of each
const THREADS: usize = 20;
const EVENTS: usize = 300;

/// A message that has not reached the computer yet.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Wait {
    /// Its own id, the same however often it is sent
    client_id: String,
    /// new, send, queue or sub
    what: String,
    /// The thread it is for, or `wait-...` for one that doesn't exist yet
    id: String,
    prompt: String,
    way: Way,
    group: String,
    project: String,
    files: Vec<Attachment>,
    at: i64,
    /// The computer said no, and why
    refused: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    name: String,
    list: Vec<ThreadSummary>,
    threads: Vec<Thread>,
    waits: Vec<Wait>,
    seen: i64,
}

pub struct Link {
    client: Option<Client>,
    at: PathBuf,
    keep: bool,
    /// none (not paired), on, away, off (switched off for this phone on the computer), or out (the computer no
    /// longer knows this phone)
    state: &'static str,
    note: String,
    hello: Option<Hello>,
    kept: Kept,
    providers: Vec<ProviderChoice>,
    projects: Vec<Project>,
    cursor: Cursor,
    working: bool,
    /// Try again now
    poke: bool,
    sending: String,
    /// Halfway through pairing: the computer is known, its owner's password is still to be typed
    pairer: Option<Pairer>,
    /// The changes the page is looking at. Only in memory
    pub looked: crate::changes::Looked,
}

/// Said by the computer until its owner has let this phone in
const OFF: &str = "AI Hub is switched off for this phone. On your computer, open Phone companion and switch it on";

fn pairing_file(p: &Places) -> PathBuf {
    p.config.join("hub-link.json")
}

impl Link {
    pub fn load(p: &Places) -> Self {
        let client = Pairing::load(&pairing_file(p))
            .ok()
            .and_then(|k| Client::new(k).ok());
        let at = p.data.join("ai-computer");
        let kept: Kept = fs::read(at.join("cache.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        Self {
            state: if client.is_some() { "away" } else { "none" },
            keep: crate::keep::Choices::load(p).keep,
            kept,
            client,
            at,
            note: String::new(),
            hello: None,
            providers: Vec::new(),
            projects: Vec::new(),
            cursor: Cursor::new(),
            working: false,
            poke: false,
            sending: String::new(),
            pairer: None,
            looked: crate::changes::Looked::default(),
        }
    }

    fn save(&mut self) {
        // The newest that were read, and only their last messages
        self.kept
            .threads
            .sort_by(|a, b| b.summary.updated_at.cmp(&a.summary.updated_at));
        self.kept.threads.truncate(THREADS);
        for t in &mut self.kept.threads {
            let n = t.events.len().saturating_sub(EVENTS);
            t.events.drain(..n);
        }
        if self.keep {
            let _ = replace(
                &self.at.join("cache.json"),
                &serde_json::to_string(&self.kept).unwrap_or_default(),
            );
        } else {
            let _ = fs::remove_file(self.at.join("cache.json"));
        }
    }

    pub fn set_keep(&mut self, on: bool) {
        self.keep = on;
        if self.client.is_some() {
            self.save();
        }
    }

    pub fn picture(&self) -> Value {
        json!({"state": self.state, "name": self.kept.name, "seen": self.kept.seen, "note": self.note, "waits": self.kept.waits.iter().filter(|w| w.refused.is_empty()).count(),
            "no_project": self.hello.as_ref().is_none_or(|h| h.permissions.no_project), "answer": self.hello.as_ref().is_none_or(|h| h.permissions.answer), "level": self.hello.as_ref().map(|h| h.permissions.level.as_str())})
    }

    /// The threads there, and the ones that wait to begin.
    pub fn summaries(&self) -> Vec<ThreadSummary> {
        let mut out: Vec<ThreadSummary> = self
            .kept
            .waits
            .iter()
            .filter(|w| w.id.starts_with("wait-"))
            .map(summary_of)
            .collect();
        out.extend(self.kept.list.iter().cloned().map(|mut s| {
            s.queued += self.kept.waits.iter().filter(|w| w.id == s.id).count() as u64;
            s
        }));
        out
    }

    pub fn last_text(&self, id: &str) -> String {
        if let Some(w) = self.kept.waits.iter().find(|w| w.id == id) {
            return one_line(&w.prompt, 120);
        }
        self.kept
            .list
            .iter()
            .find(|t| t.id == id)
            .map_or(String::new(), |t| {
                one_line(&crate::blocks::plain(&t.last_text), 120)
            })
    }

    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.kept.threads.iter().find(|t| t.summary.id == id)
    }

    pub fn head(&self, id: &str) -> Value {
        let known = self
            .kept
            .list
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .or_else(|| self.kept.waits.iter().find(|w| w.id == id).map(summary_of));
        let Some(s) = known.or_else(|| self.thread(id).map(|t| t.summary.clone())) else {
            return json!({"e": "head", "id": ""});
        };
        let name = |id: &str| {
            self.kept
                .list
                .iter()
                .find(|t| t.id == id)
                .map(|t| json!({"id": t.id, "title": t.display_title(), "state": t.state}))
        };
        let kids: Vec<Value> = self
            .kept
            .list
            .iter()
            .filter(|t| t.parent == id)
            .filter_map(|t| name(&t.id))
            .collect();
        let rules: Vec<Value> = self
            .thread(id)
            .map(|t| t.rules.iter().map(|r| json!({"scope": r.scope, "target": r.target, "text": r.text, "own": r.scope == "thread" && r.target == id})).collect())
            .unwrap_or_default();
        let working = matches!(
            s.status.as_str(),
            "queued" | "preparing" | "starting" | "running" | "handing_off"
        );
        json!({"e": "head", "id": id, "place": "computer", "title": s.display_title(), "state": s.state, "status": s.status, "said": s.state_label(), "sign": if working { "Working on your computer" } else { "" },
            "way": {"provider": s.provider, "account": s.account, "model": s.model, "effort": s.effort}, "way_label": s.provider_label, "model_label": self.model_label(&s.model),
            "local": self.is_local(&s.provider), "group": s.group, "parent": name(&s.parent), "kids": kids, "rules": rules, "tokens": s.tokens.label(), "archived": s.archived, "kept": true,
            "active": working, "project": osmund_ai_core::project_name(&s.project), "mode": s.mode, "blocked": self.blocked(&s), "ours": self.ours(&s), "changes": s.needs_user.on && s.sandbox.is_isolated() && !working, "needs": s.needs_user.reason, "loaded": self.thread(id).is_some(), "can_again": !working, "old": self.state != "on"})
    }

    /// The computer, when it is there
    pub fn client_on(&self) -> Option<Client> {
        self.client.clone().filter(|_| self.state == "on")
    }
    /// Its owner lets this phone apply and throw away. Not known is no
    pub fn may_answer(&self) -> bool {
        self.hello.as_ref().is_some_and(|h| h.permissions.answer)
    }
    pub fn changes_picture(&self) -> Value {
        let project = self
            .kept
            .list
            .iter()
            .find(|t| t.id == self.looked.thread)
            .map_or("", |t| &t.project);
        self.looked
            .picture(self.may_answer(), &crate::changes::project_of(project))
    }

    /// This phone started it: then it may go on with it, and give it rules
    fn ours(&self, s: &ThreadSummary) -> bool {
        self.client
            .as_ref()
            .is_some_and(|c| s.origin == format!("phone:{}", c.pairing().device))
    }

    /// Why nothing can be written in a thread from here: it waits for a yes that this phone may not give. One that
    /// this phone started and that is done can go on all the same; only its changes wait for the desk
    fn blocked(&self, s: &ThreadSummary) -> String {
        let may = self.hello.as_ref().is_none_or(|h| h.permissions.answer);
        let ours = self.ours(s);
        if may || !s.needs_user.on || (ours && s.status == "done") {
            return String::new();
        }
        let why = one_line(&s.needs_user.reason, 120);
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(": {why}")
        };
        format!("This thread waits for you at your computer{why}")
    }

    /// What the computer calls a model, as long as it has said so
    pub fn model_label(&self, model: &str) -> String {
        if model.is_empty() {
            return "Auto".into();
        }
        let named = self
            .providers
            .iter()
            .flat_map(|p| &p.models)
            .find(|m| m.id == model && !m.label.is_empty());
        named.map_or_else(|| crate::ways::model_label(model), |m| m.label.clone())
    }

    fn is_local(&self, provider: &str) -> bool {
        self.providers
            .iter()
            .any(|p| p.provider == provider && p.is_local())
    }

    pub fn rows(&self, id: &str) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(t) = self.thread(id) {
            // What the hub does on the way is for its own screen: here is what was said
            for e in &t.events {
                if e.kind != EventKind::Tool {
                    out.extend(page::rows(e, &self.at.join("files")));
                }
            }
        }
        for w in self.kept.waits.iter().filter(|w| w.id == id) {
            let files = page::files(
                &json!({"attachments": w.files}),
                &self.at.join(&w.client_id),
            );
            out.extend(page::mine(
                &w.prompt,
                files,
                w.refused.is_empty(),
                &w.client_id,
            ));
            if !w.refused.is_empty() {
                out.push(json!({"k": "wrong", "text": w.refused, "fix": "none", "wait": w.client_id, "seq": 0}));
            }
        }
        out
    }

    pub fn projects(&self) -> Value {
        json!(self.projects)
    }

    /// The computer's own providers and accounts, in the shape of [`crate::ways::list`].
    pub fn ways(&self) -> Value {
        let mut out = vec![
            json!({"id": "auto", "provider": "", "account": "", "label": "Auto", "local": false, "ready": true, "why": "Your computer chooses, by the job and what is left of each plan",
            "fix": "", "used": null, "again": null, "models": [{"id": "", "label": "Auto", "note": ""}], "efforts": []}),
        ];
        for p in &self.providers {
            let mut models: Vec<Value> = p.models.iter().map(|m| json!({"id": m.id, "label": if m.label.is_empty() { &m.id } else { &m.label }, "note": "", "efforts": m.efforts})).collect();
            if models.is_empty() {
                models.push(json!({"id": "", "label": if p.model.is_empty() { "Its own choice" } else { &p.model }, "note": ""}));
            }
            let efforts: Vec<Value> = p.models.first().map_or_else(Vec::new, |m| {
                m.efforts
                    .iter()
                    .map(|e| json!({"id": e, "name": crate::ways::EFFORTS.iter().find(|x| x.0 == e).map_or(e.as_str(), |x| x.1)}))
                    .collect()
            });
            out.push(json!({"id": p.id, "provider": p.provider, "account": p.account, "label": p.label, "local": p.is_local(), "ready": p.ready,
                "why": if p.why.is_empty() { &p.plan } else { &p.why }, "fix": "", "used": p.remaining_pct.map(|r| 100.0 - r), "again": osmund_ai_core::parse_ts(&p.resets_at), "models": models, "efforts": efforts}));
        }
        json!(out)
    }

    /// One event that the computer told of. New ones only: a watch that begins again repeats some.
    fn heard(&mut self, id: &str, e: Event) {
        if let Some(t) = self.kept.threads.iter_mut().find(|t| t.summary.id == id) {
            match t.events.iter_mut().find(|x| x.seq == e.seq) {
                Some(x) => *x = e,
                None => {
                    t.events.push(e);
                    t.events.sort_by_key(|e| e.seq);
                }
            }
        }
    }
}

fn summary_of(w: &Wait) -> ThreadSummary {
    let status = if w.refused.is_empty() {
        "queued"
    } else {
        "failed"
    };
    ThreadSummary {
        id: w.id.clone(),
        title: title_of(&w.prompt),
        group: w.group.clone(),
        project: w.project.clone(),
        provider: w.way.provider.clone(),
        account: w.way.account.clone(),
        model: w.way.model.clone(),
        status: status.into(),
        state: state_of(status).into(),
        updated_at: stamp(w.at),
        ..ThreadSummary::default()
    }
}

fn route(w: &Way) -> Route {
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
    Route {
        provider: some(&w.provider),
        account: some(&w.account),
        model: some(&w.model),
        effort: some(&w.effort),
    }
}

// ---- Staying in touch

/// Keeps the line to the computer while someone is looking, something waits, or a thread there is at work.
pub fn keep_up(svc: &Arc<Service>) {
    {
        let mut i = svc.ai.lock();
        i.link.poke = true;
        if i.link.client.is_none() || i.link.working || i.link.state == "out" {
            return;
        }
        i.link.working = true;
    }
    let svc = svc.clone();
    thread::spawn(move || {
        let mut pause = 2;
        loop {
            let Some(client) = svc.ai.lock().link.client.clone() else {
                break;
            };
            let began = Instant::now();
            let e = stay(&svc, &client);
            {
                let mut i = svc.ai.lock();
                let out = matches!(
                    e.as_ref().map(|e| e.code),
                    Some(Code::Unpaired | Code::Revoked)
                );
                if i.link.client.is_some() {
                    let off = e.as_ref().is_some_and(|e| e.message == OFF);
                    i.link.state = if out {
                        "out"
                    } else if off {
                        "off"
                    } else {
                        "away"
                    };
                    i.link.note = match &e {
                        Some(e) if !out && e.code != Code::Offline => e.message.clone(),
                        _ => String::new(),
                    };
                }
                i.link.save();
                i.tell_list();
                i.tell_head();
                if out || e.is_none() || !wanted(&i) {
                    i.link.working = false;
                    if e.is_none() && i.link.state == "away" {
                        // Nobody is looking: it was let go, not lost
                        i.link.poke = false;
                    }
                    return;
                }
                i.link.poke = false;
            }
            if began.elapsed() > Duration::from_secs(60) {
                pause = 2;
            }
            for _ in 0..pause * 5 {
                thread::sleep(Duration::from_millis(200));
                if svc.ai.lock().link.poke {
                    break;
                }
            }
            pause = (pause * 2).min(60);
        }
        svc.ai.lock().link.working = false;
    });
}

fn wanted(i: &crate::threads::Inner) -> bool {
    i.watched()
        || i.link.kept.waits.iter().any(|w| w.refused.is_empty())
        || i.link.kept.list.iter().any(|t| t.state == "running")
}

/// Takes over a list of threads from the computer, and says which of the person's are ready to be read.
fn listed(svc: &Service, list: Vec<ThreadSummary>) {
    let mut i = svc.ai.lock();
    let was = std::mem::replace(&mut i.link.kept.list, list);
    let locked = svc.is_locked();
    let done: Vec<(String, String)> = i
        .link
        .kept
        .list
        .iter()
        .filter(|t| t.parent.is_empty() && matches!(t.state.as_str(), "done" | "failed"))
        .filter(|t| was.iter().any(|w| w.id == t.id && w.state == "running"))
        .map(|t| (t.id.clone(), t.display_title().to_string()))
        .collect();
    for (id, title) in done {
        if !(i.looking && i.view.computer && i.view.id == id && !locked) {
            i.ready = Some((id, title, true));
        }
    }
    i.link.kept.seen = seconds();
    // Copies of threads that are gone there go here too
    let link = &mut i.link;
    link.kept
        .threads
        .retain(|t| link.kept.list.iter().any(|l| l.id == t.summary.id));
    let open = i.view.id.clone();
    i.tell_list();
    i.sync_computer(&open);
}

/// Connects, sends what waits, and then listens. Gives why it ended, or nothing when there was no more need.
fn stay(svc: &Arc<Service>, c: &Client) -> Option<LinkError> {
    let go = || -> std::result::Result<(), LinkError> {
        let hello = c.hello().map_err(|e| {
            if e.code == Code::NotAllowed {
                LinkError::new(Code::NotAllowed, OFF)
            } else {
                e
            }
        })?;
        let list = c.list(false)?;
        {
            let mut i = svc.ai.lock();
            i.link.state = "on";
            i.link.note.clear();
            i.link.kept.name = one_line(&hello.desktop, 60);
            i.link.hello = Some(hello);
        }
        listed(svc, list);
        // Asking every AI tool what it has can take a while
        let (s2, c2) = (svc.clone(), c.clone());
        thread::spawn(move || {
            let (p, j) = (c2.providers(), c2.projects());
            let mut i = s2.ai.lock();
            if let Ok(p) = p {
                i.link.providers = p;
            }
            if let Ok(j) = j {
                i.link.projects = j;
            }
            tell_ways(&s2, &mut i);
            i.tell_head();
        });
        let open = {
            let i = svc.ai.lock();
            i.view.id.clone()
        };
        flush(svc, c)?;
        if !open.is_empty() && svc.ai.lock().view.computer {
            get(svc, c, &open)?;
        }
        let cursor = Some(svc.ai.lock().link.cursor.clone()).filter(|c| !c.is_empty());
        let mut watch = c.watch(cursor)?;
        // Many events come at once: the list is asked for once they pause
        let stop = watch.stopper().ok();
        let dirty = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        helper(svc, c, &dirty, &over, stop);
        let r = loop {
            match watch.next() {
                Some(Ok(WatchItem::Event(l))) => {
                    let mut i = svc.ai.lock();
                    i.link.heard(&l.thread_id, l.event);
                    i.link.cursor.clone_from(watch.cursor());
                    let id = l.thread_id.clone();
                    i.sync_computer(&id);
                    dirty.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                Some(Ok(_)) => {
                    svc.ai.lock().link.cursor.clone_from(watch.cursor());
                }
                Some(Err(e)) => break Err(e),
                None => break Ok(()),
            }
        };
        let let_go = over.swap(true, std::sync::atomic::Ordering::SeqCst);
        if let_go {
            Ok(())
        } else {
            r
        }
    };
    go().err()
}

/// Beside the watch: sends what comes to wait, asks for the list after changes, and lets go when nobody needs it.
fn helper(
    svc: &Arc<Service>,
    c: &Client,
    dirty: &Arc<std::sync::atomic::AtomicBool>,
    over: &Arc<std::sync::atomic::AtomicBool>,
    stop: Option<impl FnOnce() + Send + 'static>,
) {
    use std::sync::atomic::Ordering::SeqCst;
    let (svc, c, dirty, over) = (svc.clone(), c.clone(), dirty.clone(), over.clone());
    thread::spawn(move || {
        let mut idle = Instant::now();
        while !over.load(SeqCst) {
            thread::sleep(Duration::from_millis(250));
            let (need, waits) = {
                let i = svc.ai.lock();
                (
                    wanted(&i) && i.link.client.is_some(),
                    i.link.kept.waits.iter().any(|w| w.refused.is_empty()),
                )
            };
            if need {
                idle = Instant::now();
            } else if idle.elapsed() > Duration::from_secs(20)
                || svc.ai.lock().link.client.is_none()
            {
                over.store(true, SeqCst);
                break;
            }
            if waits && flush(&svc, &c).is_err() {
                break;
            }
            if dirty.swap(false, SeqCst) {
                let Ok(list) = c.list(false) else { break };
                listed(&svc, list);
                svc.retell();
            }
        }
        // The watch ends with this, one way or the other
        if let Some(stop) = stop {
            stop();
        }
    });
}

/// Sends what waits, oldest first. Only a computer that can't be reached leaves it waiting.
fn flush(svc: &Arc<Service>, c: &Client) -> std::result::Result<(), LinkError> {
    loop {
        let (w, at) = {
            let mut i = svc.ai.lock();
            let l = &mut i.link;
            // Two of these never send at the same time
            if !l.sending.is_empty() {
                return Ok(());
            }
            let Some(w) = l.kept.waits.iter().find(|w| w.refused.is_empty()).cloned() else {
                return Ok(());
            };
            l.sending.clone_from(&w.client_id);
            (w, l.at.clone())
        };
        let r = send(c, &w, &at);
        let mut i = svc.ai.lock();
        i.link.sending.clear();
        match r {
            Err(e)
                if matches!(
                    e.code,
                    Code::Offline | Code::Limited | Code::Unpaired | Code::Revoked
                ) =>
            {
                return Err(e)
            }
            Err(e) => {
                if let Some(x) = i
                    .link
                    .kept
                    .waits
                    .iter_mut()
                    .find(|x| x.client_id == w.client_id)
                {
                    x.refused = e.message;
                }
                i.link.save();
                i.tell_list();
                i.sync_computer(&w.id);
            }
            Ok(new) => {
                i.link.kept.waits.retain(|x| x.client_id != w.client_id);
                for x in &mut i.link.kept.waits {
                    if x.id == w.id {
                        x.id.clone_from(&new);
                    }
                }
                i.link.save();
                let _ = gone(&at.join(&w.client_id));
                let open = i.view.computer && i.view.id == w.id;
                if open && w.what != "sub" {
                    i.view.id.clone_from(&new);
                }
                drop(i);
                let list = c.list(false)?;
                listed(svc, list);
                if open {
                    get(svc, c, if w.what == "sub" { &w.id } else { &new })?;
                }
            }
        }
    }
}

fn send(c: &Client, w: &Wait, at: &Path) -> std::result::Result<String, LinkError> {
    let mut attachments = Vec::new();
    for f in &w.files {
        let bytes = if f.kind == "text" {
            f.text.clone().into_bytes()
        } else {
            fs::read(at.join(&w.client_id).join(&f.id)).map_err(|_| {
                LinkError::new(
                    Code::Failed,
                    format!("\u{201c}{}\u{201d} is gone from this phone", f.name),
                )
            })?
        };
        attachments.push(c.attach(&f.name, &f.kind, &bytes)?);
    }
    let message = MessageReq {
        id: w.id.clone(),
        prompt: w.prompt.clone(),
        attachments: attachments.clone(),
        client_id: w.client_id.clone(),
    };
    match w.what.as_str() {
        "new" => c
            .new_thread(NewReq {
                prompt: w.prompt.clone(),
                project: w.project.clone(),
                group: w.group.clone(),
                route: route(&w.way),
                attachments,
                client_id: w.client_id.clone(),
                ..NewReq::default()
            })
            .map(|n| n.id),
        "sub" => c
            .delegate(DelegateReq {
                id: w.id.clone(),
                prompt: w.prompt.clone(),
                route: route(&w.way),
                attachments,
                client_id: w.client_id.clone(),
                ..DelegateReq::default()
            })
            .map(|n| n.id),
        // Sent when the thread is free, which may be now
        _ => c.call(&Request::Queue(message)).map(|_| w.id.clone()),
    }
}

fn get(svc: &Service, c: &Client, id: &str) -> std::result::Result<(), LinkError> {
    if id.starts_with("wait-") {
        return Ok(());
    }
    let t = c.show(id, 0)?;
    let mut i = svc.ai.lock();
    i.link.kept.threads.retain(|x| x.summary.id != id);
    i.link.kept.threads.push(t);
    i.link.save();
    i.sync_computer(id);
    Ok(())
}

/// How a thread and the list are after something was done there.
pub fn refresh(svc: &Service, c: &Client, id: &str) {
    if let Ok(list) = c.list(false) {
        listed(svc, list);
    }
    let open = {
        let i = svc.ai.lock();
        i.view.computer && i.view.id == id
    };
    if open {
        let _ = get(svc, c, id);
    }
}

/// The whole of a thread, when it is opened.
pub fn fetch(svc: &Arc<Service>, id: &str) {
    keep_up(svc);
    later(svc, id, move |svc, c, id| get(svc, c, id));
}

/// Asks the computer something beside the page, and says so when it doesn't work.
fn later(
    svc: &Arc<Service>,
    id: &str,
    what: impl FnOnce(&Arc<Service>, &Client, &str) -> std::result::Result<(), LinkError>
        + Send
        + 'static,
) {
    let (svc, id) = (svc.clone(), id.to_string());
    thread::spawn(move || {
        let Some(c) = svc.ai.lock().link.client.clone() else {
            return;
        };
        if let Err(e) = what(&svc, &c, &id) {
            let known = svc.ai.lock().link.state != "on" && e.code == Code::Offline;
            if !known {
                svc.ai.lock().tell(&json!({"e": "say", "text": e.message}));
            }
        }
    });
}

// ---- What the page asks for

pub fn request(
    svc: &Arc<Service>,
    q: &Value,
    text: &str,
    files: &[Attachment],
    tray: &Path,
) -> Result<Value> {
    let s = |k: &str| q[k].as_str().unwrap_or("");
    let id = s("id").to_string();
    let what = s("do").to_string();
    if svc.ai.lock().link.client.is_none() {
        return said("No computer is paired yet");
    }
    match what.as_str() {
        "new" | "send" | "queue" | "sub" => {
            if text.is_empty() {
                return said("Write a message first");
            }
            let client_id = chance(12);
            let mut i = svc.ai.lock();
            let at = i.link.at.join(&client_id);
            for f in files {
                for name in names_of(f) {
                    let bytes = fs::read(tray.join(&name)).map_err(|_| {
                        Problem(format!(
                            "\u{201c}{}\u{201d} is gone. Attach it again",
                            f.name
                        ))
                    })?;
                    folder(&at)
                        .and_then(|()| replace_bytes(&at.join(&name), &bytes))
                        .map_err(|_| Problem("The phone's storage may be full".into()))?;
                }
            }
            let w = Wait {
                id: if what == "new" {
                    format!("wait-{client_id}")
                } else {
                    id.clone()
                },
                client_id,
                what: what.clone(),
                prompt: text.into(),
                way: way_from(q).unwrap_or_default(),
                group: one_line(s("group"), 60),
                project: s("project").into(),
                files: files.to_vec(),
                at: seconds(),
                refused: String::new(),
            };
            let to = w.id.clone();
            i.link.kept.waits.push(w);
            i.link.save();
            if what == "new" {
                i.view.computer = true;
                i.view.id.clone_from(&to);
                i.view.rows.clear();
                i.tell_open();
            }
            i.tell_list();
            i.sync_computer(&to);
            drop(i);
            keep_up(svc);
            return Ok(json!({"id": to}));
        }
        // One that waits, taken back
        "unqueue" => {
            let n = s("n").to_string();
            let mut i = svc.ai.lock();
            if i.link.sending == n {
                return said("It is on its way already");
            }
            let Some(w) = i.link.kept.waits.iter().find(|w| w.client_id == n).cloned() else {
                return said("It was sent already");
            };
            i.link.kept.waits.retain(|w| w.client_id != n);
            i.link.save();
            let _ = gone(&i.link.at.join(&n));
            i.tell_list();
            if w.id.starts_with("wait-") && i.view.id == w.id {
                i.view = crate::threads::View::default();
                i.tell_open();
            } else {
                i.sync_computer(&w.id);
            }
            return Ok(json!({"text": w.prompt}));
        }
        "delete" if id.starts_with("wait-") => {
            let n = id.trim_start_matches("wait-").to_string();
            return request(svc, &json!({"do": "unqueue", "n": n}), "", &[], tray)
                .map(|_| json!({}));
        }
        _ => {}
    }
    if svc.ai.lock().link.state != "on" {
        return said("Your computer is off or out of reach. That works once it is back");
    }
    let ask = match what.as_str() {
        "cancel" => Request::Cancel {
            id: id.clone(),
            children: true,
        },
        "retry" => Request::Retry { id: id.clone() },
        "settle" => Request::Settle {
            id: id.clone(),
            force: false,
        },
        "unsettle" => Request::Archive {
            id: id.clone(),
            on: false,
        },
        "delete" => Request::Delete { id: id.clone() },
        "group" => Request::Group {
            id: id.clone(),
            name: one_line(text, 60),
        },
        "rename" => Request::Rename {
            id: id.clone(),
            title: one_line(text, 80),
        },
        "switch" => Request::Switch {
            id: id.clone(),
            route: route(&way_from(q).unwrap_or_default()),
        },
        "rule" => Request::RulesSet {
            scope: s("scope").into(),
            target: s("target").into(),
            text: text.into(),
        },
        "steer" => Request::Steer(MessageReq {
            id: id.clone(),
            prompt: text.into(),
            client_id: chance(12),
            ..MessageReq::default()
        }),
        _ => return said("That is not something your computer does from here"),
    };
    let deleted = what == "delete";
    later(svc, &id, move |svc, c, id| {
        c.call(&ask)?;
        if deleted {
            let mut i = svc.ai.lock();
            i.link.kept.threads.retain(|t| t.summary.id != id);
            i.link.save();
            if i.view.computer && i.view.id == id {
                i.view = crate::threads::View::default();
                i.tell_open();
            }
        }
        listed(svc, c.list(false)?);
        let open = !deleted && svc.ai.lock().view.id == id;
        if open {
            get(svc, c, id)?;
        }
        Ok(())
    });
    Ok(json!({}))
}

/// Pairing and letting go.
pub fn manage(svc: &Arc<Service>, q: &Value) -> Result<Value> {
    let p = &svc.ai.p;
    match q["do"].as_str().unwrap_or("") {
        "wake" => keep_up(svc),
        // Which of the owner's computers has the link switched on
        "find-link" => {
            svc.ai.lock().set_setup(json!({"step": "finding"}));
            let svc = svc.clone();
            thread::spawn(move || {
                let found = computers();
                svc.ai
                    .lock()
                    .set_setup(json!({"step": "links", "found": found}));
            });
        }
        // The computer's own pairing link, from its Phone page. Nothing in it is believed until the keys fit
        "pair" => {
            let Some(link) = PairLink::parse(q["code"].as_str().unwrap_or("")) else {
                return said(
                    "That is not a pairing link. Your computer shows it under Phone, Pair a phone",
                );
            };
            svc.ai.lock().set_setup(json!({"step": "pairing"}));
            let svc = svc.clone();
            thread::spawn(move || {
                let r = Pairer::begin(link, port_());
                let mut i = svc.ai.lock();
                match r {
                    Ok(p) => {
                        i.set_setup(json!({"step": "password", "user": one_line(p.user(), 60)}));
                        i.link.pairer = Some(p);
                    }
                    Err(e) => {
                        i.set_setup(json!({"step": "failed", "words": e.message, "fix": "pair"}))
                    }
                }
            });
        }
        // The password goes to that computer, locked for its key, and is kept nowhere
        "password" => {
            let Some(pairer) = svc.ai.lock().link.pairer.take() else {
                return said("Start the pairing again");
            };
            let password = q["value"].as_str().unwrap_or("").to_string();
            svc.ai.lock().set_setup(json!({"step": "pairing"}));
            let svc = svc.clone();
            thread::spawn(move || {
                let r = pairer.finish("OSmund phone", &password);
                drop(password);
                let mut i = svc.ai.lock();
                let done = match r {
                    Ok(c) if c.pairing().save(&pairing_file(&svc.ai.p)).is_ok() => {
                        i.link = Link::load(&svc.ai.p);
                        i.set_setup(json!({"step": "paired"}));
                        true
                    }
                    Ok(_) => {
                        i.set_setup(json!({"step": "failed", "words": "The pairing could not be saved. The phone's storage may be full", "fix": "pair"}));
                        false
                    }
                    Err(e) if e.code == Code::WrongPassword => {
                        i.set_setup(json!({"step": "password", "user": one_line(pairer.user(), 60), "words": "That is not the password. Try again"}));
                        i.link.pairer = Some(pairer);
                        false
                    }
                    Err(e) => {
                        i.set_setup(json!({"step": "failed", "words": e.message, "fix": "pair"}));
                        false
                    }
                };
                i.tell_list();
                drop(i);
                if done {
                    keep_up(&svc);
                }
            });
        }
        _ => {
            // The computer's own list of phones is where it is taken off for good
            let mut i = svc.ai.lock();
            i.link.client = None;
            let _ = fs::remove_file(pairing_file(p));
            gone(&i.link.at)?;
            i.link = Link::load(p);
            if i.view.computer {
                i.view = crate::threads::View::default();
                i.tell_open();
            }
            i.tell_list();
            tell_ways(svc, &mut i);
        }
    }
    Ok(json!({}))
}

fn port_() -> u16 {
    std::env::var("OSMUND_AI_LINK_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

/// The owner's computers that are awake, and whether each answers on the link's port.
fn computers() -> Value {
    let mut c = Command::new("tailscale");
    c.args(["status", "--json"]);
    let v = run(
        c,
        Vec::new(),
        Duration::from_secs(10),
        &Stops::default().begin(),
        4_000_000,
    )
    .ok()
    .and_then(|r| serde_json::from_slice::<Value>(&r.out).ok())
    .unwrap_or(Value::Null);
    let mut names: HashMap<String, Value> = HashMap::new();
    for peer in v["Peer"].as_object().into_iter().flat_map(|p| p.values()) {
        let os = peer["OS"].as_str().unwrap_or("").to_lowercase();
        if peer["UserID"] != v["Self"]["UserID"]
            || peer["Online"] != true
            || ["ios", "android", "tvos"].contains(&os.as_str())
        {
            continue;
        }
        let Some(ip) = peer["TailscaleIPs"][0]
            .as_str()
            .and_then(|i| i.parse::<IpAddr>().ok())
        else {
            continue;
        };
        let open =
            TcpStream::connect_timeout(&SocketAddr::new(ip, port_()), Duration::from_secs(2))
                .is_ok();
        names.insert(ip.to_string(), json!({"name": one_line(peer["HostName"].as_str().unwrap_or("A computer"), 60), "address": ip.to_string(), "ready": open}));
    }
    let mut all: Vec<Value> = names.into_values().collect();
    all.sort_by_key(|c| {
        (
            c["ready"] != true,
            c["name"].as_str().unwrap_or("").to_string(),
        )
    });
    json!({"on": v["BackendState"] == "Running", "computers": all})
}
