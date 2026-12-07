use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::claude_config_dirs;

use super::db::{delete_session_turns, open_write};
use super::parsers::{
    AgySummary, ClaudeIndexMeta, SessionPatch, agy_default_fallback_session_id,
    agy_isolated_launcher, agy_session_id, build_session_resume_cmd, classify_skip_reason,
    load_agy_summaries, load_claude_index_meta, mtime_to_ns, parse_agy_file, parse_claude_file,
    parse_codex_file, parse_omp_file, valid_agy_conv_id,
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
    harness: String,
    session_id: String,
    file_size: u64,
    mtime_ns: i64,
    byte_offset: u64,
    last_seq: i64,
    skipped: bool,
    skip_reason: String,
    needs_full_replace: bool,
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
            agy_isolated_launcher(&name)
                .is_some()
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
    if agy_isolated_launcher(&home_name).is_some() {
        return home_name;
    }
    "antigravity-cli".to_string()
}

fn lookup_watermark_session_id(
    candidate: &Path,
    watermarks: &HashMap<String, Watermark>,
) -> Option<String> {
    if let Some(key) = candidate.to_str()
        && let Some(wm) = watermarks.get(key).filter(|w| !w.session_id.is_empty())
    {
        return Some(wm.session_id.clone());
    }
    let canon = fs::canonicalize(candidate).ok()?;
    for (path, wm) in watermarks {
        if wm.session_id.is_empty() {
            continue;
        }
        if fs::canonicalize(path).ok().as_ref() == Some(&canon) {
            return Some(wm.session_id.clone());
        }
    }
    None
}

fn normalize_path_for_lookup(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Resolve an agy child's `parent_session_id` through the parent's watermark in the same profile
/// (`config_dir`), preserving legacy `agy:<parent>` IDs when the parent was indexed before
/// isolated-profile namespacing and routing default-profile children to `agy:.default:<parent>`
/// when `agy:<parent>` is claimed by another profile. Mirrors `discover_files` transcript selection
/// so a stale watermark for a deleted `transcript_full.jsonl` cannot override an active `transcript.jsonl`,
/// while still honoring an indexed `transcript.jsonl` when an unindexed `transcript_full.jsonl` is
/// not being synced in this run (e.g. `--file-list`).
fn resolve_agy_parent_session_id(
    config_dir: &Path,
    profile: &str,
    parent_conv_id: &str,
    watermarks: &HashMap<String, Watermark>,
    collision_state: &AgyCollisionState,
    remapped_parents: &HashMap<(String, String), String>,
    discovered_agy_paths: &HashSet<PathBuf>,
) -> String {
    if !valid_agy_conv_id(parent_conv_id) {
        return agy_session_id(profile, parent_conv_id);
    }
    let logs = config_dir
        .join("brain")
        .join(parent_conv_id)
        .join(".system_generated")
        .join("logs");
    let full = logs.join("transcript_full.jsonl");
    let compact = logs.join("transcript.jsonl");

    let wm_sid = if full.is_file() {
        lookup_watermark_session_id(&full, watermarks).or_else(|| {
            let full_being_indexed =
                discovered_agy_paths.contains(&normalize_path_for_lookup(&full));
            if full_being_indexed && agy_isolated_launcher(profile).is_some() {
                None
            } else {
                lookup_watermark_session_id(&compact, watermarks)
            }
        })
    } else if compact.is_file() {
        lookup_watermark_session_id(&compact, watermarks)
    } else {
        lookup_watermark_session_id(&full, watermarks)
            .or_else(|| lookup_watermark_session_id(&compact, watermarks))
    };

    if let Some(sid) = wm_sid {
        if let Some(remapped) = remapped_parents.get(&(profile.to_string(), sid.clone())) {
            return remapped.clone();
        }
        return sid;
    }

    let nominal = agy_session_id(profile, parent_conv_id);
    if agy_isolated_launcher(profile).is_none() {
        let fallback = agy_default_fallback_session_id(parent_conv_id);
        let default_dir_probe = full.to_string_lossy();
        let owned_by_other = agy_session_claimed_by_other_dir(
            &collision_state.owners,
            &nominal,
            default_dir_probe.as_ref(),
        );
        if collision_state.owners.contains_key(&fallback) || owned_by_other {
            return fallback;
        }
    }
    nominal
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
            "SELECT source_path, harness, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason, needs_full_replace
             FROM sync_watermarks",
        )
        .map_err(|e| format!("Failed to read sync_watermarks: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Watermark {
                    harness: r.get(1)?,
                    session_id: r.get(2)?,
                    file_size: r.get::<_, i64>(3)? as u64,
                    mtime_ns: r.get(4)?,
                    byte_offset: r.get::<_, i64>(5)? as u64,
                    last_seq: r.get(6)?,
                    skipped: r.get::<_, i64>(7).unwrap_or(0) != 0,
                    skip_reason: r.get::<_, String>(8).unwrap_or_default(),
                    needs_full_replace: r.get::<_, i64>(9).unwrap_or(0) != 0,
                },
            ))
        })
        .map_err(|e| format!("Failed to query sync_watermarks: {e}"))?;
    for row in rows.flatten() {
        map.insert(row.0, row.1);
    }
    Ok(map)
}

/// Parent `brain/<conv_id>/.system_generated/logs` directory of an agy transcript path.
/// `transcript.jsonl` and `transcript_full.jsonl` for the same conversation share this parent,
/// whereas different profiles always have distinct parents.
fn agy_conv_dir(source_path: &str) -> Option<&Path> {
    let parent = Path::new(source_path).parent()?;
    (!parent.as_os_str().is_empty()).then_some(parent)
}

