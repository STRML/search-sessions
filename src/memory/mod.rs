pub mod db;
pub mod hook;
pub mod parsers;
pub mod speed;
pub mod sync;

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Codex,
    Agy,
    Omp,
}

impl Harness {
    pub fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Agy => "agy",
            Harness::Omp => "omp",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            "agy" => Some(Harness::Agy),
            "omp" => Some(Harness::Omp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FtsMode {
    /// Single unweighted turns_fts(content) column over all non-system turns
    Flat,
    /// Single turns_fts(content) column indexing only user, assistant, and tool_use turns
    Prose,
    /// Multi-column external-content FTS5 view (prose, tool, thinking) with weighted bm25()
    Weighted,
}

impl FtsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FtsMode::Flat => "flat",
            FtsMode::Prose => "prose",
            FtsMode::Weighted => "weighted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "flat" => Some(FtsMode::Flat),
            "prose" => Some(FtsMode::Prose),
            "weighted" => Some(FtsMode::Weighted),
            _ => None,
        }
    }
}

pub fn default_db_path() -> PathBuf {
    dirs::cache_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".cache")))
        .expect("Cannot determine cache/home directory")
        .join("search-sessions")
        .join("sessions.sqlite")
}

#[derive(Subcommand, Debug)]
pub enum MemoryCommand {
    /// Inject related past-session context into an agent prompt hook
    Hook(HookArgs),
    /// Incrementally sync Claude Code, OMP, Codex, and agy sessions into the SQLite FTS5 index
    Sync(SyncArgs),
    /// List indexed sessions (mirrors Hatchery sessions_list)
    List(ListArgs),
    /// Full-text search across indexed sessions using SQLite FTS5 (mirrors Hatchery sessions_search)
    Fts(FtsArgs),
    /// Read a verbatim turn window from a session (mirrors Hatchery sessions_read)
    Read(ReadArgs),
    /// Run a read-only SQLite SELECT/WITH query over sessions and turns (mirrors Hatchery sessions_query)
    Sql(SqlArgs),
    /// Show index statistics (counts, sizes, FTS mode)
    Stats(StatsArgs),
    /// Show a terminal dashboard of model decode speed (tok/s) and TTFT across harnesses
    Speed(SpeedArgs),
    /// Prune already-indexed skill/hook/heartbeat boilerplate and noise sessions in-place
    Prune(PruneArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HookHarness {
    Claude,
    Codex,
    Agy,
}

#[derive(Args, Debug)]
pub struct HookArgs {
    /// Hook target: the harness whose payload arrives on stdin
    #[arg(value_enum)]
    pub harness: HookHarness,

    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    #[arg(long, hide = true)]
    pub budget_ms: Option<u64>,
}

#[derive(Args, Debug)]
pub struct SyncArgs {
    /// SQLite database path (default: search-sessions/sessions.sqlite in the platform cache dir, ~/Library/Caches on macOS, ~/.cache on Linux)
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Limit sync to specific harness(es) (default: claude, omp, codex, agy)
    #[arg(long, value_enum)]
    pub harness: Vec<Harness>,

    /// FTS5 indexing layout
    #[arg(long, value_enum, default_value_t = FtsMode::Weighted)]
    pub fts_mode: FtsMode,

    /// Maximum bytes stored per tool_result turn (0 = unlimited)
    #[arg(long, default_value_t = 16384)]
    pub tool_result_cap: usize,

    /// Only discover session files modified within the last N days
    #[arg(long)]
    pub since_days: Option<u64>,

    /// Read explicit TSV file list (<harness>\t<profile>\t<path>) instead of auto-discovery
    #[arg(long)]
    pub file_list: Option<PathBuf>,

    /// Drop and rebuild the SQLite database from scratch
    #[arg(long)]
    pub rebuild: bool,

    /// Output JSON summary
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Filter by harness
    #[arg(long, value_enum)]
    pub harness: Option<Harness>,

    /// Filter to sessions whose project_path contains this substring
    #[arg(long)]
    pub project: Option<String>,

    /// Filter sessions updated on/after this date (e.g. "today", "7 days ago", "2026-11-01")
    #[arg(long)]
    pub since: Option<String>,

    /// Filter sessions updated before this date
    #[arg(long)]
    pub until: Option<String>,

    /// Shorthand for a single day
    #[arg(long)]
    pub date: Option<String>,

    /// Include subagent sessions in list output
    #[arg(long)]
    pub include_subagents: bool,

    /// Pagination offset
    #[arg(long, default_value_t = 0)]
    pub cursor: usize,

    /// Maximum sessions to return
    #[arg(long, default_value_t = 50)]
    pub limit: usize,

    /// Skip automatic incremental sync when index is stale
    #[arg(long)]
    pub no_sync: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct FtsArgs {
    /// SQLite FTS5 MATCH query (supports phrases, AND, OR, NOT, prefix*, and prose:/tool:/thinking: in weighted mode)
    #[arg(required = true)]
    pub query: Vec<String>,

    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Filter by harness
    #[arg(long, value_enum)]
    pub harness: Option<Harness>,

    /// Filter by project_path substring
    #[arg(long)]
    pub project: Option<String>,

    /// Filter by turn role (user, assistant, tool_use, tool_result, thinking, system)
    #[arg(long)]
    pub role: Option<String>,

    /// Restrict search to specific session ID(s)
    #[arg(long)]
    pub session: Vec<String>,

    /// Filter turns/sessions on/after this date
    #[arg(long)]
    pub since: Option<String>,

    /// Filter turns/sessions before this date
    #[arg(long)]
    pub until: Option<String>,

    /// Shorthand for a single day
    #[arg(long)]
    pub date: Option<String>,

    /// Include subagent sessions in search results (hidden by default, matching `list`)
    #[arg(long)]
    pub include_subagents: bool,

    /// Deprecated no-op (subagents are now excluded by default; use --include-subagents to include)
    #[arg(long, hide = true)]
    pub no_subagents: bool,

    /// Optional BM25 column weights for weighted mode: prose,tool,thinking (default: 10.0,2.0,1.0)
    #[arg(long)]
    pub weights: Option<String>,

    /// Maximum hits to return
    #[arg(long, default_value_t = 15)]
    pub limit: usize,

    /// Maximum hits returned per session (0 = unlimited; ignored when --session is passed)
    #[arg(long, default_value_t = 1)]
    pub per_session: usize,

    /// Disable low-signal tool_result/thinking tail cutoff when prose hits exist
    #[arg(long)]
    pub all: bool,

    /// Include extra fields such as resume_cmd in JSON output
    #[arg(long)]
    pub verbose: bool,

    /// Maximum tokens per FTS5 snippet
    #[arg(long, default_value_t = 32)]
    pub snippet_tokens: usize,

    /// Skip automatic incremental sync when index is stale
    #[arg(long)]
    pub no_sync: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct ReadArgs {
    /// Session ID (full "<harness>:<id>" or bare native ID / unique prefix)
    pub session_id: String,

    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Starting 0-based turn sequence number (inclusive)
    #[arg(long, default_value_t = 0)]
    pub from_seq: i64,

    /// Ending 0-based turn sequence number (inclusive)
    #[arg(long)]
    pub to_seq: Option<i64>,

    /// Filter to specific turn role
    #[arg(long)]
    pub role: Option<String>,

    /// Maximum turns to return
    #[arg(long, default_value_t = 60)]
    pub limit: usize,

    /// Total character budget across returned turns
    #[arg(long, default_value_t = 32768)]
    pub max_chars: usize,

    /// Skip automatic incremental sync when index is stale
    #[arg(long)]
    pub no_sync: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct SqlArgs {
    /// Read-only SELECT or WITH SQLite query against sessions, turns, and turns_fts
    pub sql: String,

    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Maximum rows to return
    #[arg(long, default_value_t = 100)]
    pub limit: usize,

    /// Maximum serialized characters to return
    #[arg(long, default_value_t = 32768)]
    pub max_chars: usize,

    /// Skip automatic incremental sync when index is stale
    #[arg(long)]
    pub no_sync: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct StatsArgs {
    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Scan full turn content for exact byte sizes and truncation counts (slower on multi-GB DBs)
    #[arg(long)]
    pub detailed: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SpeedSort {
    Decode,
    Model,
    Steps,
    Ttft,
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

#[derive(Args, Debug)]
pub struct SpeedArgs {
    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Filter by harness (can be repeated, e.g. --harness agy --harness claude)
    #[arg(long, value_enum)]
    pub harness: Vec<Harness>,

    /// Filter models matching this case-insensitive substring
    #[arg(long)]
    pub model: Option<String>,

    /// Start of window (e.g. "14d", "30d", "7 days ago", "2026-12-01", "all") [default: 14d]
    #[arg(long)]
    pub since: Option<String>,

    /// End of window (exclusive, e.g. "today", "2026-12-08")
    #[arg(long)]
    pub until: Option<String>,

    /// Show day-by-day breakdown table (auto-enabled when --model matches 1 model)
    #[arg(long)]
    pub daily: bool,

    /// Sort order for the leaderboard
    #[arg(long, value_enum, default_value_t = SpeedSort::Decode)]
    pub sort: SpeedSort,

    /// Minimum measured steps required to display a model in the leaderboard
    #[arg(long, default_value_t = 5)]
    pub min_steps: usize,

    /// Color output mode
    #[arg(long, value_enum, default_value_t = ColorMode::Auto)]
    pub color: ColorMode,

    /// Skip incremental telemetry scan before rendering
    #[arg(long)]
    pub no_sync: bool,

    /// Output structured JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct PruneArgs {
    /// SQLite database path
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Report how many sessions/turns would be pruned without modifying the database
    #[arg(long)]
    pub dry_run: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

pub fn dispatch(cmd: MemoryCommand) -> Result<(), String> {
    match cmd {
        MemoryCommand::Hook(args) => {
            hook::run(args);
            Ok(())
        }
        MemoryCommand::Sync(args) => sync::run_sync(args),
        MemoryCommand::List(args) => db::run_list(args),
        MemoryCommand::Fts(args) => db::run_fts(args),
        MemoryCommand::Read(args) => db::run_read(args),
        MemoryCommand::Sql(args) => db::run_sql(args),
        MemoryCommand::Stats(args) => db::run_stats(args),
        MemoryCommand::Speed(args) => speed::run_speed(args),
        MemoryCommand::Prune(args) => db::run_prune(args),
    }
}
