use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::claude_config_dirs;

use super::db::{delete_session_turns, open_write};
use super::parsers::{
    valid_agy_conv_id,
    AgySummary, ClaudeIndexMeta, SessionPatch, agy_isolated_launcher, agy_session_id, classify_skip_reason, load_agy_summaries,
    load_claude_index_meta, mtime_to_ns, parse_agy_file, parse_claude_file, parse_codex_file,
    parse_omp_file,
};
use super::{FtsMode, Harness, SyncArgs, default_db_path};

#[derive(Debug, Clone)]
struct DiscoveredFile {
    harness: Harness,
    profile: String,
    config_dir: PathBuf,
    /// For agy, holds the conversation_id folder name; unused for claude/codex.
    native_hint: String,
    path: PathBuf,
}

#[derive(Debug, Clone)]
struct Watermark {
    session_id: String,
    file_size: u64,
    mtime_ns: i64,
    byte_offset: u64,
    last_seq: i64,
    skipped: bool,
    skip_reason: String,
}

#[derive(Serialize)]
struct SyncSummary {
    db_path: String,
    fts_mode: String,
    tool_result_cap: usize,
    files_discovered: usize,
    files_skipped_unchanged: usize,
    files_skipped_noise: usize,
    files_synced: usize,
    files_rekeyed: usize,
    files_errored: usize,
    turns_added: usize,
    elapsed_ms: u128,
    db_size_bytes: u64,
}

fn codex_config_dirs() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = fs::read_dir(&home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".codex"))
        })
        .filter(|p| p.join("sessions").is_dir() || p.join("archived_sessions").is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// The default agy profile plus every isolated `~/.agy-<name>` home (e.g. `~/.agy-sigint`).
fn agy_base_dirs() -> Vec<(String, PathBuf)> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut profiles: Vec<(String, PathBuf)> = fs::read_dir(&home)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with(".agy-") && agy_isolated_launcher(&name).is_some())
                .then(|| (name, e.path().join(".gemini").join("antigravity-cli")))
        })
        .collect();
    profiles.sort();
    let mut roots = vec![(
        "antigravity-cli".to_string(),
        home.join(".gemini").join("antigravity-cli"),
    )];
    roots.extend(profiles);
    roots.retain(|(_, dir)| dir.join("brain").is_dir());
    roots
}

fn omp_session_roots() -> Vec<(String, PathBuf)> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    let default_sessions = home.join(".omp").join("agent").join("sessions");
    if default_sessions.is_dir() {
        roots.push((".omp".to_string(), default_sessions));
    }
    let profiles_dir = home.join(".omp").join("profiles");
    if let Ok(entries) = fs::read_dir(&profiles_dir) {
        for entry in entries.flatten() {
            let p = entry.path().join("agent").join("sessions");
            if p.is_dir() {
                let name = format!(
                    ".omp/profiles/{}",
                    entry.file_name().to_string_lossy()
                );
                roots.push((name, p));
            }
        }
    }
    roots.sort_by(|a, b| a.0.cmp(&b.0));
    roots
}

fn walk_jsonl(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_jsonl(&path, out);
        } else if ft.is_file()
            && path.extension().is_some_and(|e| e == "jsonl")
            && !path.to_string_lossy().contains(".deleted.")
        {
            out.push(path);
        }
    }
}

