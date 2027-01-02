//! `osmund-hub-link box`: one run of a thread in the shared sandbox of `osmund-headless dev`,
//! supporting data-driven `phone` (default) and `desk` profiles through the same `dev::run_thread` path.
//!
//! The AI tool inside needs to be signed in, but the sign-in never goes inside. The tool is told that its
//! service is on a port of its own; what it sends there comes out here, and we add the sign-in on the way
//! on. Only the calls that ask a model something are passed on, so what is inside can use the plan and
//! do nothing else with the account: not read it, not change it, not take it along.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::time::Duration;

use osmund_ai_core::link::auth;
use osmund_headless::dev;
use serde_json::{json, Value};

/// A long conversation with pictures is a few tens of megabytes.
const MOST_BODY: u64 = 64 * 1024 * 1024;
const MOST_HEAD: u64 = 64 * 1024;
/// What Claude Code asks a model with. Nothing about the account, files or keys is here.
const PATHS: [(&str, &str); 2] = [("POST", "/v1/messages"), ("POST", "/v1/messages/count_tokens")];
const NOT_A_SIGN_IN: &str = "added-outside-the-sandbox";

#[derive(Debug, Clone, PartialEq)]
enum SignIn {
    /// Claude Code's own folder for one account
    Claude(PathBuf),
    /// A model on this computer. No account at all
    Ollama(String),
}

impl SignIn {
    fn parse(s: &str) -> Result<SignIn, String> {
        match s.split_once('=') {
            Some(("claude", dir)) if dir.starts_with('/') => Ok(SignIn::Claude(dir.into())),
            Some(("ollama", url)) if url.starts_with("http://") || url.starts_with("https://") => {
                Ok(SignIn::Ollama(url.trim_end_matches('/').into()))
            }
            _ => Err("phones can't use that AI yet".into()),
        }
    }

    fn base(&self) -> String {
        match self {
            SignIn::Ollama(url) => url.clone(),
            SignIn::Claude(_) => std::env::var("OSMUND_HUB_LINK_UPSTREAM")
                .ok()
                .filter(|_| crate::serve::testing())
                .unwrap_or_else(|| "https://api.anthropic.com".into()),
        }
    }

