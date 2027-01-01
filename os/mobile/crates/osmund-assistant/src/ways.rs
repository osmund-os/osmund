//! Who can answer: each provider and account with its models, for the picker. The names are the hub's
//! (`ai/hub/lib/ai/tasks/route.py`), so a thread says the same thing on the phone and on the computer.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::keep::{is_id, Choices, Way};
use crate::mind;
use crate::store::{self, Places, Settings, MODEL, MODELS};

/// Claude Code with its owner's own plan
pub const PLAN: &str = "claude-sub";
/// Anthropic with an API key
pub const KEY: &str = "anthropic";
/// A model on the owner's own computer. The account is its address
pub const LOCAL: &str = "local";

/// Anthropic lets a person sign in to the unmodified Claude Code with their own plan, but doesn't let a product
/// send its users' questions through their plans. An image for other people is built without this:
/// `cargo build --no-default-features`
pub const PLAN_OFFERED: bool = cfg!(feature = "claude-plan");

pub const EFFORTS: [(&str, &str); 5] = [
    ("low", "Quick"),
    ("medium", "Normal"),
    ("high", "Thorough"),
    ("xhigh", "Deeper"),
    ("max", "Deepest"),
];

fn note(model: &str) -> &'static str {
    match model {
        "claude-opus-5-6" => "Best for most things",
        "claude-sonnet-5-6" => "Faster, and uses less",
        "claude-haiku-5-5" => "Fastest, for short answers",
        "claude-fable-5-2" => "For the hardest questions. Uses the most",
        _ => "",
    }
}

/// Where another plan of Claude Code keeps its sign-in. The first one is Claude Code's own place.
pub fn plan_folder(p: &Places, account: &str) -> Option<PathBuf> {
    let slug = account.strip_prefix("claude@")?;
    is_id(slug).then(|| p.config.join("claude").join(slug))
}

pub fn key_of(w: &Way) -> String {
    format!("{} {}", w.provider, w.account)
}

pub fn label(w: &Way, c: &Choices) -> String {
    match w.provider.as_str() {
        PLAN => w
            .account
            .strip_prefix("claude@")
            .and_then(|s| c.plans.iter().find(|p| p.slug == s))
            .map_or_else(
                || "Claude plan".into(),
                |p| format!("Claude plan \u{b7} {}", p.label),
            ),
        KEY => "Anthropic API".into(),
        LOCAL => "Your computer".into(),
        "" => "No AI yet".into(),
        o => o.into(),
    }
}

pub fn model_label(model: &str) -> String {
    MODELS.iter().find(|m| m.0 == model).map_or_else(
        // A file's name says more than its folder
        || {
            model
                .rsplit('/')
                .next()
                .unwrap_or(model)
                .trim_end_matches(".gguf")
                .to_string()
        },
        |m| m.1.to_string(),
    )
}

/// Used, in percent, and when it starts again. Only what the service said
pub type Limit = (Option<f64>, Option<i64>);

/// What is known at the moment, for the picker.
pub struct Known<'a> {
    pub choices: &'a Choices,
    pub settings: &'a Settings,
    /// How each plan's sign-in is, by account: in, out or missing
    pub logins: &'a dyn Fn(&str) -> Option<&'static str>,
    pub limit: &'a dyn Fn(&str) -> Limit,
    /// Computers that were found, from [`crate::find`]
    pub computers: &'a Value,
}

