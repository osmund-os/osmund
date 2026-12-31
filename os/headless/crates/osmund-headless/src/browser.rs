//! Agentic browser automation, CDP-to-Semantic-Tree bridge, zero-dep HTML→Markdown extractor,
//! and isolated `BrowserContext` pool for OSmund Headless.
//!
//! Designed for high-density, zero-vision autonomous browsing & scraping:
//! - Converts Chrome DevTools Protocol `Accessibility.getFullAXTree` JSON directly into
//!   canonical `osmund_mcp::semantic::SemanticTree` (0 vision tokens, PII-redacted, passwords masked)
//! - Extracts clean, token-efficient Markdown + title/OpenGraph/JSON-LD from raw HTML in <100 µs
//! - Detects JS-hydrated SPA shells so agents only escalate from fast HTTP fetch to headless
//!   Chromium when JS execution is actually needed
//! - Pools isolated incognito `BrowserContext` slots per agent lease (~20 MiB per context instead
//!   of ~180 MiB per separate browser process) strictly over loopback `127.0.0.1` CDP.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use osmund_core::redact_pii_cow;
use osmund_doctor_core::json::{parse_json, JsonValue};
use osmund_mcp::is_loopback_cdp_endpoint;
use osmund_mcp::semantic::{
    SemanticActionKind, SemanticNode, SemanticRect, SemanticRole, SemanticState, SemanticTree,
};

use crate::mcp::push_json_escaped;
use crate::sandbox::validate_agent_id;

/// Estimated incremental RAM (MiB) per isolated incognito `BrowserContext` inside a shared pool.
pub const BROWSER_CONTEXT_EST_RAM_MB: u64 = 24;

/// Default maximum concurrent isolated incognito `BrowserContext`s on one headless node.
pub const DEFAULT_BROWSER_POOL_CAPACITY: usize = 32;

/// Structured, token-efficient extraction of an HTML document (0 vision tokens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedWebPage {
    pub url: String,
    pub title: String,
    pub canonical_url: Option<String>,
    pub description: Option<String>,
    pub markdown: String,
    pub open_graph: BTreeMap<String, String>,
    pub json_ld: Vec<String>,
    pub link_count: usize,
    pub raw_html_bytes: usize,
    pub needs_js_browser: bool,
    pub js_escalation_reason: Option<String>,
}

impl ExtractedWebPage {
    /// Serializes the extracted page to compact PII-redacted JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(self.markdown.len() + 384);
        out.push_str("{\"vision_tokens\":0,\"url\":\"");
        push_json_escaped(&mut out, redact_pii_cow(&self.url).as_ref());
        out.push_str("\",\"title\":\"");
        push_json_escaped(&mut out, redact_pii_cow(&self.title).as_ref());
        out.push('"');
        if let Some(canon) = &self.canonical_url {
            out.push_str(",\"canonical_url\":\"");
            push_json_escaped(&mut out, redact_pii_cow(canon).as_ref());
            out.push('"');
        }
        if let Some(desc) = &self.description {
            out.push_str(",\"description\":\"");
            push_json_escaped(&mut out, redact_pii_cow(desc).as_ref());
            out.push('"');
        }
        out.push_str(",\"open_graph\":{");
        for (idx, (k, v)) in self.open_graph.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('"');
            push_json_escaped(&mut out, k);
            out.push_str("\":\"");
            push_json_escaped(&mut out, redact_pii_cow(v).as_ref());
            out.push('"');
        }
        out.push_str("},\"json_ld\":[");
        for (idx, block) in self.json_ld.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('"');
            push_json_escaped(&mut out, redact_pii_cow(block).as_ref());
            out.push('"');
        }
        let _ = write!(
            out,
            "],\"link_count\":{},\"raw_html_bytes\":{},\"markdown_bytes\":{},\"needs_js_browser\":{}",
            self.link_count,
            self.raw_html_bytes,
            self.markdown.len(),
            self.needs_js_browser
        );
        if let Some(reason) = &self.js_escalation_reason {
            out.push_str(",\"js_escalation_reason\":\"");
            push_json_escaped(&mut out, reason);
            out.push('"');
        }
        out.push_str(",\"markdown\":\"");
        push_json_escaped(&mut out, redact_pii_cow(&self.markdown).as_ref());
        out.push_str("\"}");
        out
    }
}

