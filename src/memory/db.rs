use std::fs;
use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde::Serialize;

use crate::{build_date_range, floor_char_boundary, format_date, format_project_path};

use super::{
    FtsArgs, FtsMode, ListArgs, ReadArgs, SqlArgs, StatsArgs, default_db_path,
};

pub const SCHEMA_VERSION: &str = "1";

pub fn open_write(
    path: &Path,
    fts_mode: FtsMode,
    tool_result_cap: usize,
    rebuild: bool,
) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create DB directory {}: {e}", parent.display()))?;
    }
    if rebuild && path.exists() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = fs::remove_file(path.with_extension("sqlite-shm"));
    }

    let conn = Connection::open(path)
        .map_err(|e| format!("Failed to open SQLite DB {}: {e}", path.display()))?;

    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -131072;
         PRAGMA busy_timeout = 10000;",
    )
    .map_err(|e| format!("Failed to configure SQLite pragmas: {e}"))?;

    init_schema(&conn, fts_mode, tool_result_cap)?;
    Ok(conn)
}

pub fn open_read(path: &Path) -> Result<Connection, String> {
    if !path.exists() {
        return Err(format!(
            "Session database not found at {}. Run `search-sessions sync` first.",
            path.display()
        ));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)
        .map_err(|e| format!("Failed to open SQLite DB {}: {e}", path.display()))?;
    conn.execute_batch(
        "PRAGMA query_only = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -65536;",
    )
    .map_err(|e| format!("Failed to configure read-only SQLite connection: {e}"))?;
    Ok(conn)
}

fn init_schema(conn: &Connection, fts_mode: FtsMode, tool_result_cap: usize) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions (
            session_id TEXT PRIMARY KEY,
            harness TEXT NOT NULL,
            profile TEXT NOT NULL,
            project_path TEXT NOT NULL,
            git_branch TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            started_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            turn_count INTEGER NOT NULL DEFAULT 0,
            is_subagent INTEGER NOT NULL DEFAULT 0,
            parent_session_id TEXT,
            preview TEXT NOT NULL DEFAULT '',
            source_path TEXT NOT NULL,
            resume_cmd TEXT NOT NULL DEFAULT ''
        );

        CREATE INDEX IF NOT EXISTS idx_sessions_updated_at ON sessions(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_sessions_harness_updated ON sessions(harness, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_sessions_project ON sessions(project_path);

        CREATE TABLE IF NOT EXISTS turns (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            timestamp TEXT NOT NULL,
            role TEXT NOT NULL,
            tool_name TEXT,
            content TEXT NOT NULL,
            truncated INTEGER NOT NULL DEFAULT 0,
            UNIQUE(session_id, seq)
        );

        CREATE INDEX IF NOT EXISTS idx_turns_session_seq ON turns(session_id, seq);
        CREATE INDEX IF NOT EXISTS idx_turns_role ON turns(role);
        CREATE INDEX IF NOT EXISTS idx_turns_timestamp ON turns(timestamp);

        CREATE TABLE IF NOT EXISTS sync_watermarks (
            source_path TEXT PRIMARY KEY,
            harness TEXT NOT NULL,
            session_id TEXT NOT NULL,
            file_size INTEGER NOT NULL,
            mtime_ns INTEGER NOT NULL,
            byte_offset INTEGER NOT NULL,
            last_seq INTEGER NOT NULL,
            skipped INTEGER NOT NULL DEFAULT 0,
            skip_reason TEXT NOT NULL DEFAULT ''
        );",
    )
    .map_err(|e| format!("Failed to initialize base tables: {e}"))?;

    // Ensure newer watermark columns exist on pre-existing DBs
    let _ = conn.execute(
        "ALTER TABLE sync_watermarks ADD COLUMN skipped INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE sync_watermarks ADD COLUMN skip_reason TEXT NOT NULL DEFAULT ''",
        [],
    );

    // Check existing fts_mode metadata if DB already initialized
    let existing_mode: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'fts_mode'", [], |r| {
            r.get(0)
        })
        .ok();

    if let Some(existing) = existing_mode {
        if existing != fts_mode.as_str() {
            return Err(format!(
                "Database was built with fts_mode='{existing}', requested '{}'. Re-run with --rebuild to switch modes.",
                fts_mode.as_str()
            ));
        }
    } else {
        match fts_mode {
            FtsMode::Flat | FtsMode::Prose => {
                conn.execute_batch(
                    "CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(
                        content,
                        content='turns',
                        content_rowid='id',
                        tokenize='porter unicode61'
                    );",
                )
                .map_err(|e| format!("Failed to create turns_fts: {e}"))?;
            }
            FtsMode::Weighted => {
                conn.execute_batch(
                    "CREATE VIEW IF NOT EXISTS turns_fts_source AS
                    SELECT
                        id,
                        CASE WHEN role IN ('user', 'assistant') THEN content ELSE '' END AS prose,
                        CASE WHEN role IN ('tool_use', 'tool_result') THEN content ELSE '' END AS tool,
                        CASE WHEN role = 'thinking' THEN content ELSE '' END AS thinking
                    FROM turns;

                    CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(
                        prose,
                        tool,
                        thinking,
                        content='turns_fts_source',
                        content_rowid='id',
                        tokenize='porter unicode61'
                    );",
                )
                .map_err(|e| format!("Failed to create weighted turns_fts: {e}"))?;
            }
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?1), ('fts_mode', ?2), ('tool_result_cap', ?3)",
            rusqlite::params![SCHEMA_VERSION, fts_mode.as_str(), tool_result_cap.to_string()],
        )
        .map_err(|e| format!("Failed to write meta: {e}"))?;
    }

    Ok(())
}