pub fn list(p: &Places, k: &Known) -> Value {
    let mut out = Vec::new();
    let claude: Vec<Value> = MODELS
        .iter()
        .map(|m| json!({"id": m.0, "label": m.1, "note": note(m.0)}))
        .collect();
    let efforts: Vec<Value> = EFFORTS
        .iter()
        .map(|e| json!({"id": e.0, "name": e.1}))
        .collect();
    if PLAN_OFFERED {
        let mut plans = vec![String::new()];
        plans.extend(k.choices.plans.iter().map(|p| format!("claude@{}", p.slug)));
        for account in plans {
            let w = Way {
                provider: PLAN.into(),
                account: account.clone(),
                ..Way::default()
            };
            let login = if mind::claude(p).is_none() {
                Some("missing")
            } else {
                (k.logins)(&account)
            };
            let (ready, why, fix) = match login {
                Some("in") => (true, "Signed in on this phone", ""),
                Some("missing") => (false, "Claude Code is not installed", ""),
                Some(_) => (false, "Not signed in", "login"),
                None => (true, "", ""),
            };
            let (used, again) = (k.limit)(&key_of(&w));
            out.push(json!({"id": key_of(&w), "provider": PLAN, "account": account, "label": label(&w, k.choices), "local": false, "ready": ready, "why": why, "fix": fix,
                "used": used, "again": again, "models": claude, "efforts": efforts, "extra": !account.is_empty()}));
        }
    }
    let has = store::key(p).is_some();
    out.push(json!({"id": format!("{KEY} "), "provider": KEY, "account": "", "label": "Anthropic API", "local": false, "ready": has, "why": if has { "Paid for by use, on your key" } else { "No key yet" },
        "fix": if has { "" } else { "key" }, "used": null, "again": null, "models": claude, "efforts": efforts}));
    let mut seen = Vec::new();
    for c in k.computers["computers"].as_array().into_iter().flatten() {
        let address = c["address"].as_str().unwrap_or("");
        seen.push(address.to_string());
        let models: Vec<Value> = c["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|m| json!({"id": m, "label": model_label(m), "note": ""}))
            .collect();
        out.push(json!({"id": format!("{LOCAL} {address}"), "provider": LOCAL, "account": address, "label": c["name"], "local": true, "ready": !models.is_empty(),
            "why": if models.is_empty() { "No model is running" } else { "Awake" }, "fix": "", "used": null, "again": null, "models": models, "efforts": []}));
    }
    // One that was typed in, or is asleep now
    let typed = k.settings.computer.trim_start_matches("http://");
    if !typed.is_empty() && !seen.iter().any(|s| s == typed) {
        let m = &k.settings.computer_model;
        out.push(json!({"id": format!("{LOCAL} {typed}"), "provider": LOCAL, "account": typed, "label": "Your computer", "local": true, "ready": true, "why": typed, "fix": "",
            "used": null, "again": null, "models": [{"id": m, "label": if m.is_empty() { "The model it runs".into() } else { model_label(m) }, "note": ""}], "efforts": []}));
    }
    json!(out)
}

/// What a new thread starts with: the last choice, or what the assistant uses.
pub fn first(c: &Choices, s: &Settings) -> Way {
    if !c.way.provider.is_empty() && (PLAN_OFFERED || c.way.provider != PLAN) {
        return c.way.clone();
    }
    let claude = |provider: &str| Way {
        provider: provider.into(),
        model: if s.model.is_empty() {
            MODEL.into()
        } else {
            s.model.clone()
        },
        effort: "medium".into(),
        ..Way::default()
    };
    match s.ai.as_str() {
        "claude-code" if PLAN_OFFERED => claude(PLAN),
        "claude-api" => claude(KEY),
        "computer" => Way {
            provider: LOCAL.into(),
            account: s.computer.trim_start_matches("http://").into(),
            model: s.computer_model.clone(),
            ..Way::default()
        },
        _ => Way::default(),
    }
}

/// Only what there is: a request can't make up a provider, or send words to an address that isn't the owner's.
pub fn check(w: &Way, c: &Choices) -> crate::Result<Way> {
    let wrong = || crate::said("That is not a model there is");
    let mut w = w.clone();
    match w.provider.as_str() {
        PLAN if PLAN_OFFERED => {
            if !w.account.is_empty()
                && !c
                    .plans
                    .iter()
                    .any(|p| w.account == format!("claude@{}", p.slug))
            {
                return wrong();
            }
        }
        KEY if w.account.is_empty() => {}
        LOCAL => {
            w.account = store::own_computer(&w.account)?
                .trim_start_matches("http://")
                .to_string();
            w.effort = String::new();
            if w.model.len() > 200 || w.model.chars().any(char::is_control) {
                return wrong();
            }
            return Ok(w);
        }
        _ => return wrong(),
    }
    if !MODELS.iter().any(|m| m.0 == w.model) {
        return wrong();
    }
    if !EFFORTS.iter().any(|e| e.0 == w.effort) {
        w.effort = "medium".into();
    }
    Ok(w)
}
