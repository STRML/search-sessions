use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, IsTerminal};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local, NaiveDate, TimeDelta, TimeZone, Utc};
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use serde_json::Value;

use crate::{build_date_range, claude_config_dirs};

use super::db::open_write;
use super::parsers::{mtime_to_ns, valid_agy_conv_id};
use super::sync::{agy_base_dirs, codex_config_dirs, omp_session_roots, walk_jsonl};
use super::{ColorMode, FtsMode, Harness, SpeedArgs, SpeedSort, default_db_path};

// ─── Constants ──────────────────────────────────────────────────────

const DEFAULT_WINDOW_DAYS: i64 = 14;
const SPEED_PARSER_VERSION: &str = "1";
const MIN_DURATION_MS: i64 = 50;
const MIN_AGY_DURATION_MS: i64 = 500;
const MAX_DURATION_MS: i64 = 600_000;
const OLS_MAX_DURATION_MS: i64 = 300_000;
const MAX_PLAUSIBLE_TOK_S: i64 = 5_000;
const SPARK_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

// ─── Data Types ─────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct ModelSample {
    pub harness: Harness,
    pub model: String,
    pub provider: String,
    pub timestamp_ms: i64,
    pub day: String,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
    pub ttft_ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct SpeedFile {
    harness: Harness,
    path: PathBuf,
    file_size: u64,
    mtime_ns: i64,
}

#[derive(Debug, Clone)]
struct SpeedWatermark {
    file_size: u64,
    mtime_ns: i64,
}

#[derive(Debug, Default, Serialize)]
struct ScanReport {
    files_discovered: usize,
    files_parsed: usize,
    samples_written: usize,
    elapsed_ms: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum SpeedMethod {
    Exact,
    Ols,
    E2e,
}

impl SpeedMethod {
    fn label(self) -> &'static str {
        match self {
            SpeedMethod::Exact => "exact",
            SpeedMethod::Ols => "ols",
            SpeedMethod::E2e => "e2e",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct RateMetrics {
    steps: usize,
    decode_tok_s: f64,
    method: SpeedMethod,
    r2: Option<f64>,
    ttft_sec: Option<f64>,
    e2e_large_tok_s: Option<f64>,
    e2e_large_steps: usize,
    total_output_tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
struct DailyRow {
    day: String,
    metrics: RateMetrics,
}

#[derive(Debug, Clone, Serialize)]
struct ContextTtftBucket {
    label: String,
    steps: usize,
    median_sec: f64,
}

#[derive(Debug, Clone, Serialize)]
struct ModelSummary {
    harness: String,
    model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    provider: String,
    overall: RateMetrics,
    latest_day: Option<String>,
    latest_decode_tok_s: Option<f64>,
    baseline_decode_tok_s: Option<f64>,
    delta_pct: Option<f64>,
    daily: Vec<DailyRow>,
    context_ttft: Vec<ContextTtftBucket>,
}

#[derive(Debug, Serialize)]
struct SpeedJsonOutput {
    since_day: String,
    until_day: String,
    total_steps: usize,
    scan: ScanReport,
    models: Vec<ModelSummary>,
}

// ─── Schema & Storage ───────────────────────────────────────────────

pub(crate) fn init_speed_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_samples (
            source_path TEXT NOT NULL,
            sample_idx INTEGER NOT NULL,
            harness TEXT NOT NULL,
            model TEXT NOT NULL,
            provider TEXT NOT NULL DEFAULT '',
            timestamp_ms INTEGER NOT NULL,
            day TEXT NOT NULL,
            input_tokens INTEGER NOT NULL DEFAULT 0,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0,
            output_tokens INTEGER NOT NULL,
            duration_ms INTEGER NOT NULL,
            ttft_ms INTEGER,
            PRIMARY KEY (source_path, sample_idx)
        );

        CREATE INDEX IF NOT EXISTS idx_model_samples_day
            ON model_samples(day);
        CREATE INDEX IF NOT EXISTS idx_model_samples_harness_model_day
            ON model_samples(harness, model, day);

        CREATE TABLE IF NOT EXISTS speed_watermarks (
            source_path TEXT PRIMARY KEY,
            harness TEXT NOT NULL,
            file_size INTEGER NOT NULL,
            mtime_ns INTEGER NOT NULL,
            sample_count INTEGER NOT NULL DEFAULT 0
        );",
    )
    .map_err(|e| format!("Failed to initialize speed telemetry tables: {e}"))?;

    let stored_ver: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'speed_parser_version'",
            [],
            |r| r.get(0),
        )
        .ok();
    if stored_ver.as_deref() != Some(SPEED_PARSER_VERSION) {
        conn.execute_batch(
            "DELETE FROM model_samples;
             DELETE FROM speed_watermarks;",
        )
        .map_err(|e| format!("Failed to reset speed tables on parser upgrade: {e}"))?;
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('speed_parser_version', ?1)",
            [SPEED_PARSER_VERSION],
        )
        .map_err(|e| format!("Failed to record speed_parser_version: {e}"))?;
    }
    Ok(())
}

fn open_speed_write(db_path: &Path) -> Result<Connection, String> {
    let conn = if db_path.exists() {
        let c = Connection::open(db_path)
            .map_err(|e| format!("Failed to open SQLite DB {}: {e}", db_path.display()))?;
        c.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -65536;
             PRAGMA busy_timeout = 10000;",
        )
        .map_err(|e| format!("Failed to configure SQLite pragmas: {e}"))?;
        c
    } else {
        open_write(db_path, FtsMode::Weighted, 16384, false)?
    };
    init_speed_schema(&conn)?;
    Ok(conn)
}

fn open_speed_read(db_path: &Path) -> Result<Connection, String> {
    if !db_path.exists() {
        return Err(format!(
            "Session database not found at {}. Run `search-sessions speed` without --no-sync first.",
            db_path.display()
        ));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags)
        .map_err(|e| format!("Failed to open SQLite DB {}: {e}", db_path.display()))?;
    conn.execute_batch(
        "PRAGMA query_only = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| format!("Failed to configure read-only SQLite connection: {e}"))?;
    Ok(conn)
}

fn load_speed_watermarks(conn: &Connection) -> Result<HashMap<String, SpeedWatermark>, String> {
    let mut map = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT source_path, file_size, mtime_ns FROM speed_watermarks")
        .map_err(|e| format!("Failed to prepare speed_watermarks query: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                SpeedWatermark {
                    file_size: r.get::<_, i64>(1)?.max(0) as u64,
                    mtime_ns: r.get::<_, i64>(2)?,
                },
            ))
        })
        .map_err(|e| format!("Failed to query speed_watermarks: {e}"))?;
    for row in rows {
        let (path, wm) = row.map_err(|e| format!("Failed to read speed_watermark row: {e}"))?;
        map.insert(path, wm);
    }
    Ok(map)
}

// ─── File Discovery ─────────────────────────────────────────────────

