use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{
    encode_project_folder, floor_char_boundary, format_project_path, resume_command, shell_cd,
    shell_quote,
};

use super::Harness;

#[derive(Debug, Clone)]
pub struct ParsedTurn {
    pub seq: i64,
    pub timestamp: String,
    pub role: String,
    pub tool_name: Option<String>,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct SessionPatch {
    pub session_id: String,
    pub harness: Harness,
    pub profile: String,
    pub project_path: Option<String>,
    pub git_branch: Option<String>,
    pub title: Option<String>,
    pub started_at: Option<String>,
    pub updated_at: Option<String>,
    pub is_subagent: bool,
    pub parent_session_id: Option<String>,
    pub preview: Option<String>,
    pub source_path: String,
    pub resume_cmd: Option<String>,
    pub turns: Vec<ParsedTurn>,
    pub new_byte_offset: u64,
    pub last_seq: i64,
    pub file_size: u64,
    pub mtime_ns: i64,
    pub full_replace: bool,
    pub malformed_lines: usize,
    pub skip_reason: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct AgySummary {
    pub title: String,
    pub project_path: String,
    pub agent_name: String,
    pub parent_conversation_id: String,
    pub last_modified_time: String,
}

#[derive(Debug, Clone)]
pub struct ClaudeIndexMeta {
    pub project_path: String,
    pub summary: String,
}

pub fn load_agy_summaries(agy_dir: &Path) -> HashMap<String, AgySummary> {
    let mut map = HashMap::new();
    let db_path = agy_dir.join("conversation_summaries.db");
    if !db_path.is_file() {
        return map;
    }
    let uri = format!("file:{}?mode=ro&immutable=1", db_path.display());
    let Ok(conn) = Connection::open_with_flags(
        &uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) else {
        return map;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title, workspace_uris, agent_name,
                parent_conversation_id, last_modified_time
         FROM conversation_summaries",
    ) else {
        return map;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1).unwrap_or_default(),
            r.get::<_, String>(2).unwrap_or_default(),
            r.get::<_, String>(3).unwrap_or_default(),
            r.get::<_, String>(4).unwrap_or_default(),
            r.get::<_, String>(5).unwrap_or_default(),
        ))
    }) else {
        return map;
    };
    for row in rows.flatten() {
        let (conv_id, title, workspace_uris, agent_name, parent_id, last_mod) = row;
        let project_path = parse_agy_workspace_uri(&workspace_uris);
        map.insert(
            conv_id,
            AgySummary {
                title,
                project_path,
                agent_name,
                parent_conversation_id: parent_id,
                last_modified_time: normalize_timestamp(&last_mod),
            },
        );
    }
    map
}

fn parse_agy_workspace_uri(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<String>>(trimmed)
            .ok()
            .and_then(|v| v.into_iter().next())
            .unwrap_or_default()
    } else {
        trimmed.to_string()
    };
    first.strip_prefix("file://").unwrap_or(&first).to_string()
}

pub fn load_claude_index_meta(config_dirs: &[PathBuf]) -> HashMap<String, ClaudeIndexMeta> {
    let mut map = HashMap::new();
    for cfg in config_dirs {
        let projects = cfg.join("projects");
        let Ok(entries) = fs::read_dir(&projects) else {
            continue;
        };
        for entry in entries.flatten() {
            let idx_path = entry.path().join("sessions-index.json");
            if !idx_path.is_file() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&idx_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let orig_path = val
                .get("originalPath")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let Some(arr) = val.get("entries").and_then(|v| v.as_array()) else {
                continue;
            };
            for item in arr {
                let Some(sid) = item.get("sessionId").and_then(|v| v.as_str()) else {
                    continue;
                };
                if sid.is_empty() {
                    continue;
                }
                let proj = item
                    .get("projectPath")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&orig_path)
                    .to_string();
                let summary = item
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                map.insert(
                    sid.to_string(),
                    ClaudeIndexMeta {
                        project_path: proj,
                        summary,
                    },
                );
            }
        }
    }
    map
}

// ─── Shared Helpers ─────────────────────────────────────────────────

#[inline]
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[inline]
fn should_full_replace(start_offset: u64, file_size: u64, prev_file_size: Option<u64>) -> bool {
    start_offset == 0
        || start_offset > file_size
        || prev_file_size.is_some_and(|prev| file_size < prev)
}

fn parse_jsonl_line(
    line_buf: &[u8],
    ends_with_nl: bool,
    strict: bool,
    maybe_relevant: impl FnOnce(&[u8]) -> bool,
    byte_offset: &mut u64,
    malformed_lines: &mut usize,
) -> Option<Value> {
    let n = line_buf.len() as u64;
    if strict {
        if line_buf.iter().all(u8::is_ascii_whitespace) {
            if ends_with_nl {
                *byte_offset += n;
            }
            return None;
        }
        match serde_json::from_slice::<Value>(line_buf) {
            Ok(v) if v.is_object() => {
                *byte_offset += n;
                Some(v)
            }
            _ => {
                *malformed_lines += 1;
                if ends_with_nl {
                    *byte_offset += n;
                }
                None
            }
        }
    } else {
        if !maybe_relevant(line_buf) {
            if ends_with_nl {
                *byte_offset += n;
            }
            return None;
        }
        match serde_json::from_slice::<Value>(line_buf) {
            Ok(v) => {
                *byte_offset += n;
                Some(v)
            }
            Err(_) => {
                if ends_with_nl {
                    *byte_offset += n;
                }
                None
            }
        }
    }
}

pub fn sanitize_text(s: &str) -> String {
    if s.contains('\0') {
        s.replace('\0', "")
    } else {
        s.to_string()
    }
}