pub fn read_fts_mode(conn: &Connection) -> Result<FtsMode, String> {
    let raw: String = conn
        .query_row("SELECT value FROM meta WHERE key = 'fts_mode'", [], |r| {
            r.get(0)
        })
        .map_err(|e| format!("Failed to read fts_mode from meta: {e}"))?;
    FtsMode::parse(&raw).ok_or_else(|| format!("Unknown fts_mode in database: '{raw}'"))
}

pub fn delete_session_turns(
    tx: &rusqlite::Transaction<'_>,
    session_id: &str,
    fts_mode: FtsMode,
) -> Result<(), String> {
    // External-content FTS5 requires deleting from the FTS index before deleting from `turns`.
    match fts_mode {
        FtsMode::Flat => {
            tx.execute(
                "INSERT INTO turns_fts(turns_fts, rowid, content)
                 SELECT 'delete', id, content FROM turns WHERE session_id = ?1 AND role != 'system'",
                [session_id],
            )
            .map_err(|e| format!("Failed to remove FTS rows for {session_id}: {e}"))?;
        }
        FtsMode::Prose => {
            tx.execute(
                "INSERT INTO turns_fts(turns_fts, rowid, content)
                 SELECT 'delete', id, content FROM turns
                 WHERE session_id = ?1 AND role IN ('user', 'assistant', 'tool_use')",
                [session_id],
            )
            .map_err(|e| format!("Failed to remove FTS rows for {session_id}: {e}"))?;
        }
        FtsMode::Weighted => {
            tx.execute(
                "INSERT INTO turns_fts(turns_fts, rowid, prose, tool, thinking)
                 SELECT 'delete', id,
                    CASE WHEN role IN ('user', 'assistant') THEN content ELSE '' END,
                    CASE WHEN role IN ('tool_use', 'tool_result') THEN content ELSE '' END,
                    CASE WHEN role = 'thinking' THEN content ELSE '' END
                 FROM turns WHERE session_id = ?1 AND role != 'system'",
                [session_id],
            )
            .map_err(|e| format!("Failed to remove weighted FTS rows for {session_id}: {e}"))?;
        }
    }
    tx.execute("DELETE FROM turns WHERE session_id = ?1", [session_id])
        .map_err(|e| format!("Failed to delete turns for {session_id}: {e}"))?;
    Ok(())
}

// ─── List ───────────────────────────────────────────────────────────

#[derive(Serialize)]
struct SessionSummaryRow {
    session_id: String,
    harness: String,
    profile: String,
    project_path: String,
    git_branch: String,
    title: String,
    started_at: String,
    updated_at: String,
    turn_count: i64,
    is_subagent: bool,
    parent_session_id: Option<String>,
    preview: String,
    resume_cmd: String,
}

#[derive(Serialize)]
struct ListResponse {
    total_sessions: i64,
    sessions: Vec<SessionSummaryRow>,
    next_cursor: Option<usize>,
}

