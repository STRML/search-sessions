# search-sessions

<p align="center">
  <img src="assets/header.png" alt="search-sessions" width="600">
</p>

<p align="center">
  <a href="https://github.com/STRML/search-sessions/actions/workflows/ci.yml"><img src="https://github.com/STRML/search-sessions/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/Rust-SQLite%20%2B%20FTS5-orange.svg" alt="Rust + SQLite FTS5">
</p>

Long-term memory and speed telemetry for coding agents. `search-sessions` indexes every Claude Code, Codex, OMP, and agy transcript on your machine into one local SQLite FTS5 database, injects past-session pointers from harness hooks, and plots per-model decode speed (`tok/s`) and TTFT right in your terminal.

Started as a fork of [sinzin91/search-sessions](https://github.com/sinzin91/search-sessions), a no-index search over Claude Code history. That mode still works (see [Legacy search](#legacy-search-no-index)).

```
 ~/.claude*   ~/.codex*   ~/.omp   ~/.gemini/antigravity-cli   ~/.agy-*
      │            │          │                 │                  │
      └────────────┴────┬─────┴─────────────────┴──────────────────┘
                        ▼
               sessions.sqlite (WAL + FTS5 + model_samples)
                        │
        ┌───────────────┼───────────────────────┐
        ▼               ▼                       ▼
  recall CLI       prompt hook           speed dashboard
  list · fts ·     hook claude|          search-sessions speed
  read · sql       codex|agy             (tok/s · TTFT · sparklines)
```

## Model speed dashboard

Run `search-sessions speed` to compare real decode speed, TTFT, and 14-day trends across every model and harness you actually use:

<p align="center">
  <img src="assets/speed-dashboard.jpg" alt="search-sessions speed terminal dashboard showing per-model tok/s bars, deltas, TTFT, and 14-day sparklines across agy, claude, omp, and codex" width="820">
</p>

What it measures:

| Harness | Timing source | Method |
|---|---|---|
| OMP | Exact `duration` and `ttft` logged on each assistant message | Direct `output / (duration - ttft)` |
| agy | `PLANNER_RESPONSE.created_at` to final tool-call `GENERIC.created_at` | Outlier-trimmed OLS slope (`dt = TTFT + out / rate`) |
| Claude Code | Preceding `user` timestamp to final block timestamp per `requestId` | Outlier-trimmed OLS slope |
| Codex | User/tool-output timestamp to `token_usage_record` (with `token_count` fallback) | Outlier-trimmed OLS slope |

Telemetry syncs incrementally into `model_samples` and `speed_watermarks` inside `sessions.sqlite` (4,294 files / 151k steps scan in ~3.7 s cold in release mode; subsequent runs read cached watermarks in milliseconds).

```bash
search-sessions speed                        # 14-day leaderboard across all harnesses
search-sessions speed --model neon --daily   # day-by-day breakdown + TTFT by context size
search-sessions speed --harness claude --since 30d
search-sessions speed --sort ttft --json     # structured JSON for scripts or menubar widgets
```

Flags: `--since <14d|30d|all|date>`, `--until <date>`, `--harness <claude|codex|agy|omp>` (repeatable), `--model <substr>`, `--daily`, `--sort <decode|model|steps|ttft|recent>`, `--min-steps <n>`, `--color <auto|always|never>`, `--no-sync`, `--json`.

## Quick start

Install from this fork (the binary is `search-sessions`):

```bash
cargo install --git https://github.com/STRML/search-sessions --locked
```

Run the first sync. It walks every harness it finds and builds the FTS5 index:

```
$ search-sessions sync
Synced 5 files (0 unchanged, 0 noise-skipped, 0 errors, +11 turns) in 0.01s -> demo.sqlite (0.1 MB, fts_mode=weighted, cap=16384)
```

Search across all harnesses at once. Each hit prints the harness, role, project, and session ID:

```
$ search-sessions fts "eviction"
FTS (weighted) "eviction": 2 hits
  [ 1] [codex|user] 2026-11-21 12:00 — /Users/demo/render-service (codex:0b9e7d52-5a41-4c0e-8f7a-93c1d2e4a6b8 seq=0 bm25=-3.5)
       Pick a cache [eviction] policy for the thumbnail renderer
  [ 2] [omp|assistant] 2026-11-23 10:00 — /Users/demo/render-service (omp:c4d8e2f1 seq=1 bm25=-3.2) | Thumbnail cache review
       The [eviction] pass and the insert path both take the map lock, so no race there. The size counter is updated outside it.
```

Read a hit verbatim by session ID (`--from-seq` starts the window at any turn):

```
$ search-sessions read codex:0b9e7d52-5a41-4c0e-8f7a-93c1d2e4a6b8
Session: codex:0b9e7d52-5a41-4c0e-8f7a-93c1d2e4a6b8 [codex / .codex]
Project: /Users/demo/render-service  Branch: feat/cache  Turns: 2
Resume:  cd '/Users/demo/render-service' && codex resume '0b9e7d52-5a41-4c0e-8f7a-93c1d2e4a6b8'
------------------------------------------------------------

[seq=0 | 2026-11-21 12:00 | user]
Pick a cache eviction policy for the thumbnail renderer

[seq=1 | 2026-11-21 12:00 | assistant]
Use LRU with a byte budget. Eviction by entry count lets a few large thumbnails crowd out the rest.
```

The output above comes from a synthetic corpus, not real sessions. `read` takes the full `<harness>:<id>` ID, the bare native ID, or a unique prefix of the full form.

After the first run you can skip manual `sync`. `list`, `fts`, `read`, and `sql` refresh a stale index automatically (see [Auto-sync](#auto-sync)).

## Harnesses and paths

Discovery runs against your home directory. Missing directories are skipped.

| Harness | `--harness` | Indexed paths |
|---|---|---|
| Claude Code | `claude` | `projects/**/*.jsonl` under every `~/.claude*` directory that has a `projects/` folder, so extra profiles like `~/.claude-work` are included |
| Codex | `codex` | `sessions/` and `archived_sessions/` under every `~/.codex*` directory |
| OMP | `omp` | `~/.omp/agent/sessions` and `~/.omp/profiles/<name>/agent/sessions` |
| agy | `agy` | `brain/<conversation>/.system_generated/logs/transcript_full.jsonl` (or `transcript.jsonl` when the full log is missing; `speed` prefers compact `transcript.jsonl`) under `~/.gemini/antigravity-cli` and each isolated `~/.agy-<name>/.gemini/antigravity-cli` home |

Session IDs use `<harness>:<native id>`. An isolated agy profile adds its name: `agy:demo:<id>`. If a default-profile agy conversation collides with an isolated profile's legacy `agy:<id>` entry, it uses `agy:.default:<id>`.

`sync` skips noise instead of indexing it: skill and hook boilerplate, system reminders, and automated review sessions. Subagent sessions are indexed but hidden from `list` and `fts` unless you pass `--include-subagents`.

## Subcommands

| Command | What it does |
|---|---|
| `sync` | Incrementally index new and changed session files. `--harness` limits scope, `--since-days N` limits discovery by file age, `--rebuild` starts fresh, `--json` prints a summary. |
| `list` | List indexed sessions, newest first. Filters: `--harness`, `--project`, `--since`, `--until`, `--date`, `--include-subagents`. Pages with `--cursor` and `--limit` (default 50). |
| `fts` | Full-text search over turns, ranked by BM25. Accepts FTS5 queries (phrases, `AND`, `OR`, `NOT`, `prefix*`). Filters: `--harness`, `--project`, `--role`, `--session`, `--since`, `--until`, `--date`. Defaults to 15 hits, 1 per session (`--per-session 0` removes the cap). |
| `read` | Print a verbatim turn window from one session (system reminders stripped, long tool output capped). `--from-seq`, `--to-seq`, `--role`, `--limit` (60 turns), `--max-chars` (32768). |
| `sql` | Run one read-only `SELECT` or `WITH` query over `sessions`, `turns`, and `model_samples`. `--limit` (100 rows), `--max-chars`. |
| `speed` | Terminal dashboard of per-model decode speed (`tok/s`), TTFT, deltas vs prior days, and aligned sparklines across all four harnesses. Supports `--daily`, `--model`, `--harness`, `--since`, `--sort`, `--color`, `--no-sync`, and `--json`. |
| `stats` | Show session and turn counts by harness and role. `--detailed` scans content for exact sizes and truncation counts. |
| `prune` | Remove boilerplate and noise that an older sync already indexed. `--dry-run` reports without changing the database. |
| `hook` | Inject past-session pointers from a harness hook payload on stdin (`hook claude\|codex\|agy`). |

Every query subcommand accepts `--json` and `--db <path>`. `list`, `fts`, `read`, `sql`, and `speed` also accept `--no-sync`. Date filters take `today`, `7 days ago`, `14d` (`speed`), or `2026-11-01`.

`sql` is the escape hatch for questions the other commands do not cover:

```
$ search-sessions sql "SELECT harness, profile, COUNT(*) AS sessions FROM sessions GROUP BY harness, profile"
{"columns":["harness","profile","sessions"],"rows":[{"harness":"agy","profile":".agy-demo","sessions":1},{"harness":"agy","profile":"antigravity-cli","sessions":1},{"harness":"claude","profile":".claude","sessions":1},{"harness":"codex","profile":".codex","sessions":1},{"harness":"omp","profile":".omp","sessions":1}],"row_count":5,"more_rows":false,"truncated":false}
```

### FTS modes

`sync --fts-mode` picks the index layout when the database is created. All three use the `porter unicode61` tokenizer.

| Mode | Indexes | Ranking |
|---|---|---|
| `weighted` (default) | Three columns: `prose` (user and assistant turns), `tool` (tool calls and results), `thinking` | BM25 with column weights 10, 2, 1, so conversation outranks command output. Override with `fts --weights 10,2,1`. Target one column with `prose:term`, `tool:term`, or `thinking:term`. |
| `prose` | One column: user, assistant, and tool_use turns | Plain BM25 |
| `flat` | One column: every non-system turn | Plain BM25 |

An existing database keeps its mode. Switching modes requires `sync --rebuild --fts-mode <mode>`; running plain `sync` with a different mode errors out. Tool calls and results are capped at 16384 bytes per turn by default (`--tool-result-cap`, `0` for no cap). Changing the cap takes `sync --rebuild --fts-mode <mode> --tool-result-cap <n>` (a rebuild without `--fts-mode` creates a `weighted` index).

## Auto-sync

Reads sync themselves so an agent never has to remember to run `sync`. Before `list`, `fts`, `read`, or `sql` runs, `search-sessions` checks when the default index last synced. If that was more than 5 minutes ago, or the index does not exist yet, it runs an incremental sync first and skips unchanged files.

- `--no-sync` skips the check for one call.
- `SEARCH_SESSIONS_SYNC_TTL=<seconds>` changes the 300-second window. `0` turns auto-sync off.
- Passing `--db` skips auto-sync on `list`/`fts`/`read`/`sql` (custom databases only update when you run `sync --db <path>` or `speed --db <path>`).
- `speed` maintains its own `speed_watermarks` table and parses only newly modified files in the requested window, so it never forces an FTS rebuild or slows down `hook`.
- `stats` and `prune` never auto-sync.
- A lock file next to the database prevents parallel agents from running concurrent syncs. A call that loses the race searches the existing index.

## Index location

The default database is `search-sessions/sessions.sqlite` in your platform cache directory: `~/Library/Caches` on macOS, `~/.cache` on Linux. `--db <path>` points any subcommand at another file.

The index stores your session text, including code, file paths, and tool output. It is a plain SQLite file on your disk, so treat it like the transcripts it came from. Delete the file, or run `sync --rebuild`, to start clean.

## Memory hook

`search-sessions hook <claude|codex|agy>` reads a harness hook payload on stdin and prints that harness's context-injection JSON, or nothing. It exits 0 within 1.5 s.

| Event | Claude Code | Codex | agy | Injects |
|---|---|---|---|---|
| Session start | `SessionStart` | `SessionStart` | `SessionStart` | up to 5 recent sessions from the same git repo |
| Prompt with a recall cue ("last time", "did we", "we decided", ...) | `UserPromptSubmit` | `UserPromptSubmit` | `PreInvocation` | up to 3 sessions matching the prompt, same repo first |

Output is pointers only, one line per session: date, harness, title, and ID. The agent opens one with `search-sessions read <id>`. A title that looks like it holds a credential is withheld whole. Two sessions belong to the same repo when their directories share a git common dir, so the main checkout and linked worktrees share history.

Claude Code (`~/.claude/settings.json`):

```json
"hooks": {
  "SessionStart": [{"hooks": [{"type": "command", "command": "search-sessions hook claude", "timeout": 5}]}],
  "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "search-sessions hook claude", "timeout": 5}]}]
}
```

Codex takes the same shape in `~/.codex/hooks.json` with `search-sessions hook codex`. agy takes a hook group in `~/.gemini/config/hooks.json` with `SessionStart` and `PreInvocation` handlers running `search-sessions hook agy`.

## Using it from an agent

Give your agent a recall skill: a short instruction file saying that when a question is about past work ("did we try X", "why did we pick Y"), run `search-sessions fts` first, then `search-sessions read` on the best hit, and answer from the turns it read.

```markdown
When asked about earlier work, decisions, or errors:
1. Run `search-sessions fts "<distinctive terms>" --json`.
2. Run `search-sessions read <session_id> --from-seq <seq>` on the best hit.
3. Quote what you read. If nothing matches, say so.
```

`--json` returns stable fields (`session_id`, `seq`, `role`, `snippet`) to chain on. Add `--verbose` to include `resume_cmd` for each hit. [docs/claude-code-skill.md](docs/claude-code-skill.md) covers wiring the legacy search in as a Claude Code slash command.

## Legacy search (no index)

`search-sessions "query"` without a subcommand is the original upstream mode. It reads Claude Code files directly with no database and nothing to sync, which works well for a one-off search on an unindexed machine.

```
$ search-sessions "WAL mode" --deep
============================================================
  DEEP SEARCH (CLAUDE CODE): "WAL mode"
  1 matches found
============================================================

  [1] [ASST] (no summary)
      Project:  /Users/demo/billing-api
      Date:     2026-11-20 10:00
      Snippet:  Two writers share one connection. Enable WAL mode and set busy_timeout=5000 on the export worker.
      Session:  6f1c2a90-3b7d-4e55-9a1e-0d2c8b7a4e11
      Resume:   cd '/Users/demo/billing-api' && claude -r '6f1c2a90-3b7d-4e55-9a1e-0d2c8b7a4e11'

============================================================
```

| Flag | Effect |
|---|---|
| (none) | Index search: scores metadata in Claude Code's `sessions-index.json` files (summary, first prompt, branch, project path). |
| `--deep` | Search message content. Uses `rg` when on `PATH` and a slower pure-Rust scan when not. |
| `--openclaw` | Search OpenClaw sessions in `~/.openclaw/agents/<agent>/sessions`. `--agent` picks the agent (default `main`). See [docs/openclaw.md](docs/openclaw.md). |
| `--obsidian <dir>` | Search markdown files in an Obsidian vault. |
| `--project`, `--since`, `--until`, `--date`, `--limit` | Filters (`--limit` defaults to 20). |

Legacy search never sees Codex, OMP, or agy sessions. Those require the index.

## More docs

- [Installation](docs/install.md), including building from source
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)
- [Changelog](CHANGELOG.md)

## License

MIT