/// Remove inline `<system-reminder>...</system-reminder>` blocks injected into
/// Claude Code user messages and tool results so they do not pollute FTS5 or snippets.
pub fn strip_system_reminders(s: &str) -> String {
    if !s.contains("<system-reminder>") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<system-reminder>") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "<system-reminder>".len()..];
        if let Some(end) = after.find("</system-reminder>") {
            rest = &after[end + "</system-reminder>".len()..];
        } else {
            // Unclosed tag: drop remainder
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Strip Antigravity `<USER_REQUEST>...</USER_REQUEST>`, `<ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>`,
/// and `<USER_SETTINGS_CHANGE>...</USER_SETTINGS_CHANGE>` envelopes so user prose and snippets are clean.
pub fn strip_agy_envelope(s: &str) -> String {
    let trimmed = s.trim();
    if let Some(after_open) = trimmed.strip_prefix("<USER_REQUEST>") {
        if let Some(end) = after_open.find("</USER_REQUEST>") {
            return after_open[..end].trim().to_string();
        }
        return after_open.trim().to_string();
    }
    let mut out = trimmed.to_string();
    for (open, close) in [
        ("<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>"),
        ("<USER_SETTINGS_CHANGE>", "</USER_SETTINGS_CHANGE>"),
    ] {
        while let Some(start) = out.find(open) {
            if let Some(rel_end) = out[start + open.len()..].find(close) {
                let end = start + open.len() + rel_end + close.len();
                out.replace_range(start..end, "");
            } else {
                out.truncate(start);
                break;
            }
        }
    }
    out.trim().to_string()
}

/// Returns true for synthetic harness/skill/hook/notification messages that are logged with
/// `role = "user"` but are not actual user prose (and otherwise flood 10x-weighted FTS5 prose).
pub fn is_harness_plumbing_user_turn(text: &str) -> bool {
    let t = text.trim_start();
    if t.is_empty() {
        return true;
    }
    t.starts_with("Base directory for this skill:")
        || t.starts_with("# Update Config Skill")
        || t.starts_with("# AI Multi-Model Plan Review (acpx)")
        || t.starts_with("# Claude Code Doctor")
        || t.starts_with("# Building LLM-Powered Applications with Claude")
        || t.starts_with("<task-notification>")
        || t.starts_with("<system-reminder>")
        || t.starts_with("<local-command-caveat>")
        || t.starts_with("<local-command-stdout>")
        || t.starts_with("<local-command-stderr>")
        || t.starts_with("<command-name>")
        || t.starts_with("[SYSTEM NOTIFICATION - NOT USER INPUT]")
        || t.starts_with("Stop hook feedback:")
        || t.starts_with("[Request interrupted by user")
        || t.starts_with("(Re-invocation of /")
        || t.starts_with("[cache-warmer]")
        || t.starts_with("[handback-send-enforce]")
        || t.starts_with("id-check:")
        || t.starts_with("[budget notice]")
        || t.starts_with("<fork-boilerplate>")
        || t.starts_with("Warning: apply_patch was requested via exec_command.")
}

/// Returns true for zero-signal heartbeat/keepalive/ack assistant turns (e.g. OMP `.`, `ok`, `NO_REPLY`).
pub fn is_noop_assistant_turn(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    matches!(
        t,
        "." | "ok"
            | "OK"
            | "Ok"
            | "NO_REPLY"
            | "PONG"
            | "Waiting."
            | "Waiting on CI."
            | "No response requested."
            | "No change."
    )
}

pub fn cap_content(text: String, max_bytes: usize) -> (String, bool) {
    let clean = sanitize_text(&text);
    if max_bytes == 0 || clean.len() <= max_bytes {
        return (clean, false);
    }
    let total = clean.len();
    let cut = floor_char_boundary(&clean, max_bytes);
    (
        format!("{}\n... [truncated, {} bytes total]", &clean[..cut], total),
        true,
    )
}

pub fn make_preview(text: &str) -> String {
    let collapsed: String = text
        .split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.len() <= 160 {
        collapsed
    } else {
        let cut = floor_char_boundary(&collapsed, 160);
        format!("{}...", &collapsed[..cut])
    }
}

pub fn mtime_to_iso(mtime: SystemTime) -> String {
    let dt: DateTime<Utc> = mtime.into();
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn mtime_to_ns(mtime: SystemTime) -> i64 {
    mtime
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

pub fn normalize_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.to_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    }
    // Handle space separator like "2026-12-04 01:42:41.248873+00:00"
    if trimmed.len() >= 19 && trimmed.as_bytes().get(10) == Some(&b' ') {
        let mut fixed = trimmed.to_string();
        fixed.replace_range(10..11, "T");
        if let Ok(dt) = DateTime::parse_from_rfc3339(&fixed) {
            return dt.to_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        }
        // Fallback: slice YYYY-MM-DDTHH:MM:SSZ
        return format!("{}Z", &fixed[..19]);
    }
    if trimmed.ends_with('z') {
        let mut fixed = trimmed.to_string();
        fixed.pop();
        fixed.push('Z');
        if let Ok(dt) = DateTime::parse_from_rfc3339(&fixed) {
            return dt.to_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        }
    }
    trimmed.to_string()
}

fn is_temp_project_path(p: &str) -> bool {
    p.starts_with("/tmp")
        || p.starts_with("/private/tmp")
        || p.starts_with("/var/folders")
        || p.starts_with("/private/var/folders")
        || p.starts_with("-tmp")
        || p.starts_with("-private-tmp")
        || p.starts_with("-var-folders")
        || p.starts_with("-private-var-folders")
}

/// Classify zero-signal / automated plumbing, advisor-mirror, probe, and review sessions
/// that should be watermarked as skipped rather than polluting cross-session recall.
pub fn classify_skip_reason(
    harness: Harness,
    project_path: Option<&str>,
    preview: Option<&str>,
) -> Option<&'static str> {
    if let Some(proj) = project_path
        && is_temp_project_path(proj)
    {
        return Some("temp_project_dir");
    }
    let raw_prev = preview?.trim();
    if raw_prev.is_empty() {
        return None;
    }
    let prev = raw_prev
        .strip_prefix("<USER_REQUEST>")
        .map(str::trim_start)
        .unwrap_or(raw_prev);

    match harness {
        Harness::Omp => {
            if prev.starts_with("### Session update") {
                return Some("omp:advisor_mirror");
            }
            if prev.starts_with("<file name=\"/var/folders/") || prev.contains("/T/omp-review") {
                return Some("omp:omp_review");
            }
            let lower = prev.to_ascii_lowercase();
            if lower.starts_with("reply with exactly: ok")
                || lower.starts_with("reply with the single word ok")
                || lower == "reply with ok"
                || lower.starts_with("reply with ok.")
            {
                return Some("omp:probe");
            }
            if prev.contains("voxel pagoda") || prev.contains("RFC 6902 (JSON Patch)") {
                return Some("omp:bench");
            }
        }
        Harness::Claude => {
            if prev.starts_with("[SUGGESTION MODE:")
                || prev.starts_with("Your task is to create a detailed summary of the conversation")
                || prev.starts_with("Generate a 3-5 word title")
                || (prev.starts_with("<teammate-message") && prev.contains("\"shutdown_request\""))
            {
                return Some("claude:ui_plumbing");
            }
            if prev == "Reply PONG" || prev.starts_with("Reply PONG") || prev == "Warmup" {
                return Some("claude:probe");
            }
            if prev.starts_with("Run sync-krisp") || prev.contains("name: daily-briefing") {
                return Some("claude:cron");
            }
            if prev.starts_with("Review this change for security vulnerabilities")
                || prev.starts_with("You previously flagged these candidate vulnerabilities:")
            {
                return Some("claude:security_scan");
            }
            if prev.starts_with("## Code-review verifier")
                || prev.starts_with("## Adversarial Claim Verifier")
                || prev.contains("You are The Skeptic")
                || prev.starts_with("You are a senior engineer reviewing")
                || prev.starts_with("READ-ONLY: Do not write, edit, or create any file")
                || prev.starts_with("Establish the scope of a code review.")
                || prev.starts_with("You are an adversarial fact-checker.")
                || prev.starts_with("`minimal prompt → single careful diff pass")
                || prev.starts_with("You are reviewing one task's implementation:")
                || (prev.starts_with("Review target:") && prev.contains("minimal prompt"))
                || (prev.starts_with("<teammate-message") && prev.contains("You are The "))
            {
                return Some("claude:review_seat");
            }
        }
        Harness::Codex => {
            if prev.starts_with("The following is the Codex agent history whose request action") {
                return Some("codex:guardian_review");
            }
            if prev.starts_with("You are The ")
                || prev.starts_with("Adversarial review")
                || prev.starts_with("You are a strict senior")
                || prev.starts_with("You are a senior engineer reviewing")
                || prev.starts_with("You are a test reviewer")
                || prev.starts_with("Review the current code changes")
                || prev.starts_with("READ-ONLY: Do not write")
                || prev.starts_with("You are a scoped re-reviewer")
                || prev.starts_with("You are judging bug reports")
                || prev.starts_with("<user_action> <context>User initiated a review")
                || prev.contains("[cabinet: reviewer]")
                || prev.contains("contains seeded bugs")
            {
                return Some("codex:review_seat");
            }
        }
        Harness::Agy => {
            if prev.starts_with("Return ONLY a 2-4 word lowercase tab title")
                || prev.starts_with("Current tab title: \"")
            {
                return Some("agy:tab_title");
            }
            if prev.starts_with("Harness test")
                || prev.starts_with("Run a shell command `echo hello > probe.txt`")
                || prev.starts_with("Create a file named probe.txt")
            {
                return Some("agy:probe");
            }
            if prev.starts_with("You are The Architect")
                || prev.starts_with("You are a senior engineer reviewing")
                || prev.starts_with("You are the gating reviewer")
                || prev.starts_with("READ-ONLY: Do not write, edit, or create any file")
            {
                return Some("agy:review_seat");
            }
        }
    }
    None
}

fn is_preview_worthy_user_text(text: &str) -> bool {
    let t = text.trim_start();
    if t.is_empty() || is_harness_plumbing_user_turn(t) {
        return false;
    }
    !(t.starts_with("<environment_context>")
        || t.starts_with("<permissions instructions>")
        || t.starts_with("<skills_instructions>")
        || t.starts_with("# AGENTS.md")
        || t.starts_with("<INSTRUCTIONS>"))
}

fn is_codex_boilerplate(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("<permissions instructions>")
        || t.starts_with("<skills_instructions>")
        || t.starts_with("<environment_context>")
        || t.starts_with("# AGENTS.md instructions")
        || t.starts_with("<INSTRUCTIONS>")
        || t.starts_with("<collaboration_mode>")
        || t.starts_with("<turn_aborted>")
        || t.starts_with("<recommended_plugins>")
        || t.starts_with("The following is the Codex agent history whose request action")
}

fn extract_claude_tool_result_text(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => {
            let mut parts = Vec::new();
            for item in arr {
                if let Some(t) = item.get("type").and_then(|v| v.as_str()) {
                    match t {
                        "text" => {
                            if let Some(txt) = item.get("text").and_then(|v| v.as_str()) {
                                parts.push(txt.to_string());
                            }
                        }
                        "image" => parts.push("[image]".to_string()),
                        _ => {}
                    }
                } else if let Some(s) = item.as_str() {
                    parts.push(s.to_string());
                }
            }
            parts.join("\n")
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn claude_line_maybe_relevant(line: &[u8]) -> bool {
    contains_bytes(line, b"\"type\":\"user\"")
        || contains_bytes(line, b"\"type\": \"user\"")
        || contains_bytes(line, b"\"type\":\"assistant\"")
        || contains_bytes(line, b"\"type\": \"assistant\"")
        || contains_bytes(line, b"\"type\":\"custom-title\"")
        || contains_bytes(line, b"\"type\": \"custom-title\"")
        || contains_bytes(line, b"\"type\":\"ai-title\"")
        || contains_bytes(line, b"\"type\": \"ai-title\"")
        || contains_bytes(line, b"\"type\":\"summary\"")
        || contains_bytes(line, b"\"type\": \"summary\"")
}

// ─── Claude Code Parser ─────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub fn parse_claude_file(
    path: &Path,
    profile: &str,
    config_dir: &Path,
    start_offset: u64,
    start_seq: i64,
    tool_result_cap: usize,
    index_meta: &HashMap<String, ClaudeIndexMeta>,
    prev_file_size: Option<u64>,
) -> Result<SessionPatch, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let mtime_ns = mtime_to_ns(mtime);
    let fallback_ts = mtime_to_iso(mtime);

    let full_replace = should_full_replace(start_offset, file_size, prev_file_size);
    let strict = full_replace && prev_file_size.is_some();
    let seek_pos = if full_replace { 0 } else { start_offset };
    let mut next_seq = if full_replace { 0 } else { start_seq };
    let mut malformed_lines = 0usize;

    // Determine session_id and subagent hierarchy from path
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let is_subagent = path
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == "subagents");

    let (session_id, parent_session_id, resume_target_id, project_folder_name) = if is_subagent {
        let parent_dir = path.parent().and_then(|p| p.parent());
        let parent_native = parent_dir
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        let proj_folder = parent_dir
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (
            format!("claude:{parent_native}/{stem}"),
            Some(format!("claude:{parent_native}")),
            parent_native.to_string(),
            proj_folder,
        )
    } else {
        let proj_folder = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (
            format!("claude:{stem}"),
            None,
            stem.to_string(),
            proj_folder,
        )
    };

    let idx_entry = index_meta.get(&resume_target_id);
    let mut project_path: Option<String> = idx_entry
        .map(|e| e.project_path.clone())
        .filter(|s| !s.is_empty());
    let mut canonical_project_found = project_path
        .as_deref()
        .is_some_and(|p| encode_project_folder(p) == project_folder_name);
    let mut git_branch: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary_title: Option<String> = idx_entry
        .map(|e| e.summary.clone())
        .filter(|s| !s.is_empty());
    let mut started_at: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut preview: Option<String> = None;
    let mut turns: Vec<ParsedTurn> = Vec::new();
    let mut tool_id_to_name: HashMap<String, String> = HashMap::new();

    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    if seek_pos > 0 {
        file.seek(SeekFrom::Start(seek_pos))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut byte_offset = seek_pos;
    let mut line_buf: Vec<u8> = Vec::with_capacity(8192);

    loop {
        line_buf.clear();
        let n = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        let ends_with_nl = line_buf.last() == Some(&b'\n');

        let Some(record) = parse_jsonl_line(
            &line_buf,
            ends_with_nl,
            strict,
            claude_line_maybe_relevant,
            &mut byte_offset,
            &mut malformed_lines,
        ) else {
            continue;
        };

        let Some(rec_type) = record.get("type").and_then(|v| v.as_str()) else {
            continue;
        };

        match rec_type {
            "custom-title" => {
                if let Some(t) = record.get("customTitle").and_then(|v| v.as_str()) {
                    let clean = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        custom_title = Some(clean);
                    }
                }
                continue;
            }
            "ai-title" => {
                if let Some(t) = record.get("aiTitle").and_then(|v| v.as_str()) {
                    let clean = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        ai_title = Some(clean);
                    }
                }
                continue;
            }
            "summary" => {
                if let Some(t) = record.get("summary").and_then(|v| v.as_str()) {
                    let clean = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        summary_title = Some(clean);
                    }
                }
                continue;
            }
            "user" | "assistant" => {
                if record.get("isMeta").and_then(|v| v.as_bool()) == Some(true) {
                    continue;
                }
            }
            _ => continue,
        }

        if let Some(cwd) = record.get("cwd").and_then(|v| v.as_str())
            && !cwd.is_empty()
        {
            if !canonical_project_found && encode_project_folder(cwd) == project_folder_name {
                project_path = Some(cwd.to_string());
                canonical_project_found = true;
            } else if project_path.is_none() {
                project_path = Some(cwd.to_string());
            }
        }
        if git_branch.is_none()
            && let Some(br) = record.get("gitBranch").and_then(|v| v.as_str())
            && !br.is_empty()
        {
            git_branch = Some(br.to_string());
        }

        let ts_raw = record
            .get("timestamp")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ts = {
            let norm = normalize_timestamp(ts_raw);
            if norm.is_empty() {
                fallback_ts.clone()
            } else {
                norm
            }
        };
        if started_at.is_none() {
            started_at = Some(ts.clone());
        }
        updated_at = Some(ts.clone());

        let Some(content) = record.get("message").and_then(|m| m.get("content")) else {
            continue;
        };

        match content {
            Value::String(s) => {
                let clean = strip_system_reminders(&sanitize_text(s));
                if !clean.trim().is_empty() {
                    if rec_type == "user" {
                        if is_harness_plumbing_user_turn(&clean) {
                            continue;
                        }
                        if preview.is_none() && is_preview_worthy_user_text(&clean) {
                            preview = Some(make_preview(&clean));
                        }
                    } else if rec_type == "assistant" && is_noop_assistant_turn(&clean) {
                        continue;
                    }
                    turns.push(ParsedTurn {
                        seq: next_seq,
                        timestamp: ts,
                        role: rec_type.to_string(),
                        tool_name: None,
                        content: clean,
                        truncated: false,
                    });
                    next_seq += 1;
                }
            }
            Value::Array(arr) => {
                let mut text_buf: Vec<String> = Vec::new();
                let flush_text = |text_buf: &mut Vec<String>,
                                  turns: &mut Vec<ParsedTurn>,
                                  next_seq: &mut i64,
                                  preview: &mut Option<String>| {
                    if text_buf.is_empty() {
                        return;
                    }
                    let joined = strip_system_reminders(&sanitize_text(&text_buf.join("\n")));
                    text_buf.clear();
                    if joined.trim().is_empty() {
                        return;
                    }
                    if rec_type == "user" {
                        if is_harness_plumbing_user_turn(&joined) {
                            return;
                        }
                        if preview.is_none() && is_preview_worthy_user_text(&joined) {
                            *preview = Some(make_preview(&joined));
                        }
                    } else if rec_type == "assistant" && is_noop_assistant_turn(&joined) {
                        return;
                    }
                    turns.push(ParsedTurn {
                        seq: *next_seq,
                        timestamp: ts.clone(),
                        role: rec_type.to_string(),
                        tool_name: None,
                        content: joined,
                        truncated: false,
                    });
                    *next_seq += 1;
                };

                for block in arr {
                    let Some(bt) = block.get("type").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    match bt {
                        "text" => {
                            if let Some(txt) = block.get("text").and_then(|v| v.as_str())
                                && !txt.trim().is_empty()
                            {
                                text_buf.push(txt.to_string());
                            }
                        }
                        "image" => {
                            text_buf.push("[image]".to_string());
                        }
                        "thinking" => {
                            flush_text(&mut text_buf, &mut turns, &mut next_seq, &mut preview);
                            if let Some(th) = block.get("thinking").and_then(|v| v.as_str()) {
                                let clean = sanitize_text(th);
                                if !clean.trim().is_empty() {
                                    turns.push(ParsedTurn {
                                        seq: next_seq,
                                        timestamp: ts.clone(),
                                        role: "thinking".to_string(),
                                        tool_name: None,
                                        content: clean,
                                        truncated: false,
                                    });
                                    next_seq += 1;
                                }
                            }
                        }
                        "tool_use" | "server_tool_use" => {
                            flush_text(&mut text_buf, &mut turns, &mut next_seq, &mut preview);
                            let name = block
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown")
                                .to_string();
                            if let Some(id) = block.get("id").and_then(|v| v.as_str()) {
                                tool_id_to_name.insert(id.to_string(), name.clone());
                            }
                            let input_str = block
                                .get("input")
                                .map(|v| v.to_string())
                                .unwrap_or_default();
                            let (capped, truncated) =
                                cap_content(format!("{name}: {input_str}"), tool_result_cap);
                            turns.push(ParsedTurn {
                                seq: next_seq,
                                timestamp: ts.clone(),
                                role: "tool_use".to_string(),
                                tool_name: Some(name),
                                content: capped,
                                truncated,
                            });
                            next_seq += 1;
                        }
                        "tool_result" => {
                            flush_text(&mut text_buf, &mut turns, &mut next_seq, &mut preview);
                            let raw_res = block
                                .get("content")
                                .map(extract_claude_tool_result_text)
                                .unwrap_or_default();
                            let cleaned_res = strip_system_reminders(&raw_res);
                            if !cleaned_res.trim().is_empty() {
                                let tool_name = block
                                    .get("tool_use_id")
                                    .and_then(|v| v.as_str())
                                    .and_then(|id| tool_id_to_name.get(id))
                                    .cloned();
                                let (capped, truncated) = cap_content(cleaned_res, tool_result_cap);
                                turns.push(ParsedTurn {
                                    seq: next_seq,
                                    timestamp: ts.clone(),
                                    role: "tool_result".to_string(),
                                    tool_name,
                                    content: capped,
                                    truncated,
                                });
                                next_seq += 1;
                            }
                        }
                        _ => {}
                    }
                }
                flush_text(&mut text_buf, &mut turns, &mut next_seq, &mut preview);
            }
            _ => {}
        }
    }

    let title = custom_title.or(ai_title).or(summary_title);
    let final_proj = project_path.or_else(|| {
        if full_replace && !project_folder_name.is_empty() {
            Some(project_folder_name.clone())
        } else {
            None
        }
    });
    let resume = final_proj.as_deref().map(|p| {
        let short = format_project_path(p);
        resume_command(Some(config_dir), &short, &resume_target_id)
    });

    Ok(SessionPatch {
        session_id,
        harness: Harness::Claude,
        profile: profile.to_string(),
        project_path: final_proj,
        git_branch,
        title,
        started_at: started_at.or_else(|| {
            if full_replace {
                Some(fallback_ts.clone())
            } else {
                None
            }
        }),
        updated_at: updated_at.or({
            if full_replace {
                Some(fallback_ts)
            } else {
                None
            }
        }),
        is_subagent,
        parent_session_id,
        preview,
        source_path: path.to_string_lossy().into_owned(),
        resume_cmd: resume,
        turns,
        new_byte_offset: byte_offset,
        last_seq: next_seq - 1,
        file_size,
        mtime_ns,
        full_replace,
        malformed_lines,
        skip_reason: None,
    })
}