fn discover_files(
    harnesses: &HashSet<Harness>,
    since_cutoff: Option<SystemTime>,
) -> (Vec<DiscoveredFile>, Vec<PathBuf>) {
    let mut found = Vec::new();
    let claude_dirs = if harnesses.contains(&Harness::Claude) {
        claude_config_dirs()
    } else {
        Vec::new()
    };

    if harnesses.contains(&Harness::Claude) {
        for cfg in &claude_dirs {
            let profile = cfg
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| ".claude".to_string());
            let mut paths = Vec::new();
            walk_jsonl(&cfg.join("projects"), &mut paths);
            for path in paths {
                found.push(DiscoveredFile {
                    harness: Harness::Claude,
                    profile: profile.clone(),
                    config_dir: cfg.clone(),
                    native_hint: String::new(),
                    path,
                });
            }
        }
    }

    if harnesses.contains(&Harness::Codex) {
        for cfg in codex_config_dirs() {
            let profile = cfg
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| ".codex".to_string());
            let mut paths = Vec::new();
            walk_jsonl(&cfg.join("sessions"), &mut paths);
            walk_jsonl(&cfg.join("archived_sessions"), &mut paths);
            for path in paths {
                found.push(DiscoveredFile {
                    harness: Harness::Codex,
                    profile: profile.clone(),
                    config_dir: cfg.clone(),
                    native_hint: String::new(),
                    path,
                });
            }
        }
    }

    let agy_roots = if harnesses.contains(&Harness::Agy) {
        agy_base_dirs()
    } else {
        Vec::new()
    };

    for (profile, base) in &agy_roots {
        let brain = base.join("brain");
        if let Ok(entries) = fs::read_dir(&brain) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let conv_id = entry.file_name().to_string_lossy().into_owned();
                if !valid_agy_conv_id(&conv_id) {
                    continue;
                }
                let logs = entry.path().join(".system_generated").join("logs");
                let full = logs.join("transcript_full.jsonl");
                let compact = logs.join("transcript.jsonl");
                let target = if full.is_file() {
                    full
                } else if compact.is_file() {
                    compact
                } else {
                    continue;
                };
                found.push(DiscoveredFile {
                    harness: Harness::Agy,
                    profile: profile.clone(),
                    config_dir: base.clone(),
                    native_hint: conv_id,
                    path: target,
                });
            }
        }
    }

    if harnesses.contains(&Harness::Omp) {
        for (profile, sessions_dir) in omp_session_roots() {
            let mut paths = Vec::new();
            walk_jsonl(&sessions_dir, &mut paths);
            for path in paths {
                found.push(DiscoveredFile {
                    harness: Harness::Omp,
                    profile: profile.clone(),
                    config_dir: sessions_dir.clone(),
                    native_hint: String::new(),
                    path,
                });
            }
        }
    }

    if let Some(cutoff) = since_cutoff {
        found.retain(|item| {
            fs::metadata(&item.path)
                .and_then(|m| m.modified())
                .is_ok_and(|mt| mt >= cutoff)
        });
    }

    found.sort_by(|a, b| a.path.cmp(&b.path));
    (found, claude_dirs)
}

/// The profile an agy transcript belongs to, read from where it lives rather than from a list label:
/// `~/.agy-<name>/.gemini/antigravity-cli` -> `.agy-<name>`, `<home>/.gemini/antigravity-cli` -> `antigravity-cli`.
fn agy_profile_for_base(base: &Path) -> String {
    let gemini = base.parent();
    let home_name = gemini
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if home_name.starts_with(".agy-") && agy_isolated_launcher(&home_name).is_some() {
        return home_name;
    }
    "antigravity-cli".to_string()
}

fn load_file_list(path: &Path) -> Result<(Vec<DiscoveredFile>, Vec<PathBuf>), String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read --file-list {}: {e}", path.display()))?;
    let mut found = Vec::new();
    let mut claude_dirs = HashSet::new();

    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 3 {
            return Err(format!(
                "Invalid line {} in --file-list (expected <harness>\\t<profile>\\t<path>)",
                idx + 1
            ));
        }
        let harness = Harness::from_str_opt(cols[0])
            .ok_or_else(|| format!("Unknown harness '{}' at line {}", cols[0], idx + 1))?;
        let mut profile = cols[1].to_string();
        let file_path = PathBuf::from(cols[2]);

        let (config_dir, native_hint) = match harness {
            Harness::Claude => {
                let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                let cfg = home.join(&profile);
                claude_dirs.insert(cfg.clone());
                (cfg, String::new())
            }
            Harness::Codex => {
                let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                (home.join(&profile), String::new())
            }
            Harness::Omp => {
                let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                (home.join(&profile), String::new())
            }
            Harness::Agy => {
                // .../<agy_dir>/brain/<conv_id>/.system_generated/logs/transcript_full.jsonl
                let conv_id = file_path
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "unknown".to_string());
                let base = file_path
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("/"));
                profile = agy_profile_for_base(&base);
                (base, conv_id)
            }
        };

        if harness == Harness::Agy && !valid_agy_conv_id(&native_hint) {
            continue;
        }
        found.push(DiscoveredFile {
            harness,
            profile,
            config_dir,
            native_hint,
            path: file_path,
        });
    }

    Ok((found, claude_dirs.into_iter().collect()))
}