fn normalized_agy_conv_dir(source_path: &str) -> Option<PathBuf> {
    let dir = agy_conv_dir(source_path)?;
    Some(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

fn same_agy_conv_dir(a: &str, b: &str) -> bool {
    let (Some(pa), Some(pb)) = (agy_conv_dir(a), agy_conv_dir(b)) else {
        return false;
    };
    if pa == pb {
        return true;
    }
    matches!((fs::canonicalize(pa), fs::canonicalize(pb)), (Ok(ca), Ok(cb)) if ca == cb)
}

/// Extract `<conv_id>` from a legacy/default `agy:<conv_id>` session id (no second colon).
fn agy_legacy_conv_id(session_id: &str) -> Option<&str> {
    let rest = session_id.strip_prefix("agy:")?;
    (!rest.is_empty() && !rest.contains(':')).then_some(rest)
}

fn agy_disambiguated_session_id(profile: &str, conv_id: &str) -> String {
    if agy_isolated_launcher(profile).is_some() {
        agy_session_id(profile, conv_id)
    } else {
        agy_default_fallback_session_id(conv_id)
    }
}

#[derive(Default)]
struct AgyCollisionState {
    owners: HashMap<String, Vec<String>>,
    collided: HashSet<String>,
    dir_watermarks: HashMap<PathBuf, Vec<String>>,
}

/// Collect all agy `session_id -> source_paths` across `sync_watermarks` and `sessions`,
/// the set of agy `session_id`s currently claimed by >= 2 distinct conversation directories
/// in `sync_watermarks`, and a lookup from conversation dir -> watermark source paths.
fn load_agy_collision_state(
    conn: &Connection,
    watermarks: &HashMap<String, Watermark>,
) -> Result<AgyCollisionState, String> {
    let mut owners: HashMap<String, Vec<String>> = HashMap::new();
    let mut wm_dirs: HashMap<&str, HashSet<PathBuf>> = HashMap::new();
    let mut dir_watermarks: HashMap<PathBuf, Vec<String>> = HashMap::new();

    for (path, wm) in watermarks {
        if wm.harness != "agy" {
            continue;
        }
        owners
            .entry(wm.session_id.clone())
            .or_default()
            .push(path.clone());
        if let Some(dir) = normalized_agy_conv_dir(path) {
            wm_dirs
                .entry(wm.session_id.as_str())
                .or_default()
                .insert(dir.clone());
            dir_watermarks.entry(dir).or_default().push(path.clone());
        }
    }
    for paths in dir_watermarks.values_mut() {
        paths.sort();
    }

    let mut stmt = conn
        .prepare("SELECT session_id, source_path FROM sessions WHERE harness = 'agy'")
        .map_err(|e| format!("Failed to read agy sessions: {e}"))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| format!("Failed to query agy sessions: {e}"))?;
    for row in rows.flatten() {
        owners.entry(row.0).or_default().push(row.1);
    }

    let collided: HashSet<String> = wm_dirs
        .into_iter()
        .filter_map(|(sid, dirs)| (dirs.len() >= 2).then(|| sid.to_string()))
        .collect();

    Ok(AgyCollisionState {
        owners,
        collided,
        dir_watermarks,
    })
}

fn agy_session_claimed_by_other_dir(
    owners: &HashMap<String, Vec<String>>,
    session_id: &str,
    source_path: &str,
) -> bool {
    owners.get(session_id).is_some_and(|paths| {
        paths
            .iter()
            .any(|owner| !same_agy_conv_dir(owner, source_path))
    })
}

/// Find a same-conversation sibling watermark (e.g. `transcript.jsonl` when `transcript_full.jsonl`
/// appears in the same `logs/` directory) that either owns `target_session_id` or holds a collided
/// legacy `agy:<conv_id>` id for this conversation.
fn find_agy_same_dir_sibling<'a>(
    item: &DiscoveredFile,
    target_session_id: &str,
    watermarks: &'a HashMap<String, Watermark>,
    collision_state: &AgyCollisionState,
) -> Option<(String, &'a Watermark)> {
    let source_str = item.path.to_string_lossy();
    let dir = normalized_agy_conv_dir(source_str.as_ref())?;
    let paths = collision_state.dir_watermarks.get(&dir)?;
    let mut best: Option<(String, &'a Watermark)> = None;
    for sib_path in paths {
        if sib_path == source_str.as_ref() {
            continue;
        }
        let Some(sib_wm) = watermarks.get(sib_path) else {
            continue;
        };
        let same_session = sib_wm.session_id == target_session_id;
        let same_default_fallback = agy_isolated_launcher(&item.profile).is_none()
            && sib_wm.session_id == agy_default_fallback_session_id(&item.native_hint);
        let collided_legacy = collision_state.collided.contains(&sib_wm.session_id)
            && agy_legacy_conv_id(&sib_wm.session_id) == Some(item.native_hint.as_str());
        if !(same_session || same_default_fallback || collided_legacy) {
            continue;
        }
        let replace = best
            .as_ref()
            .is_none_or(|(_, cur)| cur.skipped && !sib_wm.skipped);
        if replace {
            best = Some((sib_path.clone(), sib_wm));
        }
    }
    best
}

fn has_other_profile_agy_watermark(
    tx: &rusqlite::Transaction<'_>,
    session_id: &str,
    source_path: &str,
) -> Result<bool, String> {
    let mut stmt = tx
        .prepare_cached(
            "SELECT source_path FROM sync_watermarks WHERE session_id = ?1 AND source_path != ?2",
        )
        .map_err(|e| e.to_string())?;
    let paths = stmt
        .query_map(params![session_id, source_path], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    for row in paths {
        let other = row.map_err(|e| e.to_string())?;
        if !same_agy_conv_dir(&other, source_path) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn session_source_path(
    tx: &rusqlite::Transaction<'_>,
    session_id: &str,
) -> Result<Option<String>, String> {
    tx.prepare_cached("SELECT source_path FROM sessions WHERE session_id = ?1")
        .map_err(|e| e.to_string())?
        .query_row([session_id], |r| r.get::<_, String>(0))
        .optional()
        .map_err(|e| e.to_string())
}

struct CommitOutcome {
    turns_added: usize,
    files_synced: usize,
    files_skipped_noise: usize,
    files_refused: usize,
    moved_agy_sessions: Vec<(String, String, String)>,
}

struct PrevWatermark {
    session_id: String,
    skipped: bool,
    last_seq: i64,
    /// Equals `p.source_path` for an existing watermark, or the superseded sibling path
    /// (e.g. `transcript.jsonl`) on a same-conversation agy transcript upgrade.
    source_path: String,
}

fn commit_chunk(
    conn: &mut Connection,
    patches: &[SessionPatch],
    had_watermark: &HashMap<String, PrevWatermark>,
    authoritative_parent: &HashSet<String>,
    collided_agy_sessions: &HashSet<String>,
    fts_mode: FtsMode,
) -> Result<CommitOutcome, String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin transaction: {e}"))?;

    let mut turns_added = 0usize;
    let mut files_synced = 0usize;
    let mut files_skipped_noise = 0usize;
    let mut files_refused = 0usize;
    let mut moved_agy_sessions: Vec<(String, String, String)> = Vec::new();

    {
        let mut count_session_turns = tx
            .prepare_cached("SELECT COUNT(*) FROM turns WHERE session_id = ?1")
            .map_err(|e| e.to_string())?;
        let mut upsert_session = tx
            .prepare_cached(
                "INSERT INTO sessions (
                    session_id, harness, profile, project_path, git_branch, title,
                    started_at, updated_at, turn_count, is_subagent, parent_session_id,
                    preview, source_path, resume_cmd
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(session_id) DO UPDATE SET
                    project_path = CASE
                        WHEN (sessions.project_path = '' OR (sessions.project_path = 'unknown' AND sessions.resume_cmd NOT GLOB 'cd *'))
                            AND ?17 = 1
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
                    started_at = CASE
                        WHEN ?16 = 1 AND excluded.started_at != '' THEN excluded.started_at
                        ELSE sessions.started_at
                    END,
                    updated_at = CASE
                        WHEN ?16 = 1 AND excluded.updated_at != '' THEN excluded.updated_at
                        WHEN excluded.updated_at > sessions.updated_at THEN excluded.updated_at
                        ELSE sessions.updated_at
                    END,
                    is_subagent = CASE
                        WHEN ?15 = 1 THEN excluded.is_subagent
                        ELSE sessions.is_subagent
                    END,
                    parent_session_id = CASE
                        WHEN ?15 = 1 THEN excluded.parent_session_id
                        ELSE sessions.parent_session_id
                    END,
                    preview = CASE
                        WHEN ?16 = 1 AND excluded.preview != '' THEN excluded.preview
                        WHEN sessions.preview = '' AND excluded.preview != '' THEN excluded.preview
                        ELSE sessions.preview
                    END,
                    source_path = CASE
                        WHEN ?16 = 1 THEN excluded.source_path
                        ELSE sessions.source_path
                    END,
                    resume_cmd = CASE
                        WHEN sessions.resume_cmd = '' AND excluded.resume_cmd != '' THEN excluded.resume_cmd
                        WHEN (sessions.project_path = '' OR (sessions.project_path = 'unknown' AND sessions.resume_cmd NOT GLOB 'cd *'))
                            AND ?17 = 1
                            AND excluded.resume_cmd != ''
                        THEN excluded.resume_cmd
                        ELSE sessions.resume_cmd
                    END,
                    turn_count = (SELECT COUNT(*) FROM turns WHERE turns.session_id = excluded.session_id)",
            )
            .map_err(|e| e.to_string())?;

        let mut replace_session = tx
            .prepare_cached(
                "INSERT INTO sessions (
                    session_id, harness, profile, project_path, git_branch, title,
                    started_at, updated_at, turn_count, is_subagent, parent_session_id,
                    preview, source_path, resume_cmd
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(session_id) DO UPDATE SET
                    harness = excluded.harness,
                    profile = excluded.profile,
                    project_path = excluded.project_path,
                    git_branch = excluded.git_branch,
                    title = excluded.title,
                    started_at = excluded.started_at,
                    updated_at = excluded.updated_at,
                    is_subagent = excluded.is_subagent,
                    parent_session_id = excluded.parent_session_id,
                    preview = excluded.preview,
                    source_path = excluded.source_path,
                    resume_cmd = excluded.resume_cmd,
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
                    source_path, harness, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason, needs_full_replace
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)
                 ON CONFLICT(source_path) DO UPDATE SET
                    session_id = excluded.session_id,
                    file_size = excluded.file_size,
                    mtime_ns = excluded.mtime_ns,
                    byte_offset = excluded.byte_offset,
                    last_seq = excluded.last_seq,
                    skipped = excluded.skipped,
                    skip_reason = excluded.skip_reason,
                    needs_full_replace = 0",
            )
            .map_err(|e| e.to_string())?;

        let mut mark_needs_full_replace = tx
            .prepare_cached(
                "UPDATE sync_watermarks SET needs_full_replace = 1 WHERE source_path = ?1",
            )
            .map_err(|e| e.to_string())?;

        let mut delete_watermark = tx
            .prepare_cached("DELETE FROM sync_watermarks WHERE source_path = ?1")
            .map_err(|e| e.to_string())?;

        let mut count_all_watermarks = tx
            .prepare_cached("SELECT COUNT(*) FROM sync_watermarks WHERE session_id = ?1")
            .map_err(|e| e.to_string())?;

        let mut count_other_active_owners = tx
            .prepare_cached(
                "SELECT COUNT(*) FROM sync_watermarks
                 WHERE session_id = ?1 AND source_path != ?2 AND skipped = 0 AND last_seq >= 0",
            )
            .map_err(|e| e.to_string())?;

        let mut delete_session_row = tx
            .prepare_cached("DELETE FROM sessions WHERE session_id = ?1")
            .map_err(|e| e.to_string())?;

        let mut update_agy_child_parents = tx
            .prepare_cached(
                "UPDATE sessions SET parent_session_id = ?1
                 WHERE harness = 'agy' AND profile = ?2 AND parent_session_id = ?3",
            )
            .map_err(|e| e.to_string())?;

        let mut mark_session_subagent = tx
            .prepare_cached("UPDATE sessions SET is_subagent = 1 WHERE session_id = ?1")
            .map_err(|e| e.to_string())?;

        // Process accepted departing full-replace patches before remaining ones so a co-owner
        // leaving a shared session_id updates its watermark before the remaining owner checks
        // active co-owner count.
        let mut order: Vec<usize> = (0..patches.len()).collect();
        order.sort_by_key(|&i| {
            let p = &patches[i];
            let departs = p.full_replace
                && had_watermark.get(&p.source_path).is_some_and(|prev| {
                    p.skip_reason.is_some()
                        || p.session_id != prev.session_id
                        || p.turns.is_empty()
                });
            if departs { 0u8 } else { 1u8 }
        });

        for idx in order {
            let p = &patches[idx];
            let prev = had_watermark.get(&p.source_path);
            let is_same_dir_upgrade =
                prev.is_some_and(|w| w.source_path != p.source_path);
            let mut session_id = p.session_id.clone();
            let mut target_wm_session_id = session_id.clone();
            let mut agy_is_takeover = false;

            if p.harness == Harness::Agy {
                if p.full_replace
                    && let Some(prev) = prev
                {
                    let has_malformed = p.malformed_lines != 0;
                    let prev_owned_turns = !prev.skipped && prev.last_seq >= 0;
                    let existing_turns: i64 = if prev_owned_turns {
                        count_session_turns
                            .query_row([&prev.session_id], |r| r.get(0))
                            .map_err(|e| format!("count turns {}: {e}", prev.session_id))?
                    } else {
                        0
                    };
                    let unexpected_empty = prev_owned_turns
                        && existing_turns > 0
                        && p.turns.is_empty()
                        && p.skip_reason.is_none();
                    let collided_empty = p.turns.is_empty()
                        && p.skip_reason.is_none()
                        && (collided_agy_sessions.contains(&prev.session_id)
                            || collided_agy_sessions.contains(&session_id));
                    if has_malformed || unexpected_empty || collided_empty {
                        eprintln!(
                            "WARN: refusing full replace of {}: parsed {} turns vs {} indexed (malformed_lines={}); preserving indexed turns",
                            p.source_path,
                            p.turns.len(),
                            existing_turns,
                            p.malformed_lines
                        );
                        if !is_same_dir_upgrade {
                            mark_needs_full_replace
                                .execute([&p.source_path])
                                .map_err(|e| {
                                    format!("mark needs_full_replace {}: {e}", p.source_path)
                                })?;
                        }
                        files_refused += 1;
                        continue;
                    }
                }

                let other_wm =
                    has_other_profile_agy_watermark(&tx, &session_id, &p.source_path)?;
                let existing_sess_path = session_source_path(&tx, &session_id)?;
                let other_sess_owner = existing_sess_path
                    .as_deref()
                    .is_some_and(|sp| !same_agy_conv_dir(sp, &p.source_path));
                let takeover_allowed =
                    collided_agy_sessions.contains(&session_id) && !other_wm;

                if other_wm || (other_sess_owner && !takeover_allowed) {
                    if p.full_replace {
                        let redirected = agy_legacy_conv_id(&session_id)
                            .map(|conv_id| agy_disambiguated_session_id(&p.profile, conv_id));
                        let Some(candidate) = redirected else {
                            eprintln!(
                                "WARN: refusing agy patch for {} because {} is owned by another profile",
                                p.source_path, session_id
                            );
                            if prev.is_some() && !is_same_dir_upgrade {
                                mark_needs_full_replace
                                    .execute([&p.source_path])
                                    .map_err(|e| {
                                        format!("mark needs_full_replace {}: {e}", p.source_path)
                                    })?;
                            }
                            files_refused += 1;
                            continue;
                        };
                        let cand_other_wm = has_other_profile_agy_watermark(
                            &tx,
                            &candidate,
                            &p.source_path,
                        )?;
                        let cand_other_sess = session_source_path(&tx, &candidate)?
                            .as_deref()
                            .is_some_and(|sp| !same_agy_conv_dir(sp, &p.source_path));
                        if cand_other_wm || cand_other_sess {
                            eprintln!(
                                "WARN: refusing agy redirect for {} because {} is also owned by another profile",
                                p.source_path, candidate
                            );
                            if prev.is_some() && !is_same_dir_upgrade {
                                mark_needs_full_replace
                                    .execute([&p.source_path])
                                    .map_err(|e| {
                                        format!("mark needs_full_replace {}: {e}", p.source_path)
                                    })?;
                            }
                            files_refused += 1;
                            continue;
                        }
                        session_id = candidate;
                    } else {
                        eprintln!(
                            "WARN: deferring incremental agy patch for {} on shared session {} and marking needs_full_replace",
                            p.source_path, session_id
                        );
                        if prev.is_some() && !is_same_dir_upgrade {
                            mark_needs_full_replace
                                .execute([&p.source_path])
                                .map_err(|e| {
                                    format!("mark needs_full_replace {}: {e}", p.source_path)
                                })?;
                        }
                        files_refused += 1;
                        continue;
                    }
                }

                target_wm_session_id.clone_from(&session_id);
                let target_sess_path = if session_id == p.session_id {
                    existing_sess_path
                } else {
                    session_source_path(&tx, &session_id)?
                };
                agy_is_takeover = target_sess_path
                    .as_deref()
                    .is_some_and(|sp| !same_agy_conv_dir(sp, &p.source_path));

                let staying_on_prev =
                    prev.is_some_and(|w| w.session_id == session_id);
                let should_delete_turns = p.full_replace
                    && !(agy_is_takeover && p.turns.is_empty() && p.skip_reason.is_none())
                    && (staying_on_prev || (target_sess_path.is_some() && !agy_is_takeover))
                    && !has_other_profile_agy_watermark(&tx, &session_id, &p.source_path)?;

                if should_delete_turns {
                    delete_session_turns(&tx, &session_id, fts_mode)?;
                    if p.skip_reason.is_some() || p.turns.is_empty() {
                        delete_session_row
                            .execute([&session_id])
                            .map_err(|e| format!("delete session {}: {e}", session_id))?;
                    }
                }
            } else if p.full_replace
                && let Some(prev) = prev
            {
                // On any full replace of a previously watermarked non-agy file:
                // 1. Refuse unconditionally when any line failed validation (malformed_lines != 0),
                //    regardless of turn counts or prior skipped state.
                // 2. Refuse an unexpected 0-turn non-noise truncation of an active indexed session.
                // 3. Refuse writing turns into a destination session_id actively owned by another
                //    watermark (prevents merging unrelated turns into another session or committing
                //    a co-owner rewrite without replacing its turns).
                // 4. Only delete turns/session rows under the file's own previous active session_id
                //    when no other active owner (skipped = 0 AND last_seq >= 0) remains.
                let has_malformed = p.malformed_lines != 0;
                let prev_owned_turns = !prev.skipped && prev.last_seq >= 0;
                let existing_turns: i64 = if prev_owned_turns {
                    count_session_turns
                        .query_row([&prev.session_id], |r| r.get(0))
                        .map_err(|e| format!("count turns {}: {e}", prev.session_id))?
                } else {
                    0
                };
                let unexpected_empty = prev_owned_turns
                    && existing_turns > 0
                    && p.turns.is_empty()
                    && p.skip_reason.is_none();
                let dest_has_other_owner = p.skip_reason.is_none()
                    && !p.turns.is_empty()
                    && count_other_active_owners
                        .query_row(params![&session_id, &p.source_path], |r| r.get::<_, i64>(0))
                        .map_err(|e| format!("count dest active owners {}: {e}", session_id))?
                        > 0;
                if has_malformed || unexpected_empty || dest_has_other_owner {
                    eprintln!(
                        "WARN: refusing full replace of {}: parsed {} turns vs {} indexed (malformed_lines={}, dest_owned={}); preserving indexed turns and marking needs_full_replace",
                        p.source_path,
                        p.turns.len(),
                        existing_turns,
                        p.malformed_lines,
                        dest_has_other_owner
                    );
                    mark_needs_full_replace
                        .execute([&p.source_path])
                        .map_err(|e| format!("mark needs_full_replace {}: {e}", p.source_path))?;
                    files_refused += 1;
                    continue;
                }
                if prev_owned_turns
                    && count_other_active_owners
                        .query_row(params![&prev.session_id, &p.source_path], |r| {
                            r.get::<_, i64>(0)
                        })
                        .map_err(|e| {
                            format!("count active watermark owners {}: {e}", prev.session_id)
                        })?
                        == 0
                {
                    delete_session_turns(&tx, &prev.session_id, fts_mode)?;
                    if p.skip_reason.is_some()
                        || session_id != prev.session_id
                        || p.turns.is_empty()
                    {
                        delete_session_row
                            .execute([&prev.session_id])
                            .map_err(|e| format!("delete session {}: {e}", prev.session_id))?;
                    }
                }
                if p.skip_reason.is_some() {
                    target_wm_session_id.clone_from(&prev.session_id);
                }
            }

            if !p.turns.is_empty() {
                for t in &p.turns {
                    let changes = insert_turn
                        .execute(params![
                            session_id,
                            t.seq,
                            t.timestamp,
                            t.role,
                            t.tool_name,
                            t.content,
                            if t.truncated { 1i64 } else { 0i64 },
                        ])
                        .map_err(|e| format!("insert turn {}: {e}", session_id))?;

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

                let full_meta_replace = p.full_replace
                    && p.harness == Harness::Agy
                    && (collided_agy_sessions.contains(&session_id) || agy_is_takeover);
                if full_meta_replace {
                    replace_session
                        .execute(params![
                            session_id,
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
                        .map_err(|e| format!("replace session {}: {e}", session_id))?;
                } else {
                    let update_parent: i64 = if authoritative_parent.contains(&p.source_path) {
                        1
                    } else {
                        0
                    };
                    let refresh_source_meta: i64 =
                        if p.full_replace && p.harness == Harness::Agy && is_same_dir_upgrade {
                            1
                        } else {
                            0
                        };
                    let has_project_meta: i64 = if p.project_path.as_deref().is_some_and(|proj| {
                        !proj.is_empty()
                            && (proj != "unknown"
                                || p.resume_cmd
                                    .as_deref()
                                    .is_some_and(|r| r.starts_with("cd ")))
                    }) {
                        1
                    } else {
                        0
                    };
                    upsert_session
                        .execute(params![
                            session_id,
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
                            update_parent,
                            refresh_source_meta,
                            has_project_meta,
                        ])
                        .map_err(|e| format!("upsert session {}: {e}", session_id))?;
                }
            } else if !p.full_replace
                && p.skip_reason.is_none()
                && p.is_subagent
                && prev.is_some_and(|w| !w.skipped && w.last_seq >= 0)
            {
                mark_session_subagent
                    .execute([&session_id])
                    .map_err(|e| format!("mark subagent {}: {e}", session_id))?;
            }

            let skipped_flag: i64 = if p.skip_reason.is_some() { 1 } else { 0 };
            let skip_reason_str = p.skip_reason.unwrap_or("");
            upsert_wm
                .execute(params![
                    p.source_path,
                    p.harness.as_str(),
                    target_wm_session_id,
                    p.file_size as i64,
                    p.mtime_ns,
                    p.new_byte_offset as i64,
                    p.last_seq,
                    skipped_flag,
                    skip_reason_str,
                ])
                .map_err(|e| format!("upsert watermark {}: {e}", p.source_path))?;

            if p.harness == Harness::Agy {
                if let Some(prev_wm) = prev {
                    if is_same_dir_upgrade {
                        delete_watermark
                            .execute([&prev_wm.source_path])
                            .map_err(|e| {
                                format!("delete superseded watermark {}: {e}", prev_wm.source_path)
                            })?;
                    }
                    if prev_wm.session_id != target_wm_session_id {
                        if !p.turns.is_empty() {
                            let move_entry = (
                                p.profile.clone(),
                                prev_wm.session_id.clone(),
                                target_wm_session_id.clone(),
                            );
                            if !moved_agy_sessions.contains(&move_entry) {
                                moved_agy_sessions.push(move_entry);
                            }
                        }
                        if collided_agy_sessions.contains(&prev_wm.session_id)
                            && (!p.turns.is_empty() || p.skip_reason.is_some())
                        {
                            let remaining: i64 = count_all_watermarks
                                .query_row([&prev_wm.session_id], |r| r.get(0))
                                .map_err(|e| e.to_string())?;
                            if remaining == 0 {
                                delete_session_turns(&tx, &prev_wm.session_id, fts_mode)?;
                                delete_session_row
                                    .execute([&prev_wm.session_id])
                                    .map_err(|e| {
                                        format!("delete orphaned session {}: {e}", prev_wm.session_id)
                                    })?;
                            }
                        }
                    }
                }
                if !p.turns.is_empty()
                    && agy_isolated_launcher(&p.profile).is_none()
                    && let Some(conv_id) = target_wm_session_id.strip_prefix("agy:.default:")
                {
                    let fallback_entry = (
                        p.profile.clone(),
                        format!("agy:{conv_id}"),
                        target_wm_session_id.clone(),
                    );
                    if !moved_agy_sessions.contains(&fallback_entry) {
                        moved_agy_sessions.push(fallback_entry);
                    }
                }
            }

            if p.skip_reason.is_some() {
                files_skipped_noise += 1;
            } else {
                files_synced += 1;
            }
        }

        for (profile, old_sid, new_sid) in &moved_agy_sessions {
            update_agy_child_parents
                .execute(params![new_sid, profile, old_sid])
                .map_err(|e| format!("update child parent_session_id {old_sid}->{new_sid}: {e}"))?;
        }
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit transaction: {e}"))?;
    Ok(CommitOutcome {
        turns_added,
        files_synced,
        files_skipped_noise,
        files_refused,
        moved_agy_sessions,
    })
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
    let full_scope = args.harness.is_empty() && args.since_days.is_none() && args.file_list.is_none();
    let db_path = args.db.unwrap_or_else(default_db_path);
    let mut conn = open_write(&db_path, args.fts_mode, args.tool_result_cap, args.rebuild)?;
    let watermarks = load_watermarks(&conn)?;
    let agy_collision = load_agy_collision_state(&conn, &watermarks)?;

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

    // Filter out files whose (file_size, mtime_ns) match their recorded watermark,
    // except agy files whose watermark shares a session_id across multiple conversation directories.
    let mut dirty: Vec<(&DiscoveredFile, Option<&Watermark>, Option<(String, &Watermark)>, bool)> =
        discovered
            .par_iter()
            .filter_map(|item| {
                let meta = fs::metadata(&item.path).ok()?;
                let size = meta.len();
                let mtime_ns = mtime_to_ns(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
                let key = item.path.to_string_lossy();
                if let Some(wm) = watermarks.get(key.as_ref()) {
                    let force_reparse = item.harness == Harness::Agy
                        && (agy_collision.collided.contains(&wm.session_id)
                            || agy_session_claimed_by_other_dir(
                                &agy_collision.owners,
                                &wm.session_id,
                                key.as_ref(),
                            ));
                    if !force_reparse
                        && !wm.needs_full_replace
                        && wm.file_size == size
                        && wm.mtime_ns == mtime_ns
                    {
                        return None;
                    }
                    return Some((item, Some(wm), None, force_reparse));
                }
                if item.harness == Harness::Agy {
                    let mut target_sid = agy_session_id(&item.profile, &item.native_hint);
                    if agy_isolated_launcher(&item.profile).is_none()
                        && agy_session_claimed_by_other_dir(
                            &agy_collision.owners,
                            &target_sid,
                            key.as_ref(),
                        )
                    {
                        target_sid = agy_default_fallback_session_id(&item.native_hint);
                    }
                    let sibling = find_agy_same_dir_sibling(
                        item,
                        &target_sid,
                        &watermarks,
                        &agy_collision,
                    );
                    let force_reparse = sibling
                        .as_ref()
                        .is_some_and(|(_, sw)| agy_collision.collided.contains(&sw.session_id));
                    return Some((item, None, sibling, force_reparse));
                }
                Some((item, None, None, false))
            })
            .collect();

    if dirty.iter().any(|(_, _, _, force_reparse)| *force_reparse) {
        // Order isolated-profile splits BEFORE default-profile rebuilds (across chunks too)
        // so default sees unshared ownership on `agy:<id>` once isolated profiles split off.
        dirty.sort_by_key(|(item, _, _, force_reparse)| {
            if *force_reparse {
                if agy_isolated_launcher(&item.profile).is_some() {
                    0u8
                } else {
                    1u8
                }
            } else {
                2u8
            }
        });
    }

    let files_skipped_unchanged = files_discovered - dirty.len();

    // Only load auxiliary metadata maps if there are dirty files for those harnesses
    let has_dirty_claude = dirty.iter().any(|(d, _, _, _)| d.harness == Harness::Claude);
    let has_dirty_agy = dirty.iter().any(|(d, _, _, _)| d.harness == Harness::Agy);

    let claude_index_meta: HashMap<String, ClaudeIndexMeta> = if has_dirty_claude {
        load_claude_index_meta(&claude_dirs)
    } else {
        HashMap::new()
    };
    let mut agy_summaries: HashMap<PathBuf, HashMap<String, AgySummary>> = HashMap::new();
    let mut discovered_agy_paths: HashSet<PathBuf> = HashSet::new();
    if has_dirty_agy {
        for (d, _, _, _) in dirty.iter().filter(|(d, _, _, _)| d.harness == Harness::Agy) {
            agy_summaries
                .entry(d.config_dir.clone())
                .or_insert_with(|| load_agy_summaries(&d.config_dir));
        }
        for d in discovered.iter().filter(|d| d.harness == Harness::Agy) {
            discovered_agy_paths.insert(normalize_path_for_lookup(&d.path));
        }
    }
    let no_agy_summaries = HashMap::new();

    let mut files_synced = 0usize;
    let mut files_skipped_noise = 0usize;
    let mut files_errored = 0usize;
    let mut turns_added = 0usize;
    let mut remapped_agy_parents: HashMap<(String, String), String> = HashMap::new();

    const CHUNK_SIZE: usize = 256;
    for chunk in dirty.chunks(CHUNK_SIZE) {
        let parsed: Vec<Result<SessionPatch, String>> = chunk
            .par_iter()
            .map(|(item, wm, sibling_wm, force_reparse)| {
                // If this file was already classified as noise/trash and only grew (e.g. live advisor mirror),
                // keep it skipped without parsing appended turns.
                if !*force_reparse
                    && let Some(w) = wm
                    && w.skipped
                    && !w.needs_full_replace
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
                        malformed_lines: 0,
                        skip_reason: Some(reason),
                    });
                }

                let (offset, next_seq) = if *force_reparse {
                    (0, 0)
                } else {
                    wm.map(|w| {
                        if w.needs_full_replace || w.skipped {
                            (0, 0)
                        } else {
                            (w.byte_offset, w.last_seq + 1)
                        }
                    })
                    .unwrap_or((0, 0))
                };
                let prev_file_size = wm
                    .map(|w| w.file_size)
                    .or_else(|| sibling_wm.as_ref().map(|(_, sw)| sw.file_size));
                let mut patch = match item.harness {
                    Harness::Claude => parse_claude_file(
                        &item.path,
                        &item.profile,
                        &item.config_dir,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        &claude_index_meta,
                        prev_file_size,
                    ),
                    Harness::Codex => parse_codex_file(
                        &item.path,
                        &item.profile,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        prev_file_size,
                    ),
                    Harness::Agy => parse_agy_file(
                        &item.path,
                        &item.profile,
                        &item.native_hint,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        agy_summaries.get(&item.config_dir).unwrap_or(&no_agy_summaries),
                        prev_file_size,
                    ),
                    Harness::Omp => parse_omp_file(
                        &item.path,
                        &item.profile,
                        offset,
                        next_seq,
                        args.tool_result_cap,
                        prev_file_size,
                    ),
                }?;

                if item.harness == Harness::Agy {
                    let prev_sid = patch.session_id.clone();
                    if let Some(w) = wm {
                        if *force_reparse && agy_isolated_launcher(&item.profile).is_some() {
                            patch.session_id = agy_session_id(&item.profile, &item.native_hint);
                        } else {
                            patch.session_id.clone_from(&w.session_id);
                        }
                    } else if let Some((_, sw)) = sibling_wm
                        && agy_isolated_launcher(&item.profile).is_none()
                        && sw.session_id == agy_default_fallback_session_id(&item.native_hint)
                    {
                        patch.session_id.clone_from(&sw.session_id);
                    } else if agy_isolated_launcher(&item.profile).is_none()
                        && agy_session_claimed_by_other_dir(
                            &agy_collision.owners,
                            &patch.session_id,
                            &patch.source_path,
                        )
                    {
                        patch.session_id = agy_default_fallback_session_id(&item.native_hint);
                    }
                    if patch.session_id != prev_sid
                        && let Some(ref existing_resume) = patch.resume_cmd
                    {
                        let rebuilt = build_session_resume_cmd(
                            patch.harness,
                            &patch.session_id,
                            &patch.profile,
                            patch.project_path.as_deref().unwrap_or("unknown"),
                            existing_resume,
                        );
                        patch.resume_cmd = (!rebuilt.is_empty()).then_some(rebuilt);
                    }
                    if let Some(parent_conv_id) = agy_summaries
                        .get(&item.config_dir)
                        .and_then(|m| m.get(&item.native_hint))
                        .map(|s| s.parent_conversation_id.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        patch.parent_session_id = Some(resolve_agy_parent_session_id(
                            &item.config_dir,
                            &item.profile,
                            parent_conv_id,
                            &watermarks,
                            &agy_collision,
                            &remapped_agy_parents,
                            &discovered_agy_paths,
                        ));
                    }
                } else if let Some(w) = wm
                    && !patch.full_replace
                    && patch.session_id != w.session_id
                {
                    patch.session_id.clone_from(&w.session_id);
                    if let Some(ref existing_resume) = patch.resume_cmd {
                        let rebuilt = build_session_resume_cmd(
                            patch.harness,
                            &patch.session_id,
                            &patch.profile,
                            patch.project_path.as_deref().unwrap_or("unknown"),
                            existing_resume,
                        );
                        patch.resume_cmd = (!rebuilt.is_empty()).then_some(rebuilt);
                    }
                }
                if patch.full_replace
                    && patch.skip_reason.is_none()
                    && patch.malformed_lines == 0
                    && let Some(reason) = classify_skip_reason(
                        patch.harness,
                        patch.project_path.as_deref(),
                        patch.preview.as_deref(),
                    )
                {
                    patch.turns.clear();
                    patch.new_byte_offset = patch.file_size;
                    patch.last_seq = -1;
                    patch.skip_reason = Some(reason);
                }
                Ok(patch)
            })
            .collect();

        let mut ok_patches = Vec::with_capacity(parsed.len());
        let mut had_wm: HashMap<String, PrevWatermark> = HashMap::new();
        let mut authoritative_parent = HashSet::new();
        for (idx, res) in parsed.into_iter().enumerate() {
            match res {
                Ok(p) => {
                    let (item, prev_wm, ref sibling_wm, _) = chunk[idx];
                    if let Some(w) = prev_wm {
                        had_wm.insert(
                            p.source_path.clone(),
                            PrevWatermark {
                                session_id: w.session_id.clone(),
                                skipped: w.skipped,
                                last_seq: w.last_seq,
                                source_path: p.source_path.clone(),
                            },
                        );
                    } else if let Some((sib_path, sw)) = sibling_wm {
                        had_wm.insert(
                            p.source_path.clone(),
                            PrevWatermark {
                                session_id: sw.session_id.clone(),
                                skipped: sw.skipped,
                                last_seq: sw.last_seq,
                                source_path: sib_path.clone(),
                            },
                        );
                    }
                    let has_parent_meta = match item.harness {
                        Harness::Claude => true,
                        Harness::Agy => agy_summaries
                            .get(&item.config_dir)
                            .is_some_and(|m| m.contains_key(&item.native_hint)),
                        Harness::Codex | Harness::Omp => p.full_replace || p.is_subagent,
                    };
                    if has_parent_meta {
                        authoritative_parent.insert(p.source_path.clone());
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
            let outcome = commit_chunk(
                &mut conn,
                &ok_patches,
                &had_wm,
                &authoritative_parent,
                &agy_collision.collided,
                args.fts_mode,
            )?;
            turns_added += outcome.turns_added;
            files_synced += outcome.files_synced;
            files_skipped_noise += outcome.files_skipped_noise;
            files_errored += outcome.files_refused;
            for (profile, old_sid, new_sid) in outcome.moved_agy_sessions {
                remapped_agy_parents.insert((profile, old_sid), new_sid);
            }
        }
    }

    // Record last_synced_at (Unix seconds) only when session files were actually visible;
    // a sandboxed run that discovers 0 files must not reset the 5m TTL and mask staleness.
    // A sync limited by harness, age or file list did not look everywhere, so it leaves the
    // freshness stamp alone and auto-sync still covers the rest.
    if files_discovered > 0 && full_scope {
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
        files_errored,
        turns_added,
        elapsed_ms,
        db_size_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_watermark(session_id: &str) -> Watermark {
        Watermark {
            harness: "agy".to_string(),
            session_id: session_id.to_string(),
            file_size: 10,
            mtime_ns: 1,
            byte_offset: 10,
            last_seq: 0,
            skipped: false,
            skip_reason: String::new(),
            needs_full_replace: false,
        }
    }

    #[test]
    fn resolve_agy_parent_prefers_full_over_compact_watermark() {
        let cfg = Path::new("/tmp/home/.agy-sigint/.gemini/antigravity-cli");
        let logs = cfg.join("brain/parent-1/.system_generated/logs");
        let mut wms = HashMap::new();
        let collision = AgyCollisionState::default();
        let remapped = HashMap::new();
        let discovered = HashSet::new();
        wms.insert(
            logs.join("transcript.jsonl").to_string_lossy().into_owned(),
            dummy_watermark("agy:parent-compact-id"),
        );
        assert_eq!(
            resolve_agy_parent_session_id(
                cfg,
                ".agy-sigint",
                "parent-1",
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            "agy:parent-compact-id"
        );

        wms.insert(
            logs.join("transcript_full.jsonl")
                .to_string_lossy()
                .into_owned(),
            dummy_watermark("agy:parent-full-id"),
        );
        assert_eq!(
            resolve_agy_parent_session_id(
                cfg,
                ".agy-sigint",
                "parent-1",
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            "agy:parent-full-id"
        );
    }

    #[test]
    fn resolve_agy_parent_rejects_invalid_and_traversal_conv_ids() {
        let cfg = Path::new("/tmp/home/.agy-sigint/.gemini/antigravity-cli");
        let traversal = "../../.gemini/antigravity-cli/brain/parent-1";
        let mut wms = HashMap::new();
        let collision = AgyCollisionState::default();
        let remapped = HashMap::new();
        let discovered = HashSet::new();
        // Even if the raw joined path were present in watermarks, invalid conv ids must never be looked up.
        let joined = cfg
            .join("brain")
            .join(traversal)
            .join(".system_generated/logs/transcript_full.jsonl");
        wms.insert(
            joined.to_string_lossy().into_owned(),
            dummy_watermark("agy:hijacked"),
        );

        assert_eq!(
            resolve_agy_parent_session_id(
                cfg,
                ".agy-sigint",
                traversal,
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            format!("agy:sigint:{traversal}")
        );
        assert_eq!(
            resolve_agy_parent_session_id(
                cfg,
                ".agy-sigint",
                "bad:id",
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            "agy:sigint:bad:id"
        );
    }

    #[test]
    fn resolve_agy_parent_ignores_other_profile_watermarks() {
        let default_cfg = Path::new("/tmp/home/.gemini/antigravity-cli");
        let sigint_cfg = Path::new("/tmp/home/.agy-sigint/.gemini/antigravity-cli");
        let mut wms = HashMap::new();
        let collision = AgyCollisionState::default();
        let remapped = HashMap::new();
        let discovered = HashSet::new();
        wms.insert(
            default_cfg
                .join("brain/parent-2/.system_generated/logs/transcript_full.jsonl")
                .to_string_lossy()
                .into_owned(),
            dummy_watermark("agy:parent-2"),
        );

        assert_eq!(
            resolve_agy_parent_session_id(
                sigint_cfg,
                ".agy-sigint",
                "parent-2",
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            "agy:sigint:parent-2"
        );
    }

    #[test]
    fn resolve_agy_parent_routes_default_child_to_fallback_when_legacy_owned_by_isolated() {
        let default_cfg = Path::new("/tmp/home/.gemini/antigravity-cli");
        let sigint_path = "/tmp/home/.agy-sigint/.gemini/antigravity-cli/brain/parent-3/.system_generated/logs/transcript_full.jsonl";
        let wms = HashMap::new();
        let mut collision = AgyCollisionState::default();
        collision
            .owners
            .insert("agy:parent-3".to_string(), vec![sigint_path.to_string()]);
        let remapped = HashMap::new();
        let discovered = HashSet::new();

        assert_eq!(
            resolve_agy_parent_session_id(
                default_cfg,
                "antigravity-cli",
                "parent-3",
                &wms,
                &collision,
                &remapped,
                &discovered,
            ),
            "agy:.default:parent-3"
        );
    }
}