// ─── Codex Parser ───────────────────────────────────────────────────

fn codex_line_maybe_relevant(line: &[u8]) -> bool {
    contains_bytes(line, b"\"session_meta\"")
        || contains_bytes(line, b"\"response_item\"")
        || contains_bytes(line, b"\"type\":\"message\"")
        || contains_bytes(line, b"\"type\": \"message\"")
        || contains_bytes(line, b"\"type\":\"function_call")
        || contains_bytes(line, b"\"type\": \"function_call")
}

fn codex_session_id_from_filename(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    // rollout-2026-12-03T15-55-33-<uuid> -> extract trailing UUID if present
    if let Some(rest) = stem.strip_prefix("rollout-")
        && rest.len() > 20
    {
        return rest[20..].to_string();
    }
    stem.to_string()
}

fn codex_guardian_patch(
    path: &Path,
    profile: &str,
    file_size: u64,
    mtime_ns: i64,
    malformed_lines: usize,
) -> SessionPatch {
    let id = codex_session_id_from_filename(path);
    SessionPatch {
        session_id: format!("codex:{id}"),
        harness: Harness::Codex,
        profile: profile.to_string(),
        project_path: None,
        git_branch: None,
        title: None,
        started_at: None,
        updated_at: None,
        is_subagent: true,
        parent_session_id: None,
        preview: None,
        source_path: path.to_string_lossy().into_owned(),
        resume_cmd: None,
        turns: Vec::new(),
        new_byte_offset: file_size,
        last_seq: -1,
        file_size,
        mtime_ns,
        full_replace: true,
        malformed_lines,
        skip_reason: Some("codex:guardian_review"),
    }
}