fn load_watermarks(conn: &Connection) -> Result<HashMap<String, Watermark>, String> {
    let mut map = HashMap::new();
    let mut stmt = conn
        .prepare(
            "SELECT source_path, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason
             FROM sync_watermarks",
        )
        .map_err(|e| format!("Failed to read sync_watermarks: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Watermark {
                    session_id: r.get(1)?,
                    file_size: r.get::<_, i64>(2)? as u64,
                    mtime_ns: r.get(3)?,
                    byte_offset: r.get::<_, i64>(4)? as u64,
                    last_seq: r.get(5)?,
                    skipped: r.get::<_, i64>(6).unwrap_or(0) != 0,
                    skip_reason: r.get::<_, String>(7).unwrap_or_default(),
                },
            ))
        })
        .map_err(|e| format!("Failed to query sync_watermarks: {e}"))?;
    for row in rows.flatten() {
        map.insert(row.0, row.1);
    }
    Ok(map)
}

fn id_changed(item: &DiscoveredFile, wm: Option<&Watermark>) -> bool {
    let Some(wm) = wm else {
        return false;
    };
    item.harness == Harness::Agy && agy_session_id(&item.profile, &item.native_hint) != wm.session_id
}

fn commit_chunk(
    conn: &mut Connection,
    patches: &[SessionPatch],
    had_watermark: &HashSet<String>,
    fts_mode: FtsMode,
) -> Result<usize, String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin transaction: {e}"))?;
    let turns_added = write_patches(&tx, patches, had_watermark, fts_mode)?;
    tx.commit()
        .map_err(|e| format!("Failed to commit transaction: {e}"))?;
    Ok(turns_added)
}

fn classify_noise(patch: &mut SessionPatch) {
    if !patch.full_replace || patch.skip_reason.is_some() {
        return;
    }
    if let Some(reason) = classify_skip_reason(
        patch.harness,
        patch.project_path.as_deref(),
        patch.preview.as_deref(),
    ) {
        patch.turns.clear();
        patch.new_byte_offset = patch.file_size;
        patch.last_seq = -1;
        patch.skip_reason = Some(reason);
    }
}