pub fn run_list(args: ListArgs) -> Result<(), String> {
    super::sync::maybe_auto_sync(args.db.as_deref(), args.no_sync);
    let db_path = args.db.unwrap_or_else(default_db_path);
    let conn = open_read(&db_path)?;
    let date_range = build_date_range(
        args.since.as_deref(),
        args.until.as_deref(),
        args.date.as_deref(),
    )?;

    let mut where_clauses: Vec<String> = Vec::new();
    let mut params: Vec<rusqlite::types::Value> = Vec::new();

    if !args.include_subagents {
        where_clauses.push("is_subagent = 0".to_string());
    }
    if let Some(h) = args.harness {
        where_clauses.push("harness = ?".to_string());
        params.push(rusqlite::types::Value::Text(h.as_str().to_string()));
    }
    if let Some(ref proj) = args.project {
        where_clauses.push("LOWER(project_path) LIKE ?".to_string());
        params.push(rusqlite::types::Value::Text(format!(
            "%{}%",
            proj.to_lowercase()
        )));
    }
    if let Some(ref since) = date_range.since {
        where_clauses.push("updated_at >= ?".to_string());
        params.push(rusqlite::types::Value::Text(
            since.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ));
    }
    if let Some(ref until) = date_range.until {
        where_clauses.push("updated_at < ?".to_string());
        params.push(rusqlite::types::Value::Text(
            until.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ));
    }

    let where_sql = if where_clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_clauses.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) FROM sessions {where_sql}");
    let total_sessions: i64 = conn
        .query_row(&count_sql, params_from_iter(params.iter()), |r| r.get(0))
        .map_err(|e| format!("Failed to count sessions: {e}"))?;

    let mut query_params = params;
    query_params.push(rusqlite::types::Value::Integer(args.limit as i64));
    query_params.push(rusqlite::types::Value::Integer(args.cursor as i64));

    let sql = format!(
        "SELECT session_id, harness, profile, project_path, git_branch, title,
                started_at, updated_at, turn_count, is_subagent, parent_session_id,
                preview, resume_cmd
         FROM sessions
         {where_sql}
         ORDER BY updated_at DESC
         LIMIT ? OFFSET ?"
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to prepare list query: {e}"))?;
    let rows = stmt
        .query_map(params_from_iter(query_params.iter()), |r| {
            Ok(SessionSummaryRow {
                session_id: r.get(0)?,
                harness: r.get(1)?,
                profile: r.get(2)?,
                project_path: r.get(3)?,
                git_branch: r.get(4)?,
                title: r.get(5)?,
                started_at: r.get(6)?,
                updated_at: r.get(7)?,
                turn_count: r.get(8)?,
                is_subagent: r.get::<_, i64>(9)? != 0,
                parent_session_id: r.get(10)?,
                preview: r.get(11)?,
                resume_cmd: r.get(12)?,
            })
        })
        .map_err(|e| format!("Failed to query sessions: {e}"))?;

    let mut sessions = Vec::new();
    for row in rows {
        sessions.push(row.map_err(|e| format!("Row read error: {e}"))?);
    }

    let next_cursor = if (args.cursor + sessions.len()) < total_sessions as usize {
        Some(args.cursor + sessions.len())
    } else {
        None
    };

    if args.json {
        let resp = ListResponse {
            total_sessions,
            sessions,
            next_cursor,
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "Sessions: showing {} of {} (offset {})",
            sessions.len(),
            total_sessions,
            args.cursor
        );
        for (i, s) in sessions.iter().enumerate() {
            let label = if !s.title.is_empty() {
                s.title.as_str()
            } else if !s.preview.is_empty() {
                s.preview.as_str()
            } else {
                "(untitled)"
            };
            println!(
                "  [{:>2}] [{}] {} — {} ({} turns)",
                args.cursor + i + 1,
                s.harness,
                format_date(&s.updated_at),
                format_project_path(&s.project_path),
                s.turn_count
            );
            println!("       {} | {}", s.session_id, label);
        }
    }

    Ok(())
}

// ─── FTS Search ─────────────────────────────────────────────────────