/// Extracts clean Markdown, title, OpenGraph, JSON-LD, and SPA JS-escalation signal from raw HTML
/// in a single linear pass with zero external dependencies.
pub fn extract_web_page(url: &str, html: &str) -> ExtractedWebPage {
    let mut title = String::new();
    let mut canonical_url: Option<String> = None;
    let mut description: Option<String> = None;
    let mut open_graph: BTreeMap<String, String> = BTreeMap::new();
    let mut json_ld: Vec<String> = Vec::new();
    let mut markdown = String::with_capacity((html.len() / 4).clamp(256, 65_536));
    let mut link_count = 0usize;
    let mut has_spa_marker = false;

    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut skip_tag: Option<&'static str> = None;
    let mut in_title = false;
    let mut in_json_ld = false;
    let mut json_ld_buf = String::new();
    let mut in_pre = false;
    let mut pending_href: Option<String> = None;
    let mut link_text_buf = String::new();
    let mut last_was_space = true;

    while i < len {
        if bytes[i] == b'<' {
            // HTML comment <!-- ... -->
            if i + 4 <= len && &bytes[i..i + 4] == b"<!--" {
                if let Some(end) = find_subslice(&bytes[i + 4..], b"-->") {
                    i += 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }

            let Some(rel_end) = find_byte(&bytes[i + 1..], b'>') else {
                break;
            };
            let raw_tag = &html[i + 1..i + 1 + rel_end];
            i += rel_end + 2;

            let trimmed = raw_tag.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
                continue;
            }

            let is_close = trimmed.starts_with('/');
            let tag_body = if is_close {
                trimmed[1..].trim_start()
            } else {
                trimmed
            };
            let name_end = tag_body
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(tag_body.len());
            let tag_name = tag_body[..name_end].to_ascii_lowercase();
            let attrs = &tag_body[name_end..];

            if let Some(skip) = skip_tag {
                if is_close && tag_name == skip {
                    if in_json_ld {
                        let cleaned = json_ld_buf.trim();
                        if !cleaned.is_empty() {
                            json_ld.push(cleaned.to_string());
                        }
                        json_ld_buf.clear();
                        in_json_ld = false;
                    }
                    skip_tag = None;
                }
                continue;
            }

            if !is_close {
                match tag_name.as_str() {
                    "script" => {
                        if let Some(ty) = extract_attr(attrs, "type") {
                            if ty.eq_ignore_ascii_case("application/ld+json") {
                                in_json_ld = true;
                                json_ld_buf.clear();
                            }
                        }
                        if attrs.contains("__NEXT_DATA__") || attrs.contains("__NUXT__") {
                            has_spa_marker = true;
                        }
                        skip_tag = Some("script");
                        continue;
                    }
                    "style" => {
                        skip_tag = Some("style");
                        continue;
                    }
                    "noscript" => {
                        skip_tag = Some("noscript");
                        continue;
                    }
                    "svg" => {
                        skip_tag = Some("svg");
                        continue;
                    }
                    "title" => {
                        in_title = true;
                        continue;
                    }
                    "meta" => {
                        let name_attr = extract_attr(attrs, "name");
                        let prop_attr = extract_attr(attrs, "property");
                        let content_attr = extract_attr(attrs, "content");
                        if let Some(content) = content_attr {
                            let decoded = decode_html_entities(&content);
                            if let Some(n) = name_attr {
                                if n.eq_ignore_ascii_case("description") && description.is_none() {
                                    description = Some(decoded.clone());
                                }
                            }
                            if let Some(p) = prop_attr {
                                if p.starts_with("og:") {
                                    open_graph.insert(p, decoded);
                                }
                            }
                        }
                        continue;
                    }
                    "link" => {
                        if let Some(rel) = extract_attr(attrs, "rel") {
                            if rel.eq_ignore_ascii_case("canonical") && canonical_url.is_none() {
                                canonical_url =
                                    extract_attr(attrs, "href").map(|h| decode_html_entities(&h));
                            }
                        }
                        continue;
                    }
                    "div" => {
                        if let Some(id_val) = extract_attr(attrs, "id") {
                            if matches!(id_val.as_str(), "root" | "app" | "__next" | "__nuxt") {
                                has_spa_marker = true;
                            }
                        }
                        ensure_newline(&mut markdown);
                        last_was_space = true;
                        continue;
                    }
                    "h1" => {
                        ensure_blank_line(&mut markdown);
                        markdown.push_str("# ");
                        last_was_space = true;
                    }
                    "h2" => {
                        ensure_blank_line(&mut markdown);
                        markdown.push_str("## ");
                        last_was_space = true;
                    }
                    "h3" => {
                        ensure_blank_line(&mut markdown);
                        markdown.push_str("### ");
                        last_was_space = true;
                    }
                    "h4" | "h5" | "h6" => {
                        ensure_blank_line(&mut markdown);
                        markdown.push_str("#### ");
                        last_was_space = true;
                    }
                    "p" | "section" | "article" | "main" | "header" | "footer" | "tr" => {
                        ensure_blank_line(&mut markdown);
                        last_was_space = true;
                    }
                    "br" => {
                        markdown.push('\n');
                        last_was_space = true;
                    }
                    "li" => {
                        ensure_newline(&mut markdown);
                        markdown.push_str("- ");
                        last_was_space = true;
                    }
                    "td" | "th" => {
                        if !markdown.ends_with('\n') && !markdown.is_empty() {
                            markdown.push_str(" | ");
                        }
                        last_was_space = true;
                    }
                    "pre" => {
                        ensure_blank_line(&mut markdown);
                        markdown.push_str("```\n");
                        in_pre = true;
                        last_was_space = true;
                    }
                    "code" if !in_pre => {
                        markdown.push('`');
                        last_was_space = false;
                    }
                    "a" => {
                        if let Some(href) = extract_attr(attrs, "href") {
                            let h = decode_html_entities(&href);
                            if !h.is_empty() && !h.starts_with("javascript:") {
                                pending_href = Some(h);
                                link_text_buf.clear();
                                link_count += 1;
                            }
                        }
                    }
                    _ => {}
                }
            } else {
                match tag_name.as_str() {
                    "title" => in_title = false,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "li" | "tr" => {
                        ensure_newline(&mut markdown);
                        last_was_space = true;
                    }
                    "pre" => {
                        if !markdown.ends_with('\n') {
                            markdown.push('\n');
                        }
                        markdown.push_str("```\n");
                        in_pre = false;
                        last_was_space = true;
                    }
                    "code" if !in_pre => {
                        markdown.push('`');
                    }
                    "a" => {
                        if let Some(href) = pending_href.take() {
                            let label = link_text_buf.trim();
                            if !label.is_empty() {
                                if !last_was_space && !markdown.is_empty() {
                                    markdown.push(' ');
                                }
                                markdown.push('[');
                                markdown.push_str(label);
                                markdown.push_str("](");
                                markdown.push_str(&href);
                                markdown.push(')');
                                last_was_space = false;
                            }
                            link_text_buf.clear();
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        // Plain text run up to next '<'
        let next_lt = find_byte(&bytes[i..], b'<').unwrap_or(len - i);
        let chunk = &html[i..i + next_lt];
        i += next_lt;

        if in_json_ld {
            json_ld_buf.push_str(chunk);
            continue;
        }
        if skip_tag.is_some() {
            continue;
        }

        let decoded = decode_html_entities(chunk);
        if in_title {
            title.push_str(&decoded);
            continue;
        }
        if pending_href.is_some() {
            let start_empty = link_text_buf.is_empty();
            push_collapsed_ws(&mut link_text_buf, &decoded, start_empty);
            continue;
        }
        if in_pre {
            markdown.push_str(&decoded);
            last_was_space = decoded.ends_with(char::is_whitespace);
        } else {
            last_was_space = push_collapsed_ws(&mut markdown, &decoded, last_was_space);
        }
    }

    let cleaned_title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned_md = markdown.trim().to_string();
    let visible_chars = cleaned_md.chars().filter(|c| !c.is_whitespace()).count();

    let (needs_js_browser, js_escalation_reason) = if visible_chars < 80 && has_spa_marker {
        (
            true,
            Some("SPA root container detected with <80 visible characters; escalate to pooled headless Chromium".into()),
        )
    } else if visible_chars < 40 && html.len() > 2048 {
        (
            true,
            Some("large HTML shell with <40 visible characters; likely JS-rendered".into()),
        )
    } else {
        (false, None)
    };

    ExtractedWebPage {
        url: url.to_string(),
        title: cleaned_title,
        canonical_url,
        description,
        markdown: cleaned_md,
        open_graph,
        json_ld,
        link_count,
        raw_html_bytes: html.len(),
        needs_js_browser,
        js_escalation_reason,
    }
}

/// Converts a Chrome DevTools Protocol `Accessibility.getFullAXTree` JSON response into a
/// canonical `osmund_mcp::semantic::SemanticTree` (0 vision tokens, password-masked).
pub fn ax_tree_to_semantic_tree(
    surface_id: &str,
    page_url: &str,
    cdp_ax_json: &str,
    timestamp_unix_ms: u64,
) -> Result<SemanticTree, String> {
    let parsed = parse_json(cdp_ax_json).map_err(|e| format!("invalid CDP AXTree JSON: {e}"))?;
    let JsonValue::Object(root_obj) = parsed else {
        return Err("expected JSON object from CDP Accessibility.getFullAXTree".into());
    };

    let nodes_val = root_obj
        .get("result")
        .and_then(JsonValue::as_object)
        .and_then(|r| r.get("nodes"))
        .or_else(|| root_obj.get("nodes"))
        .ok_or_else(|| "missing 'nodes' array in CDP AXTree payload".to_string())?;

    let JsonValue::Array(raw_nodes) = nodes_val else {
        return Err("'nodes' field in CDP AXTree must be an array".into());
    };

    let mut root = SemanticNode::new(
        "cdp-root",
        SemanticRole::Window,
        redact_pii_cow(page_url).into_owned(),
    );
    root.rect = SemanticRect::new(0, 0, 1280, 720);
    root.state.enabled = true;
    root.state.visible = true;
    root.actions = vec![SemanticActionKind::Observe, SemanticActionKind::Find];
    root.ipc_target = Some("browser".into());

    let mut focused_node_id: Option<String> = None;

    for (idx, item) in raw_nodes.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj
            .get("ignored")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let node_id = obj
            .get_str("nodeId")
            .map(str::to_string)
            .unwrap_or_else(|| format!("ax-{idx}"));
        let ax_role = obj
            .get("role")
            .and_then(JsonValue::as_object)
            .and_then(|r| r.get_str("value"))
            .unwrap_or("generic");
        let name = obj
            .get("name")
            .and_then(JsonValue::as_object)
            .and_then(|n| n.get_str("value"))
            .unwrap_or("");
        let value = obj
            .get("value")
            .and_then(JsonValue::as_object)
            .and_then(|v| v.get_str("value"))
            .map(str::to_string);

        let role = map_cdp_role(ax_role);
        if name.is_empty()
            && value.is_none()
            && matches!(role, SemanticRole::Custom | SemanticRole::Panel)
        {
            continue;
        }

        let mut node = SemanticNode::new(
            format!("ax-{node_id}"),
            role,
            redact_pii_cow(name).into_owned(),
        );
        node.state = SemanticState {
            enabled: true,
            visible: true,
            password: role == SemanticRole::PasswordField,
            ..SemanticState::default()
        };

        if let Some(JsonValue::Array(props)) = obj.get("properties") {
            for p in props {
                if let Some(po) = p.as_object() {
                    let pname = po.get_str("name").unwrap_or("");
                    let pval = po.get("value").and_then(JsonValue::as_object);
                    match pname {
                        "focused" => {
                            if pval
                                .and_then(|v| v.get("value"))
                                .and_then(JsonValue::as_bool)
                                .unwrap_or(false)
                            {
                                node.state.focused = true;
                                focused_node_id = Some(node.id.clone());
                            }
                        }
                        "disabled" => {
                            if pval
                                .and_then(|v| v.get("value"))
                                .and_then(JsonValue::as_bool)
                                .unwrap_or(false)
                            {
                                node.state.enabled = false;
                            }
                        }
                        "checked" => {
                            let is_checked = pval
                                .and_then(|v| v.get_str("value"))
                                .map(|s| s == "true")
                                .unwrap_or(false);
                            node.state.checked = Some(is_checked);
                        }
                        "expanded" => {
                            let is_exp = pval
                                .and_then(|v| v.get("value"))
                                .and_then(JsonValue::as_bool)
                                .unwrap_or(false);
                            node.state.expanded = Some(is_exp);
                        }
                        _ => {}
                    }
                }
            }
        }

        if let Some(val) = value {
            if node.state.password {
                node.text = Some("<REDACTED_SECRET>".into());
                node.state.value = Some("<REDACTED_SECRET>".into());
            } else {
                let safe = redact_pii_cow(&val).into_owned();
                node.text = Some(safe.clone());
                node.state.value = Some(safe);
            }
        }

        node.actions = match role {
            SemanticRole::Button
            | SemanticRole::Link
            | SemanticRole::MenuItem
            | SemanticRole::Tab => {
                vec![
                    SemanticActionKind::Click,
                    SemanticActionKind::Hover,
                    SemanticActionKind::Focus,
                ]
            }
            SemanticRole::TextField | SemanticRole::PasswordField => vec![
                SemanticActionKind::Click,
                SemanticActionKind::Focus,
                SemanticActionKind::Type,
                SemanticActionKind::Key,
            ],
            SemanticRole::Checkbox | SemanticRole::Toggle | SemanticRole::RadioButton => {
                vec![SemanticActionKind::Click, SemanticActionKind::Focus]
            }
            SemanticRole::ScrollArea => vec![SemanticActionKind::Scroll],
            _ => vec![SemanticActionKind::Focus],
        };
        node.ipc_target = Some("browser".into());
        root.children.push(node);
    }

    Ok(SemanticTree {
        surface_id: surface_id.to_string(),
        app_id: "osmund-headless-browser".into(),
        layout_id: "osmund".into(),
        timestamp_unix_ms,
        focused_node_id,
        root,
    })
}

/// Queries a strictly loopback-only Chromium CDP `/json/version` endpoint (`127.0.0.1` / `localhost`).
pub fn probe_loopback_cdp_version(endpoint: &str, timeout_ms: u64) -> Result<String, String> {
    if !is_loopback_cdp_endpoint(endpoint) {
        return Err(format!("non-loopback CDP endpoint rejected: {endpoint}"));
    }
    let addr = extract_loopback_host_port(endpoint)?;
    let mut stream = TcpStream::connect(&addr)
        .map_err(|e| format!("failed to connect to loopback CDP {addr}: {e}"))?;
    let dur = Some(Duration::from_millis(timeout_ms.max(100)));
    let _ = stream.set_read_timeout(dur);
    let _ = stream.set_write_timeout(dur);
    let req = format!("GET /json/version HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("CDP HTTP write failed: {e}"))?;
    let mut buf = Vec::with_capacity(1024);
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    if let Some((_, body)) = text.split_once("\r\n\r\n") {
        Ok(body.trim().to_string())
    } else {
        Err("malformed HTTP response from loopback CDP endpoint".into())
    }
}

/// Isolated incognito `BrowserContext` lease inside a shared headless Chromium pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledBrowserContext {
    pub agent_id: String,
    pub context_id: String,
    pub cdp_endpoint: String,
    pub incognito: bool,
    pub est_ram_mb: u64,
    pub acquired_unix: u64,
}

/// Bounded pool of isolated incognito `BrowserContext`s sharing one hardened Chromium process
/// inside `osmund-agent.slice` (~24 MiB/context instead of ~180 MiB per standalone Chromium).
#[derive(Debug, Clone)]
pub struct BrowserContextPool {
    cdp_endpoint: String,
    max_contexts: usize,
    next_seq: u64,
    active: BTreeMap<String, PooledBrowserContext>,
}

impl BrowserContextPool {
    pub fn new(cdp_endpoint: impl Into<String>, max_contexts: usize) -> Result<Self, String> {
        let ep = cdp_endpoint.into();
        if !is_loopback_cdp_endpoint(&ep) {
            return Err(format!("non-loopback CDP endpoint rejected: {ep}"));
        }
        Ok(Self {
            cdp_endpoint: ep,
            max_contexts: max_contexts.clamp(1, 256),
            next_seq: 1,
            active: BTreeMap::new(),
        })
    }

    pub fn acquire(
        &mut self,
        agent_id: &str,
        now_unix: u64,
    ) -> Result<PooledBrowserContext, String> {
        validate_agent_id(agent_id)?;
        if let Some(existing) = self.active.get(agent_id) {
            return Ok(existing.clone());
        }
        if self.active.len() >= self.max_contexts {
            return Err(format!(
                "browser context pool exhausted ({}/{} active contexts)",
                self.active.len(),
                self.max_contexts
            ));
        }
        let ctx_id = format!("ctx-{}-{:04}", agent_id, self.next_seq);
        self.next_seq += 1;
        let slot = PooledBrowserContext {
            agent_id: agent_id.to_string(),
            context_id: ctx_id,
            cdp_endpoint: self.cdp_endpoint.clone(),
            incognito: true,
            est_ram_mb: BROWSER_CONTEXT_EST_RAM_MB,
            acquired_unix: now_unix,
        };
        self.active.insert(agent_id.to_string(), slot.clone());
        Ok(slot)
    }

    pub fn release(&mut self, agent_id: &str) -> Option<PooledBrowserContext> {
        self.active.remove(agent_id)
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    pub fn capacity(&self) -> usize {
        self.max_contexts
    }

    pub fn estimated_total_ram_mb(&self) -> u64 {
        // ~110 MiB shared base Chromium process + 24 MiB per active incognito BrowserContext
        if self.active.is_empty() {
            0
        } else {
            110 + (self.active.len() as u64) * BROWSER_CONTEXT_EST_RAM_MB
        }
    }

    pub fn to_status_json(&self) -> String {
        let mut out = String::with_capacity(256 + self.active.len() * 128);
        out.push_str("{\"cdp_endpoint\":\"");
        push_json_escaped(&mut out, &self.cdp_endpoint);
        let _ = write!(
            out,
            "\",\"active_contexts\":{},\"max_contexts\":{},\"est_total_ram_mb\":{},\"contexts\":[",
            self.active.len(),
            self.max_contexts,
            self.estimated_total_ram_mb()
        );
        for (idx, ctx) in self.active.values().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"agent_id\":\"");
            push_json_escaped(&mut out, &ctx.agent_id);
            out.push_str("\",\"context_id\":\"");
            push_json_escaped(&mut out, &ctx.context_id);
            let _ = write!(
                out,
                "\",\"incognito\":{},\"est_ram_mb\":{}}}",
                ctx.incognito, ctx.est_ram_mb
            );
        }
        out.push_str("]}");
        out
    }
}

fn map_cdp_role(ax_role: &str) -> SemanticRole {
    match ax_role {
        "RootWebArea" | "WebArea" => SemanticRole::Window,
        "button" => SemanticRole::Button,
        "link" => SemanticRole::Link,
        "textbox" | "searchbox" | "combobox" => SemanticRole::TextField,
        "password" => SemanticRole::PasswordField,
        "checkbox" => SemanticRole::Checkbox,
        "switch" => SemanticRole::Toggle,
        "radio" => SemanticRole::RadioButton,
        "slider" => SemanticRole::Slider,
        "listitem" => SemanticRole::ListItem,
        "menuitem" => SemanticRole::MenuItem,
        "tab" => SemanticRole::Tab,
        "dialog" | "alertdialog" => SemanticRole::Dialog,
        "toolbar" | "navigation" => SemanticRole::Toolbar,
        "menu" => SemanticRole::Menu,
        "img" | "image" => SemanticRole::Image,
        "StaticText" | "heading" => SemanticRole::Label,
        "region" | "main" | "article" => SemanticRole::Panel,
        _ => SemanticRole::Custom,
    }
}

fn extract_loopback_host_port(endpoint: &str) -> Result<String, String> {
    let stripped = endpoint
        .strip_prefix("http://")
        .or_else(|| endpoint.strip_prefix("ws://"))
        .ok_or_else(|| format!("unsupported loopback CDP scheme: {endpoint}"))?;
    let host_port = stripped.split('/').next().unwrap_or("");
    if host_port.is_empty() {
        return Err("missing host:port in CDP endpoint".into());
    }
    Ok(host_port.to_string())
}

fn find_byte(haystack: &[u8], needle: u8) -> Option<usize> {
    haystack.iter().position(|&b| b == needle)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let needle = format!("{name}=");
    let mut pos = 0usize;
    while let Some(idx) = lower[pos..].find(&needle) {
        let abs = pos + idx;
        if abs > 0 {
            let prev = attrs.as_bytes()[abs - 1];
            if !prev.is_ascii_whitespace() {
                pos = abs + needle.len();
                continue;
            }
        }
        let val_start = abs + needle.len();
        let rest = attrs[val_start..].trim_start();
        if let Some(first) = rest.as_bytes().first().copied() {
            if first == b'"' || first == b'\'' {
                let inner = &rest[1..];
                if let Some(end) = inner.find(first as char) {
                    return Some(inner[..end].to_string());
                }
            } else {
                let end = rest
                    .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                    .unwrap_or(rest.len());
                return Some(rest[..end].to_string());
            }
        }
        return None;
    }
    None
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = find_byte(&bytes[i + 1..], b';') {
                if semi <= 10 {
                    let ent = &input[i + 1..i + 1 + semi];
                    let decoded = match ent {
                        "amp" => Some("&".to_string()),
                        "lt" => Some("<".to_string()),
                        "gt" => Some(">".to_string()),
                        "quot" => Some("\"".to_string()),
                        "apos" | "#39" => Some("'".to_string()),
                        "nbsp" => Some(" ".to_string()),
                        _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                            u32::from_str_radix(&ent[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                                .map(|c| c.to_string())
                        }
                        _ if ent.starts_with('#') => ent[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string()),
                        _ => None,
                    };
                    if let Some(s) = decoded {
                        out.push_str(&s);
                        i += semi + 2;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn push_collapsed_ws(out: &mut String, text: &str, mut last_was_space: bool) -> bool {
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(ch);
            last_was_space = false;
        }
    }
    last_was_space
}

fn ensure_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    if out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_markdown_extracts_clean_signal_og_jsonld_and_strips_scripts() {
        let html = r#"<!doctype html>
<html>
<head>
  <title>OSmund &amp; Headless Docs</title>
  <meta name="description" content="Fast agent runtime">
  <meta property="og:title" content="OSmund Headless">
  <link rel="canonical" href="https://osmund.uk/headless/">
  <style>body { color: red; }</style>
  <script>alert("secret_js_noise")</script>
  <script type="application/ld+json">{"@type":"SoftwareApplication","name":"OSmund"}</script>
</head>
<body>
  <h1>Welcome to OSmund</h1>
  <p>Zero-vision browsing with <a href="https://osmund.uk">OSmund Docs</a> &amp; Bubblewrap.</p>
  <ul><li>138 MiB idle RAM</li><li>0 vision tokens</li></ul>
  <pre>cargo test --workspace</pre>
</body>
</html>"#;

        let page = extract_web_page("https://osmund.uk/headless", html);
        assert_eq!(page.title, "OSmund & Headless Docs");
        assert_eq!(
            page.canonical_url.as_deref(),
            Some("https://osmund.uk/headless/")
        );
        assert_eq!(page.description.as_deref(), Some("Fast agent runtime"));
        assert_eq!(
            page.open_graph.get("og:title").map(String::as_str),
            Some("OSmund Headless")
        );
        assert_eq!(page.json_ld.len(), 1);
        assert!(page.json_ld[0].contains("SoftwareApplication"));
        assert!(!page.markdown.contains("secret_js_noise"));
        assert!(!page.markdown.contains("color: red"));
        assert!(page.markdown.contains("# Welcome to OSmund"));
        assert!(page.markdown.contains("[OSmund Docs](https://osmund.uk)"));
        assert!(page.markdown.contains("- 138 MiB idle RAM"));
        assert!(page.markdown.contains("cargo test --workspace"));
        assert!(!page.needs_js_browser);
        assert!(page.to_json().contains("\"vision_tokens\":0"));
    }

    #[test]
    fn spa_shell_triggers_js_browser_escalation_signal() {
        let spa = r#"<html><head><title>App</title></head><body><div id="root"></div><script src="/bundle.js"></script></body></html>"#;
        let page = extract_web_page("https://app.example.com", spa);
        assert!(page.needs_js_browser);
        assert!(page.js_escalation_reason.is_some());
    }

    #[test]
    fn cdp_ax_tree_converts_to_redacted_semantic_tree_with_password_masking() {
        let ax_json = r#"{
          "result": {
            "nodes": [
              {"nodeId":"1","ignored":false,"role":{"value":"RootWebArea"},"name":{"value":"Sign in"}},
              {"nodeId":"2","ignored":false,"role":{"value":"textbox"},"name":{"value":"Email"},"value":{"value":"alice@osmund.uk"},"properties":[{"name":"focused","value":{"value":true}}]},
              {"nodeId":"3","ignored":false,"role":{"value":"password"},"name":{"value":"Password"},"value":{"value":"super-secret-pw"}},
              {"nodeId":"4","ignored":false,"role":{"value":"button"},"name":{"value":"Continue"}}
            ]
          }
        }"#;
        let tree = ax_tree_to_semantic_tree(
            "wayland-osmund-w1",
            "https://example.com/login",
            ax_json,
            12345,
        )
        .unwrap();
        assert_eq!(tree.focused_node_id.as_deref(), Some("ax-2"));
        let json = tree.to_json_redacted();
        assert!(!json.contains("alice@osmund.uk"));
        assert!(!json.contains("super-secret-pw"));
        assert!(json.contains("<REDACTED_EMAIL>"));
        assert!(json.contains("<REDACTED_SECRET>"));
        assert!(json.contains("Continue"));
    }

    #[test]
    fn browser_context_pool_enforces_loopback_capacity_and_cleanup() {
        assert!(BrowserContextPool::new("http://192.168.1.50:9222", 8).is_err());

        let mut pool = BrowserContextPool::new("http://127.0.0.1:19222", 2).unwrap();
        assert_eq!(pool.estimated_total_ram_mb(), 0);
        let c1 = pool.acquire("worker-1", 100).unwrap();
        let c2 = pool.acquire("worker-2", 101).unwrap();
        assert_ne!(c1.context_id, c2.context_id);
        assert!(c1.incognito);
        assert_eq!(pool.active_count(), 2);
        assert_eq!(pool.estimated_total_ram_mb(), 158);
        assert!(pool.acquire("worker-3", 102).is_err());

        pool.release("worker-1").unwrap();
        assert_eq!(pool.active_count(), 1);
        assert!(pool.acquire("worker-3", 103).is_ok());
    }
}