/// Move one agy transcript from the session id it was indexed under to the id it maps to now, in one
/// transaction: write it in full under the new id, move its watermark, carry the old row's descriptive
/// fields over when the new parse lacks them, and mark every other file still on the old id for a full
/// re-read. The old id's rows go only once no live watermark references them, so a parse failure, or a
/// file that still owns the old id, never loses indexed turns.
fn rekey_file(
    conn: &mut Connection,
    item: &DiscoveredFile,
    old_id: &str,
    summaries: &HashMap<String, AgySummary>,
    tool_result_cap: usize,
    fts_mode: FtsMode,
) -> Result<(), String> {
    let mut patch = parse_agy_file(
        &item.path,
        &item.profile,
        &item.native_hint,
        0,
        0,
        tool_result_cap,
        summaries,
    )?;
    classify_noise(&mut patch);
    if !summaries.contains_key(&item.native_hint) {
        return Err("no conversation summary for it yet; retrying next sync".to_string());
    }
    let own: HashSet<String> = std::iter::once(patch.source_path.clone()).collect();

    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin transaction: {e}"))?;
    let sharers: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM sync_watermarks WHERE session_id = ?1 AND skipped = 0 AND source_path != ?2",
            params![old_id, patch.source_path],
            |r| r.get(0),
        )
        .map_err(|e| format!("count sharers of {old_id}: {e}"))?;
    let old_turns: i64 = tx
        .query_row("SELECT COUNT(*) FROM turns WHERE session_id = ?1", [old_id], |r| r.get(0))
        .map_err(|e| format!("count turns of {old_id}: {e}"))?;
    let parsed = patch.turns.len() as i64;
    let short = if sharers == 0 { parsed < old_turns } else { parsed == 0 };
    if patch.skip_reason.is_none() && short {
        return Err(format!(
            "parsed {parsed} turns, {old_id} holds {old_turns}; keeping the old rows until the transcript reads in full"
        ));
    }
    write_patches(&tx, std::slice::from_ref(&patch), &own, fts_mode)?;
    tx.execute(
        "UPDATE sync_watermarks SET mtime_ns = 0, byte_offset = 0, last_seq = -1
         WHERE session_id = ?1 AND skipped = 0",
        [old_id],
    )
    .map_err(|e| format!("reset sharers of {old_id}: {e}"))?;
    let still_owned: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM sync_watermarks WHERE session_id = ?1 AND skipped = 0",
            [old_id],
            |r| r.get(0),
        )
        .map_err(|e| format!("count owners of {old_id}: {e}"))?;
    if still_owned == 0 {
        delete_session_turns(&tx, old_id, fts_mode)?;
        tx.execute("DELETE FROM sessions WHERE session_id = ?1", [old_id])
            .map_err(|e| format!("delete session {old_id}: {e}"))?;
    }
    tx.commit()
        .map_err(|e| format!("Failed to commit transaction: {e}"))
}