#[derive(Serialize)]
struct FtsHit {
    session_id: String,
    harness: String,
    project_path: String,
    title: String,
    is_subagent: bool,
    timestamp: String,
    seq: i64,
    role: String,
    tool_name: Option<String>,
    score: f64,
    snippet: String,
    resume_cmd: String,
}

#[derive(Serialize)]
struct FtsResponse {
    fts_mode: String,
    query: String,
    hits: Vec<FtsHit>,
    more: bool,
}

/// Auto-quote bare hyphenated identifiers (e.g. `whoami-guard` -> `"whoami-guard"`,
/// `prose:mlx-serve` -> `prose:"mlx-serve"`) so SQLite FTS5 does not interpret `-term`
/// inside a kebab-case identifier as a column-negation or NOT operator.
/// Preserves existing double-quoted phrases, boolean keywords, and leading `-exclude` negations.
pub fn normalize_fts_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let bytes = raw.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Preserve whitespace verbatim
        if bytes[i].is_ascii_whitespace() {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        // Preserve already-quoted phrases verbatim
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'"' {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            out.push_str(&raw[start..i]);
            continue;
        }

        // Scan one non-whitespace token (stopping before quotes or parens)
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'"'
            && bytes[i] != b'('
            && bytes[i] != b')'
        {
            i += 1;
        }
        if start == i {
            // Single paren
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }

        let tok = &raw[start..i];
        if let Some((col, rest)) = tok.split_once(':') {
            if !col.is_empty()
                && col.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && rest.contains('-')
                && !rest.starts_with('-')
                && !rest.ends_with('-')
            {
                let (core, star) = rest
                    .strip_suffix('*')
                    .map(|c| (c, "*"))
                    .unwrap_or((rest, ""));
                out.push_str(col);
                out.push_str(":\"");
                out.push_str(core);
                out.push('"');
                out.push_str(star);
                continue;
            }
        } else if tok.contains('-') && !tok.starts_with('-') && !tok.ends_with('-') {
            let (core, star) = tok
                .strip_suffix('*')
                .map(|c| (c, "*"))
                .unwrap_or((tok, ""));
            out.push('"');
            out.push_str(core);
            out.push('"');
            out.push_str(star);
            continue;
        }

        out.push_str(tok);
    }

    out
}

fn parse_weights(raw: Option<&str>) -> Result<(f64, f64, f64), String> {
    let Some(s) = raw else {
        return Ok((10.0, 2.0, 1.0));
    };
    let parts: Vec<f64> = s
        .split(',')
        .map(|p| {
            p.trim()
                .parse::<f64>()
                .map_err(|_| format!("Invalid weight '{p}' in --weights '{s}'"))
        })
        .collect::<Result<_, _>>()?;
    if parts.len() != 3 {
        return Err(format!(
            "--weights expects 3 comma-separated floats (prose,tool,thinking), got '{s}'"
        ));
    }
    Ok((parts[0], parts[1], parts[2]))
}