pub fn parse_codex_file(
    path: &Path,
    profile: &str,
    start_offset: u64,
    start_seq: i64,
    tool_result_cap: usize,
    prev_file_size: Option<u64>,
) -> Result<SessionPatch, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let mtime_ns = mtime_to_ns(mtime);
    let fallback_ts = mtime_to_iso(mtime);

    let full_replace = should_full_replace(start_offset, file_size, prev_file_size);
    let strict = full_replace && prev_file_size.is_some();
    let seek_pos = if full_replace { 0 } else { start_offset };
    let mut next_seq = if full_replace { 0 } else { start_seq };
    let mut malformed_lines = 0usize;

    let mut native_id = codex_session_id_from_filename(path);
    let mut project_path: Option<String> = None;
    let mut git_branch: Option<String> = None;
    let mut is_subagent = false;
    let mut seen_session_meta = false;
    let mut guardian_skip = false;
    let mut started_at: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut preview: Option<String> = None;
    let mut turns: Vec<ParsedTurn> = Vec::new();
    let mut call_id_to_name: HashMap<String, String> = HashMap::new();

    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    if seek_pos > 0 {
        file.seek(SeekFrom::Start(seek_pos))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut byte_offset = seek_pos;
    let mut line_buf: Vec<u8> = Vec::with_capacity(8192);
    let mut line_idx = 0usize;

    loop {
        line_buf.clear();
        let n = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        let ends_with_nl = line_buf.last() == Some(&b'\n');
        let is_first = line_idx == 0 && seek_pos == 0;
        line_idx += 1;

        let Some(record) = parse_jsonl_line(
            &line_buf,
            ends_with_nl,
            strict,
            |buf| is_first || codex_line_maybe_relevant(buf),
            &mut byte_offset,
            &mut malformed_lines,
        ) else {
            continue;
        };

        let rec_type = record.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let ts_raw = record
            .get("timestamp")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ts = {
            let norm = normalize_timestamp(ts_raw);
            if norm.is_empty() {
                fallback_ts.clone()
            } else {
                norm
            }
        };

        if rec_type == "session_meta" {
            if let Some(p) = record.get("payload") {
                // Skip Codex's internal sandbox-approval guardian classifier subagents:
                // they duplicate the parent rollout wrapped in a safety-review prompt (~45% of Codex files).
                let is_guardian = p
                    .get("thread_source")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s == "guardian_review")
                    || p.get("source")
                        .and_then(|s| s.get("subagent"))
                        .and_then(|sa| sa.get("other"))
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s == "guardian");
                if is_guardian {
                    if !full_replace || seen_session_meta || !turns.is_empty() {
                        continue;
                    }
                    if strict {
                        // In strict resync mode, keep reading to validate the rest of the file before
                        // allowing a skip classification to replace an existing session.
                        guardian_skip = true;
                        continue;
                    }
                    return Ok(codex_guardian_patch(
                        path,
                        profile,
                        file_size,
                        mtime_ns,
                        malformed_lines,
                    ));
                }
                seen_session_meta = true;
                if p.get("source").and_then(|s| s.get("subagent")).is_some()
                    || p.get("thread_source")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s == "subagent")
                {
                    is_subagent = true;
                }
                if full_replace
                    && let Some(id) = p
                        .get("id")
                        .or_else(|| p.get("session_id"))
                        .and_then(|v| v.as_str())
                    && !id.is_empty()
                {
                    native_id = id.to_string();
                }
                if let Some(cwd) = p.get("cwd").and_then(|v| v.as_str())
                    && !cwd.is_empty()
                {
                    project_path = Some(cwd.to_string());
                }
                if let Some(br) = p
                    .get("git")
                    .and_then(|g| g.get("branch"))
                    .and_then(|v| v.as_str())
                    && !br.is_empty()
                {
                    git_branch = Some(br.to_string());
                }
                if let Some(pts) = p.get("timestamp").and_then(|v| v.as_str()) {
                    let norm = normalize_timestamp(pts);
                    if !norm.is_empty() && started_at.is_none() {
                        started_at = Some(norm);
                    }
                }
            }
            continue;
        }

        if guardian_skip {
            continue;
        }

        // Legacy Codex line 0 without "type": "session_meta"
        if is_first && rec_type.is_empty() && record.get("id").is_some() {
            seen_session_meta = true;
            if let Some(id) = record.get("id").and_then(|v| v.as_str())
                && !id.is_empty()
            {
                native_id = id.to_string();
            }
            if let Some(cwd) = record.get("cwd").and_then(|v| v.as_str())
                && !cwd.is_empty()
            {
                project_path = Some(cwd.to_string());
            }
            if let Some(br) = record
                .get("git")
                .and_then(|g| g.get("branch"))
                .and_then(|v| v.as_str())
                && !br.is_empty()
            {
                git_branch = Some(br.to_string());
            }
            if started_at.is_none() {
                started_at = Some(ts);
            }
            continue;
        }

        let payload = if rec_type == "response_item" {
            match record.get("payload") {
                Some(p) => p,
                None => continue,
            }
        } else if rec_type == "message"
            || rec_type == "function_call"
            || rec_type == "function_call_output"
        {
            &record
        } else {
            continue;
        };

        let ptype = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match ptype {
            "message" => {
                let raw_role = payload.get("role").and_then(|v| v.as_str()).unwrap_or("");
                let role = match raw_role {
                    "user" => "user",
                    "assistant" => "assistant",
                    "developer" | "system" => "system",
                    _ => continue,
                };
                let mut parts = Vec::new();
                if let Some(arr) = payload.get("content").and_then(|v| v.as_array()) {
                    for b in arr {
                        let bt = b.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if bt == "input_image" || bt == "image" {
                            parts.push("[image]".to_string());
                        } else if let Some(txt) = b.get("text").and_then(|v| v.as_str())
                            && !txt.trim().is_empty()
                        {
                            parts.push(txt.to_string());
                        }
                    }
                } else if let Some(s) = payload.get("content").and_then(|v| v.as_str())
                    && !s.trim().is_empty()
                {
                    parts.push(s.to_string());
                }
                if parts.is_empty() {
                    continue;
                }
                let text = sanitize_text(&parts.join("\n"));
                // Drop repetitive harness prompt injections (<permissions instructions>, <skills_instructions>, etc.)
                if (role == "system" || role == "user")
                    && (is_codex_boilerplate(&text) || is_harness_plumbing_user_turn(&text))
                {
                    continue;
                }
                if role == "assistant" && is_noop_assistant_turn(&text) {
                    continue;
                }
                if started_at.is_none() {
                    started_at = Some(ts.clone());
                }
                updated_at = Some(ts.clone());
                if role == "user" && preview.is_none() && is_preview_worthy_user_text(&text) {
                    preview = Some(make_preview(&text));
                }
                turns.push(ParsedTurn {
                    seq: next_seq,
                    timestamp: ts,
                    role: role.to_string(),
                    tool_name: None,
                    content: text,
                    truncated: false,
                });
                next_seq += 1;
            }
            "function_call" | "custom_tool_call" => {
                let name = payload
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                if let Some(cid) = payload.get("call_id").and_then(|v| v.as_str()) {
                    call_id_to_name.insert(cid.to_string(), name.clone());
                }
                let args_val = payload
                    .get("arguments")
                    .or_else(|| payload.get("input"))
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                let (capped, truncated) =
                    cap_content(format!("{name}: {args_val}"), tool_result_cap);
                if started_at.is_none() {
                    started_at = Some(ts.clone());
                }
                updated_at = Some(ts.clone());
                turns.push(ParsedTurn {
                    seq: next_seq,
                    timestamp: ts,
                    role: "tool_use".to_string(),
                    tool_name: Some(name),
                    content: capped,
                    truncated,
                });
                next_seq += 1;
            }
            "function_call_output" | "custom_tool_call_output" => {
                let out_str = payload
                    .get("output")
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                if out_str.trim().is_empty() {
                    continue;
                }
                let tool_name = payload
                    .get("call_id")
                    .and_then(|v| v.as_str())
                    .and_then(|cid| call_id_to_name.get(cid))
                    .cloned();
                let (capped, truncated) = cap_content(out_str, tool_result_cap);
                if started_at.is_none() {
                    started_at = Some(ts.clone());
                }
                updated_at = Some(ts.clone());
                turns.push(ParsedTurn {
                    seq: next_seq,
                    timestamp: ts,
                    role: "tool_result".to_string(),
                    tool_name,
                    content: capped,
                    truncated,
                });
                next_seq += 1;
            }
            "reasoning" => {
                let mut parts = Vec::new();
                if let Some(arr) = payload.get("summary").and_then(|v| v.as_array()) {
                    for b in arr {
                        if let Some(txt) = b.get("text").and_then(|v| v.as_str())
                            && !txt.trim().is_empty()
                        {
                            parts.push(txt.to_string());
                        }
                    }
                }
                if !parts.is_empty() {
                    let clean = sanitize_text(&parts.join("\n"));
                    if started_at.is_none() {
                        started_at = Some(ts.clone());
                    }
                    updated_at = Some(ts.clone());
                    turns.push(ParsedTurn {
                        seq: next_seq,
                        timestamp: ts,
                        role: "thinking".to_string(),
                        tool_name: None,
                        content: clean,
                        truncated: false,
                    });
                    next_seq += 1;
                }
            }
            _ => {}
        }
    }

    if guardian_skip && malformed_lines == 0 {
        return Ok(codex_guardian_patch(path, profile, file_size, mtime_ns, 0));
    }

    let quoted_id = shell_quote(&native_id);
    let resume = project_path
        .as_deref()
        .map(|p| {
            format!(
                "{} && codex resume {quoted_id}",
                shell_cd(&format_project_path(p))
            )
        })
        .or_else(|| {
            if full_replace {
                Some(format!("codex resume {quoted_id}"))
            } else {
                None
            }
        });

    Ok(SessionPatch {
        session_id: format!("codex:{native_id}"),
        harness: Harness::Codex,
        profile: profile.to_string(),
        project_path: project_path.or_else(|| {
            if full_replace {
                Some("unknown".to_string())
            } else {
                None
            }
        }),
        git_branch,
        title: None,
        started_at: started_at.or_else(|| {
            if full_replace {
                Some(fallback_ts.clone())
            } else {
                None
            }
        }),
        updated_at: updated_at.or({
            if full_replace {
                Some(fallback_ts)
            } else {
                None
            }
        }),
        is_subagent,
        parent_session_id: None,
        preview,
        source_path: path.to_string_lossy().into_owned(),
        resume_cmd: resume,
        turns,
        new_byte_offset: byte_offset,
        last_seq: next_seq - 1,
        file_size,
        mtime_ns,
        full_replace,
        malformed_lines,
        skip_reason: None,
    })
}