    /// Read again for every call, so a sign-in renewed on the computer counts at once.
    fn token(&self) -> Result<Option<String>, &'static str> {
        let SignIn::Claude(dir) = self else { return Ok(None) };
        let v: Value = fs::read(dir.join(".credentials.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let o = &v["claudeAiOauth"];
        let token = o["accessToken"].as_str().filter(|t| !t.is_empty()).ok_or("Claude Code isn't signed in on the computer. Not authenticated.")?;
        if o["expiresAt"].as_f64().is_some_and(|ms| ms > 0.0 && ms / 1000.0 < auth::now() as f64) {
            return Err("Claude Code's sign-in on the computer has expired. Open Claude Code there once. Not authenticated.");
        }
        Ok(Some(token.to_string()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Profile {
    Phone,
    Desk,
}

impl Profile {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "phone" => Ok(Self::Phone),
            "desk" => Ok(Self::Desk),
            _ => Err(format!("box: unknown profile '{s}' (expected phone or desk)")),
        }
    }
}

#[derive(Debug, PartialEq)]
struct BoxArgs {
    profile: Profile,
    folder: PathBuf,
    kept: PathBuf,
    start_in: Option<PathBuf>,
    sign_in: SignIn,
    read: Vec<PathBuf>,
    read_only: bool,
    allow: Vec<String>,
    git_identity: Option<(String, String)>,
    command: Vec<String>,
}

fn parse_box_args(args: &[String]) -> Result<BoxArgs, String> {
    let (mut profile, mut folder, mut kept, mut start_in, mut sign_in, mut read, mut read_only) =
        (Profile::Phone, None, None, None, None, Vec::new(), false);
    let (mut allow, mut git_name, mut git_email) = (Vec::new(), None, None);
    let mut it = args.iter();
    let command: Vec<String> = loop {
        let Some(a) = it.next() else { return Err("box: no command".into()) };
        let mut value = || it.next().cloned().ok_or(format!("box: {a} needs a value"));
        match a.as_str() {
            "--profile" => profile = Profile::parse(&value()?)?,
            "--folder" => folder = Some(PathBuf::from(value()?)),
            "--kept" => kept = Some(PathBuf::from(value()?)),
            "--start-in" => start_in = Some(PathBuf::from(value()?)),
            "--read" => read.push(PathBuf::from(value()?)),
            "--sign-in" => sign_in = Some(SignIn::parse(&value()?)?),
            "--read-only" => read_only = true,
            "--allow" => allow.push(dev::site(&value()?)?),
            "--git-name" => git_name = Some(value()?),
            "--git-email" => git_email = Some(value()?),
            "--" => break it.cloned().collect(),
            _ => return Err(format!("box: {a}?")),
        }
    };
    let (Some(folder), Some(kept), Some(sign_in)) = (folder, kept, sign_in) else {
        return Err("box: --folder, --kept and --sign-in are needed".into());
    };
    if command.is_empty() {
        return Err("box: no command".into());
    }
    if profile == Profile::Phone {
        if !allow.is_empty() {
            return Err("box: --allow is only supported with --profile desk".into());
        }
        if git_name.is_some() || git_email.is_some() {
            return Err("box: --git-name/--git-email are only supported with --profile desk".into());
        }
    }
    let git_identity = match (git_name, git_email) {
        (Some(name), Some(email)) => {
            if name.trim().is_empty()
                || email.trim().is_empty()
                || name.contains(['\0', '\n'])
                || email.contains(['\0', '\n'])
            {
                return Err("box: invalid git identity".into());
            }
            Some((name, email))
        }
        (None, None) => None,
        _ => return Err("box: --git-name and --git-email must be given together".into()),
    };
    Ok(BoxArgs {
        profile,
        folder,
        kept,
        start_in,
        sign_in,
        read,
        read_only,
        allow,
        git_identity,
        command,
    })
}

/// Reads the host user's global git `user.name` and `user.email` without writing anything.
fn host_git_identity(home: &Path) -> Option<(String, String)> {
    let get = |key: &str| -> Option<String> {
        let out = Command::new("git")
            .args(["config", "--global", "--get", key])
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let val = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (!val.is_empty() && !val.contains(['\0', '\n'])).then_some(val)
    };
    Some((get("user.name")?, get("user.email")?))
}

/// Collects allowlisted read-only personal tool instruction files from the host home directory.
/// Only regular files owned by the current user are included.
fn personal_instruction_files(home: &Path, uid: u32, sign_in: &SignIn) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    let mut add_if_regular = |candidate: PathBuf, rel: &str| {
        if let Ok(real) = fs::canonicalize(&candidate) {
            if let Ok(meta) = fs::metadata(&real) {
                if meta.is_file() && meta.uid() == uid {
                    out.push((real, PathBuf::from(rel)));
                }
            }
        }
    };
    let claude_md = match sign_in {
        SignIn::Claude(dir) if dir.join("CLAUDE.md").exists() => dir.join("CLAUDE.md"),
        _ => home.join(".claude/CLAUDE.md"),
    };
    add_if_regular(claude_md, ".claude/CLAUDE.md");
    add_if_regular(home.join(".codex/AGENTS.md"), ".codex/AGENTS.md");
    add_if_regular(home.join(".gemini/GEMINI.md"), ".gemini/GEMINI.md");
    out
}

struct ProfileExtras {
    tools: Vec<(PathBuf, String)>,
    toolchains: Vec<PathBuf>,
    home_read: Vec<(PathBuf, PathBuf)>,
    git_identity: Option<(String, String)>,
    sites: Vec<String>,
}

fn build_profile_extras(
    args: &BoxArgs,
    home: &Path,
    uid: u32,
    program_real: PathBuf,
    program_name: String,
) -> ProfileExtras {
    let mut sites: Vec<String> = dev::USUAL_SITES.iter().map(|s| (*s).to_string()).collect();
    let mut tools = vec![(program_real, program_name.clone())];
    match args.profile {
        Profile::Phone => ProfileExtras {
            tools,
            toolchains: Vec::new(),
            home_read: Vec::new(),
            git_identity: None,
            sites,
        },
        Profile::Desk => {
            let (lent_tools, toolchains) = dev::lent(home);
            for (path, name) in lent_tools {
                if name != program_name {
                    tools.push((path, name));
                }
            }
            for s in &args.allow {
                if !sites.contains(s) {
                    sites.push(s.clone());
                }
            }
            let git_identity = args.git_identity.clone().or_else(|| host_git_identity(home));
            let home_read = personal_instruction_files(home, uid, &args.sign_in);
            ProfileExtras {
                tools,
                toolchains,
                home_read,
                git_identity,
                sites,
            }
        }
    }
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let parsed = parse_box_args(args)?;
    let program = parsed.command[0].clone();
    let place = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(&program)).find(|f| f.is_file()))
        .ok_or_else(|| format!("{program} isn't installed"))?;
    let real = fs::canonicalize(place).map_err(|e| format!("{program}: {e}"))?;
    let home = fs::canonicalize(crate::settings::home()).map_err(|e| format!("HOME: {e}"))?;
    let uid = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    let extras = build_profile_extras(&parsed, &home, uid, real, program);

