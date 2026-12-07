> Generated: 2026-12-07 | Base commit: b5cef8a | Token-lean codemap

# Memory hook

## Flow

```text
stdin JSON ─▶ hook event/cue gate ─▶ read-only SQLite ─▶ repo key + FTS
     ▲                                               └─▶ pointer-only JSON
     └──────────────── stdout, empty on error
```

## Owners

| Concern | Source |
|---|---|
| Hook entry, watchdog, harness formats | `src/memory/hook.rs` |
| Git directory discovery | `src/memory/hook.rs::find_git_dir` |
| Session rows and turns FTS | `src/memory/db.rs` |
| Binary-level fixture tests | `tests/memory_tests.rs` |

## Invariants

- Recall cue and event gates run before database or filesystem access.
- Repository identity is the canonical git common directory.
- Recall term selection uses document frequency from an FTS5 vocabulary.
- Hook queries never use `snippet()` and return user/assistant pointer data only.
- `run_fts` output is independent and byte-stable.