fn discover_speed_files(
    harnesses: &HashSet<Harness>,
    since_cutoff: Option<SystemTime>,
) -> Vec<SpeedFile> {
    let mut raw: Vec<(Harness, PathBuf)> = Vec::new();

    if harnesses.contains(&Harness::Claude) {
        for cfg in claude_config_dirs() {
            let mut paths = Vec::new();
            walk_jsonl(&cfg.join("projects"), &mut paths);
            for p in paths {
                raw.push((Harness::Claude, p));
            }
        }
    }

    if harnesses.contains(&Harness::Codex) {
        for cfg in codex_config_dirs() {
            let mut paths = Vec::new();
            walk_jsonl(&cfg.join("sessions"), &mut paths);
            walk_jsonl(&cfg.join("archived_sessions"), &mut paths);
            for p in paths {
                raw.push((Harness::Codex, p));
            }
        }
    }

    if harnesses.contains(&Harness::Agy) {
        for (_profile, base) in agy_base_dirs() {
            let brain = base.join("brain");
            let Ok(entries) = fs::read_dir(&brain) else {
                continue;
            };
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
                // Prefer compact transcript.jsonl (identical timestamps/tokens, much smaller)
                let compact = logs.join("transcript.jsonl");
                let full = logs.join("transcript_full.jsonl");
                let target = if compact.is_file() {
                    compact
                } else if full.is_file() {
                    full
                } else {
                    continue;
                };
                raw.push((Harness::Agy, target));
            }
        }
    }

    if harnesses.contains(&Harness::Omp) {
        for (_profile, sessions_dir) in omp_session_roots() {
            let mut paths = Vec::new();
            walk_jsonl(&sessions_dir, &mut paths);
            for p in paths {
                raw.push((Harness::Omp, p));
            }
        }
    }

    let mut out = Vec::with_capacity(raw.len());
    for (harness, path) in raw {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let Ok(mtime) = meta.modified() else {
            continue;
        };
        if let Some(cutoff) = since_cutoff
            && mtime < cutoff
        {
            continue;
        }
        out.push(SpeedFile {
            harness,
            path,
            file_size: meta.len(),
            mtime_ns: mtime_to_ns(mtime),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn sync_speed_telemetry(
    conn: &mut Connection,
    harnesses: &HashSet<Harness>,
    since_cutoff: Option<SystemTime>,
) -> Result<ScanReport, String> {
    let started = Instant::now();
    let discovered = discover_speed_files(harnesses, since_cutoff);
    let watermarks = load_speed_watermarks(conn)?;

    let to_parse: Vec<SpeedFile> = discovered
        .iter()
        .filter(|f| {
            let key = f.path.to_string_lossy();
            watermarks
                .get(key.as_ref())
                .is_none_or(|wm| wm.file_size != f.file_size || wm.mtime_ns != f.mtime_ns)
        })
        .cloned()
        .collect();

    let mut report = ScanReport {
        files_discovered: discovered.len(),
        files_parsed: to_parse.len(),
        samples_written: 0,
        elapsed_ms: 0,
    };

    if to_parse.is_empty() {
        report.elapsed_ms = started.elapsed().as_millis();
        return Ok(report);
    }

    let parsed: Vec<(SpeedFile, Vec<ModelSample>)> = to_parse
        .into_par_iter()
        .map(|f| {
            let samples = extract_samples_from_file(f.harness, &f.path);
            (f, samples)
        })
        .collect();

    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start speed telemetry transaction: {e}"))?;
    {
        let mut del_samples = tx
            .prepare_cached("DELETE FROM model_samples WHERE source_path = ?1")
            .map_err(|e| e.to_string())?;
        let mut ins_sample = tx
            .prepare_cached(
                "INSERT INTO model_samples (
                    source_path, sample_idx, harness, model, provider,
                    timestamp_ms, day, input_tokens, cache_read_tokens,
                    output_tokens, duration_ms, ttft_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )
            .map_err(|e| e.to_string())?;
        let mut upsert_wm = tx
            .prepare_cached(
                "INSERT INTO speed_watermarks (source_path, harness, file_size, mtime_ns, sample_count)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(source_path) DO UPDATE SET
                    harness = excluded.harness,
                    file_size = excluded.file_size,
                    mtime_ns = excluded.mtime_ns,
                    sample_count = excluded.sample_count",
            )
            .map_err(|e| e.to_string())?;

        for (file, samples) in parsed {
            let path_str = file.path.to_string_lossy();
            del_samples
                .execute([path_str.as_ref()])
                .map_err(|e| format!("Failed to clear samples for {path_str}: {e}"))?;
            for (idx, s) in samples.iter().enumerate() {
                ins_sample
                    .execute(params![
                        path_str.as_ref(),
                        idx as i64,
                        s.harness.as_str(),
                        s.model,
                        s.provider,
                        s.timestamp_ms,
                        s.day,
                        s.input_tokens,
                        s.cache_read_tokens,
                        s.output_tokens,
                        s.duration_ms,
                        s.ttft_ms,
                    ])
                    .map_err(|e| format!("Failed to insert sample for {path_str}: {e}"))?;
            }
            upsert_wm
                .execute(params![
                    path_str.as_ref(),
                    file.harness.as_str(),
                    file.file_size as i64,
                    file.mtime_ns,
                    samples.len() as i64,
                ])
                .map_err(|e| format!("Failed to update speed watermark for {path_str}: {e}"))?;
            report.samples_written += samples.len();
        }
    }
    tx.commit()
        .map_err(|e| format!("Failed to commit speed telemetry transaction: {e}"))?;

    report.elapsed_ms = started.elapsed().as_millis();
    Ok(report)
}

// ─── Per-Harness Parsers ────────────────────────────────────────────

#[inline]
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn parse_ts_ms(s: &str) -> Option<i64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.timestamp_millis());
    }
    if trimmed.ends_with('z') {
        let mut fixed = trimmed.to_string();
        fixed.pop();
        fixed.push('Z');
        if let Ok(dt) = DateTime::parse_from_rfc3339(&fixed) {
            return Some(dt.timestamp_millis());
        }
    }
    None
}

fn day_from_ms(ts_ms: i64) -> String {
    match Local.timestamp_millis_opt(ts_ms).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => Utc
            .timestamp_millis_opt(ts_ms)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
    }
}

fn is_plausible_sample(out_tok: i64, dur_ms: i64, min_dur_ms: i64) -> bool {
    if out_tok <= 0 || !(min_dur_ms..=MAX_DURATION_MS).contains(&dur_ms) {
        return false;
    }
    !(out_tok >= 100 && out_tok.saturating_mul(1000) / dur_ms > MAX_PLAUSIBLE_TOK_S)
}

pub(crate) fn extract_samples_from_file(harness: Harness, path: &Path) -> Vec<ModelSample> {
    match harness {
        Harness::Agy => parse_agy_speed(path),
        Harness::Omp => parse_omp_speed(path),
        Harness::Claude => parse_claude_speed(path),
        Harness::Codex => parse_codex_speed(path),
    }
}

/// Extract timing samples from an `agy` transcript JSONL.
///
/// `PLANNER_RESPONSE.created_at` marks request start; each emitted tool call is logged
/// as a following `GENERIC` step as it finishes streaming, so `max(generic.created_at)`
/// across the turn's `k` tool calls marks stream completion.
fn parse_agy_speed(path: &Path) -> Vec<ModelSample> {
    enum AgyRow {
        Planner {
            ts_ms: i64,
            model: String,
            in_tok: i64,
            cache_tok: i64,
            out_tok: i64,
            tool_count: usize,
        },
        Generic {
            ts_ms: i64,
        },
        Boundary,
    }

    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);
    let mut rows: Vec<AgyRow> = Vec::new();

    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        let is_planner = contains_bytes(&buf, b"PLANNER_RESPONSE");
        let is_generic = !is_planner && contains_bytes(&buf, b"GENERIC");
        let is_checkpoint = !is_planner && !is_generic && contains_bytes(&buf, b"CHECKPOINT");
        if !is_planner && !is_generic && !is_checkpoint {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<Value>(&buf) else {
            continue;
        };
        match val.get("type").and_then(Value::as_str) {
            Some("PLANNER_RESPONSE") => {
                let Some(ts_ms) = val
                    .get("created_at")
                    .and_then(Value::as_str)
                    .and_then(parse_ts_ms)
                else {
                    rows.push(AgyRow::Boundary);
                    continue;
                };
                let model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let out_tok = val
                    .get("output_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let in_tok = val.get("input_tokens").and_then(Value::as_i64).unwrap_or(0);
                let cache_tok = val
                    .get("cache_read_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let tool_count = val
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                rows.push(AgyRow::Planner {
                    ts_ms,
                    model,
                    in_tok,
                    cache_tok,
                    out_tok,
                    tool_count,
                });
            }
            Some("GENERIC") => {
                if let Some(ts_ms) = val
                    .get("created_at")
                    .and_then(Value::as_str)
                    .and_then(parse_ts_ms)
                {
                    rows.push(AgyRow::Generic { ts_ms });
                }
            }
            Some("CHECKPOINT") => rows.push(AgyRow::Boundary),
            _ => {}
        }
    }

    let mut samples = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let AgyRow::Planner {
            ts_ms,
            model,
            in_tok,
            cache_tok,
            out_tok,
            tool_count,
        } = row
        else {
            continue;
        };
        if *tool_count == 0 || *out_tok <= 0 || model.is_empty() {
            continue;
        }
        let mut matched = 0usize;
        let mut max_end_ms = *ts_ms;
        for next in &rows[i + 1..] {
            match next {
                AgyRow::Generic { ts_ms: g_ts } => {
                    if *g_ts > max_end_ms {
                        max_end_ms = *g_ts;
                    }
                    matched += 1;
                    if matched == *tool_count {
                        break;
                    }
                }
                AgyRow::Planner { .. } | AgyRow::Boundary => break,
            }
        }
        if matched != *tool_count {
            continue;
        }
        let dur_ms = max_end_ms - *ts_ms;
        if !is_plausible_sample(*out_tok, dur_ms, MIN_AGY_DURATION_MS) {
            continue;
        }
        samples.push(ModelSample {
            harness: Harness::Agy,
            model: model.clone(),
            provider: String::new(),
            timestamp_ms: *ts_ms,
            day: day_from_ms(*ts_ms),
            input_tokens: (*in_tok).max(0),
            cache_read_tokens: (*cache_tok).max(0),
            output_tokens: *out_tok,
            duration_ms: dur_ms,
            ttft_ms: None,
        });
    }
    samples
}

/// Extract exact `duration` + `ttft` samples from an `omp` session JSONL.
fn parse_omp_speed(path: &Path) -> Vec<ModelSample> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);
    let mut samples = Vec::new();

    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        if !contains_bytes(&buf, b"\"assistant\"") || !contains_bytes(&buf, b"\"duration\"") {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<Value>(&buf) else {
            continue;
        };
        if val.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let Some(msg) = val.get("message").and_then(Value::as_object) else {
            continue;
        };
        if msg.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let model = msg
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if model.is_empty() {
            continue;
        }
        let provider = msg
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let Some(dur_f) = msg.get("duration").and_then(Value::as_f64) else {
            continue;
        };
        let dur_ms = dur_f.round() as i64;
        if !(MIN_DURATION_MS..=MAX_DURATION_MS).contains(&dur_ms) {
            continue;
        }
        let Some(usage) = msg.get("usage").and_then(Value::as_object) else {
            continue;
        };
        let out_tok = usage.get("output").and_then(Value::as_i64).unwrap_or(0);
        if !is_plausible_sample(out_tok, dur_ms, MIN_DURATION_MS) {
            continue;
        }
        let in_tok = usage.get("input").and_then(Value::as_i64).unwrap_or(0)
            + usage.get("cacheWrite").and_then(Value::as_i64).unwrap_or(0);
        let cache_tok = usage.get("cacheRead").and_then(Value::as_i64).unwrap_or(0);
        let ttft_ms = msg
            .get("ttft")
            .and_then(Value::as_f64)
            .map(|t| t.round() as i64)
            .filter(|&t| t > 0 && t < dur_ms);
        let ts_ms = val
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts_ms)
            .or_else(|| msg.get("timestamp").and_then(Value::as_i64));
        let Some(ts_ms) = ts_ms else {
            continue;
        };

        samples.push(ModelSample {
            harness: Harness::Omp,
            model,
            provider,
            timestamp_ms: ts_ms,
            day: day_from_ms(ts_ms),
            input_tokens: in_tok.max(0),
            cache_read_tokens: cache_tok.max(0),
            output_tokens: out_tok,
            duration_ms: dur_ms,
            ttft_ms,
        });
    }
    samples
}