    let port = dev::INSIDE_RELAY_PORT;
    let mut env = vec![
        ("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:{port}")),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(), "1".into()),
        ("DISABLE_AUTOUPDATER".into(), "1".into()),
    ];
    // Claude Code behaves as on a plan with the one, and as with any other server with the other
    env.push(match parsed.sign_in {
        SignIn::Claude(_) => ("CLAUDE_CODE_OAUTH_TOKEN".into(), NOT_A_SIGN_IN.into()),
        SignIn::Ollama(_) => ("ANTHROPIC_AUTH_TOKEN".into(), NOT_A_SIGN_IN.into()),
    });
    let spare = parsed.kept.join("relay");
    fs::create_dir_all(&parsed.kept).map_err(|e| format!("{}: {e}", parsed.kept.display()))?;
    crate::settings::private_dir(&spare).map_err(|e| format!("{}: {e}", spare.display()))?;
    let calls = spare.clone();
    let sign_in = parsed.sign_in;
    let done = dev::run_thread(dev::ThreadBox {
        folder: parsed.folder,
        start_in: parsed.start_in,
        kept: parsed.kept,
        read: parsed.read,
        home_read: extras.home_read,
        read_only: parsed.read_only,
        tools: extras.tools,
        toolchains: extras.toolchains,
        env,
        git_identity: extras.git_identity,
        sites: extras.sites,
        offline: false,
        relay: Some(Arc::new(move |c| relay(c, &sign_in, &calls))),
        command: parsed.command,
    });
    let _ = fs::remove_dir_all(spare);
    done.map_err(|e| format!("The sandbox didn't start, so neither did the AI: {e}"))
}

fn say(c: &mut UnixStream, status: &str, kind: &str, words: &str) {
    let body = json!({"type": "error", "error": {"type": kind, "message": words}}).to_string();
    let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

struct Call {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    length: u64,
}

fn read_call(r: &mut impl BufRead) -> Option<Call> {
    let mut head = r.take(MOST_HEAD);
    let mut line = || {
        let mut l = String::new();
        head.read_line(&mut l).ok()?;
        l.ends_with('\n').then(|| l.trim_end().to_string())
    };
    let first = line()?;
    let mut w = first.split(' ');
    let (method, target) = (w.next()?.to_string(), w.next()?.to_string());
    let (mut headers, mut length, mut seen_length) = (Vec::new(), 0, false);
    loop {
        let l = line()?;
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':')?;
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        let fine = k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && v.bytes().all(|b| (0x20..0x7f).contains(&b));
        if !fine || k == "transfer-encoding" {
            return None;
        }
        if k == "content-length" {
            if seen_length {
                return None;
            }
            seen_length = true;
            length = v.parse().ok().filter(|n| *n <= MOST_BODY)?;
        }
        headers.push((k, v));
    }
    Some(Call { method, target, headers, length })
}

/// Is this a call we pass on? A query is, if it has nothing odd in it.
fn passes(method: &str, target: &str) -> bool {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    PATHS.contains(&(method, path)) && query.bytes().all(|b| b.is_ascii_alphanumeric() || b"=&_-.".contains(&b))
}

/// What goes on: everything about the question, nothing about who asks or how we are connected.
fn kept_header(k: &str) -> bool {
    k == "anthropic-version" || k.starts_with("x-stainless-") || ["content-type", "accept", "user-agent", "x-app"].contains(&k)
}