fn write_patches(
    tx: &rusqlite::Transaction<'_>,
    patches: &[SessionPatch],
    had_watermark: &HashSet<String>,
    fts_mode: FtsMode,
) -> Result<usize, String> {
    let mut turns_added = 0usize;

    {
        let mut upsert_session = tx
            .prepare_cached(
                "INSERT INTO sessions (
                    session_id, harness, profile, project_path, git_branch, title,
                    started_at, updated_at, turn_count, is_subagent, parent_session_id,
                    preview, source_path, resume_cmd
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(session_id) DO UPDATE SET
                    profile = excluded.profile,
                    project_path = CASE
                        WHEN sessions.project_path IN ('', 'unknown') AND excluded.project_path NOT IN ('', 'unknown')
                        THEN excluded.project_path
                        ELSE sessions.project_path
                    END,
                    git_branch = CASE
                        WHEN excluded.git_branch != '' THEN excluded.git_branch
                        ELSE sessions.git_branch
                    END,
                    title = CASE
                        WHEN excluded.title != '' THEN excluded.title
                        ELSE sessions.title
                    END,
                    updated_at = CASE
                        WHEN excluded.updated_at > sessions.updated_at THEN excluded.updated_at
                        ELSE sessions.updated_at
                    END,
                    preview = CASE
                        WHEN sessions.preview = '' AND excluded.preview != '' THEN excluded.preview
                        ELSE sessions.preview
                    END,
                    resume_cmd = CASE
                        WHEN excluded.resume_cmd != '' AND excluded.profile != sessions.profile THEN excluded.resume_cmd
                        WHEN sessions.resume_cmd = '' AND excluded.resume_cmd != '' THEN excluded.resume_cmd
                        ELSE sessions.resume_cmd
                    END,
                    turn_count = (SELECT COUNT(*) FROM turns WHERE turns.session_id = excluded.session_id)",
            )
            .map_err(|e| e.to_string())?;

        let mut insert_turn = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO turns (
                    session_id, seq, timestamp, role, tool_name, content, truncated
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|e| e.to_string())?;

        let mut insert_fts_single = if matches!(fts_mode, FtsMode::Flat | FtsMode::Prose) {
            Some(
                tx.prepare_cached("INSERT INTO turns_fts(rowid, content) VALUES (?1, ?2)")
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };

        let mut insert_fts_weighted = if fts_mode == FtsMode::Weighted {
            Some(
                tx.prepare_cached(
                    "INSERT INTO turns_fts(rowid, prose, tool, thinking) VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };

        let mut upsert_wm = tx
            .prepare_cached(
                "INSERT INTO sync_watermarks (
                    source_path, harness, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(source_path) DO UPDATE SET
                    session_id = excluded.session_id,
                    file_size = excluded.file_size,
                    mtime_ns = excluded.mtime_ns,
                    byte_offset = excluded.byte_offset,
                    last_seq = excluded.last_seq,
                    skipped = excluded.skipped,
                    skip_reason = excluded.skip_reason",
            )
            .map_err(|e| e.to_string())?;

        for p in patches {
            // If this file previously had a watermark and is being full-replaced (file shrank/rewritten),
            // cleanly remove its old FTS + turn rows first.
            if p.full_replace && had_watermark.contains(&p.source_path) {
                delete_session_turns(tx, &p.session_id, fts_mode)?;
            }

            if !p.turns.is_empty() {
                for t in &p.turns {
                    let changes = insert_turn
                        .execute(params![
                            p.session_id,
                            t.seq,
                            t.timestamp,
                            t.role,
                            t.tool_name,
                            t.content,
                            if t.truncated { 1i64 } else { 0i64 },
                        ])
                        .map_err(|e| format!("insert turn {}: {e}", p.session_id))?;

                    if changes > 0 {
                        let rowid = tx.last_insert_rowid();
                        turns_added += 1;
                        match fts_mode {
                            FtsMode::Flat => {
                                if t.role != "system"
                                    && let Some(ref mut stmt) = insert_fts_single
                                {
                                    stmt.execute(params![rowid, t.content])
                                        .map_err(|e| format!("insert fts flat: {e}"))?;
                                }
                            }
                            FtsMode::Prose => {
                                if matches!(t.role.as_str(), "user" | "assistant" | "tool_use")
                                    && let Some(ref mut stmt) = insert_fts_single
                                {
                                    stmt.execute(params![rowid, t.content])
                                        .map_err(|e| format!("insert fts prose: {e}"))?;
                                }
                            }
                            FtsMode::Weighted => {
                                if t.role != "system"
                                    && let Some(ref mut stmt) = insert_fts_weighted
                                {
                                    let (prose, tool, thinking) = match t.role.as_str() {
                                        "user" | "assistant" => (t.content.as_str(), "", ""),
                                        "tool_use" | "tool_result" => ("", t.content.as_str(), ""),
                                        "thinking" => ("", "", t.content.as_str()),
                                        _ => ("", "", ""),
                                    };
                                    stmt.execute(params![rowid, prose, tool, thinking])
                                        .map_err(|e| format!("insert fts weighted: {e}"))?;
                                }
                            }
                        }
                    }
                }

                upsert_session
                    .execute(params![
                        p.session_id,
                        p.harness.as_str(),
                        p.profile,
                        p.project_path.as_deref().unwrap_or("unknown"),
                        p.git_branch.as_deref().unwrap_or(""),
                        p.title.as_deref().unwrap_or(""),
                        p.started_at.as_deref().unwrap_or(""),
                        p.updated_at.as_deref().unwrap_or(""),
                        p.turns.len() as i64,
                        if p.is_subagent { 1i64 } else { 0i64 },
                        p.parent_session_id,
                        p.preview.as_deref().unwrap_or(""),
                        p.source_path,
                        p.resume_cmd.as_deref().unwrap_or(""),
                    ])
                    .map_err(|e| format!("upsert session {}: {e}", p.session_id))?;
            }

            let skipped_flag: i64 = if p.skip_reason.is_some() { 1 } else { 0 };
            let skip_reason_str = p.skip_reason.unwrap_or("");
            upsert_wm
                .execute(params![
                    p.source_path,
                    p.harness.as_str(),
                    p.session_id,
                    p.file_size as i64,
                    p.mtime_ns,
                    p.new_byte_offset as i64,
                    p.last_seq,
                    skipped_flag,
                    skip_reason_str,
                ])
                .map_err(|e| format!("upsert watermark {}: {e}", p.source_path))?;
        }
    }

    Ok(turns_added)
}

pub fn run_sync(args: SyncArgs) -> Result<(), String> {
    let json = args.json;
    let summary = run_sync_inner(args)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "Synced {} files ({} unchanged, {} noise-skipped, {} errors, +{} turns) in {:.2}s -> {} ({:.1} MB, fts_mode={}, cap={})",
            summary.files_synced,
            summary.files_skipped_unchanged,
            summary.files_skipped_noise,
            summary.files_errored,
            summary.turns_added,
            summary.elapsed_ms as f64 / 1000.0,
            summary.db_path,
            summary.db_size_bytes as f64 / (1024.0 * 1024.0),
            summary.fts_mode,
            summary.tool_result_cap
        );
    }
    Ok(())
}

/// Automatically run a quiet incremental sync against the default DB when `last_synced_at`
/// is older than `SEARCH_SESSIONS_SYNC_TTL` (default 300s = 5 min).
/// Skips when `--no-sync` is passed, when a custom `--db` path is given, or when another
/// sync holds the lockfile. Fails open (warns to stderr) in read-only sandboxes.
pub fn maybe_auto_sync(db_override: Option<&Path>, no_sync: bool) {
    if no_sync || db_override.is_some() {
        return;
    }
    let ttl_secs: u64 = std::env::var("SEARCH_SESSIONS_SYNC_TTL")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(300);
    if ttl_secs == 0 {
        return;
    }

    let db_path = default_db_path();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut fts_mode = FtsMode::Weighted;
    let mut tool_result_cap = 16384usize;

    if db_path.exists() {
        if let Ok(conn) = super::db::open_read(&db_path) {
            let last_sync: u64 = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'last_synced_at'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if now_secs.saturating_sub(last_sync) < ttl_secs {
                return;
            }
            if let Ok(m) = super::db::read_fts_mode(&conn) {
                fts_mode = m;
            }
            if let Ok(cap_s) = conn.query_row(
                "SELECT value FROM meta WHERE key = 'tool_result_cap'",
                [],
                |r| r.get::<_, String>(0),
            ) && let Ok(cap) = cap_s.parse::<usize>()
            {
                tool_result_cap = cap;
            }
        }
    }

    // Best-effort non-blocking lockfile to prevent concurrent stampedes across subagents
    let lock_path = db_path.with_extension("sqlite.sync.lock");
    if let Some(parent) = lock_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&lock_path)
        && let Ok(mtime) = meta.modified()
        && SystemTime::now()
            .duration_since(mtime)
            .is_ok_and(|age| age.as_secs() > 180)
    {
        let _ = fs::remove_file(&lock_path);
    }
    let Ok(_lock_file) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
    else {
        return;
    };

    let res = run_sync_inner(SyncArgs {
        db: Some(db_path),
        harness: Vec::new(),
        fts_mode,
        tool_result_cap,
        since_days: None,
        file_list: None,
        rebuild: false,
        json: false,
    });
    let _ = fs::remove_file(&lock_path);

    match res {
        Err(e) => {
            eprintln!("NOTE: auto-sync skipped ({e}); querying existing index.");
        }
        Ok(summary) if summary.files_discovered == 0 => {
            eprintln!(
                "NOTE: auto-sync discovered 0 session files (sandboxed?); index may be stale."
            );
        }
        Ok(_) => {}
    }
}

fn run_sync_inner(args: SyncArgs) -> Result<SyncSummary, String> {
    let start = Instant::now();
    let db_path = args.db.unwrap_or_else(default_db_path);
    let mut conn = open_write(&db_path, args.fts_mode, args.tool_result_cap, args.rebuild)?;
    let mut watermarks = load_watermarks(&conn)?;

    let harnesses: HashSet<Harness> = if args.harness.is_empty() {
        [Harness::Claude, Harness::Codex, Harness::Agy, Harness::Omp]
            .into_iter()
            .collect()
    } else {
        args.harness.iter().copied().collect()
    };

    let since_cutoff = args
        .since_days
        .map(|d| SystemTime::now() - Duration::from_secs(d * 86_400));

    let (discovered, claude_dirs) = if let Some(ref fl) = args.file_list {
        load_file_list(fl)?
    } else {
        discover_files(&harnesses, since_cutoff)
    };

    let files_discovered = discovered.len();

    // Files indexed under a session id they no longer map to (isolated agy profiles namespace their ids)
    // are re-keyed first, each in its own transaction; files that shared the old id are then dirty.
    let renamed: Vec<&DiscoveredFile> = discovered
        .iter()
        .filter(|item| id_changed(item, watermarks.get(item.path.to_string_lossy().as_ref())))
        .collect();
    let mut files_rekeyed = 0usize;
    let mut rekey_failed: HashSet<&Path> = HashSet::new();
    if !renamed.is_empty() {
        let mut rekey_summaries: HashMap<PathBuf, HashMap<String, AgySummary>> = HashMap::new();
        for item in renamed {
            let key = item.path.to_string_lossy().into_owned();
            let old_id = watermarks[&key].session_id.clone();
            let sums = rekey_summaries
                .entry(item.config_dir.clone())
                .or_insert_with(|| load_agy_summaries(&item.config_dir));
            match rekey_file(&mut conn, item, &old_id, sums, args.tool_result_cap, args.fts_mode) {
                Ok(()) => files_rekeyed += 1,
                Err(e) => {
                    eprintln!("WARN: re-key {key}: {e}");
                    rekey_failed.insert(item.path.as_path());
                }
            }
        }
        watermarks = load_watermarks(&conn)?;
    }

    // Filter out files whose (file_size, mtime_ns) match their recorded watermark
    let dirty: Vec<(&DiscoveredFile, Option<&Watermark>)> = discovered
        .par_iter()
        .filter(|item| !rekey_failed.contains(item.path.as_path()))
        .filter_map(|item| {
            let meta = fs::metadata(&item.path).ok()?;
            let size = meta.len();
            let mtime_ns = mtime_to_ns(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            let key = item.path.to_string_lossy();
            if let Some(wm) = watermarks.get(key.as_ref()) {
                if wm.file_size == size && wm.mtime_ns == mtime_ns {
                    return None;
                }
                return Some((item, Some(wm)));
            }
            Some((item, None))
        })
        .collect();

    let files_skipped_unchanged =
        files_discovered.saturating_sub(dirty.len() + files_rekeyed + rekey_failed.len());

    // Only load auxiliary metadata maps if there are dirty files for those harnesses
    let has_dirty_claude = dirty.iter().any(|(d, _)| d.harness == Harness::Claude);
    let has_dirty_agy = dirty.iter().any(|(d, _)| d.harness == Harness::Agy);

    let claude_index_meta: HashMap<String, ClaudeIndexMeta> = if has_dirty_claude {
        load_claude_index_meta(&claude_dirs)
    } else {
        HashMap::new()
    };
    let mut agy_summaries: HashMap<PathBuf, HashMap<String, AgySummary>> = HashMap::new();
    if has_dirty_agy {
        for (d, _) in dirty.iter().filter(|(d, _)| d.harness == Harness::Agy) {
            agy_summaries
                .entry(d.config_dir.clone())
                .or_insert_with(|| load_agy_summaries(&d.config_dir));
        }
    }
    let no_agy_summaries = HashMap::new();

    let mut files_synced = 0usize;
    let mut files_skipped_noise = 0usize;
    let mut files_errored = rekey_failed.len();
    let mut turns_added = 0usize;

    const CHUNK_SIZE: usize = 256;
    for chunk in dirty.chunks(CHUNK_SIZE) {
        let parsed: Vec<Result<SessionPatch, String>> = chunk
            .par_iter()
            .map(|(item, wm)| {
                // If this file was already classified as noise/trash and only grew (e.g. live advisor mirror),
                // keep it skipped without parsing appended turns.
                if let Some(w) = wm
                    && w.skipped
                    && let Ok(meta) = fs::metadata(&item.path)
                    && meta.len() >= w.file_size
                {
                    let reason: &'static str = match w.skip_reason.as_str() {
                        "temp_project_dir" => "temp_project_dir",
                        "omp:advisor_mirror" => "omp:advisor_mirror",
                        "omp:omp_review" => "omp:omp_review",
                        "omp:probe" => "omp:probe",
                        "omp:bench" => "omp:bench",
                        "claude:ui_plumbing" => "claude:ui_plumbing",
                        "claude:probe" => "claude:probe",
                        "claude:cron" => "claude:cron",
                        "claude:security_scan" => "claude:security_scan",
                        "claude:review_seat" => "claude:review_seat",
                        "codex:guardian_review" => "codex:guardian_review",
                        "codex:review_seat" => "codex:review_seat",
                        "agy:tab_title" => "agy:tab_title",
                        "agy:probe" => "agy:probe",
                        "agy:review_seat" => "agy:review_seat",
                        _ => "skipped",
                    };
                    let mtime_ns = mtime_to_ns(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
                    return Ok(SessionPatch {
                        session_id: w.session_id.clone(),
                        harness: item.harness,
                        profile: item.profile.clone(),
                        project_path: None,
                        git_branch: None,
                        title: None,
                        started_at: None,
                        updated_at: None,
                        is_subagent: false,
                        parent_session_id: None,
                        preview: None,
                        source_path: item.path.to_string_lossy().into_owned(),
                        resume_cmd: None,
                        turns: Vec::new(),
                        new_byte_offset: meta.len(),
                        last_seq: -1,
                        file_size: meta.len(),
                        mtime_ns,
                        full_replace: false,
                        skip_reason: Some(reason),
                    });
                }

                let (offset, next_seq) = wm
                    .map(|w| (w.byte_offset, w.last_seq + 1))
                    .unwrap_or((0, 0));
                let mut patch = match item.harness {
                    Harness::Claude => parse_claude_file(
                        &item.path,
                        &item.profile,
                        &item.config_dir,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        &claude_index_meta,
                    ),
                    Harness::Codex => parse_codex_file(
                        &item.path,
                        &item.profile,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                    ),
                    Harness::Agy => parse_agy_file(
                        &item.path,
                        &item.profile,
                        &item.native_hint,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        agy_summaries.get(&item.config_dir).unwrap_or(&no_agy_summaries),
                    ),
                    Harness::Omp => parse_omp_file(
                        &item.path,
                        &item.profile,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                    ),
                }?;

                classify_noise(&mut patch);
                Ok(patch)
            })
            .collect();

        let mut ok_patches = Vec::with_capacity(parsed.len());
        let mut had_wm = HashSet::new();
        for (idx, res) in parsed.into_iter().enumerate() {
            match res {
                Ok(p) => {
                    if chunk[idx].1.is_some() {
                        had_wm.insert(p.source_path.clone());
                    }
                    if p.skip_reason.is_some() {
                        files_skipped_noise += 1;
                    } else {
                        files_synced += 1;
                    }
                    ok_patches.push(p);
                }
                Err(e) => {
                    files_errored += 1;
                    eprintln!("WARN: {e}");
                }
            }
        }

        if !ok_patches.is_empty() {
            turns_added += commit_chunk(&mut conn, &ok_patches, &had_wm, args.fts_mode)?;
        }
    }

    // Record last_synced_at (Unix seconds) only when session files were actually visible;
    // a sandboxed run that discovers 0 files must not reset the 5m TTL and mask staleness.
    if files_discovered > 0 {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('last_synced_at', ?1)",
            params![now_secs.to_string()],
        );
    }

    // Non-blocking WAL checkpoint so sync never stalls on concurrent readers
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    let db_size_bytes = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let elapsed_ms = start.elapsed().as_millis();

    Ok(SyncSummary {
        db_path: db_path.display().to_string(),
        fts_mode: args.fts_mode.as_str().to_string(),
        tool_result_cap: args.tool_result_cap,
        files_discovered,
        files_skipped_unchanged,
        files_skipped_noise,
        files_synced,
        files_rekeyed,
        files_errored,
        turns_added,
        elapsed_ms,
        db_size_bytes,
    })
}