// ─── Agy (Antigravity) Parser ───────────────────────────────────────

/// The launcher of an isolated agy profile home (`.agy-sigint` -> `agy-sigint`), or None for the
/// default profile. Only `.agy-[A-Za-z0-9_-]+` qualifies, since the name ends up in a shell command.
pub fn agy_isolated_launcher(profile: &str) -> Option<&str> {
    let name = profile.strip_prefix('.')?;
    let suffix = name.strip_prefix("agy-")?;
    let safe = !suffix.is_empty()
        && suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then_some(name)
}

/// Conversation ids are UUIDs; anything else (a `:` in particular) could collide with the
/// `agy:<profile>:<id>` encoding, so such folders are not indexed.
pub fn valid_agy_conv_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Default-profile sessions keep `agy:<id>`; isolated profiles get `agy:<name>:<id>` so the same
/// conversation id in two profiles stays two sessions.
pub fn agy_session_id(profile: &str, conv_id: &str) -> String {
    match agy_isolated_launcher(profile).and_then(|l| l.strip_prefix("agy-")) {
        Some(name) => format!("agy:{name}:{conv_id}"),
        None => format!("agy:{conv_id}"),
    }
}

/// Collision-free fallback id for a default-profile agy conversation when `agy:<id>` is already
/// claimed by an isolated profile's legacy index entry. Isolated profile names forbid `.`, so
/// `agy:.default:<id>` cannot collide with any `agy:<name>:<id>` or `agy:<id>`.
pub fn agy_default_fallback_session_id(conv_id: &str) -> String {
    format!("agy:.default:{conv_id}")
}