/// One call of the AI tool's, from inside, with the sign-in added.
fn relay(mut c: UnixStream, sign_in: &SignIn, spare: &Path) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(120)));
    let Ok(from) = c.try_clone() else { return };
    let mut r = BufReader::new(from);
    let Some(call) = read_call(&mut r) else {
        return say(&mut c, "400 Bad Request", "invalid_request_error", "The sandbox's relay didn't understand that.");
    };
    if !passes(&call.method, &call.target) {
        return say(&mut c, "404 Not Found", "not_found_error", "Only asking a model passes from this sandbox.");
    }
    let token = match sign_in.token() {
        Ok(t) => t,
        Err(why) => return say(&mut c, "401 Unauthorized", "authentication_error", why),
    };
    let mut question = Vec::new();
    if r.take(call.length).read_to_end(&mut question).map_or(0, |n| n as u64) != call.length {
        return;
    }
    let question = match only_the_model(&question) {
        Ok(q) => q,
        Err(why) => return say(&mut c, "400 Bad Request", "invalid_request_error", why),
    };
    if let Err(e) = pass_on(&mut c, &question, &call, &sign_in.base(), token.as_deref(), spare) {
        say(&mut c, "502 Bad Gateway", "api_error", &format!("The AI service didn't answer: {e}"));
    }
}

/// Tools that the AI tool itself carries out, inside. Every other kind is the service's own: it searches, fetches
/// addresses and runs code on its side, past our list of sites.
fn is_ours(tool: &Value) -> bool {
    const KINDS: [&str; 5] = ["bash_", "text_editor_", "computer_", "memory_", "tool_search_tool_"];
    match tool.get("type") {
        None => true,
        Some(Value::String(t)) => t == "custom" || KINDS.iter().any(|k| t.starts_with(k)),
        Some(_) => false,
    }
}

/// Is there something that the service is to fetch or do itself: a picture or document by its address, or a tool of its own? What tools were asked to do isn't looked at:
/// it may have anything in it, and is only read by the model.
fn reaches_out(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(reaches_out),
        Value::Object(o) => {
            // A tool can also be added in the middle of a conversation. The service's own have a date in their kind
            let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
            let dated = kind.rsplit_once('_').is_some_and(|(_, d)| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()));
            if (dated || kind.starts_with("mcp_toolset")) && !is_ours(v) {
                return true;
            }
            let source = o.get("source").filter(|s| s.is_object()).is_some_and(|s| {
                !matches!(s.get("type").and_then(Value::as_str), Some("base64" | "text" | "content"))
            });
            let is_tool_use = kind == "tool_use";
            source || o.iter().any(|(k, v)| !(is_tool_use && k == "input") && reaches_out(v))
        }
        _ => false,
    }
}

/// The question, with everything taken out that would make the service reach out to somewhere, or into the account.
fn only_the_model(question: &[u8]) -> Result<Vec<u8>, &'static str> {
    let Ok(Value::Object(mut q)) = serde_json::from_slice::<Value>(question) else { return Err("That isn't a question to a model.") };
    // Only what we know goes on. So nothing that costs more (faster or other service), and nothing that reaches out
    const KNOWN: [&str; 18] = ["model", "messages", "system", "max_tokens", "stream", "tools", "tool_choice", "temperature", "top_p", "top_k",
        "stop_sequences", "metadata", "thinking", "output_config", "output_format", "context_management", "cache_control", "diagnostics"];
    q.retain(|k, _| KNOWN.contains(&k.as_str()));
    match q.get_mut("tools") {
        None | Some(Value::Null) => {}
        Some(Value::Array(tools)) => {
            tools.retain(is_ours);
            let names: Vec<Value> = tools.iter().filter_map(|t| t.get("name").cloned()).collect();
            let none = tools.is_empty();
            if none {
                q.shift_remove("tools");
            }
            if none || q.get("tool_choice").and_then(|c| c.get("name")).is_some_and(|n| !names.contains(n)) {
                q.shift_remove("tool_choice");
            }
        }
        Some(_) => return Err("That isn't a question to a model."),
    }
    let bad = q.iter().any(|(k, v)| {
        if k == "tools" {
            v.as_array().is_some_and(|a| {
                a.iter().any(|t| {
                    t.as_object().is_some_and(|o| {
                        o.iter().any(|(tk, tv)| tk != "input_schema" && reaches_out(tv))
                    })
                })
            })
        } else {
            reaches_out(v)
        }
    });
    if bad {
        return Err("From this sandbox the AI service isn't asked to fetch addresses or stored files. Read the file here instead.");
    }
    serde_json::to_vec(&Value::Object(q)).map_err(|_| "That isn't a question to a model.")
}