/// Extract per-API-request samples from a Claude Code session JSONL.
///
/// Claude Code emits one `assistant` row per content block (`thinking`, `text`, `tool_use`)
/// sharing the same `requestId` and final `usage.output_tokens`. We group by `requestId`
/// (taking the preceding `user` timestamp as request start and `max(assistant.timestamp)`
/// as stream end) so tokens are never double-counted.
fn parse_claude_speed(path: &Path) -> Vec<ModelSample> {
    struct PendingReq {
        model: String,
        start_ms: i64,
        end_ms: i64,
        input_tokens: i64,
        cache_read_tokens: i64,
        output_tokens: i64,
    }

    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);

    let mut last_user_ms: Option<i64> = None;
    let mut req_order: Vec<String> = Vec::new();
    let mut reqs: HashMap<String, PendingReq> = HashMap::new();

    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        let maybe_user = contains_bytes(&buf, b"\"user\"");
        let maybe_asst = contains_bytes(&buf, b"\"assistant\"");
        if !maybe_user && !maybe_asst {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<Value>(&buf) else {
            continue;
        };
        match val.get("type").and_then(Value::as_str) {
            Some("user") => {
                if let Some(ts_ms) = val
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_ts_ms)
                {
                    last_user_ms = Some(ts_ms);
                }
            }
            Some("assistant") => {
                let Some(ts_ms) = val
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_ts_ms)
                else {
                    continue;
                };
                let Some(msg) = val.get("message").and_then(Value::as_object) else {
                    continue;
                };
                let model = msg
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if model.is_empty() || model == "<synthetic>" {
                    continue;
                }
                let Some(usage) = msg.get("usage").and_then(Value::as_object) else {
                    continue;
                };
                let out_tok = usage
                    .get("output_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if out_tok <= 0 {
                    continue;
                }
                let in_tok = usage
                    .get("input_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    + usage
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                let cache_tok = usage
                    .get("cache_read_input_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let req_id = val
                    .get("requestId")
                    .and_then(Value::as_str)
                    .or_else(|| msg.get("id").and_then(Value::as_str))
                    .unwrap_or("");
                if req_id.is_empty() {
                    continue;
                }

                if let Some(existing) = reqs.get_mut(req_id) {
                    if ts_ms > existing.end_ms {
                        existing.end_ms = ts_ms;
                    }
                    if out_tok > existing.output_tokens {
                        existing.output_tokens = out_tok;
                    }
                    if in_tok > existing.input_tokens {
                        existing.input_tokens = in_tok;
                    }
                    if cache_tok > existing.cache_read_tokens {
                        existing.cache_read_tokens = cache_tok;
                    }
                } else if let Some(start_ms) = last_user_ms {
                    req_order.push(req_id.to_string());
                    reqs.insert(
                        req_id.to_string(),
                        PendingReq {
                            model: model.to_string(),
                            start_ms,
                            end_ms: ts_ms,
                            input_tokens: in_tok.max(0),
                            cache_read_tokens: cache_tok.max(0),
                            output_tokens: out_tok,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    let mut samples = Vec::new();
    for rid in req_order {
        let Some(req) = reqs.remove(&rid) else {
            continue;
        };
        let dur_ms = req.end_ms - req.start_ms;
        if !is_plausible_sample(req.output_tokens, dur_ms, MIN_DURATION_MS) {
            continue;
        }
        samples.push(ModelSample {
            harness: Harness::Claude,
            model: req.model,
            provider: String::new(),
            timestamp_ms: req.start_ms,
            day: day_from_ms(req.start_ms),
            input_tokens: req.input_tokens,
            cache_read_tokens: req.cache_read_tokens,
            output_tokens: req.output_tokens,
            duration_ms: dur_ms,
            ttft_ms: None,
        });
    }
    samples
}

/// Extract per-turn samples from a Codex rollout JSONL.
///
/// Tracks `turn_context.model`, marks request start on user messages and tool outputs,
/// and measures stream end at `token_usage_record` (emitted before tool execution) with
/// deduplicated `event_msg/token_count` fallback for older rollouts.
fn parse_codex_speed(path: &Path) -> Vec<ModelSample> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);

    let mut current_model: Option<String> = None;
    let mut request_start_ms: Option<i64> = None;
    let mut saw_model_output = false;
    let mut seen_usage_record = false;
    let mut seen_resp_ids: HashSet<String> = HashSet::new();
    let mut last_total_tokens: Option<i64> = None;
    let mut samples = Vec::new();

    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        let relevant = contains_bytes(&buf, b"turn_context")
            || contains_bytes(&buf, b"session_meta")
            || contains_bytes(&buf, b"token_usage_record")
            || contains_bytes(&buf, b"token_count")
            || contains_bytes(&buf, b"task_started")
            || contains_bytes(&buf, b"UserMessage")
            || contains_bytes(&buf, b"AgentMessage")
            || contains_bytes(&buf, b"Reasoning")
            || contains_bytes(&buf, b"user_message")
            || contains_bytes(&buf, b"tool_call")
            || contains_bytes(&buf, b"function_call")
            || contains_bytes(&buf, b"\"reasoning\"")
            || (contains_bytes(&buf, b"\"message\"")
                && (contains_bytes(&buf, b"\"user\"") || contains_bytes(&buf, b"\"assistant\"")));
        if !relevant {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<Value>(&buf) else {
            continue;
        };
        let row_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        let ts_ms = val
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts_ms);
        let payload = val.get("payload").and_then(Value::as_object);

        match row_type {
            "turn_context" | "session_meta" => {
                if let Some(m) = payload
                    .and_then(|p| p.get("model"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    current_model = Some(m.to_string());
                }
            }
            "response_item" => {
                let pt = payload
                    .and_then(|p| p.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let role = payload
                    .and_then(|p| p.get("role"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if pt == "function_call_output"
                    || pt == "custom_tool_call_output"
                    || (pt == "message" && role == "user")
                {
                    if let Some(ts) = ts_ms {
                        request_start_ms = Some(ts);
                        saw_model_output = false;
                    }
                } else if matches!(pt, "reasoning" | "function_call" | "custom_tool_call")
                    || (pt == "message" && role == "assistant")
                {
                    saw_model_output = true;
                }
            }
            "token_usage_record" => {
                seen_usage_record = true;
                let (Some(ts), Some(pl), Some(start_ms), Some(model)) =
                    (ts_ms, payload, request_start_ms, current_model.as_ref())
                else {
                    continue;
                };
                if !saw_model_output {
                    continue;
                }
                if let Some(rid) = pl.get("response_id").and_then(Value::as_str)
                    && !rid.is_empty()
                    && !seen_resp_ids.insert(rid.to_string())
                {
                    continue;
                }
                let Some(usage) = pl.get("usage").and_then(Value::as_object) else {
                    continue;
                };
                let out_tok = usage
                    .get("output_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let in_tok = usage
                    .get("input_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let cache_tok = usage
                    .get("cached_input_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let dur_ms = ts - start_ms;
                request_start_ms = None;
                saw_model_output = false;
                if is_plausible_sample(out_tok, dur_ms, MIN_DURATION_MS) {
                    samples.push(ModelSample {
                        harness: Harness::Codex,
                        model: model.clone(),
                        provider: String::new(),
                        timestamp_ms: start_ms,
                        day: day_from_ms(start_ms),
                        input_tokens: (in_tok - cache_tok).max(0),
                        cache_read_tokens: cache_tok.max(0),
                        output_tokens: out_tok,
                        duration_ms: dur_ms,
                        ttft_ms: None,
                    });
                }
            }
            "event_msg" => {
                let Some(pl) = payload else {
                    continue;
                };
                let pt = pl.get("type").and_then(Value::as_str).unwrap_or("");
                match pt {
                    "task_started" | "user_message" => {
                        if let Some(ts) = ts_ms {
                            request_start_ms = Some(ts);
                            saw_model_output = false;
                        }
                    }
                    "item_completed" => {
                        match pl
                            .get("item")
                            .and_then(|i| i.get("type"))
                            .and_then(Value::as_str)
                        {
                            Some("UserMessage") => {
                                if let Some(ts) = ts_ms {
                                    request_start_ms = Some(ts);
                                    saw_model_output = false;
                                }
                            }
                            Some("AgentMessage" | "Reasoning") => {
                                saw_model_output = true;
                            }
                            _ => {}
                        }
                    }
                    "token_count" => {
                        if seen_usage_record {
                            continue;
                        }
                        let Some(info) = pl.get("info").and_then(Value::as_object) else {
                            continue;
                        };
                        let total = info
                            .get("total_token_usage")
                            .and_then(|u| u.get("total_tokens"))
                            .and_then(Value::as_i64);
                        if total.is_some() && total == last_total_tokens {
                            continue;
                        }
                        last_total_tokens = total;

                        let (Some(ts), Some(start_ms), Some(model)) =
                            (ts_ms, request_start_ms, current_model.as_ref())
                        else {
                            continue;
                        };
                        if !saw_model_output {
                            continue;
                        }
                        let Some(last) = info.get("last_token_usage").and_then(Value::as_object)
                        else {
                            continue;
                        };
                        let out_tok = last
                            .get("output_tokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let in_tok = last
                            .get("input_tokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let cache_tok = last
                            .get("cached_input_tokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let dur_ms = ts - start_ms;
                        request_start_ms = None;
                        saw_model_output = false;
                        if is_plausible_sample(out_tok, dur_ms, MIN_DURATION_MS) {
                            samples.push(ModelSample {
                                harness: Harness::Codex,
                                model: model.clone(),
                                provider: String::new(),
                                timestamp_ms: start_ms,
                                day: day_from_ms(start_ms),
                                input_tokens: (in_tok - cache_tok).max(0),
                                cache_read_tokens: cache_tok.max(0),
                                output_tokens: out_tok,
                                duration_ms: dur_ms,
                                ttft_ms: None,
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    samples
}

// ─── Speed Statistics ───────────────────────────────────────────────

fn median_f64(vals: &mut [f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        Some(vals[mid])
    } else {
        Some((vals[mid - 1] + vals[mid]) / 2.0)
    }
}

/// Ordinary least squares fit of `dt_sec = intercept + slope * out_tokens`.
/// Returns `(intercept_sec, decode_tok_s, r2)`.
fn fit_ols(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = points.len();
    if n < 3 {
        return None;
    }
    let nf = n as f64;
    let mx = points.iter().map(|(x, _)| *x).sum::<f64>() / nf;
    let my = points.iter().map(|(_, y)| *y).sum::<f64>() / nf;
    let mut sxx = 0.0;
    let mut syy = 0.0;
    let mut sxy = 0.0;
    for &(x, y) in points {
        let dx = x - mx;
        let dy = y - my;
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    if sxx <= 1e-6 || syy <= 1e-9 || sxy <= 1e-9 {
        return None;
    }
    let slope = sxy / sxx;
    if slope <= 1e-9 {
        return None;
    }
    let intercept = my - slope * mx;
    let r2 = ((sxy * sxy) / (sxx * syy)).clamp(0.0, 1.0);
    Some((intercept, 1.0 / slope, r2))
}

/// Robust OLS: 1-pass MAD residual trim when `n >= 10` so stray API stalls don't warp the slope.
fn fit_ols_robust(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let initial = fit_ols(points)?;
    if points.len() < 10 {
        return Some(initial);
    }
    let (ic, rate, _) = initial;
    let slope = 1.0 / rate;
    let mut abs_res: Vec<f64> = points
        .iter()
        .map(|&(x, y)| (y - (ic + slope * x)).abs())
        .collect();
    let mad = median_f64(&mut abs_res).unwrap_or(0.0);
    if mad <= 0.05 {
        return Some(initial);
    }
    let thresh = (mad * 4.0).max(5.0);
    let trimmed: Vec<(f64, f64)> = points
        .iter()
        .copied()
        .filter(|&(x, y)| (y - (ic + slope * x)).abs() <= thresh)
        .collect();
    if trimmed.len() >= 5 {
        fit_ols(&trimmed).or(Some(initial))
    } else {
        Some(initial)
    }
}

fn compute_rate_metrics(raw: &[&ModelSample]) -> Option<RateMetrics> {
    // Filter obvious human-approval wait outliers (>60s for <500 output tokens)
    let clean: Vec<&ModelSample> = raw
        .iter()
        .copied()
        .filter(|s| !(s.output_tokens < 500 && s.duration_ms > 60_000))
        .collect();
    if clean.is_empty() {
        return None;
    }

    let total_output_tokens: i64 = clean.iter().map(|s| s.output_tokens).sum();

    // Large end-to-end throughput (>= 2k output tokens)
    let large: Vec<&ModelSample> = clean
        .iter()
        .copied()
        .filter(|s| s.output_tokens >= 2_000 && s.duration_ms <= OLS_MAX_DURATION_MS)
        .collect();
    let e2e_large_tok_s = if !large.is_empty() {
        let tot_out: f64 = large.iter().map(|s| s.output_tokens as f64).sum();
        let tot_sec: f64 = large.iter().map(|s| s.duration_ms as f64 / 1000.0).sum();
        (tot_sec > 0.0).then_some(tot_out / tot_sec)
    } else {
        None
    };

    // 1. Direct exact decode when harness logs TTFT (OMP)
    let direct: Vec<&ModelSample> = clean
        .iter()
        .copied()
        .filter(|s| {
            s.ttft_ms.is_some_and(|ttft| {
                let decode_ms = s.duration_ms - ttft;
                decode_ms >= 50 && ttft * 100 < s.duration_ms * 95
            })
        })
        .collect();
    if direct.len() >= 3 && direct.len() * 2 >= clean.len() {
        let tot_out: f64 = direct.iter().map(|s| s.output_tokens as f64).sum();
        let tot_decode_sec: f64 = direct
            .iter()
            .map(|s| (s.duration_ms - s.ttft_ms.unwrap_or(0)) as f64 / 1000.0)
            .sum();
        let mut ttfts: Vec<f64> = clean
            .iter()
            .filter_map(|s| s.ttft_ms.map(|t| t as f64 / 1000.0))
            .collect();
        if tot_decode_sec > 0.0 {
            return Some(RateMetrics {
                steps: clean.len(),
                decode_tok_s: tot_out / tot_decode_sec,
                method: SpeedMethod::Exact,
                r2: None,
                ttft_sec: median_f64(&mut ttfts),
                e2e_large_tok_s,
                e2e_large_steps: large.len(),
                total_output_tokens,
            });
        }
    }

    // 2. OLS decode slope across steps (separates TTFT intercept from decode rate)
    let mut small_dts: Vec<f64> = clean
        .iter()
        .filter(|s| s.output_tokens < 150)
        .map(|s| s.duration_ms as f64 / 1000.0)
        .collect();
    let ttft_small = median_f64(&mut small_dts);

    let pts_500: Vec<(f64, f64)> = clean
        .iter()
        .filter(|s| s.output_tokens >= 500 && s.duration_ms <= OLS_MAX_DURATION_MS)
        .map(|s| (s.output_tokens as f64, s.duration_ms as f64 / 1000.0))
        .collect();
    let pts_200: Vec<(f64, f64)> = clean
        .iter()
        .filter(|s| s.output_tokens >= 200 && s.duration_ms <= OLS_MAX_DURATION_MS)
        .map(|s| (s.output_tokens as f64, s.duration_ms as f64 / 1000.0))
        .collect();
    let pts_all: Vec<(f64, f64)> = clean
        .iter()
        .filter(|s| s.duration_ms <= OLS_MAX_DURATION_MS)
        .map(|s| (s.output_tokens as f64, s.duration_ms as f64 / 1000.0))
        .collect();

    let ols_choice = if pts_500.len() >= 8 {
        fit_ols_robust(&pts_500)
    } else if pts_200.len() >= 5 {
        fit_ols_robust(&pts_200)
    } else {
        fit_ols_robust(&pts_all)
    };

    if let Some((intercept, rate, r2)) = ols_choice
        && r2 >= 0.35
        && (1.0..=5000.0).contains(&rate)
    {
        return Some(RateMetrics {
            steps: clean.len(),
            decode_tok_s: rate,
            method: SpeedMethod::Ols,
            r2: Some(r2),
            ttft_sec: ttft_small.or_else(|| (intercept >= 0.0).then_some(intercept)),
            e2e_large_tok_s,
            e2e_large_steps: large.len(),
            total_output_tokens,
        });
    }

    // 3. Fallback: weighted end-to-end tok/s
    let tot_out: f64 = clean.iter().map(|s| s.output_tokens as f64).sum();
    let tot_sec: f64 = clean.iter().map(|s| s.duration_ms as f64 / 1000.0).sum();
    if tot_sec <= 0.0 {
        return None;
    }
    Some(RateMetrics {
        steps: clean.len(),
        decode_tok_s: tot_out / tot_sec,
        method: SpeedMethod::E2e,
        r2: None,
        ttft_sec: ttft_small,
        e2e_large_tok_s,
        e2e_large_steps: large.len(),
        total_output_tokens,
    })
}

fn compute_context_ttft(samples: &[&ModelSample]) -> Vec<ContextTtftBucket> {
    let buckets = [
        ("0–100k", 0i64, 100_000i64),
        ("100–250k", 100_000, 250_000),
        ("250–400k", 250_000, 400_000),
        ("400k+", 400_000, i64::MAX),
    ];
    let mut out = Vec::new();
    for (label, lo, hi) in buckets {
        let mut vals: Vec<f64> = samples
            .iter()
            .filter_map(|s| {
                let ctx = s.input_tokens + s.cache_read_tokens;
                if ctx < lo || ctx >= hi {
                    return None;
                }
                if let Some(t) = s.ttft_ms {
                    Some(t as f64 / 1000.0)
                } else if s.output_tokens < 150 && s.duration_ms <= 60_000 {
                    Some(s.duration_ms as f64 / 1000.0)
                } else {
                    None
                }
            })
            .collect();
        if vals.len() >= 3
            && let Some(med) = median_f64(&mut vals)
        {
            out.push(ContextTtftBucket {
                label: label.to_string(),
                steps: vals.len(),
                median_sec: med,
            });
        }
    }
    out
}

/// Sort key that groups variants of the same base model across effort levels
/// (e.g. `gemini-4-neon-medium` and `gemini-4-neon-high`, or `claude-sonnet-5-5`
/// and `claude-sonnet-5-5-high`).
fn model_sort_key(model: &str) -> (String, bool, u8, String) {
    let lower = model.to_lowercase();
    let (without_effort, effort_rank) = if let Some(stem) = lower.strip_suffix("-minimal") {
        (stem, 1u8)
    } else if let Some(stem) = lower.strip_suffix("-low") {
        (stem, 2u8)
    } else if let Some(stem) = lower.strip_suffix("-medium") {
        (stem, 3u8)
    } else if let Some(stem) = lower.strip_suffix("-xhigh") {
        (stem, 5u8)
    } else if let Some(stem) = lower.strip_suffix("-high") {
        (stem, 4u8)
    } else if let Some(stem) = lower.strip_suffix("-max") {
        (stem, 6u8)
    } else {
        (lower.as_str(), 0u8)
    };
    let (base, is_tiered) = match without_effort.strip_suffix("-tiered") {
        Some(stem) => (stem, true),
        None => (without_effort, false),
    };
    (base.to_string(), is_tiered, effort_rank, lower)
}

fn summarize_models(
    samples: &[ModelSample],
    min_steps: usize,
    sort: SpeedSort,
) -> Vec<ModelSummary> {
    let mut grouped: BTreeMap<(String, String), Vec<&ModelSample>> = BTreeMap::new();
    for s in samples {
        grouped
            .entry((s.harness.as_str().to_string(), s.model.clone()))
            .or_default()
            .push(s);
    }

    let mut summaries = Vec::new();
    for ((harness, model), group) in grouped {
        if group.len() < min_steps {
            continue;
        }
        let Some(overall) = compute_rate_metrics(&group) else {
            continue;
        };

        // Most common non-empty provider
        let mut prov_counts: HashMap<&str, usize> = HashMap::new();
        for s in &group {
            if !s.provider.is_empty() {
                *prov_counts.entry(s.provider.as_str()).or_insert(0) += 1;
            }
        }
        let provider = prov_counts
            .into_iter()
            .max_by_key(|(_, c)| *c)
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();

        // Daily series
        let mut by_day: BTreeMap<&str, Vec<&ModelSample>> = BTreeMap::new();
        for s in &group {
            by_day.entry(s.day.as_str()).or_default().push(s);
        }
        let mut daily = Vec::new();
        for (day, day_samples) in by_day {
            if let Some(m) = compute_rate_metrics(&day_samples) {
                daily.push(DailyRow {
                    day: day.to_string(),
                    metrics: m,
                });
            }
        }

        // Latest active day vs prior baseline (require >= 5 steps on latest day for delta)
        let eligible: Vec<&DailyRow> = daily.iter().filter(|d| d.metrics.steps >= 5).collect();
        let (latest_day, latest_decode, baseline_decode, delta_pct) =
            if let Some(last) = eligible.last() {
                let prior = &eligible[..eligible.len() - 1];
                if !prior.is_empty() {
                    let mut prior_rates: Vec<f64> =
                        prior.iter().map(|d| d.metrics.decode_tok_s).collect();
                    let base = median_f64(&mut prior_rates);
                    let delta = base
                        .filter(|&b| b > 0.0)
                        .map(|b| ((last.metrics.decode_tok_s - b) / b) * 100.0);
                    (
                        Some(last.day.clone()),
                        Some(last.metrics.decode_tok_s),
                        base,
                        delta,
                    )
                } else {
                    (
                        Some(last.day.clone()),
                        Some(last.metrics.decode_tok_s),
                        None,
                        None,
                    )
                }
            } else {
                (
                    daily.last().map(|d| d.day.clone()),
                    daily.last().map(|d| d.metrics.decode_tok_s),
                    None,
                    None,
                )
            };

        let context_ttft = compute_context_ttft(&group);
        summaries.push(ModelSummary {
            harness,
            model,
            provider,
            overall,
            latest_day,
            latest_decode_tok_s: latest_decode,
            baseline_decode_tok_s: baseline_decode,
            delta_pct,
            daily,
            context_ttft,
        });
    }

    match sort {
        SpeedSort::Decode => summaries.sort_by(|a, b| {
            let ra = a.latest_decode_tok_s.unwrap_or(a.overall.decode_tok_s);
            let rb = b.latest_decode_tok_s.unwrap_or(b.overall.decode_tok_s);
            rb.total_cmp(&ra)
        }),
        SpeedSort::Model => summaries.sort_by(|a, b| {
            model_sort_key(&a.model)
                .cmp(&model_sort_key(&b.model))
                .then_with(|| a.harness.cmp(&b.harness))
        }),
        SpeedSort::Steps => summaries.sort_by(|a, b| b.overall.steps.cmp(&a.overall.steps)),
        SpeedSort::Ttft => summaries.sort_by(|a, b| {
            let ta = a.overall.ttft_sec.unwrap_or(f64::INFINITY);
            let tb = b.overall.ttft_sec.unwrap_or(f64::INFINITY);
            ta.total_cmp(&tb)
        }),
        SpeedSort::Recent => summaries.sort_by(|a, b| {
            b.latest_day
                .cmp(&a.latest_day)
                .then_with(|| b.overall.steps.cmp(&a.overall.steps))
        }),
    }
    summaries
}

// ─── Date Window Parsing ────────────────────────────────────────────

struct SpeedWindow {
    since_day: Option<String>,
    until_day: Option<String>,
    since_cutoff: Option<SystemTime>,
    label: String,
}

fn parse_speed_window(
    since_arg: Option<&str>,
    until_arg: Option<&str>,
) -> Result<SpeedWindow, String> {
    let today = Local::now().date_naive();

    if let Some(raw) = since_arg {
        let lower = raw.trim().to_lowercase();
        if lower == "all" {
            let until_day = parse_until_day(until_arg)?;
            return Ok(SpeedWindow {
                since_day: None,
                until_day,
                since_cutoff: None,
                label: "all time".to_string(),
            });
        }
        if let Some(days_str) = lower.strip_suffix('d')
            && let Ok(days) = days_str.parse::<i64>()
            && days > 0
        {
            let start_date = today - TimeDelta::days(days - 1);
            let cutoff = SystemTime::now()
                .checked_sub(Duration::from_secs(((days + 1) as u64) * 86_400))
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let until_day = parse_until_day(until_arg)?;
            return Ok(SpeedWindow {
                since_day: Some(start_date.format("%Y-%m-%d").to_string()),
                until_day,
                since_cutoff: Some(cutoff),
                label: format!("last {days}d"),
            });
        }
    }

    if since_arg.is_none() && until_arg.is_none() {
        let start_date = today - TimeDelta::days(DEFAULT_WINDOW_DAYS - 1);
        let cutoff = SystemTime::now()
            .checked_sub(Duration::from_secs(
                ((DEFAULT_WINDOW_DAYS + 1) as u64) * 86_400,
            ))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        return Ok(SpeedWindow {
            since_day: Some(start_date.format("%Y-%m-%d").to_string()),
            until_day: None,
            since_cutoff: Some(cutoff),
            label: format!("last {DEFAULT_WINDOW_DAYS}d"),
        });
    }

    let range = build_date_range(since_arg, until_arg, None)?;
    let since_day = range
        .since
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string());
    let until_day = range
        .until
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string());
    let cutoff = range.since.map(|dt| {
        let secs = (dt.timestamp() - 86_400).max(0) as u64;
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    });
    let label = match (&since_day, &until_day) {
        (Some(s), Some(u)) => format!("{s} .. {u}"),
        (Some(s), None) => format!("since {s}"),
        (None, Some(u)) => format!("until {u}"),
        (None, None) => "all time".to_string(),
    };
    Ok(SpeedWindow {
        since_day,
        until_day,
        since_cutoff: cutoff,
        label,
    })
}

fn parse_until_day(until_arg: Option<&str>) -> Result<Option<String>, String> {
    let Some(u) = until_arg else {
        return Ok(None);
    };
    let range = build_date_range(None, Some(u), None)?;
    Ok(range
        .until
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string()))
}

// ─── Querying Samples ───────────────────────────────────────────────

fn query_samples(
    conn: &Connection,
    harnesses: &HashSet<Harness>,
    model_substr: Option<&str>,
    since_day: Option<&str>,
    until_day: Option<&str>,
) -> Result<Vec<ModelSample>, String> {
    let mut clauses: Vec<String> = Vec::new();
    let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();

    if harnesses.len() < 4 && !harnesses.is_empty() {
        let placeholders = vec!["?"; harnesses.len()].join(", ");
        clauses.push(format!("harness IN ({placeholders})"));
        for h in harnesses {
            bind_vals.push(rusqlite::types::Value::Text(h.as_str().to_string()));
        }
    }
    if let Some(m) = model_substr {
        clauses.push("LOWER(model) LIKE ?".to_string());
        bind_vals.push(rusqlite::types::Value::Text(format!(
            "%{}%",
            m.to_lowercase()
        )));
    }
    if let Some(s) = since_day {
        clauses.push("day >= ?".to_string());
        bind_vals.push(rusqlite::types::Value::Text(s.to_string()));
    }
    if let Some(u) = until_day {
        clauses.push("day < ?".to_string());
        bind_vals.push(rusqlite::types::Value::Text(u.to_string()));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT harness, model, provider, timestamp_ms, day,
                input_tokens, cache_read_tokens, output_tokens, duration_ms, ttft_ms
         FROM model_samples
         {where_sql}
         ORDER BY timestamp_ms ASC"
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to query model_samples: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(bind_vals), |r| {
            let h_str: String = r.get(0)?;
            Ok(ModelSample {
                harness: Harness::from_str_opt(&h_str).unwrap_or(Harness::Agy),
                model: r.get(1)?,
                provider: r.get(2)?,
                timestamp_ms: r.get(3)?,
                day: r.get(4)?,
                input_tokens: r.get(5)?,
                cache_read_tokens: r.get(6)?,
                output_tokens: r.get(7)?,
                duration_ms: r.get(8)?,
                ttft_ms: r.get(9)?,
            })
        })
        .map_err(|e| format!("Failed to read model_samples: {e}"))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("Failed to decode model_sample: {e}"))?);
    }
    Ok(out)
}

// ─── ANSI Terminal Dashboard Renderer ───────────────────────────────

struct Palette {
    enabled: bool,
}

impl Palette {
    fn new(mode: ColorMode) -> Self {
        let enabled = match mode {
            ColorMode::Always => true,
            ColorMode::Never => false,
            ColorMode::Auto => {
                std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
            }
        };
        Self { enabled }
    }

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn bold(&self, s: &str) -> String {
        self.wrap("1", s)
    }
    fn dim(&self, s: &str) -> String {
        self.wrap("2", s)
    }
    fn cyan_bold(&self, s: &str) -> String {
        self.wrap("1;38;5;51", s)
    }
    fn slate(&self, s: &str) -> String {
        self.wrap("38;5;245", s)
    }
    fn rule(&self, s: &str) -> String {
        self.wrap("38;5;239", s)
    }
    fn green(&self, s: &str) -> String {
        self.wrap("1;38;5;84", s)
    }
    fn red(&self, s: &str) -> String {
        self.wrap("1;38;5;203", s)
    }
    fn gold(&self, s: &str) -> String {
        self.wrap("1;38;5;220", s)
    }

    fn harness_badge(&self, harness: &str) -> String {
        let padded = format!("{harness:<6}");
        let code = match harness {
            "agy" => "38;5;45",
            "claude" => "38;5;215",
            "omp" => "38;5;177",
            "codex" => "38;5;114",
            _ => "38;5;250",
        };
        self.wrap(code, &padded)
    }

    fn bar_color(&self, ratio: f64) -> &'static str {
        if ratio >= 0.80 {
            "38;5;51" // electric cyan
        } else if ratio >= 0.55 {
            "38;5;84" // emerald
        } else if ratio >= 0.30 {
            "38;5;220" // amber gold
        } else {
            "38;5;209" // warm coral
        }
    }
}

fn fmt_commas(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        let rem = s.len() - i;
        if i > 0 && rem.is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn truncate_display(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        format!("{s:<max_chars$}")
    } else if max_chars <= 1 {
        s.chars().take(max_chars).collect()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn fmt_ttft(sec: Option<f64>) -> String {
    match sec {
        None => "   — ".to_string(),
        Some(v) if v < 1.0 => format!("{:>3.0}ms", v * 1000.0),
        Some(v) if v < 10.0 => format!("{v:>4.1}s"),
        Some(v) => format!("{v:>4.0}s"),
    }
}

fn fmt_bar(value: f64, max_val: f64, width: usize, pal: &Palette) -> String {
    if max_val <= 0.0 || width == 0 {
        return " ".repeat(width);
    }
    let ratio = (value / max_val).clamp(0.0, 1.0);
    let eighths = (ratio * (width * 8) as f64).round() as usize;
    let full = eighths / 8;
    let rem = eighths % 8;
    let mut filled = String::with_capacity(width * 3);
    for _ in 0..full.min(width) {
        filled.push('█');
    }
    let mut used = full.min(width);
    if rem > 0 && used < width {
        let partial = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'][rem];
        filled.push(partial);
        used += 1;
    }
    let empty = "░".repeat(width.saturating_sub(used));
    format!(
        "{}{}",
        pal.wrap(pal.bar_color(ratio), &filled),
        pal.rule(&empty)
    )
}

fn build_day_slots(summaries: &[ModelSummary], max_slots: usize) -> Vec<String> {
    let mut all_days: Vec<&str> = summaries
        .iter()
        .flat_map(|m| m.daily.iter().map(|d| d.day.as_str()))
        .collect();
    all_days.sort_unstable();
    all_days.dedup();
    if all_days.is_empty() {
        return Vec::new();
    }
    let first = NaiveDate::parse_from_str(all_days[0], "%Y-%m-%d").ok();
    let last = NaiveDate::parse_from_str(all_days[all_days.len() - 1], "%Y-%m-%d").ok();
    if let (Some(f), Some(l)) = (first, last) {
        let span = (l - f).num_days() + 1;
        if span <= max_slots as i64 {
            return (0..span)
                .map(|off| (f + TimeDelta::days(off)).format("%Y-%m-%d").to_string())
                .collect();
        }
        let start = l - TimeDelta::days(max_slots as i64 - 1);
        return (0..max_slots as i64)
            .map(|off| {
                (start + TimeDelta::days(off))
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .collect();
    }
    all_days
        .into_iter()
        .rev()
        .take(max_slots)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(String::from)
        .collect()
}

fn fmt_sparkline(
    daily: &[DailyRow],
    slots: &[String],
    delta_pct: Option<f64>,
    pal: &Palette,
) -> String {
    if slots.is_empty() {
        return String::new();
    }
    let map: HashMap<&str, f64> = daily
        .iter()
        .map(|d| (d.day.as_str(), d.metrics.decode_tok_s))
        .collect();
    let active_vals: Vec<f64> = slots
        .iter()
        .filter_map(|d| map.get(d.as_str()).copied())
        .collect();
    let min_v = active_vals.iter().copied().fold(f64::INFINITY, f64::min);
    let max_v = active_vals
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let span = max_v - min_v;
    let last_active_day = daily.last().map(|d| d.day.as_str());

    let mut out = String::new();
    for day in slots {
        if let Some(&v) = map.get(day.as_str()) {
            let idx = if span <= 1e-6 {
                4usize
            } else {
                (((v - min_v) / span) * 7.0).round().clamp(0.0, 7.0) as usize
            };
            let ch = SPARK_BLOCKS[idx].to_string();
            if Some(day.as_str()) == last_active_day {
                match delta_pct {
                    Some(d) if d >= 5.0 => out.push_str(&pal.green(&ch)),
                    Some(d) if d <= -5.0 => out.push_str(&pal.red(&ch)),
                    _ => out.push_str(&pal.cyan_bold(&ch)),
                }
            } else {
                out.push_str(&pal.wrap("38;5;75", &ch));
            }
        } else {
            out.push_str(&pal.rule("·"));
        }
    }
    out
}

fn fmt_delta(delta_pct: Option<f64>, pal: &Palette) -> String {
    match delta_pct {
        None => pal.slate("      — "),
        Some(d) if d >= 5.0 => pal.green(&format!("{d:+5.0}% ▲")),
        Some(d) if d <= -5.0 => pal.red(&format!("{d:+5.0}% ▼")),
        Some(d) => pal.slate(&format!("{d:+5.0}% ·")),
    }
}

fn fmt_rate_cell(rate: f64, is_e2e: bool) -> String {
    let prefix = if is_e2e { "~" } else { "" };
    format!("{:>9}", format!("{prefix}{rate:.0} t/s"))
}

fn render_dashboard(
    summaries: &[ModelSummary],
    window_label: &str,
    total_steps: usize,
    scan: &ScanReport,
    show_daily: bool,
    pal: &Palette,
) -> String {
    let mut out = String::new();
    let harnesses_seen: HashSet<&str> = summaries.iter().map(|s| s.harness.as_str()).collect();
    let slots = build_day_slots(summaries, 14);
    let trend_hdr = if slots.len() >= 2 {
        let a = &slots[0][5..];
        let b = &slots[slots.len() - 1][5..];
        format!("{a}→{b}")
    } else {
        "Trend".to_string()
    };
    let spark_w = slots.len().max(trend_hdr.chars().count());
    // 30 (Model) + 1 + 6 (Tool) + 2 + 9 (Decode) + 1 + 10 (Speed) + 2 + 8 (vs prev) + 2 + 5 (TTFT) + 2 + spark_w + 2 + 7 (Steps)
    let rule_w = 87 + spark_w;

    // Top telemetry banner
    let scan_note = if scan.files_parsed > 0 {
        format!(
            "  ·  scanned {} files in {}ms",
            scan.files_parsed, scan.elapsed_ms
        )
    } else {
        String::new()
    };
    let header_left = format!("⚡ {}", pal.cyan_bold("MODEL SPEED"));
    let header_meta = pal.slate(&format!(
        "{window_label}  ·  {} harness{}  ·  {} steps{scan_note}",
        harnesses_seen.len(),
        if harnesses_seen.len() == 1 { "" } else { "es" },
        fmt_commas(total_steps)
    ));
    out.push_str(&format!("{header_left}   {header_meta}\n"));
    out.push_str(&format!("{}\n", pal.rule(&"━".repeat(rule_w))));

    if summaries.is_empty() {
        out.push_str(&format!(
            "{}\n",
            pal.slate(
                "No matching model speed samples in this window. Try --since 30d or --min-steps 1."
            )
        ));
        return out;
    }

    let max_rate = summaries
        .iter()
        .map(|s| s.latest_decode_tok_s.unwrap_or(s.overall.decode_tok_s))
        .fold(0.0f64, f64::max);

    // Table header
    let hdr_line = format!(
        "{:<30} {:<6}  {:>9} {:<10}  {:>8}  {:>5}  {:<spark_w$}  {:>7}",
        "Model", "Tool", "Decode", "Speed", "vs prev", "TTFT", trend_hdr, "Steps"
    );
    out.push_str(&format!("{}\n", pal.dim(&hdr_line)));
    out.push_str(&format!("{}\n", pal.rule(&"─".repeat(rule_w))));

    for s in summaries {
        let display_rate = s.latest_decode_tok_s.unwrap_or(s.overall.decode_tok_s);
        let rate_str = fmt_rate_cell(display_rate, s.overall.method == SpeedMethod::E2e);
        let rate_styled = if (display_rate - max_rate).abs() < 0.5 {
            pal.gold(&rate_str)
        } else {
            pal.bold(&rate_str)
        };
        let bar = fmt_bar(display_rate, max_rate, 10, pal);
        let delta = fmt_delta(s.delta_pct, pal);
        let ttft = fmt_ttft(s.overall.ttft_sec);
        let spark = fmt_sparkline(&s.daily, &slots, s.delta_pct, pal);
        let spark_pad = " ".repeat(spark_w.saturating_sub(slots.len()));
        let steps_str = pal.slate(&format!("{:>7}", fmt_commas(s.overall.steps)));

        out.push_str(&format!(
            "{} {}  {} {}  {}  {}  {}{}  {}\n",
            truncate_display(&s.model, 30),
            pal.harness_badge(&s.harness),
            rate_styled,
            bar,
            delta,
            ttft,
            spark,
            spark_pad,
            steps_str,
        ));
    }

    // Callout strip
    out.push_str(&format!("{}\n", pal.rule(&"─".repeat(rule_w))));
    let mut callouts = Vec::new();
    if let Some(fastest) = summaries.iter().max_by(|a, b| {
        let ra = a.latest_decode_tok_s.unwrap_or(a.overall.decode_tok_s);
        let rb = b.latest_decode_tok_s.unwrap_or(b.overall.decode_tok_s);
        ra.total_cmp(&rb)
    }) {
        let r = fastest
            .latest_decode_tok_s
            .unwrap_or(fastest.overall.decode_tok_s);
        callouts.push(format!(
            "{} {} {}",
            pal.slate("Fastest:"),
            pal.gold(&fastest.model),
            pal.bold(&format!("({r:.0} t/s)"))
        ));
    }
    if let Some(mover) = summaries
        .iter()
        .filter(|s| s.delta_pct.is_some_and(|d| d.abs() >= 5.0))
        .max_by(|a, b| {
            a.delta_pct
                .unwrap_or(0.0)
                .abs()
                .total_cmp(&b.delta_pct.unwrap_or(0.0).abs())
        })
        && let Some(d) = mover.delta_pct
    {
        let arrow = if d > 0.0 {
            pal.green(&format!("{d:+.0}% ▲"))
        } else {
            pal.red(&format!("{d:+.0}% ▼"))
        };
        callouts.push(format!(
            "{} {} {arrow}",
            pal.slate("Biggest move:"),
            pal.bold(&mover.model)
        ));
    }
    if !callouts.is_empty() {
        out.push_str(&format!("{}\n", callouts.join(&pal.slate("   ·   "))));
    }

    // Daily drill-down (explicit --daily OR single-model match), grouped by base model + effort
    if show_daily || summaries.len() == 1 {
        let mut daily_order: Vec<&ModelSummary> = summaries.iter().collect();
        daily_order.sort_by(|a, b| {
            model_sort_key(&a.model)
                .cmp(&model_sort_key(&b.model))
                .then_with(|| a.harness.cmp(&b.harness))
        });
        for s in daily_order {
            out.push('\n');
            let prov_tag = if s.provider.is_empty() {
                String::new()
            } else {
                format!(" ({})", s.provider)
            };
            out.push_str(&format!(
                "{} {} {}{}\n",
                pal.cyan_bold("▸"),
                pal.bold(&s.model),
                pal.harness_badge(&s.harness),
                pal.slate(&prov_tag)
            ));
            out.push_str(&format!(
                "{}\n",
                pal.dim(&format!(
                    "  {:<10}  {:>9} {:<14}  {:>8}  {:>10}  {:>6}  {:>7}",
                    "Date", "Decode", "Bar", "Fit", "E2E >=2k", "TTFT", "Steps"
                ))
            ));
            let day_max = s
                .daily
                .iter()
                .map(|d| d.metrics.decode_tok_s)
                .fold(0.0f64, f64::max);
            for d in &s.daily {
                let m = &d.metrics;
                let fit_str = match (m.method, m.r2) {
                    (SpeedMethod::Exact, _) => "exact".to_string(),
                    (SpeedMethod::Ols, Some(r2)) => format!("R² {r2:.2}"),
                    _ => m.method.label().to_string(),
                };
                let e2e_str = m
                    .e2e_large_tok_s
                    .map(|v| format!("{v:6.0} t/s"))
                    .unwrap_or_else(|| "       — ".to_string());
                out.push_str(&format!(
                    "  {}  {} {}  {:>8}  {:>10}  {:>6}  {:>7}\n",
                    pal.slate(&d.day),
                    pal.bold(&fmt_rate_cell(m.decode_tok_s, m.method == SpeedMethod::E2e)),
                    fmt_bar(m.decode_tok_s, day_max, 14, pal),
                    pal.slate(&fit_str),
                    e2e_str,
                    fmt_ttft(m.ttft_sec),
                    pal.slate(&fmt_commas(m.steps)),
                ));
            }
            if !s.context_ttft.is_empty() {
                let parts: Vec<String> = s
                    .context_ttft
                    .iter()
                    .map(|b| {
                        format!(
                            "{} {} {}",
                            pal.slate(&b.label),
                            pal.bold(fmt_ttft(Some(b.median_sec)).trim()),
                            pal.dim(&format!("(n={})", b.steps))
                        )
                    })
                    .collect();
                out.push_str(&format!(
                    "  {} {}\n",
                    pal.slate("TTFT by context:"),
                    parts.join(&pal.slate("  ·  "))
                ));
            }
        }
    } else {
        out.push_str(&format!(
            "{}\n",
            pal.dim(
                "Tip: --daily for day-by-day table  ·  --model <name>  ·  --harness agy|claude|omp|codex  ·  --since 30d  ·  --json"
            )
        ));
    }

    out
}

// ─── CLI Entry Point ────────────────────────────────────────────────

pub fn run_speed(args: SpeedArgs) -> Result<(), String> {
    let db_path = args.db.unwrap_or_else(default_db_path);
    let harnesses: HashSet<Harness> = if args.harness.is_empty() {
        [Harness::Claude, Harness::Codex, Harness::Agy, Harness::Omp]
            .into_iter()
            .collect()
    } else {
        args.harness.iter().copied().collect()
    };

    let window = parse_speed_window(args.since.as_deref(), args.until.as_deref())?;
    let SpeedWindow {
        since_day,
        until_day,
        since_cutoff,
        label: window_label,
    } = window;

    let (samples, scan) = if args.no_sync {
        let conn = open_speed_read(&db_path)?;
        let rows = query_samples(
            &conn,
            &harnesses,
            args.model.as_deref(),
            since_day.as_deref(),
            until_day.as_deref(),
        )?;
        (rows, ScanReport::default())
    } else {
        let mut conn = open_speed_write(&db_path)?;
        let scan = sync_speed_telemetry(&mut conn, &harnesses, since_cutoff)?;
        let rows = query_samples(
            &conn,
            &harnesses,
            args.model.as_deref(),
            since_day.as_deref(),
            until_day.as_deref(),
        )?;
        (rows, scan)
    };

    let summaries = summarize_models(&samples, args.min_steps, args.sort);
    let total_steps: usize = summaries.iter().map(|s| s.overall.steps).sum();

    if args.json {
        let payload = SpeedJsonOutput {
            since_day: since_day.unwrap_or_default(),
            until_day: until_day.unwrap_or_default(),
            total_steps,
            scan,
            models: summaries,
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|e| format!("Failed to serialize speed JSON: {e}"))?
        );
        return Ok(());
    }

    let pal = Palette::new(args.color);
    let rendered = render_dashboard(
        &summaries,
        &window_label,
        total_steps,
        &scan,
        args.daily,
        &pal,
    );
    print!("{rendered}");
    Ok(())
}

// ─── Tests ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn write_lines(dir: &Path, name: &str, lines: &[&str]) -> PathBuf {
        let p = dir.join(name);
        let mut f = File::create(&p).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
        p
    }

    #[test]
    fn parses_agy_multi_tool_streaming_duration() {
        let tmp = TempDir::new().unwrap();
        let p = write_lines(
            tmp.path(),
            "transcript.jsonl",
            &[
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-08T18:00:02Z","model":"gemini-4-neon-high","input_tokens":5000,"cache_read_tokens":200000,"output_tokens":16000,"tool_calls":[{"name":"a"},{"name":"b"},{"name":"c"}]}"#,
                r#"{"step_index":2,"type":"GENERIC","created_at":"2026-12-08T18:00:19Z"}"#,
                r#"{"step_index":3,"type":"GENERIC","created_at":"2026-12-08T18:01:26Z"}"#,
                r#"{"step_index":4,"type":"GENERIC","created_at":"2026-12-08T18:01:46Z"}"#,
                // Pure text response (no tool_calls) must be ignored
                r#"{"step_index":5,"type":"PLANNER_RESPONSE","created_at":"2026-12-08T18:02:00Z","model":"gemini-4-neon-high","output_tokens":500}"#,
            ],
        );
        let samples = parse_agy_speed(&p);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].model, "gemini-4-neon-high");
        assert_eq!(samples[0].output_tokens, 16000);
        // 18:01:46 - 18:00:02 = 104s (uses LAST tool call, not first 17s one)
        assert_eq!(samples[0].duration_ms, 104_000);
        assert_eq!(samples[0].cache_read_tokens, 200_000);
    }

    #[test]
    fn parses_omp_exact_duration_and_ttft() {
        let tmp = TempDir::new().unwrap();
        let p = write_lines(
            tmp.path(),
            "omp.jsonl",
            &[
                r#"{"type":"model_usage","timestamp":"2026-12-07T19:30:42.055Z","model":"deepseek-flash","duration":795,"purpose":"title","usage":{"input":545,"output":6}}"#,
                r#"{"type":"message","timestamp":"2026-12-07T19:30:45.184Z","message":{"role":"assistant","model":"DeepSeek-V4.1-Flash","provider":"studio-local","duration":1778.6,"ttft":603.9,"usage":{"input":1290,"output":180,"cacheRead":64157,"cacheWrite":0}}}"#,
                // Buffered call where ttft >= duration drops ttft to None
                r#"{"type":"message","timestamp":"2026-12-07T19:30:46.679Z","message":{"role":"assistant","model":"DeepSeek-V4.1-Flash","provider":"studio-local","duration":1340.0,"ttft":1340.0,"usage":{"input":512,"output":122,"cacheRead":65628,"cacheWrite":0}}}"#,
            ],
        );
        let samples = parse_omp_speed(&p);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].provider, "studio-local");
        assert_eq!(samples[0].duration_ms, 1779);
        assert_eq!(samples[0].ttft_ms, Some(604));
        assert_eq!(samples[0].output_tokens, 180);
        assert_eq!(samples[1].ttft_ms, None);
    }

    #[test]
    fn parses_claude_groups_by_request_id_and_skips_synthetic() {
        let tmp = TempDir::new().unwrap();
        let p = write_lines(
            tmp.path(),
            "claude.jsonl",
            &[
                r#"{"type":"user","timestamp":"2026-12-08T16:04:06.000Z","message":{"role":"user","content":"hi"}}"#,
                r#"{"type":"assistant","timestamp":"2026-12-08T16:04:08.000Z","requestId":"req_1","message":{"model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":500,"cache_read_input_tokens":1000,"output_tokens":885}}}"#,
                r#"{"type":"assistant","timestamp":"2026-12-08T16:04:14.250Z","requestId":"req_1","message":{"model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":500,"cache_read_input_tokens":1000,"output_tokens":885}}}"#,
                r#"{"type":"assistant","timestamp":"2026-12-08T16:04:15.000Z","requestId":"req_syn","message":{"model":"<synthetic>","usage":{"output_tokens":50}}}"#,
            ],
        );
        let samples = parse_claude_speed(&p);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].model, "claude-opus-5-5");
        assert_eq!(samples[0].output_tokens, 885);
        assert_eq!(samples[0].duration_ms, 8250);
        assert_eq!(samples[0].input_tokens, 510);
        assert_eq!(samples[0].cache_read_tokens, 1000);
    }

    #[test]
    fn parses_codex_token_usage_record_and_ignores_post_tool_token_count() {
        let tmp = TempDir::new().unwrap();
        // Modern Codex rollout with token_usage_record + post-tool token_count race
        let p = write_lines(
            tmp.path(),
            "codex_modern.jsonl",
            &[
                r#"{"timestamp":"2026-12-08T18:17:53.500Z","type":"turn_context","payload":{"model":"gpt-6.2-sol"}}"#,
                r#"{"timestamp":"2026-12-08T18:17:53.550Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage"}}}"#,
                r#"{"timestamp":"2026-12-08T18:17:57.180Z","type":"response_item","payload":{"type":"custom_tool_call","name":"exec"}}"#,
                r#"{"timestamp":"2026-12-08T18:17:57.200Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":36000,"cached_input_tokens":7000,"output_tokens":140}}}"#,
                // Tool output fires right before the previous turn's token_count — must NOT emit bogus fast sample
                r#"{"timestamp":"2026-12-08T18:17:57.400Z","type":"response_item","payload":{"type":"custom_tool_call_output"}}"#,
                r#"{"timestamp":"2026-12-08T18:17:57.500Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":36000,"cached_input_tokens":7000,"output_tokens":2500},"total_token_usage":{"total_tokens":38500}}}}"#,
            ],
        );
        let samples = parse_codex_speed(&p);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].model, "gpt-6.2-sol");
        assert_eq!(samples[0].duration_ms, 3650);
        assert_eq!(samples[0].output_tokens, 140);

        // Legacy Codex rollout using only token_count (no token_usage_record)
        let p2 = write_lines(
            tmp.path(),
            "codex_legacy.jsonl",
            &[
                r#"{"timestamp":"2026-12-08T18:17:53.500Z","type":"turn_context","payload":{"model":"gpt-6.2-sol"}}"#,
                r#"{"timestamp":"2026-12-08T18:17:58.000Z","type":"response_item","payload":{"type":"custom_tool_call_output"}}"#,
                r#"{"timestamp":"2026-12-08T18:18:02.900Z","type":"response_item","payload":{"type":"function_call","name":"shell"}}"#,
                r#"{"timestamp":"2026-12-08T18:18:03.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":40000,"cached_input_tokens":30000,"output_tokens":500},"total_token_usage":{"total_tokens":76640}}}}"#,
            ],
        );
        let samples2 = parse_codex_speed(&p2);
        assert_eq!(samples2.len(), 1);
        assert_eq!(samples2[0].duration_ms, 5000);
        assert_eq!(samples2[0].output_tokens, 500);
    }

    #[test]
    fn ols_recovers_decode_rate_and_ttft_despite_outlier() {
        // True model: dt = 5.0s + out / 200.0 tok/s
        let mut pts = Vec::new();
        for i in 1..=15 {
            let out = (i * 500) as f64;
            pts.push((out, 5.0 + out / 200.0));
        }
        // Add one huge stall outlier
        pts.push((1000.0, 95.0));
        let (ic, rate, r2) = fit_ols_robust(&pts).unwrap();
        assert!((rate - 200.0).abs() < 1.0, "rate={rate}");
        assert!((ic - 5.0).abs() < 0.2, "ic={ic}");
        assert!(r2 > 0.99, "r2={r2}");
    }

    #[test]
    fn renders_clean_plain_dashboard_without_ansi() {
        let make = |day: &str, out: i64, dur: i64| ModelSample {
            harness: Harness::Agy,
            model: "gemini-4-neon-high".to_string(),
            provider: String::new(),
            timestamp_ms: 1_796_700_000_000,
            day: day.to_string(),
            input_tokens: 2000,
            cache_read_tokens: 150_000,
            output_tokens: out,
            duration_ms: dur,
            ttft_ms: None,
        };
        let mut samples = Vec::new();
        for k in 1..=10 {
            let out = k * 600;
            // Day 1: 150 tok/s + 5s TTFT
            samples.push(make("2026-12-07", out, 5000 + out * 1000 / 150));
            // Day 2: 180 tok/s + 5s TTFT (+20% faster)
            samples.push(make("2026-12-08", out, 5000 + out * 1000 / 180));
        }
        let summaries = summarize_models(&samples, 5, SpeedSort::Decode);
        assert_eq!(summaries.len(), 1);
        let d = summaries[0].delta_pct.unwrap();
        assert!((d - 20.0).abs() < 1.0, "delta={d}");

        let pal = Palette::new(ColorMode::Never);
        let txt = render_dashboard(
            &summaries,
            "last 14d",
            samples.len(),
            &ScanReport::default(),
            true,
            &pal,
        );
        assert!(!txt.contains("\x1b["), "plain mode leaked ANSI escapes");
        assert!(txt.contains("MODEL SPEED"));
        assert!(txt.contains("gemini-4-neon-high"));
        assert!(txt.contains("+20% ▲"));
        assert!(txt.contains("2026-12-08"));
    }

    #[test]
    fn model_sort_key_groups_effort_variants_together() {
        let mut names = vec![
            "gemini-4-neon-high",
            "gemini-4-carbon-high",
            "gemini-4-hydrogen-tiered-xhigh",
            "claude-sonnet-5-5-high",
            "gemini-4-neon-medium",
            "gemini-4-hydrogen-low",
            "claude-sonnet-5-5",
            "gemini-4-carbon-medium",
            "gemini-4-hydrogen-high",
            "gemini-4-hydrogen-tiered-high",
            "gemini-4-hydrogen-medium",
        ];
        names.sort_by_key(|m| model_sort_key(m));
        assert_eq!(
            names,
            vec![
                "claude-sonnet-5-5",
                "claude-sonnet-5-5-high",
                "gemini-4-carbon-medium",
                "gemini-4-carbon-high",
                "gemini-4-hydrogen-low",
                "gemini-4-hydrogen-medium",
                "gemini-4-hydrogen-high",
                "gemini-4-hydrogen-tiered-high",
                "gemini-4-hydrogen-tiered-xhigh",
                "gemini-4-neon-medium",
                "gemini-4-neon-high",
            ]
        );
    }
}