/// Build a shell-quoted resume command from persisted session columns (used to migrate
/// pre-quoting databases and sanitize read-only queries against unmigrated databases).
/// When `project_path == "unknown"`, `stored_resume_cmd` disambiguates a real relative directory
/// named `unknown` (`cd ...`) from the missing-project sentinel.
pub fn build_session_resume_cmd(
    harness: Harness,
    session_id: &str,
    profile: &str,
    project_path: &str,
    stored_resume_cmd: &str,
) -> String {
    let has_project = !project_path.is_empty()
        && (project_path != "unknown" || stored_resume_cmd.starts_with("cd "));
    match harness {
        Harness::Claude => {
            if !has_project {
                return String::new();
            }
            let native = session_id.strip_prefix("claude:").unwrap_or(session_id);
            let target_id = native.split_once('/').map_or(native, |(parent, _)| parent);
            let cfg_dir = dirs::home_dir()
                .map(|h| h.join(profile))
                .unwrap_or_else(|| PathBuf::from(profile));
            let short = format_project_path(project_path);
            resume_command(Some(&cfg_dir), &short, target_id)
        }
        Harness::Codex => {
            let native = session_id.strip_prefix("codex:").unwrap_or(session_id);
            let quoted_id = shell_quote(native);
            if has_project {
                format!(
                    "{} && codex resume {quoted_id}",
                    shell_cd(&format_project_path(project_path))
                )
            } else {
                format!("codex resume {quoted_id}")
            }
        }
        Harness::Agy => {
            let conv_id = session_id.rsplit(':').next().unwrap_or(session_id);
            let launcher = agy_isolated_launcher(profile).unwrap_or("agy");
            let quoted_id = shell_quote(conv_id);
            if has_project {
                format!(
                    "{} && {launcher} --conversation {quoted_id}",
                    shell_cd(&format_project_path(project_path))
                )
            } else {
                format!("{launcher} --conversation {quoted_id}")
            }
        }
        Harness::Omp => {
            let native = session_id.strip_prefix("omp:").unwrap_or(session_id);
            let quoted_id = shell_quote(native);
            if has_project {
                format!(
                    "{} && omp --resume {quoted_id}",
                    shell_cd(&format_project_path(project_path))
                )
            } else {
                format!("omp --resume {quoted_id}")
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn parse_agy_file(
    path: &Path,
    profile: &str,
    conv_id: &str,
    start_offset: u64,
    start_seq: i64,
    tool_result_cap: usize,
    summaries: &HashMap<String, AgySummary>,
    prev_file_size: Option<u64>,
) -> Result<SessionPatch, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let mtime_ns = mtime_to_ns(mtime);
    let fallback_ts = mtime_to_iso(mtime);

    let full_replace = should_full_replace(start_offset, file_size, prev_file_size);
    let strict = full_replace && prev_file_size.is_some();
    let seek_pos = if full_replace { 0 } else { start_offset };
    let mut next_seq = if full_replace { 0 } else { start_seq };
    let mut malformed_lines = 0usize;

    let summary = summaries.get(conv_id);
    let project_path = summary
        .map(|s| s.project_path.clone())
        .filter(|s| !s.is_empty());
    let title = summary
        .map(|s| {
            if !s.title.is_empty() {
                s.title.clone()
            } else if !s.agent_name.is_empty() {
                format!("[{}]", s.agent_name)
            } else {
                String::new()
            }
        })
        .filter(|s| !s.is_empty());
    let parent_session_id = summary
        .map(|s| s.parent_conversation_id.as_str())
        .filter(|s| !s.is_empty())
        .map(|p| agy_session_id(profile, p));
    let is_subagent = parent_session_id.is_some();

    let mut started_at: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut preview: Option<String> = None;
    let mut turns: Vec<ParsedTurn> = Vec::new();

    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    if seek_pos > 0 {
        file.seek(SeekFrom::Start(seek_pos))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut byte_offset = seek_pos;
    let mut line_buf: Vec<u8> = Vec::with_capacity(8192);

    loop {
        line_buf.clear();
        let n = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        let ends_with_nl = line_buf.last() == Some(&b'\n');

        let Some(record) = parse_jsonl_line(
            &line_buf,
            ends_with_nl,
            strict,
            |_| true,
            &mut byte_offset,
            &mut malformed_lines,
        ) else {
            continue;
        };

        let Some(rec_type) = record.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        let ts_raw = record
            .get("created_at")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ts = {
            let norm = normalize_timestamp(ts_raw);
            if norm.is_empty() {
                fallback_ts.clone()
            } else {
                norm
            }
        };

        match rec_type {
            "USER_INPUT" => {
                let txt = record.get("content").and_then(|v| v.as_str()).unwrap_or("");
                let clean = strip_agy_envelope(&sanitize_text(txt));
                if !clean.trim().is_empty() && !is_harness_plumbing_user_turn(&clean) {
                    if started_at.is_none() {
                        started_at = Some(ts.clone());
                    }
                    updated_at = Some(ts.clone());
                    if preview.is_none() && is_preview_worthy_user_text(&clean) {
                        preview = Some(make_preview(&clean));
                    }
                    turns.push(ParsedTurn {
                        seq: next_seq,
                        timestamp: ts,
                        role: "user".to_string(),
                        tool_name: None,
                        content: clean,
                        truncated: false,
                    });
                    next_seq += 1;
                }
            }
            "PLANNER_RESPONSE" => {
                if let Some(th) = record.get("thinking").and_then(|v| v.as_str()) {
                    let clean = sanitize_text(th);
                    if !clean.trim().is_empty() {
                        if started_at.is_none() {
                            started_at = Some(ts.clone());
                        }
                        updated_at = Some(ts.clone());
                        turns.push(ParsedTurn {
                            seq: next_seq,
                            timestamp: ts.clone(),
                            role: "thinking".to_string(),
                            tool_name: None,
                            content: clean,
                            truncated: false,
                        });
                        next_seq += 1;
                    }
                }
                if let Some(txt) = record.get("content").and_then(|v| v.as_str()) {
                    let clean = sanitize_text(txt);
                    if !clean.trim().is_empty() && !is_noop_assistant_turn(&clean) {
                        if started_at.is_none() {
                            started_at = Some(ts.clone());
                        }
                        updated_at = Some(ts.clone());
                        turns.push(ParsedTurn {
                            seq: next_seq,
                            timestamp: ts.clone(),
                            role: "assistant".to_string(),
                            tool_name: None,
                            content: clean,
                            truncated: false,
                        });
                        next_seq += 1;
                    }
                }
                if let Some(calls) = record.get("tool_calls").and_then(|v| v.as_array()) {
                    for call in calls {
                        let name = call
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string();
                        let args_str = call.get("args").map(|v| v.to_string()).unwrap_or_default();
                        let (capped, truncated) =
                            cap_content(format!("{name}: {args_str}"), tool_result_cap);
                        if started_at.is_none() {
                            started_at = Some(ts.clone());
                        }
                        updated_at = Some(ts.clone());
                        turns.push(ParsedTurn {
                            seq: next_seq,
                            timestamp: ts.clone(),
                            role: "tool_use".to_string(),
                            tool_name: Some(name),
                            content: capped,
                            truncated,
                        });
                        next_seq += 1;
                    }
                }
            }
            "GENERIC" => {
                let txt = record.get("content").and_then(|v| v.as_str()).unwrap_or("");
                if !txt.trim().is_empty() {
                    let (capped, truncated) = cap_content(txt.to_string(), tool_result_cap);
                    if started_at.is_none() {
                        started_at = Some(ts.clone());
                    }
                    updated_at = Some(ts.clone());
                    turns.push(ParsedTurn {
                        seq: next_seq,
                        timestamp: ts,
                        role: "tool_result".to_string(),
                        tool_name: None,
                        content: capped,
                        truncated,
                    });
                    next_seq += 1;
                }
            }
            "ERROR_MESSAGE" => {
                let txt = record.get("content").and_then(|v| v.as_str()).unwrap_or("");
                let clean = sanitize_text(txt);
                if !clean.trim().is_empty() {
                    if started_at.is_none() {
                        started_at = Some(ts.clone());
                    }
                    updated_at = Some(ts.clone());
                    turns.push(ParsedTurn {
                        seq: next_seq,
                        timestamp: ts,
                        role: "system".to_string(),
                        tool_name: None,
                        content: clean,
                        truncated: false,
                    });
                    next_seq += 1;
                }
            }
            _ => {}
        }
    }

    let launcher = agy_isolated_launcher(profile).unwrap_or("agy");
    let quoted_id = shell_quote(conv_id);
    let proj_for_resume = project_path.as_deref().unwrap_or("");
    let resume = if !proj_for_resume.is_empty() {
        Some(format!(
            "{} && {launcher} --conversation {quoted_id}",
            shell_cd(&format_project_path(proj_for_resume))
        ))
    } else {
        Some(format!("{launcher} --conversation {quoted_id}"))
    };

    let summary_mod = summary
        .map(|s| s.last_modified_time.clone())
        .filter(|s| !s.is_empty());

    Ok(SessionPatch {
        session_id: agy_session_id(profile, conv_id),
        harness: Harness::Agy,
        profile: profile.to_string(),
        project_path: project_path.or_else(|| {
            if full_replace {
                Some("unknown".to_string())
            } else {
                None
            }
        }),
        git_branch: None,
        title,
        started_at: started_at.or_else(|| {
            if full_replace {
                summary_mod.clone().or_else(|| Some(fallback_ts.clone()))
            } else {
                None
            }
        }),
        updated_at: updated_at.or_else(|| {
            if full_replace {
                summary_mod.or(Some(fallback_ts))
            } else {
                None
            }
        }),
        is_subagent,
        parent_session_id,
        preview,
        source_path: path.to_string_lossy().into_owned(),
        resume_cmd: resume,
        turns,
        new_byte_offset: byte_offset,
        last_seq: next_seq - 1,
        file_size,
        mtime_ns,
        full_replace,
        malformed_lines,
        skip_reason: None,
    })
}

// ─── OMP (oh-my-pi) Parser ──────────────────────────────────────────

fn omp_line_maybe_relevant(line: &[u8]) -> bool {
    contains_bytes(line, b"\"type\":\"session\"")
        || contains_bytes(line, b"\"type\": \"session\"")
        || contains_bytes(line, b"\"type\":\"title\"")
        || contains_bytes(line, b"\"type\": \"title\"")
        || contains_bytes(line, b"\"type\":\"title_change\"")
        || contains_bytes(line, b"\"type\": \"title_change\"")
        || contains_bytes(line, b"\"type\":\"message\"")
        || contains_bytes(line, b"\"type\": \"message\"")
}

fn omp_session_id_from_filename(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    // 2026-11-23T15-41-24-501Z_<uuid> -> trailing part after '_'
    stem.rsplit_once('_')
        .map(|(_, id)| id.to_string())
        .unwrap_or_else(|| stem.to_string())
}

pub fn parse_omp_file(
    path: &Path,
    profile: &str,
    start_offset: u64,
    start_seq: i64,
    tool_result_cap: usize,
    prev_file_size: Option<u64>,
) -> Result<SessionPatch, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let mtime_ns = mtime_to_ns(mtime);
    let fallback_ts = mtime_to_iso(mtime);

    let full_replace = should_full_replace(start_offset, file_size, prev_file_size);
    let strict = full_replace && prev_file_size.is_some();
    let seek_pos = if full_replace { 0 } else { start_offset };
    let mut next_seq = if full_replace { 0 } else { start_seq };
    let mut malformed_lines = 0usize;

    let mut native_id = omp_session_id_from_filename(path);
    let mut project_path: Option<String> = None;
    let mut title: Option<String> = None;
    let mut started_at: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut preview: Option<String> = None;
    let mut turns: Vec<ParsedTurn> = Vec::new();

    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    if seek_pos > 0 {
        file.seek(SeekFrom::Start(seek_pos))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut byte_offset = seek_pos;
    let mut line_buf: Vec<u8> = Vec::with_capacity(8192);

    loop {
        line_buf.clear();
        let n = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        let ends_with_nl = line_buf.last() == Some(&b'\n');

        let Some(record) = parse_jsonl_line(
            &line_buf,
            ends_with_nl,
            strict,
            omp_line_maybe_relevant,
            &mut byte_offset,
            &mut malformed_lines,
        ) else {
            continue;
        };

        let Some(rec_type) = record.get("type").and_then(|v| v.as_str()) else {
            continue;
        };

        match rec_type {
            "session" => {
                if full_replace
                    && let Some(id) = record.get("id").and_then(|v| v.as_str())
                    && !id.is_empty()
                {
                    native_id = id.to_string();
                }
                if let Some(cwd) = record.get("cwd").and_then(|v| v.as_str())
                    && !cwd.is_empty()
                {
                    project_path = Some(cwd.to_string());
                }
                if let Some(t) = record.get("title").and_then(|v| v.as_str()) {
                    let clean = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        title = Some(clean);
                    }
                }
                if let Some(ts_raw) = record.get("timestamp").and_then(|v| v.as_str()) {
                    let norm = normalize_timestamp(ts_raw);
                    if !norm.is_empty() && started_at.is_none() {
                        started_at = Some(norm);
                    }
                }
            }
            "title" | "title_change" => {
                if let Some(t) = record.get("title").and_then(|v| v.as_str()) {
                    let clean = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        title = Some(clean);
                    }
                }
            }
            "message" => {
                let ts_raw = record
                    .get("timestamp")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ts = {
                    let norm = normalize_timestamp(ts_raw);
                    if norm.is_empty() {
                        fallback_ts.clone()
                    } else {
                        norm
                    }
                };
                let Some(msg) = record.get("message") else {
                    continue;
                };
                let Some(role) = msg.get("role").and_then(|v| v.as_str()) else {
                    continue;
                };
                match role {
                    "user" => {
                        let content = msg
                            .get("content")
                            .map(extract_claude_tool_result_text)
                            .unwrap_or_default();
                        let clean = strip_system_reminders(&sanitize_text(&content));
                        if !clean.trim().is_empty() && !is_harness_plumbing_user_turn(&clean) {
                            if started_at.is_none() {
                                started_at = Some(ts.clone());
                            }
                            updated_at = Some(ts.clone());
                            if preview.is_none() && is_preview_worthy_user_text(&clean) {
                                preview = Some(make_preview(&clean));
                            }
                            turns.push(ParsedTurn {
                                seq: next_seq,
                                timestamp: ts,
                                role: "user".to_string(),
                                tool_name: None,
                                content: clean,
                                truncated: false,
                            });
                            next_seq += 1;
                        }
                    }
                    "assistant" => {
                        let Some(content) = msg.get("content") else {
                            continue;
                        };
                        match content {
                            Value::String(s) => {
                                let clean = sanitize_text(s);
                                if !clean.trim().is_empty() && !is_noop_assistant_turn(&clean) {
                                    if started_at.is_none() {
                                        started_at = Some(ts.clone());
                                    }
                                    updated_at = Some(ts.clone());
                                    turns.push(ParsedTurn {
                                        seq: next_seq,
                                        timestamp: ts,
                                        role: "assistant".to_string(),
                                        tool_name: None,
                                        content: clean,
                                        truncated: false,
                                    });
                                    next_seq += 1;
                                }
                            }
                            Value::Array(arr) => {
                                let mut text_buf = Vec::new();
                                let flush =
                                    |text_buf: &mut Vec<String>,
                                     turns: &mut Vec<ParsedTurn>,
                                     next_seq: &mut i64| {
                                        if text_buf.is_empty() {
                                            return;
                                        }
                                        let joined = sanitize_text(&text_buf.join("\n"));
                                        text_buf.clear();
                                        if joined.trim().is_empty()
                                            || is_noop_assistant_turn(&joined)
                                        {
                                            return;
                                        }
                                        turns.push(ParsedTurn {
                                            seq: *next_seq,
                                            timestamp: ts.clone(),
                                            role: "assistant".to_string(),
                                            tool_name: None,
                                            content: joined,
                                            truncated: false,
                                        });
                                        *next_seq += 1;
                                    };
                                for block in arr {
                                    let Some(bt) = block.get("type").and_then(|v| v.as_str())
                                    else {
                                        continue;
                                    };
                                    match bt {
                                        "text" => {
                                            if let Some(txt) =
                                                block.get("text").and_then(|v| v.as_str())
                                                && !txt.trim().is_empty()
                                            {
                                                text_buf.push(txt.to_string());
                                            }
                                        }
                                        "thinking" => {
                                            flush(&mut text_buf, &mut turns, &mut next_seq);
                                            if let Some(th) =
                                                block.get("thinking").and_then(|v| v.as_str())
                                            {
                                                let clean = sanitize_text(th);
                                                if !clean.trim().is_empty() {
                                                    turns.push(ParsedTurn {
                                                        seq: next_seq,
                                                        timestamp: ts.clone(),
                                                        role: "thinking".to_string(),
                                                        tool_name: None,
                                                        content: clean,
                                                        truncated: false,
                                                    });
                                                    next_seq += 1;
                                                }
                                            }
                                        }
                                        "toolCall" | "tool_use" => {
                                            flush(&mut text_buf, &mut turns, &mut next_seq);
                                            let name = block
                                                .get("name")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("unknown")
                                                .to_string();
                                            let args_str = block
                                                .get("arguments")
                                                .or_else(|| block.get("input"))
                                                .map(|v| v.to_string())
                                                .unwrap_or_default();
                                            let (capped, truncated) = cap_content(
                                                format!("{name}: {args_str}"),
                                                tool_result_cap,
                                            );
                                            turns.push(ParsedTurn {
                                                seq: next_seq,
                                                timestamp: ts.clone(),
                                                role: "tool_use".to_string(),
                                                tool_name: Some(name),
                                                content: capped,
                                                truncated,
                                            });
                                            next_seq += 1;
                                        }
                                        _ => {}
                                    }
                                }
                                flush(&mut text_buf, &mut turns, &mut next_seq);
                                if !turns.is_empty() {
                                    if started_at.is_none() {
                                        started_at = Some(ts.clone());
                                    }
                                    updated_at = Some(ts);
                                }
                            }
                            _ => {}
                        }
                    }
                    "toolResult" => {
                        let tool_name = msg
                            .get("toolName")
                            .and_then(|v| v.as_str())
                            .map(String::from);
                        let raw = msg
                            .get("content")
                            .map(extract_claude_tool_result_text)
                            .unwrap_or_default();
                        if !raw.trim().is_empty() {
                            let (capped, truncated) = cap_content(raw, tool_result_cap);
                            if started_at.is_none() {
                                started_at = Some(ts.clone());
                            }
                            updated_at = Some(ts);
                            turns.push(ParsedTurn {
                                seq: next_seq,
                                timestamp: updated_at.clone().unwrap_or_default(),
                                role: "tool_result".to_string(),
                                tool_name,
                                content: capped,
                                truncated,
                            });
                            next_seq += 1;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    let quoted_id = shell_quote(&native_id);
    let resume = project_path
        .as_deref()
        .map(|p| {
            format!(
                "{} && omp --resume {quoted_id}",
                shell_cd(&format_project_path(p))
            )
        })
        .or_else(|| {
            if full_replace {
                Some(format!("omp --resume {quoted_id}"))
            } else {
                None
            }
        });

    Ok(SessionPatch {
        session_id: format!("omp:{native_id}"),
        harness: Harness::Omp,
        profile: profile.to_string(),
        project_path: project_path.or_else(|| {
            if full_replace {
                Some("unknown".to_string())
            } else {
                None
            }
        }),
        git_branch: None,
        title,
        started_at: started_at.or_else(|| {
            if full_replace {
                Some(fallback_ts.clone())
            } else {
                None
            }
        }),
        updated_at: updated_at.or({
            if full_replace {
                Some(fallback_ts)
            } else {
                None
            }
        }),
        is_subagent: false,
        parent_session_id: None,
        preview,
        source_path: path.to_string_lossy().into_owned(),
        resume_cmd: resume,
        turns,
        new_byte_offset: byte_offset,
        last_seq: next_seq - 1,
        file_size,
        mtime_ns,
        full_replace,
        malformed_lines,
        skip_reason: None,
    })
}
