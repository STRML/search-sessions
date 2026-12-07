# search-sessions

<p align="center">
  <img src="assets/header.png" alt="search-sessions" width="600">
</p>

[![CI](https://github.com/STRML/search-sessions/actions/workflows/ci.yml/badge.svg)](https://github.com/STRML/search-sessions/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

search-sessions is a long-term memory for coding agents. It syncs every Claude Code, Codex, OMP, and agy session on your machine into one local SQLite database with an FTS5 full-text index, so you or your agent can find a past decision and read the turns around it.

It started as a fork of [sinzin91/search-sessions](https://github.com/sinzin91/search-sessions), a no-index search over Claude Code history. That mode still exists (see [Legacy search](#legacy-search-no-index)).

```
 ~/.claude*   ~/.codex*   ~/.omp   ~/.gemini/antigravity-cli   ~/.agy-*
      │            │          │                 │                  │
      └────────────┴────┬─────┴─────────────────┴──────────────────┘
                      sync
                        │
              sessions.sqlite (FTS5)
                        │
         list · fts · read · sql · stats · prune
```

## Quick start

Install from this fork (the binary is `search-sessions`):

```bash
cargo install --git https://github.com/STRML/search-sessions --locked
```

Run the first sync. It walks every harness it finds and builds the index:

```
$ search-sessions sync
Synced 5 files (0 unchanged, 0 noise-skipped, 0 errors, +11 turns) in 0.01s -> demo.sqlite (0.1 MB, fts_mode=weighted, cap=16384)
```

Search it. Each hit shows the harness, the role, the project, and the session ID:

```
$ search-sessions fts "eviction"
FTS (weighted) "eviction": 2 hits
  [ 1] [codex|user] 2026-11-21 12:00 — /Users/demo/render-service (codex:0b9e7d52-5a41-4c0e-8f7a-93c1d2e4a6b8 seq=0 bm25=-3.5)
       Pick a cache [eviction] policy for the thumbnail renderer
  [ 2] [omp|assistant] 2026-11-23 10:00 — /Users/demo/render-service (omp:c4d8e2f1 seq=1 bm25=-3.2) | Thumbnail cache review
       The [eviction] pass and the insert path both take the map lock, so no race there. The size counter is updated outside it.
```

Read a hit by its session ID. `--from-seq` starts the window at a turn number:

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

The output above comes from a small synthetic corpus, not real sessions. `read` takes the full `<harness>:<id>` ID, the bare native ID, or a unique prefix of the full form.

You can skip the manual sync after the first run. `list`, `fts`, `read`, and `sql` refresh a stale index themselves (see [Auto-sync](#auto-sync)).

## Harnesses and paths

Discovery runs against your home directory. A harness with no matching directory is skipped.

| Harness | `--harness` | Indexed paths |
|---|---|---|
| Claude Code | `claude` | `projects/**/*.jsonl` under every `~/.claude*` directory that has a `projects/` folder, so extra profiles like `~/.claude-work` are included |
| Codex | `codex` | `sessions/` and `archived_sessions/` under every `~/.codex*` directory |
| OMP | `omp` | `~/.omp/agent/sessions` and `~/.omp/profiles/<name>/agent/sessions` |
| agy | `agy` | `brain/<conversation>/.system_generated/logs/transcript_full.jsonl` (or `transcript.jsonl` when the full log is missing) under `~/.gemini/antigravity-cli` and under each isolated `~/.agy-<name>/.gemini/antigravity-cli` home |

Session IDs are `<harness>:<native id>`. An isolated agy profile adds its name: `agy:demo:<id>`. If a default-profile agy conversation collides with an isolated profile's legacy `agy:<id>` entry, it uses `agy:.default:<id>`.

`sync` also drops noise instead of indexing it: skill and hook boilerplate, system reminders, and automated review sessions. Subagent sessions are indexed but hidden from `list` and `fts` unless you pass `--include-subagents`.

## Subcommands

| Command | What it does |
|---|---|
| `sync` | Incrementally index new and changed session files. `--harness` limits it, `--since-days N` limits discovery by file age, `--rebuild` starts the database over, `--json` prints a summary. |
| `list` | List indexed sessions, newest first. Filters: `--harness`, `--project`, `--since`, `--until`, `--date`, `--include-subagents`. Pages with `--cursor` and `--limit` (default 50). |
| `fts` | Full-text search over turns, ranked by BM25. Takes an FTS5 query (phrases, `AND`, `OR`, `NOT`, `prefix*`). Filters: `--harness`, `--project`, `--role`, `--session`, `--since`, `--until`, `--date`. Returns 15 hits by default, one per session; `--per-session 0` removes the cap. |
| `read` | Print a window of turns from one session, as indexed (system reminders stripped, long tool content capped). `--from-seq`, `--to-seq`, `--role`, `--limit` (60 turns), `--max-chars` (32768). |
| `sql` | Run one read-only `SELECT` or `WITH` query over the `sessions` and `turns` tables. `--limit` (100 rows), `--max-chars`. |
| `stats` | Show session and turn counts by harness and role. `--detailed` scans content for exact sizes and truncation counts. |
| `prune` | Remove boilerplate and noise that an older sync already indexed. `--dry-run` reports without changing anything. |

Every subcommand accepts `--json` and `--db <path>`. `list`, `fts`, `read`, and `sql` also accept `--no-sync`. Date filters take `today`, `7 days ago`, or `2026-11-01`.

`sql` is the escape hatch for questions the other commands don't cover:

```
$ search-sessions sql "SELECT harness, profile, COUNT(*) AS sessions FROM sessions GROUP BY harness, profile"
{"columns":["harness","profile","sessions"],"rows":[{"harness":"agy","profile":".agy-demo","sessions":1},{"harness":"agy","profile":"antigravity-cli","sessions":1},{"harness":"claude","profile":".claude","sessions":1},{"harness":"codex","profile":".codex","sessions":1},{"harness":"omp","profile":".omp","sessions":1}],"row_count":5,"more_rows":false,"truncated":false}
```

### FTS modes

`sync --fts-mode` picks the index layout when the database is created. All three use the `porter unicode61` tokenizer.

| Mode | Indexes | Ranking |
|---|---|---|
| `weighted` (default) | Three columns: `prose` (user and assistant turns), `tool` (tool calls and results), `thinking` | BM25 with column weights 10, 2, 1, so conversation outranks command output. Override with three numbers, `fts --weights 10,2,1`. Target one column with `prose:term`, `tool:term`, or `thinking:term`. |
| `prose` | One column: user, assistant, and tool_use turns | Plain BM25 |
| `flat` | One column: every non-system turn | Plain BM25 |

An existing database keeps its mode. Switching modes means `sync --rebuild --fts-mode <mode>`; a plain `sync` with a different mode errors out. Tool calls and results are cut at 16384 bytes per turn by default (`--tool-result-cap`, `0` for no cap). The cap applies when a file is indexed, so changing it takes `sync --rebuild --fts-mode <mode> --tool-result-cap <n>` (a rebuild without `--fts-mode` creates a `weighted` index).

## Auto-sync

Reads sync themselves, so an agent never has to remember to run `sync`. Before `list`, `fts`, `read`, or `sql` runs, search-sessions checks when the default index last synced. If that was more than 5 minutes ago, or the index doesn't exist yet, it runs an incremental sync first. Unchanged files are skipped.

- `--no-sync` skips the check for one call.
- `SEARCH_SESSIONS_SYNC_TTL=<seconds>` changes the 300-second window. `0` turns auto-sync off.
- Passing `--db` also skips it. A custom database only changes when you run `sync --db <path>` yourself.
- `stats` and `prune` never auto-sync.
- A lock file next to the database keeps parallel agents from starting several syncs at once. A call that loses the race searches the existing index.

## Index location

The default database is `search-sessions/sessions.sqlite` in your platform cache directory: `~/Library/Caches` on macOS, `~/.cache` on Linux. `--db <path>` points any subcommand at another file.

The index stores your session text, including code, file paths, and tool output. It is a plain SQLite file on your disk, so treat it like the transcripts it came from. Delete the file, or run `sync --rebuild`, to start clean.

## Memory hook

`search-sessions hook <claude|codex|agy>` reads a harness hook payload on stdin and prints that harness's context-injection JSON, or nothing. It always exits 0 within 1.5 s.

| Event | Claude Code | Codex | agy | Injects |
|---|---|---|---|---|
| Session start | `SessionStart` | `SessionStart` | `SessionStart` | up to 5 recent sessions from the same git repo |
| Prompt with a recall cue ("last time", "did we", "we decided", ...) | `UserPromptSubmit` | `UserPromptSubmit` | `PreInvocation` | up to 3 sessions matching the prompt, same repo first |

Output is pointers only, one line per session: date, harness, title and id. The agent opens one with `search-sessions read <id>`. A title that looks like it holds a credential is withheld whole. Two sessions belong to the same repo when their directories share a git common dir, so the main checkout and its linked worktrees see each other's history.

Claude Code (`~/.claude/settings.json`):

```json
"hooks": {
  "SessionStart": [{"hooks": [{"type": "command", "command": "search-sessions hook claude", "timeout": 5}]}],
  "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "search-sessions hook claude", "timeout": 5}]}]
}
```

Codex takes the same shape in `~/.codex/hooks.json` with `search-sessions hook codex`. agy takes a hook group in `~/.gemini/config/hooks.json` with `SessionStart` and `PreInvocation` handlers running `search-sessions hook agy`.

## Using it from an agent

Give your agent a recall skill: a short instruction file that says when a question is about past work ("did we try X", "why did we pick Y"), run `search-sessions fts` first, then `search-sessions read` on the best hit, and answer from the turns it read instead of from memory. A minimal version:

```markdown
When asked about earlier work, decisions, or errors:
1. Run `search-sessions fts "<distinctive terms>" --json`.
2. Run `search-sessions read <session_id> --from-seq <seq>` on the best hit.
3. Quote what you read. If nothing matches, say so.
```

`--json` gives the agent stable fields (`session_id`, `seq`, `role`, `snippet`) to chain on. Add `--verbose` to include the `resume_cmd` for each hit. [docs/claude-code-skill.md](docs/claude-code-skill.md) covers wiring the legacy search in as a Claude Code slash command.

## Legacy search (no index)

`search-sessions "query"` without a subcommand is the original upstream mode. It reads Claude Code files directly. There is no database and nothing to sync, which makes it the right choice for a one-off search on a machine you haven't indexed.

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
| (none) | Index search: scores the metadata in Claude Code's `sessions-index.json` files (summary, first prompt, branch, project path). |
| `--deep` | Search message content. Uses `rg` when it is on your PATH and a slower pure-Rust scan when it is not. |
| `--openclaw` | Search OpenClaw sessions in `~/.openclaw/agents/<agent>/sessions`. `--agent` picks the agent (default `main`). See [docs/openclaw.md](docs/openclaw.md). |
| `--obsidian <dir>` | Search the markdown files in an Obsidian vault. |
| `--project`, `--since`, `--until`, `--date`, `--limit` | Filters; `--limit` defaults to 20. |

Legacy search never sees Codex, OMP, or agy sessions. Those need the index.

## More docs

- [Installation](docs/install.md), including building from source
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)
- [Changelog](CHANGELOG.md)

## License

MIT
