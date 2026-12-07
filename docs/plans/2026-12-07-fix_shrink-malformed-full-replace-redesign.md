# Redesign: validate full-replace resyncs unconditionally and decouple turn ownership from skipped/empty watermarks

## Goal

Prevent a shrunk, truncated, or mid-write malformed transcript from destructively replacing or corrupting indexed turns across all four harnesses (Claude, Codex, agy, OMP), while allowing clean valid rewrites and preventing skipped, empty, or guardian files from interfering with real sessions.

## Findings by the mistake behind them (rounds 1-4 + plan review)

| Mistake | Findings | Design change that rules it out |
|---|---|---|
| Gating malformed-line refusal on turn count (`turns.len() < existing_turns` or `existing_turns > 0`) | R1 P0 (equal turn counts erase turn A), R4 P0 (malformed replacement of skipped file adds turns to session B) | **Unconditional malformed refusal**: any `full_replace` of a previously watermarked file with `malformed_lines != 0` is refused unconditionally, regardless of turn counts or whether the previous watermark was skipped |
| Mixing guardian skip detection with incremental appends, mid-file records, or skipping line validation | R1 P0 (guardian returns before validating rest of file), R2 P0 (appended guardian emits `full_replace`), R3 P0 (appended guardian adopts payload ID B), Plan P1 (mid-file guardian wipes active session on later full replace) | `is_guardian` only classifies a file when `full_replace && !seen_session_meta && turns.is_empty()`; all other guardian records are ignored; under `validate_all_lines`, all remaining lines are validated before setting `skip_reason`; `!patch.full_replace` always pins `patch.session_id` to `w.session_id` |
| Detecting shrink only from `byte_offset`, not `file_size` | Plan P0 (shrink to `byte_offset <= new_size < prev_file_size` parsed as incremental append, bypassing strict validation and resurrecting pruned sessions) | `should_full_replace` triggers on `start_offset == 0 || start_offset > file_size || prev_file_size.is_some_and(|p| file_size < p)`; skipped/pending watermarks always start at `(0, 0)`; `run_prune` also resets `byte_offset = file_size, last_seq = -1` |
| Treating skipped or 0-turn watermarks as turn owners and deleting by new `p.session_id` | R2 P0 (guardian payload ID deletes B), R3 P0 (guardian filename ID deletes A), R4 P1 (skipped guardian blocks A's replacement), Plan P0 (0-turn `skipped = 0, last_seq = -1` watermark blocks/deletes A), Plan P1 (identity change orphans old `sessions` row), Plan P1 (same-chunk ordering when one co-owner departs) | Active turn owner = `skipped = 0 AND last_seq >= 0`; `delete_session_turns` only targets `prev.session_id` when `!prev.skipped && prev.last_seq >= 0 && other_active_owners == 0`; deletes departed `sessions` rows on skip/identity-change/empty; departing full-replace patches commit before remaining ones |
| Leaving a refused shrink with only its old `byte_offset` | R1 P1 (refused rewrite later grows >= old offset and is parsed as an append) | Persist `sync_watermarks.needs_full_replace = 1` on refusal; dirty filtering, skipped fast path, and offset selection treat `needs_full_replace = 1` as a mandatory offset-0 strict full replace until a clean commit resets it to `0` |

## Design

1. **Strict line validation & shrink detection (`src/memory/parsers.rs`):**
   - `should_full_replace(start_offset, file_size, prev_file_size)` returns `start_offset == 0 || start_offset > file_size || prev_file_size.is_some_and(|prev| file_size < prev)`.
   - When `full_replace && validate_all_lines` (`wm.is_some()`), every non-whitespace line is parsed with `serde_json::from_slice::<Value>` without pre-filtering; any parse error (including truncated trailing lines without `\n`) or non-object JSON value increments `malformed_lines`.
   - Initial sync (`wm.is_none()`) and incremental appends (`!full_replace`) keep the existing fast pre-filter and tolerant parsing.
   - In `parse_codex_file`, track `seen_session_meta`. `is_guardian` only triggers when `full_replace && !seen_session_meta && turns.is_empty()`; any mid-file or appended guardian `session_meta` is ignored (`continue`). Under `validate_all_lines`, it sets `guardian_skip = true` and validates the rest of the file before emitting `codex_guardian_patch` (and emits no `skip_reason` if `malformed_lines != 0`).

2. **Unconditional malformed refusal, active turn ownership & `needs_full_replace` (`src/memory/db.rs`, `src/memory/sync.rs`):**
   - Add `needs_full_replace INTEGER NOT NULL DEFAULT 0` to `sync_watermarks` (plus idempotent `ALTER TABLE` migration in `init_schema`).
   - In `run_prune`, set `skipped = 1, skip_reason = ?1, byte_offset = file_size, last_seq = -1`.
   - In `run_sync_inner`:
     - Files with `wm.needs_full_replace == true` are always dirty, bypass the skipped-file fast path, and parse from `(offset = 0, next_seq = 0)` with `validate_all_lines = true`. Files with `wm.skipped == true` that exit the skipped fast path (because they shrank) also parse from `(0, 0)`.
     - Incremental patches (`!patch.full_replace`) always keep `w.session_id` across all harnesses.
     - `classify_skip_reason` only runs when `patch.malformed_lines == 0`.
   - In `commit_chunk`, order accepted departing full-replace patches (`skip_reason.is_some() || session_id != prev.session_id || turns.is_empty()`) before remaining ones. For each `full_replace` of a previously watermarked file (`prev`):
     - **Refuse unconditionally** if `p.malformed_lines != 0`.
     - **Refuse** if `!prev.skipped && prev.last_seq >= 0 && p.turns.is_empty() && p.skip_reason.is_none()` and `prev.session_id` currently has `> 0` turns (protects against 0-byte `O_TRUNC` mid-write).
     - On refusal: `UPDATE sync_watermarks SET needs_full_replace = 1 WHERE source_path = ?1`, leave turns/sessions/offset/mtime intact, increment `files_refused` (reported in `files_errored`), and `continue`.
     - On acceptance: if `!prev.skipped && prev.last_seq >= 0`, count active co-owners (`SELECT COUNT(*) FROM sync_watermarks WHERE session_id = ?1 AND source_path != ?2 AND skipped = 0 AND last_seq >= 0`). If `0`, call `delete_session_turns(&tx, &prev.session_id, fts_mode)` and, when `p.skip_reason.is_some() || p.session_id != prev.session_id || p.turns.is_empty()`, also `DELETE FROM sessions WHERE session_id = ?1` for `prev.session_id`.
     - If `p.skip_reason.is_some()`, keep the watermark's `session_id` on `prev.session_id`.
     - On commit, `upsert_wm` resets `needs_full_replace = 0`.

## Failure matrix

| # | State / event | Expected result | Test |
|---|---|---|---|
| 1 | Indexed session (Claude/Codex/agy/OMP) shrinks with a malformed or non-object line | Refused; turns, FTS, offset intact; `needs_full_replace = 1`; retries until repaired | `test_refuses_full_replace_on_shrunk_malformed_transcript` |
| 2 | Indexed session truncated to 0 bytes (`O_TRUNC`) | Refused; turns intact; `needs_full_replace = 1`; recovers when rewritten | `test_refuses_full_replace_on_zero_byte_truncation` |
| 3 | Indexed 1-turn session A rewritten shorter with 1 valid turn B + malformed line | Refused unconditionally (`malformed_lines != 0`); A kept, B not inserted | `test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown` |
| 4 | Refused shrink later rewritten cleanly larger than original `byte_offset` | `needs_full_replace = 1` forces offset-0 full replace; old turns removed, all new turns indexed | `test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown` |
| 5 | Indexed Codex session shrunk to `guardian_review` + trailing malformed line | Strict scan catches malformed line; refused; indexed turns kept | `test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown` |
| 6 | Indexed Codex session appended with `guardian_review` (`payload.id = B`) + valid message (and later full-replaced) | Mid-file/appended `is_guardian` ignored; `session_id` stays pinned; turns preserved even after later full replace | `test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown` |
| 7 | File B (filename A, `payload.id = B`) shrunk to valid guardian record | Deletes only B's turns & session row; session A untouched | `test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown` |
| 8 | Skipped guardian file G shrunk to non-guardian (`payload.id = B`) + malformed line | Refused unconditionally (`malformed_lines != 0`); session B untouched | `test_skipped_empty_and_partial_tail_shrink_invariants` |
| 9 | Session A shrinks cleanly while separate skipped or 0-turn file G shares id A | Skipped/0-turn watermark G ignored by `skipped = 0 AND last_seq >= 0`; A's old turns replaced cleanly | `test_skipped_empty_and_partial_tail_shrink_invariants` |
| 10 | File with trailing unterminated line (`byte_offset < file_size`) shrinks to `byte_offset <= new_size < prev_file_size` with malformed line | `prev_file_size` shrink check triggers strict `full_replace`; refused cleanly | `test_skipped_empty_and_partial_tail_shrink_invariants` |
| 11 | Indexed session cleanly rewritten shorter with valid JSONL (`malformed_lines == 0`, >=1 turn) | Accepted; old turns replaced cleanly; FTS integrity check passes | `test_incremental_append_and_truncate_resync` |
