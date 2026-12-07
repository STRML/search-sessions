> Generated: 2026-12-07 | Base commit: b5cef8a | Token-lean codemap

`search-sessions` is a Rust CLI; `src/main.rs` routes general search and the
`memory` module implements sync, FTS, read, and hook commands.

## Commands

| Task | Command |
|---|---|
| Build | `cargo build` |
| Tests | `cargo test` |
| Run CLI | `cargo run -- <args>` |

## Where to Edit

| Task / Symptom | Start Here | Subsystem Map |
|---|---|---|
| Hook lifecycle and prompt recall | `src/memory/hook.rs` | `memory-hook.md` |
| SQLite schema and FTS queries | `src/memory/db.rs` | `memory.md` |
| Session ingestion and parsers | `src/memory/parsers.rs` | `memory.md` |
| Sync orchestration | `src/memory/sync.rs` | `memory.md` |
| CLI dispatch | `src/main.rs`, `src/memory/mod.rs` | `memory.md` |
| End-to-end memory tests | `tests/memory_tests.rs` | `memory-hook.md` |

## Codemaps Index

| File | Lines / KB | Read when... |
|---|---:|---|
| `memory.md` | 30 lines / 4 KB | changing memory indexing or DB |
| `memory-hook.md` | 28 lines / 4 KB | changing the hook |

## System Flow

```text
CLI (src/main.rs)
  └─▶ memory command (src/memory/mod.rs)
       ├─▶ sync ─▶ parsers ─▶ SQLite + FTS (db.rs)
       ├─▶ search/read ─────▶ SQLite + FTS (db.rs)
       └─▶ hook ────────────▶ read-only SQLite + hook JSON
```

## Invariants & Seams

- Hook output must use each harness's JSON protocol; see `memory-hook.md`.
- Hook database reads are read-only and fail open with empty stdout.
- `tests/memory_tests.rs` exercises the compiled binary and fixture databases.
- FTS schema and query behavior are owned by `src/memory/db.rs`.
