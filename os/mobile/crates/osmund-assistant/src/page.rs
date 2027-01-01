//! What the page draws: a thread as a flat list of rows, each about a screen or less, and the list of threads
//! as a tree. The page only places them, so a thousand messages cost what is in sight.

use std::path::Path;

use osmund_ai_core::{parse_ts, thread_tree, Event, EventKind, ThreadSummary, TreeRow};
use serde_json::{json, Value};

use crate::attach::small_name;
use crate::blocks::{self, pieces};
use crate::stream::files_of;

/// What a message shows of its attachments. `at` is the thread's folder.
pub fn files(data: &Value, at: &Path) -> Value {
    files_of(data)
        .iter()
        .map(|f| {
            json!({"name": f.name, "kind": f.kind, "text": f.text.chars().take(300).collect::<String>(),
                "small": Some(at.join(small_name(&f.id))).filter(|s| f.kind == "picture" && s.exists()).map_or(String::new(), |s| s.display().to_string())})
        })
        .collect()
}

/// The rows of one event. `writing`: more of it is still to come.
pub fn rows(e: &Event, at: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    match e.kind {
        EventKind::User => out.extend(mine(
            &e.text,
            files(&e.data, at),
            e.data["pending"] == true,
            "",
        )),
        EventKind::Assistant => {
            let writing = e.data["state"] == "writing";
            out = blocks::read(&e.text, writing);
            if !writing && !e.text.trim().is_empty() {
                out.push(
                    json!({"k": "foot", "model": e.data["label"], "tokens": e.data["tokens"]}),
                );
            }
        }
        EventKind::Tool => {
            out.push(json!({"k": "did", "text": e.text, "ok": e.data["ok"] != false}))
        }
        EventKind::Swap => out.push(json!({"k": "note", "text": e.text})),
        EventKind::Child => {
            let (head, body) = e.text.split_once(":\n").unwrap_or((&e.text, ""));
            out.push(json!({"k": "child", "id": e.data["child"], "text": head, "body": crate::one_line(&blocks::plain(&body.chars().take(400).collect::<String>()), 400),
                "state": crate::keep::state_of(e.data["child_status"].as_str().unwrap_or(""))}));
        }
        EventKind::Error => out.push(
            json!({"k": "wrong", "text": e.text, "fix": e.data["fix"].as_str().unwrap_or("retry")}),
        ),
        EventKind::NeedsUser => out.push(json!({"k": "needs", "text": e.text})),
        EventKind::Diff => out.push(json!({"k": "note", "text": e.text})),
        // The hub shows only these of its own notes
        EventKind::Status => {
            if ["Working in a sandbox", "pinned", "unpinned"]
                .iter()
                .any(|s| e.text.starts_with(s))
            {
                out.push(json!({"k": "note", "text": e.text}));
            }
        }
        EventKind::Other(_) => {}
    }
    for r in &mut out {
        r["seq"] = json!(e.seq);
    }
    out
}

/// A message of the person's own. `wait` names one that has not gone yet, so that it can be taken back.
pub fn mine(text: &str, files: Value, pending: bool, wait: &str) -> Vec<Value> {
    let parts = pieces(text);
    let many = parts.len();
    parts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!({"k": "you", "text": t, "first": i == 0, "last": i + 1 == many, "pending": pending, "wait": wait,
                "files": if i == 0 { files.clone() } else { json!([]) }})
        })
        .collect()
}

/// The first row that differs.
pub fn differs(old: &[Value], new: &[Value]) -> Option<usize> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    (same < old.len() || same < new.len()).then_some(same)
}

/// Threads as the list shows them: groups, and sub-threads under their parent, folded unless `open` says so.
pub fn tree(
    threads: &[ThreadSummary],
    last: &dyn Fn(&str) -> String,
    way: &dyn Fn(&ThreadSummary) -> String,
    open: &dyn Fn(&str) -> bool,
    now: i64,
) -> Vec<Value> {
    let rows = thread_tree(threads);
    let named = rows
        .iter()
        .any(|r| matches!(r, TreeRow::Group { name, .. } if !name.is_empty()));
    let mut out = Vec::new();
    // Everything deeper than this is folded away
    let mut hidden: Option<usize> = None;
    for r in rows {
        match r {
            TreeRow::Group {
                name,
                is_project,
                count,
                running,
            } => {
                hidden = None;
                if named {
                    let title = if name.is_empty() {
                        "Not in a group"
                    } else if is_project {
                        osmund_ai_core::project_name(&name)
                    } else {
                        &name
                    };
                    out.push(json!({"k": "group", "id": format!("group {name}"), "title": title, "group": if is_project { "" } else { &name }, "count": count, "running": running}));
                }
            }
            TreeRow::Thread { index, depth } => {
                if hidden.is_some_and(|h| depth > h) {
                    continue;
                }
                let t = &threads[index];
                let kids = threads
                    .iter()
                    .filter(|k| k.parent == t.id && k.id != t.id)
                    .count();
                let unfolded = kids > 0 && open(&t.id);
                hidden = (kids > 0 && !unfolded).then_some(depth);
                out.push(json!({"k": "thread", "id": t.id, "depth": depth.min(4), "title": t.display_title(), "last": last(&t.id), "state": t.state, "said": t.state_label(),
                    "needs": t.needs_user.on, "at": parse_ts(&t.updated_at).unwrap_or(now), "way": way(t), "kids": kids, "open": unfolded, "group": t.group, "archived": t.archived, "queued": t.queued}));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, parent: &str, group: &str) -> ThreadSummary {
        ThreadSummary {
            id: id.into(),
            title: id.into(),
            parent: parent.into(),
            group: group.into(),
            updated_at: "2026-12-31T14:05:00Z".into(),
            state: "done".into(),
            ..ThreadSummary::default()
        }
    }
    fn names(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}{}", r["depth"], r["title"].as_str().unwrap_or("")))
            .collect()
    }

    #[test]
    fn sub_threads_fold_under_their_parent() {
        let all = [
            t("a", "", ""),
            t("b", "a", ""),
            t("c", "b", ""),
            t("d", "", ""),
        ];
        let show = |open: &[&str]| {
            names(&tree(
                &all,
                &|_| String::new(),
                &|_| String::new(),
                &|id| open.contains(&id),
                0,
            ))
        };
        assert_eq!(show(&[]), ["0a", "0d"]);
        assert_eq!(show(&["a"]), ["0a", "1b", "0d"]);
        assert_eq!(show(&["a", "b"]), ["0a", "1b", "2c", "0d"]);
        assert_eq!(show(&["b"]), ["0a", "0d"]);
        // One that is its own parent, or two that are each other's, end somewhere
        let odd = [t("a", "a", ""), t("b", "c", ""), t("c", "b", "")];
        let _ = tree(&odd, &|_| String::new(), &|_| String::new(), &|_| true, 0);
    }

    #[test]
    fn groups_have_headings_once_there_are_any() {
        let rows = tree(
            &[t("a", "", "Home"), t("b", "", "")],
            &|_| String::new(),
            &|_| String::new(),
            &|_| false,
            0,
        );
        assert_eq!(rows.iter().filter(|r| r["k"] == "group").count(), 2);
    }
}
