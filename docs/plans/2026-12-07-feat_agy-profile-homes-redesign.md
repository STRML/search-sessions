# Redesign: index isolated agy profiles without unsafe re-keying

## Goal

Index `~/.agy-<name>/.gemini/antigravity-cli` homes beside the default agy profile, with per-profile
summaries, a correct resume launcher, and distinct session ids per profile. Rows already in an index
must reach their new identity without losing or splitting turns.

## Findings by the mistake behind them (rounds 1-4)

| Mistake | Findings | Design change that rules it out |
|---|---|---|
| Untrusted profile name used in a shell command | R1 P0 escape profile names | `agy_isolated_launcher` accepts only `agy-[A-Za-z0-9_-]+`; anything else falls back to `agy` / is not discovered (kept from round 2, ruled fixed in R2) |
| Profile identity not part of the session key | R1 P0 distinct sessions, R2 P0 (no-dot home) | ids are `agy:<id>` (default) and `agy:<name>:<id>` (isolated); discovery admits only dot-prefixed homes (ruled fixed in R3) |
| File-list profile label not normalized | R1 P1 launcher for `agy-sigint` | leading dot optional in `agy_isolated_launcher` (ruled fixed in R2) |
| Changing a persisted id with no safe move of existing rows | R1 P1 refresh metadata, R2 P1 refresh, R2 P0 migrate turns, R3 P0 shared old id, R3 P0 delete before replacement, R4 P1 stale + no new turns | **Re-key inside the replacement's own transaction** (below) |
| Pushing the repair onto the user with a destructive command | R4 P0 rebuild deletes first, R4 P1 wrong `--db` | no rebuild guidance at all: sync heals the index itself |

## Re-key design (revised after Fable plan review)

The first draft re-keyed inside each chunk with a `shared_old` set. Fable found it reopens R3 "delete before
replacement" (a sharer's full replace can run while the renamed file's chunk failed), orphans an id two renamed
files share, and loses the sharer obligation if the run dies. The built design avoids cross-chunk reasoning:

1. The agy profile comes from the transcript's path (`~/.agy-<name>/.gemini/antigravity-cli` -> `.agy-<name>`,
   `<home>/.gemini/antigravity-cli` -> `antigravity-cli`), never from a `--file-list` label (an unrecognized layout is the default
   profile), so a stale label cannot re-key a file back and forth.
2. Before the normal loop, each renamed file is re-keyed in its own transaction (`rekey_file`):
   - full parse, full replace under the new id, watermark moved to the new id;
   - the re-key is refused (WARN, counted in `files_errored`, retried next sync, file kept out of the normal loop) when
     the conversation has no summary row yet, or when the parse is short: fewer turns than the old id holds when no
     other file shares it, or zero turns when one does;
   - every other non-skipped watermark on the old id is reset to offset 0 / mtime 0 (the obligation is
     persisted in the DB, so a crash leaves sharers dirty for any later run);
   - the old id's turns and session row are deleted only when no non-skipped watermark still references it.
   A parse or transaction failure leaves the old rows and watermark untouched (WARN, retried next sync).
3. Watermarks are reloaded, then the normal loop runs. Reset sharers are dirty at offset 0 and take the existing
   full-replace path, so the sharer's turns are rebuilt from its own transcript; its session row is
   upserted, never deleted, so metadata survives a missing summaries DB.

## Failure matrix

| # | State / event | Result | Test |
|---|---|---|---|
| 1 | Renamed file fails to parse, or parses short (truncated, empty, malformed tail) | Re-key refused; old rows and watermark kept; file skipped this run; counted as errored; next sync retries | E2E `test_rekey_keeps_old_rows_while_transcript_reads_short` |
| 2 | Re-key transaction fails | Rollback; nothing changed | tx semantics |
| 3 | Renamed file plus a sharer of the old id | Renamed -> new id; sharer reset, full-replaced from its own transcript; turns lost to the legacy collision come back under the new id | E2E `test_rekey_leaves_a_shared_old_id_to_its_other_file` |
| 4 | Run dies after a re-key commits | Sharer watermark already reset in that commit; any later sync re-reads it | follows from 3 (same tx) |
| 5 | Two renamed files share one old id | First re-key resets the second (still on the old id, so it is counted as an owner); second re-key then deletes the old id | counting is inside each tx |
| 6 | Unchanged renamed file | Re-keyed once; later syncs skip it | E2E `test_agy_session_indexed_under_old_id_is_rekeyed_by_sync` |
| 7 | `--file-list` with a stale profile label | Profile from path; same id as discovery | E2E `test_file_list_label_cannot_override_agy_profile_from_path` |
| 8 | Summaries DB unreadable, or no row for the conversation | Re-key refused, retried next sync; no fields are copied between ids | refusal path shared with row 1 |
| 8b | Conversation folder name outside `[A-Za-z0-9_-]` (e.g. `sigint:conv-1`) | Not indexed, so ids cannot collide across profiles | E2E `test_agy_conversation_folder_with_colon_is_not_indexed` |
| 9 | Home named `.agy-$(cmd)` or `agy-x` | Not discovered | E2E (existing) |
| 10 | Same conversation id in two profiles | Two sessions | E2E (existing) |
| 11 | Child session skipped by `--since-days` | Dangling display-only `parent_session_id`; accepted | none |

No user-facing rebuild command is involved; a normal sync heals the index.

## Out of scope

Non-agy harnesses: their ids come from the transcript, not the profile, so they never change.
