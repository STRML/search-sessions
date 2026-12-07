> Generated: 2026-12-07 | Base commit: b5cef8a | Token-lean codemap

# Memory subsystem

## Flow

```text
memory CLI (src/memory/mod.rs)
  ├─▶ sync.rs ─▶ parsers.rs ─▶ db.rs (SQLite schema + FTS)
  ├─▶ db.rs (search, read, stats)
  └─▶ hook.rs (harness hook payload and read-only retrieval)
```

## Owners

| Concern | Source |
|---|---|
| Command definitions and routing | `src/memory/mod.rs` |
| SQLite schema and FTS index/query | `src/memory/db.rs` |
| Harness transcript parsing | `src/memory/parsers.rs` |
| Index refresh | `src/memory/sync.rs` |
| Prompt hooks | `src/memory/hook.rs` |
| Integration tests | `tests/memory_tests.rs` |

## Seams

- `db.rs` owns indexed content schema and normal FTS result formatting.
- `hook.rs` owns fail-open hook output; hook-specific querying must preserve
  `run_fts` output behavior.
- E2E tests invoke the compiled binary and seed SQLite using the real schema.