pub fn run_fts(args: FtsArgs) -> Result<(), String> {
    super::sync::maybe_auto_sync(args.db.as_deref(), args.no_sync);
    let db_path = args.db.unwrap_or_else(default_db_path);
    let conn = open_read(&db_path)?;
    let fts_mode = read_fts_mode(&conn)?;
    let (w_prose, w_tool, w_thinking) = parse_weights(args.weights.as_deref())?;
    let date_range = build_date_range(
        args.since.as_deref(),
        args.until.as_deref(),
        args.date.as_deref(),
    )?;

    let raw_query = args.query.join(" ");
    if raw_query.trim().is_empty() {
        return Err("Empty FTS query".to_string());
    }
    let query_str = normalize_fts_query(&raw_query);

    let mut where_clauses = vec!["turns_fts MATCH ?".to_string()];
    let mut params: Vec<rusqlite::types::Value> =
        vec![rusqlite::types::Value::Text(query_str.clone())];

    if args.no_subagents {
        where_clauses.push("s.is_subagent = 0".to_string());
    }
    if let Some(h) = args.harness {
        where_clauses.push("s.harness = ?".to_string());
        params.push(rusqlite::types::Value::Text(h.as_str().to_string()));
    }
    if let Some(ref proj) = args.project {
        where_clauses.push("LOWER(s.project_path) LIKE ?".to_string());
        params.push(rusqlite::types::Value::Text(format!(
            "%{}%",
            proj.to_lowercase()
        )));
    }
    if let Some(ref role) = args.role {
        where_clauses.push("t.role = ?".to_string());
        params.push(rusqlite::types::Value::Text(role.clone()));
    }
    if !args.session.is_empty() {
        let placeholders = vec!["?"; args.session.len()].join(", ");
        where_clauses.push(format!("t.session_id IN ({placeholders})"));
        for sid in &args.session {
            params.push(rusqlite::types::Value::Text(sid.clone()));
        }
    }
    if let Some(ref since) = date_range.since {
        where_clauses.push("t.timestamp >= ?".to_string());
        params.push(rusqlite::types::Value::Text(
            since.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ));
    }
    if let Some(ref until) = date_range.until {
        where_clauses.push("t.timestamp < ?".to_string());
        params.push(rusqlite::types::Value::Text(
            until.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ));
    }

    let snippet_tokens = args.snippet_tokens.clamp(4, 64);
    let (score_expr, snippet_expr) = match fts_mode {
        FtsMode::Flat | FtsMode::Prose => (
            "bm25(turns_fts)".to_string(),
            format!("snippet(turns_fts, 0, '[', ']', '...', {snippet_tokens})"),
        ),
        FtsMode::Weighted => (
            format!("bm25(turns_fts, {w_prose}, {w_tool}, {w_thinking})"),
            format!("snippet(turns_fts, -1, '[', ']', '...', {snippet_tokens})"),
        ),
    };

    let per_session_cap = if !args.session.is_empty() {
        0
    } else {
        args.per_session
    };
    let fetch_limit = if per_session_cap > 0 {
        ((args.limit * 6).max(args.limit + 1)).min(500) as i64
    } else {
        (args.limit + 1) as i64
    };
    params.push(rusqlite::types::Value::Integer(fetch_limit));

    let sql = format!(
        "SELECT
            t.session_id,
            s.harness,
            s.project_path,
            s.title,
            s.is_subagent,
            t.timestamp,
            t.seq,
            t.role,
            t.tool_name,
            {score_expr} AS score,
            {snippet_expr} AS snippet,
            s.resume_cmd
         FROM turns_fts
         JOIN turns t ON t.id = turns_fts.rowid
         JOIN sessions s ON s.session_id = t.session_id
         WHERE {}
         ORDER BY score
         LIMIT ?",
        where_clauses.join(" AND ")
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("FTS5 query error (check MATCH syntax): {e}"))?;
    let rows = stmt
        .query_map(params_from_iter(params.iter()), |r| {
            Ok(FtsHit {
                session_id: r.get(0)?,
                harness: r.get(1)?,
                project_path: r.get(2)?,
                title: r.get(3)?,
                is_subagent: r.get::<_, i64>(4)? != 0,
                timestamp: r.get(5)?,
                seq: r.get(6)?,
                role: r.get(7)?,
                tool_name: r.get(8)?,
                score: r.get(9)?,
                snippet: r.get(10)?,
                resume_cmd: r.get(11)?,
            })
        })
        .map_err(|e| format!("FTS5 execution error: {e}"))?;

    let mut hits = Vec::new();
    let mut per_sess_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut more = false;
    for row in rows {
        let hit = row.map_err(|e| format!("FTS row error: {e}"))?;
        if per_session_cap > 0 {
            let cnt = per_sess_counts.entry(hit.session_id.clone()).or_insert(0);
            if *cnt >= per_session_cap {
                continue;
            }
            *cnt += 1;
        }
        if hits.len() >= args.limit {
            more = true;
            break;
        }
        hits.push(hit);
    }

    if args.json {
        let resp = FtsResponse {
            fts_mode: fts_mode.as_str().to_string(),
            query: query_str,
            hits,
            more,
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "FTS ({}) \"{}\": {} hits{}",
            fts_mode.as_str(),
            query_str,
            hits.len(),
            if more { "+" } else { "" }
        );
        for (i, h) in hits.iter().enumerate() {
            let clean_snippet: String = h.snippet.split_whitespace().collect::<Vec<_>>().join(" ");
            let sub = if h.is_subagent { " [subagent]" } else { "" };
            let tool = h
                .tool_name
                .as_deref()
                .map(|n| format!(":{n}"))
                .unwrap_or_default();
            println!(
                "  [{:>2}] [{}|{}{}{}] {} — {} (seq={}, bm25={:.2})",
                i + 1,
                h.harness,
                h.role,
                tool,
                sub,
                format_date(&h.timestamp),
                format_project_path(&h.project_path),
                h.seq,
                h.score
            );
            println!("       Session: {}", h.session_id);
            if !h.title.is_empty() {
                println!("       Title:   {}", h.title);
            }
            println!("       Snippet: {clean_snippet}");
        }
    }

    Ok(())
}