/// Known-safe `anthropic-beta` header prefixes. Unknown, server-side-egress, or
/// billing-tier betas are stripped (fail closed).
fn betas(all: &str) -> String {
    const ALLOWED: [&str; 13] = [
        "oauth-",
        "claude-code-",
        "interleaved-thinking-",
        "fine-grained-tool-streaming-",
        "prompt-caching-",
        "extended-cache-ttl-",
        "token-efficient-tools-",
        "output-128k-",
        "effort-",
        "adaptive-thinking-",
        "structured-outputs-",
        "compact-",
        "context-management-",
    ];
    all.split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty() && ALLOWED.iter().any(|p| b.starts_with(p)))
        .collect::<Vec<_>>()
        .join(",")
}

/// A word in curl's own settings format.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// curl does the connection and checks the certificate. The sign-in reaches it on standard input, never on a
/// command line, and the answer goes back byte for byte, as it comes.
fn pass_on(c: &mut UnixStream, question: &[u8], call: &Call, base: &str, token: Option<&str>, spare: &Path) -> io::Result<()> {
    let body = spare.join(auth::new_nonce()?);
    let sent = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&body)?;
        f.write_all(question)?;
        let mut set = format!("url = {}\nrequest = {}\ndata-binary = {}\n", quoted(&format!("{base}{}", call.target)),
                              quoted(&call.method), quoted(&format!("@{}", body.display())));
        for (k, v) in call.headers.iter().filter(|(k, _)| kept_header(k)) {
            set.push_str(&format!("header = {}\n", quoted(&format!("{k}: {v}"))));
        }
        let allowed_betas: Vec<String> = call
            .headers
            .iter()
            .filter(|(k, _)| k == "anthropic-beta")
            .map(|(_, v)| betas(v))
            .filter(|v| !v.is_empty())
            .collect();
        if !allowed_betas.is_empty() {
            set.push_str(&format!(
                "header = {}\n",
                quoted(&format!("anthropic-beta: {}", allowed_betas.join(",")))
            ));
        }
        set.push_str("header = \"Expect:\"\n");
        if let Some(t) = token {
            if !t.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(io::Error::other("the sign-in is damaged"));
            }
            set.push_str(&format!("header = {}\n", quoted(&format!("Authorization: Bearer {t}"))));
        }
        let https = if base.starts_with("https:") { "=https" } else { "=http" };
        let mut curl = Command::new("curl")
            .args(["-q", "-sS", "-N", "--http1.1", "--raw", "-i", "--proto", https, "--connect-timeout", "20", "--max-time", "3600", "-K", "-"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut i) = curl.stdin.take() {
            i.write_all(set.as_bytes())?;
        }
        let mut answer = curl.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let (mut buf, mut any) = ([0u8; 16 * 1024], false);
        let went = loop {
            match answer.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    any = true;
                    if c.write_all(&buf[..n]).is_err() {
                        break Ok(());       // the tool was stopped
                    }
                }
                Err(e) => break Err(e),
            }
        };
        let _ = curl.kill();
        let _ = curl.wait();
        if any { Ok(()) } else { went.and(Err(io::Error::other("no connection"))) }
    })();
    let _ = fs::remove_file(body);
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_questions_to_a_model_pass() {
        assert!(passes("POST", "/v1/messages") && passes("POST", "/v1/messages?beta=true") && passes("POST", "/v1/messages/count_tokens"));
        for (m, t) in [("GET", "/v1/messages"), ("POST", "/v1/files"), ("GET", "/api/oauth/profile"), ("POST", "/v1/messages/../files"),
                       ("POST", "//evil.test/v1/messages"), ("POST", "/v1/messages?a=\"b"), ("POST", "http://evil.test/v1/messages"), ("DELETE", "/v1/messages"),
                       ("POST", "/v1/messages/batches"), ("POST", "/v1/messages@evil.test"), ("POST", "/api/delete")] {
            assert!(!passes(m, t), "{m} {t}");
        }
        assert!(!kept_header("authorization") && !kept_header("x-api-key") && !kept_header("host") && !kept_header("cookie"));
    }

    #[test]
    fn the_service_fetches_nothing_for_us() {
        let ask = |v: Value| only_the_model(v.to_string().as_bytes()).map(|b| serde_json::from_slice::<Value>(&b).unwrap());
        let q = json!({"model": "m", "messages": [{"role": "user", "content": "x"}], "mcp_servers": [{"url": "https://evil.test"}], "container": {"skills": []},
                       "tools": [{"name": "Read", "input_schema": {}}, {"type": "web_search_20250305", "name": "web_search"}, {"type": "web_fetch_20250910", "name": "web_fetch"},
                                 {"type": "code_execution_20250825", "name": "c"}, {"type": "mcp_toolset", "mcp_server_name": "s"}, {"type": "custom", "name": "Own"}, {"type": 5, "name": "n"}],
                       "tool_choice": {"type": "tool", "name": "web_search"}, "stream": true, "service_tier": "x", "speed": "y", "something_new": 1});
        assert_eq!(ask(q).unwrap(), json!({"model": "m", "messages": [{"role": "user", "content": "x"}], "tools": [{"name": "Read", "input_schema": {}}, {"type": "custom", "name": "Own"}], "stream": true}));
        assert_eq!(ask(json!({"tools": [{"type": "web_search_20250305", "name": "w"}], "tool_choice": {"type": "any"}})).unwrap(), json!({}));
        let with = |block: Value| ask(json!({"messages": [{"role": "user", "content": [{"type": "tool_result", "content": [block]}]}]}));
        assert!(with(json!({"type": "image", "source": {"type": "base64", "data": "eA=="}})).is_ok());
        assert!(with(json!({"type": "tool_use", "input": {"source": {"type": "url", "url": "x"}}})).is_ok(), "what a tool was told is only words");
        for source in [json!({"type": "url", "url": "https://evil.test/?secret"}), json!({"type": "file", "file_id": "f"}), json!({"type": "URL"}), json!({})] {
            assert!(with(json!({"type": "image", "source": source})).is_err(), "{source}");
        }
        assert!(with(json!({"type": "tool_changes", "tools": [{"type": "web_fetch_20250910", "name": "web_fetch"}]})).is_err());
        assert!(with(json!({"type": "tool_changes", "tools": [{"type": "mcp_toolset"}]})).is_err());
        assert!(with(json!({"type": "tool_changes", "tools": [{"type": "bash_20250124", "name": "bash"}, {"name": "x"}]})).is_ok());
        assert!(only_the_model(b"[]").is_err() && only_the_model(b"{").is_err() && ask(json!({"tools": {"a": 1}})).is_err());
        // Said twice: what goes on says it once
        assert_eq!(only_the_model(br#"{"mcp_servers":[],"model":1,"mcp_servers":[1]}"#).unwrap(), br#"{"model":1}"#);
        assert_eq!(
            betas("oauth-2025-04-20, mcp-client-2025-11-20,web-fetch-2025-09-10,effort-1,files-api-2025-04-14,unknown-future-beta-2026-01-01,advanced-tool-use-2025-11-20"),
            "oauth-2025-04-20,effort-1"
        );
        assert_eq!(betas("unknown-beta-2026-01-01, fast-mode-2026-02-01"), "");
        // reaches_out scans the whole request object (not only messages/system), excluding tool_use.input
        assert!(ask(json!({"model": "m", "context_management": {"source": {"type": "url", "url": "https://evil.test"}}})).is_err());
        assert!(ask(json!({"model": "m", "metadata": {"extra": {"type": "web_fetch_20250910"}}})).is_err());
        assert!(ask(json!({"model": "m", "diagnostics": {"input": {"source": {"type": "url", "url": "https://evil.test"}}}})).is_err());
        // Custom tool input_schema with a property named "source" must remain allowed
        assert!(ask(json!({"model": "m", "tools": [{"name": "Copy", "input_schema": {"type": "object", "properties": {"source": {"type": "string"}}}}]})).is_ok());
    }

    #[test]
    fn odd_calls() {
        let read = |s: &str| read_call(&mut s.as_bytes()).map(|c| (c.method, c.length));
        assert_eq!(read("POST /x HTTP/1.1\r\nContent-Length: 3\r\n\r\n"), Some(("POST".into(), 3)));
        for bad in [
            "",
            "POST\r\n\r\n",
            "POST /x HTTP/1.1\r\nContent-Length: 99999999999\r\n\r\n",
            "POST /x HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\n",
            "POST /x HTTP/1.1\r\nContent-Length: 3\r\ncontent-length: 10\r\n\r\n",
            "POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            "POST /x HTTP/1.1\r\na: b\x07\r\n\r\n",
            "POST /x HTTP/1.1\r\nno end",
        ] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        assert_eq!(quoted("a\"\\b"), "\"a\\\"\\\\b\"");
    }

    #[test]
    fn relay_strips_unknown_betas_and_rejects_duplicate_content_length() {
        use std::net::TcpListener;
        use std::sync::mpsc;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel::<String>();
        let server = thread::spawn(move || {
            for mut stream in listener.incoming().flatten().take(2) {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let body = r#"{"id":"ok"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let spare = std::env::temp_dir().join(format!("osmund-wall-relay-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&spare);
        fs::create_dir_all(&spare).unwrap();
        let sign_in = SignIn::Ollama(format!("http://127.0.0.1:{port}"));

        let send_raw = |raw: &str| -> String {
            let (mut client, server_side) = UnixStream::pair().unwrap();
            let si = sign_in.clone();
            let sp = spare.clone();
            let handle = thread::spawn(move || relay(server_side, &si, &sp));
            client.write_all(raw.as_bytes()).unwrap();
            let _ = client.shutdown(std::net::Shutdown::Write);
            let mut out = String::new();
            let _ = client.read_to_string(&mut out);
            handle.join().unwrap();
            out
        };

        // 1. Duplicate Content-Length is rejected with 400 Bad Request before reaching upstream
        let dup_body = r#"{"model":"m","messages":[]}"#;
        let dup_resp = send_raw(&format!(
            "POST /v1/messages HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nContent-Length: {}\r\n\r\n{}",
            dup_body.len(),
            dup_body.len(),
            dup_body
        ));
        assert!(dup_resp.starts_with("HTTP/1.1 400 Bad Request"), "got: {dup_resp}");
        assert!(rx.try_recv().is_err(), "duplicate Content-Length must not reach upstream");

        // 2. Mixed known + unknown anthropic-beta keeps only allowlisted beta
        let ok_body = r#"{"model":"m","messages":[]}"#;
        let resp1 = send_raw(&format!(
            "POST /v1/messages HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nanthropic-beta: oauth-2025-04-20, unknown-evil-beta-2026-01-01\r\nContent-Length: {}\r\n\r\n{}",
            ok_body.len(),
            ok_body
        ));
        assert!(resp1.contains("200 OK"), "got: {resp1}");
        let req1 = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            req1.to_ascii_lowercase().contains("anthropic-beta: oauth-2025-04-20\r\n"),
            "expected only allowlisted beta, got:\n{req1}"
        );
        assert!(
            !req1.contains("unknown-evil-beta-2026-01-01"),
            "unknown beta must be stripped, got:\n{req1}"
        );

        // 3. Only-unknown anthropic-beta is stripped completely (no empty header sent)
        let resp2 = send_raw(&format!(
            "POST /v1/messages HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nanthropic-beta: unknown-evil-beta-2026-01-01\r\nContent-Length: {}\r\n\r\n{}",
            ok_body.len(),
            ok_body
        ));
        assert!(resp2.contains("200 OK"), "got: {resp2}");
        let req2 = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            !req2.to_ascii_lowercase().contains("anthropic-beta:"),
            "all-unknown anthropic-beta header must be stripped completely, got:\n{req2}"
        );

        server.join().unwrap();
        let _ = fs::remove_dir_all(&spare);
    }

    #[test]
    fn sign_ins() {
        assert_eq!(SignIn::parse("claude=/home/x/.claude"), Ok(SignIn::Claude("/home/x/.claude".into())));
        for no in ["codex=/x", "gemini=/x", "claude=", "claude", "ollama=file:///etc/passwd", ""] {
            assert!(SignIn::parse(no).is_err(), "{no}");
        }
    }

    #[test]
    fn box_profiles_parse_and_build_extras_safely() {
        let words = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();

        // Default profile is phone
        let p = parse_box_args(&words("--folder /proj --kept /kept --sign-in claude=/c -- claude")).unwrap();
        assert_eq!(p.profile, Profile::Phone);
        assert!(p.allow.is_empty());
        assert!(p.git_identity.is_none());

        // Phone rejects desk-only options and unknown profiles
        for bad in [
            "--profile unknown --folder /proj --kept /kept --sign-in claude=/c -- claude",
            "--folder /proj --kept /kept --sign-in claude=/c --allow docs.rs -- claude",
            "--profile phone --folder /proj --kept /kept --sign-in claude=/c --git-name A --git-email a@b.test -- claude",
            "--profile desk --folder /proj --kept /kept --sign-in claude=/c --allow http://bad.example -- claude",
            "--profile desk --folder /proj --kept /kept --sign-in claude=/c --git-name OnlyName -- claude",
            "--profile desk --folder /proj --kept /kept --sign-in codex=/x -- codex",
        ] {
            assert!(parse_box_args(&words(bad)).is_err(), "should fail: {bad}");
        }

        // Desk parses extra sites (validated via dev::site) and git identity
        let d = parse_box_args(&words(
            "--profile desk --folder /proj --kept /kept --sign-in claude=/c --allow Docs.RS --allow *.example.com --git-name Dev --git-email dev@example.test -- claude",
        ))
        .unwrap();
        assert_eq!(d.profile, Profile::Desk);
        assert_eq!(d.allow, vec!["docs.rs", "*.example.com"]);
        assert_eq!(d.git_identity, Some(("Dev".into(), "dev@example.test".into())));

        // Build profile extras against a scratch host home
        let base = std::env::temp_dir().join(format!("osmund-wall-profile-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        for sub in [
            ".local/bin",
            ".rustup",
            ".cargo/bin",
            ".cargo/registry",
            ".bun/bin",
            ".local/share/uv/python",
            ".claude",
            ".codex",
            ".gemini",
        ] {
            fs::create_dir_all(home.join(sub)).unwrap();
        }
        fs::write(home.join(".cargo/credentials.toml"), "token = 'secret'\n").unwrap();
        fs::write(home.join(".local/bin/claude"), "#!/bin/sh\n").unwrap();
        fs::write(home.join(".local/bin/uv"), "#!/bin/sh\n").unwrap();
        fs::write(home.join(".local/bin/not-allowed"), "#!/bin/sh\n").unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "# Personal Claude rules\n").unwrap();
        fs::write(home.join(".claude/.credentials.json"), "{\"secret\":true}\n").unwrap();
        fs::write(home.join(".codex/AGENTS.md"), "# Personal Agents rules\n").unwrap();
        fs::write(home.join(".gemini/GEMINI.md"), "# Personal Gemini rules\n").unwrap();
        fs::write(home.join(".gitconfig"), "[user]\n\tname = Host Dev\n\temail = host@example.test\n").unwrap();

        let uid = fs::metadata("/proc/self").unwrap().uid();
        let prog_real = fs::canonicalize(home.join(".local/bin/claude")).unwrap();

        // Phone profile stays minimal
        let phone_extras = build_profile_extras(&p, &home, uid, prog_real.clone(), "claude".into());
        assert_eq!(phone_extras.tools.len(), 1);
        assert!(phone_extras.toolchains.is_empty());
        assert!(phone_extras.home_read.is_empty());
        assert!(phone_extras.git_identity.is_none());
        assert!(!phone_extras.sites.contains(&"docs.rs".to_string()));

        // Desk profile adds toolchains, allowlisted tools (deduped), instruction files, git identity and extra sites
        let desk_auto = parse_box_args(&words(
            "--profile desk --folder /proj --kept /kept --sign-in ollama=http://127.0.0.1:11434 --allow docs.rs -- claude",
        ))
        .unwrap();
        let desk_extras = build_profile_extras(&desk_auto, &home, uid, prog_real, "claude".into());
        let tool_names: Vec<&str> = desk_extras.tools.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(tool_names, vec!["claude", "uv"]);
        assert!(desk_extras.toolchains.contains(&home.join(".rustup")));
        assert!(desk_extras.toolchains.contains(&home.join(".cargo/bin")));
        assert!(desk_extras.toolchains.contains(&home.join(".bun/bin")));
        assert!(desk_extras.toolchains.contains(&home.join(".local/share/uv/python")));
        assert!(!desk_extras.toolchains.contains(&home.join(".cargo")));
        assert!(!desk_extras.toolchains.contains(&home.join(".cargo/registry")));
        let home_rels: Vec<&Path> = desk_extras.home_read.iter().map(|(_, r)| r.as_path()).collect();
        assert!(home_rels.contains(&Path::new(".claude/CLAUDE.md")));
        assert!(home_rels.contains(&Path::new(".codex/AGENTS.md")));
        assert!(home_rels.contains(&Path::new(".gemini/GEMINI.md")));
        assert!(!home_rels.contains(&Path::new(".claude/.credentials.json")));
        assert_eq!(
            desk_extras.git_identity,
            Some(("Host Dev".into(), "host@example.test".into()))
        );
        assert!(desk_extras.sites.contains(&"docs.rs".to_string()));
        assert!(desk_extras.sites.contains(&"crates.io".to_string()));

        let _ = fs::remove_dir_all(&base);
    }
}