// ─── Read ───────────────────────────────────────────────────────────

#[derive(Serialize)]
struct ReadTurn {
    seq: i64,
    timestamp: String,
    role: String,
    tool_name: Option<String>,
    content: String,
    truncated: bool,
}

#[derive(Serialize)]
struct ReadResponse {
    session_id: String,
    harness: String,
    profile: String,
    project_path: String,
    git_branch: String,
    title: String,
    started_at: String,
    updated_at: String,
    turn_count: i64,
    is_subagent: bool,
    parent_session_id: Option<String>,
    source_path: String,
    resume_cmd: String,
    turns: Vec<ReadTurn>,
    more: bool,
}

fn resolve_session_id(conn: &Connection, input: &str) -> Result<String, String> {
    // Exact match first
    if let Ok(exact) = conn.query_row(
        "SELECT session_id FROM sessions WHERE session_id = ?1",
        [input],
        |r| r.get::<_, String>(0),
    ) {
        return Ok(exact);
    }
    // Try matching native ID after "<harness>:" or unique prefix
    let mut stmt = conn
        .prepare(
            "SELECT session_id FROM sessions
             WHERE session_id LIKE ?1 OR session_id LIKE ?2
             LIMIT 5",
        )
        .map_err(|e| e.to_string())?;
    let suffix_pat = format!("%:{input}");
    let prefix_pat = format!("{input}%");
    let matches: Vec<String> = stmt
        .query_map([suffix_pat, prefix_pat], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    match matches.len() {
        0 => Err(format!("Unknown session_id: '{input}'")),
        1 => Ok(matches.into_iter().next().unwrap()),
        _ => Err(format!(
            "Ambiguous session_id '{input}', matches: {}",
            matches.join(", ")
        )),
    }
}

pub fn run_read(args: ReadArgs) -> Result<(), String> {
    super::sync::maybe_auto_sync(args.db.as_deref(), args.no_sync);
    let db_path = args.db.unwrap_or_else(default_db_path);
    let conn = open_read(&db_path)?;
    let session_id = resolve_session_id(&conn, &args.session_id)?;

    let meta = conn
        .query_row(
            "SELECT harness, profile, project_path, git_branch, title,
                    started_at, updated_at, turn_count, is_subagent,
                    parent_session_id, source_path, resume_cmd
             FROM sessions WHERE session_id = ?1",
            [&session_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)? != 0,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                ))
            },
        )
        .map_err(|e| format!("Failed to read session metadata: {e}"))?;

    let to_seq = args.to_seq.unwrap_or(meta.7);
    let mut where_clauses = vec![
        "session_id = ?".to_string(),
        "seq >= ?".to_string(),
        "seq <= ?".to_string(),
    ];
    let mut params = vec![
        rusqlite::types::Value::Text(session_id.clone()),
        rusqlite::types::Value::Integer(args.from_seq),
        rusqlite::types::Value::Integer(to_seq),
    ];
    if let Some(ref role) = args.role {
        where_clauses.push("role = ?".to_string());
        params.push(rusqlite::types::Value::Text(role.clone()));
    }
    params.push(rusqlite::types::Value::Integer((args.limit + 1) as i64));

    let sql = format!(
        "SELECT seq, timestamp, role, tool_name, content, truncated
         FROM turns
         WHERE {}
         ORDER BY seq ASC
         LIMIT ?",
        where_clauses.join(" AND ")
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(params.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)? != 0,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut raw_turns = Vec::new();
    for row in rows {
        raw_turns.push(row.map_err(|e| e.to_string())?);
    }

    let more = raw_turns.len() > args.limit;
    raw_turns.truncate(args.limit);

    let mut remaining = args.max_chars;
    let mut turns = Vec::with_capacity(raw_turns.len());
    for (seq, timestamp, role, tool_name, content, stored_trunc) in raw_turns {
        let budget = remaining.max(256);
        let (clipped, did_clip) = if content.len() > budget {
            let end = floor_char_boundary(&content, budget);
            (format!("{}...", &content[..end]), true)
        } else {
            (content, false)
        };
        remaining = remaining.saturating_sub(clipped.len());
        turns.push(ReadTurn {
            seq,
            timestamp,
            role,
            tool_name,
            content: clipped,
            truncated: stored_trunc || did_clip,
        });
    }

    let resp = ReadResponse {
        session_id,
        harness: meta.0,
        profile: meta.1,
        project_path: meta.2,
        git_branch: meta.3,
        title: meta.4,
        started_at: meta.5,
        updated_at: meta.6,
        turn_count: meta.7,
        is_subagent: meta.8,
        parent_session_id: meta.9,
        source_path: meta.10,
        resume_cmd: meta.11,
        turns,
        more,
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "Session: {} [{} / {}]",
            resp.session_id, resp.harness, resp.profile
        );
        println!(
            "Project: {}  Branch: {}  Turns: {}",
            format_project_path(&resp.project_path),
            resp.git_branch,
            resp.turn_count
        );
        if !resp.title.is_empty() {
            println!("Title:   {}", resp.title);
        }
        println!("Resume:  {}", resp.resume_cmd);
        println!("------------------------------------------------------------");
        for t in &resp.turns {
            let tool = t
                .tool_name
                .as_deref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            println!(
                "\n[seq={} | {} | {}{}]",
                t.seq,
                format_date(&t.timestamp),
                t.role,
                tool
            );
            println!("{}", t.content);
        }
        if resp.more {
            println!(
                "\n... more turns available (pass --from-seq {})",
                resp.turns.last().map(|t| t.seq + 1).unwrap_or(0)
            );
        }
    }

    Ok(())
}

// ─── Read-Only SQL ──────────────────────────────────────────────────

fn strip_leading_sql_comments(sql: &str) -> &str {
    let mut s = sql.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, after)| after).trim_start();
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, after)| after).trim_start();
        } else {
            break;
        }
    }
    s
}

pub fn validate_readonly_sql(sql: &str) -> Result<String, String> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err("Empty SQL query".to_string());
    }
    if trimmed.len() > 16_384 {
        return Err("SQL query exceeds 16384 character limit".to_string());
    }
    let clean = strip_leading_sql_comments(trimmed);
    let upper = clean.to_ascii_uppercase();
    if !(upper.starts_with("SELECT ")
        || upper.starts_with("SELECT\n")
        || upper.starts_with("SELECT\t")
        || upper.starts_with("WITH ")
        || upper.starts_with("WITH\n")
        || upper.starts_with("WITH\t")
        || upper.starts_with("EXPLAIN "))
    {
        return Err("Only read-only SELECT, WITH, or EXPLAIN queries are allowed".to_string());
    }
    Ok(trimmed.to_string())
}

#[derive(Serialize)]
struct SqlResponse {
    columns: Vec<String>,
    rows: Vec<serde_json::Map<String, serde_json::Value>>,
    row_count: usize,
    more_rows: bool,
    truncated: bool,
}

fn sqlite_val_to_json(v: ValueRef<'_>) -> serde_json::Value {
    match v {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(i) => serde_json::Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        ValueRef::Text(bytes) => {
            serde_json::Value::String(String::from_utf8_lossy(bytes).into_owned())
        }
        ValueRef::Blob(bytes) => {
            serde_json::Value::String(format!("<blob {} bytes>", bytes.len()))
        }
    }
}

pub fn run_sql(args: SqlArgs) -> Result<(), String> {
    super::sync::maybe_auto_sync(args.db.as_deref(), args.no_sync);
    let db_path = args.db.unwrap_or_else(default_db_path);
    let sql = validate_readonly_sql(&args.sql)?;
    let conn = open_read(&db_path)?;

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("SQL prepare error: {e}"))?;
    let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();

    let mut rows_out: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();
    let mut more_rows = false;
    let mut approx_chars = 0usize;
    let mut truncated = false;

    let mut rows = stmt.query([]).map_err(|e| format!("SQL query error: {e}"))?;
    while let Some(row) = rows.next().map_err(|e| format!("SQL step error: {e}"))? {
        if rows_out.len() >= args.limit {
            more_rows = true;
            break;
        }
        let mut obj = serde_json::Map::with_capacity(columns.len());
        for (i, col) in columns.iter().enumerate() {
            let val = sqlite_val_to_json(row.get_ref(i).map_err(|e| e.to_string())?);
            approx_chars += col.len() + val.to_string().len() + 4;
            obj.insert(col.clone(), val);
        }
        if approx_chars > args.max_chars && !rows_out.is_empty() {
            truncated = true;
            more_rows = true;
            break;
        }
        rows_out.push(obj);
    }

    let resp = SqlResponse {
        row_count: rows_out.len(),
        columns,
        rows: rows_out,
        more_rows,
        truncated,
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            serde_json::to_string(&resp).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}

// ─── Stats ──────────────────────────────────────────────────────────

#[derive(Serialize)]
struct HarnessStat {
    harness: String,
    sessions: i64,
    subagents: i64,
    turns: i64,
}

#[derive(Serialize)]
struct RoleStat {
    role: String,
    turns: i64,
    content_bytes: i64,
    truncated_turns: i64,
}

#[derive(Serialize)]
struct StatsResponse {
    db_path: String,
    db_size_bytes: u64,
    fts_mode: String,
    tool_result_cap: String,
    total_sessions: i64,
    total_turns: i64,
    by_harness: Vec<HarnessStat>,
    by_role: Vec<RoleStat>,
}

pub fn run_stats(args: StatsArgs) -> Result<(), String> {
    let db_path = args.db.unwrap_or_else(default_db_path);
    let conn = open_read(&db_path)?;
    let db_size_bytes = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let fts_mode = read_fts_mode(&conn)?.as_str().to_string();
    let tool_result_cap: String = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'tool_result_cap'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "unknown".to_string());

    let total_sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap_or(0);
    let total_turns: i64 = conn
        .query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))
        .unwrap_or(0);

    let mut stmt = conn
        .prepare(
            "SELECT harness,
                    COUNT(*),
                    SUM(CASE WHEN is_subagent = 1 THEN 1 ELSE 0 END),
                    COALESCE(SUM(turn_count), 0)
             FROM sessions
             GROUP BY harness
             ORDER BY harness",
        )
        .map_err(|e| e.to_string())?;
    let by_harness: Vec<HarnessStat> = stmt
        .query_map([], |r| {
            Ok(HarnessStat {
                harness: r.get(0)?,
                sessions: r.get(1)?,
                subagents: r.get(2)?,
                turns: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    let mut stmt = conn
        .prepare(
            "SELECT role, COUNT(*), COALESCE(SUM(LENGTH(CAST(content AS BLOB))), 0),
                    SUM(CASE WHEN truncated = 1 THEN 1 ELSE 0 END)
             FROM turns
             GROUP BY role
             ORDER BY COUNT(*) DESC",
        )
        .map_err(|e| e.to_string())?;
    let by_role: Vec<RoleStat> = stmt
        .query_map([], |r| {
            Ok(RoleStat {
                role: r.get(0)?,
                turns: r.get(1)?,
                content_bytes: r.get(2)?,
                truncated_turns: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    let resp = StatsResponse {
        db_path: db_path.display().to_string(),
        db_size_bytes,
        fts_mode,
        tool_result_cap,
        total_sessions,
        total_turns,
        by_harness,
        by_role,
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&resp).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "DB: {} ({:.1} MB) | fts_mode={} | tool_result_cap={}",
            resp.db_path,
            resp.db_size_bytes as f64 / (1024.0 * 1024.0),
            resp.fts_mode,
            resp.tool_result_cap
        );
        println!(
            "Totals: {} sessions, {} turns",
            resp.total_sessions, resp.total_turns
        );
        println!("By harness:");
        for h in &resp.by_harness {
            println!(
                "  {:8} sessions={:<6} (subagents={:<6}) turns={}",
                h.harness, h.sessions, h.subagents, h.turns
            );
        }
        println!("By role:");
        for r in &resp.by_role {
            println!(
                "  {:12} turns={:<8} size={:>7.1} MB  truncated={}",
                r.role,
                r.turns,
                r.content_bytes as f64 / (1024.0 * 1024.0),
                r.truncated_turns
            );
        }
    }

    Ok(())
}
