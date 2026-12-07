# Redesign: index isolated agy profiles without unsafe re-keying

## Goal

Index `~/.agy-<name>/.gemini/antigravity-cli` homes beside the default agy profile, with per-profile
summaries, a correct resume launcher, and distinct session ids per profile, without any sync path that
deletes or moves turns indexed under another id.

## Findings by the mistake behind them (rounds 1-6)

| Mistake | Findings | Design change that rules it out |
|---|---|---|
| Untrusted profile name used in a shell command | R1 P0 escape profile names | `agy_isolated_launcher` accepts only `agy-[A-Za-z0-9_-]+`; anything else falls back to `agy` / is not discovered (kept from round 2, ruled fixed in R2) |
| Profile identity not part of the session key | R1 P0 distinct sessions, R2 P0 (no-dot home) | ids are `agy:<id>` (default) and `agy:<name>:<id>` (isolated); discovery admits only dot-prefixed homes (ruled fixed in R3) |
| File-list profile label not normalized | R1 P1 launcher for `agy-sigint` | leading dot optional in `agy_isolated_launcher` (ruled fixed in R2) |
| Changing a persisted id with no safe move of existing rows | R1 P1 refresh metadata, R2 P1 refresh, R2 P0 migrate turns, R3 P0 shared old id, R3 P0 delete before replacement, R4 P1 stale + no new turns | **Sticky ids**: an indexed file keeps its id; only new files get the namespaced id (below) |
| Pushing the repair onto the user with a destructive command | R4 P0 rebuild deletes first, R4 P1 wrong `--db` | no repair needed: legacy rows keep working under their ids |

## Design: sticky session ids (no re-key)

Rounds 3-6 all blocked on one decision: changing the session id of a file that is already indexed. Every fix
(in-transaction re-key, sharer resets, short-parse guards, metadata carry-forward) opened a new hole. The
migration has no users: `fork/main` discovers only the default agy profile, whose ids do not change, and no
script passes `--file-list`. The only rows under a pre-namespacing id are the ones this branch's own first
commit wrote into one local index, and they keep working under those ids.

1. A file that already has a watermark keeps that watermark's `session_id` for every later sync.
2. A file with no watermark gets `agy_session_id(profile, conv)`: `agy:<id>` for the default profile,
   `agy:<name>:<id>` for `~/.agy-<name>`.
3. The profile comes from the transcript path (`~/.agy-<name>/.gemini/antigravity-cli` -> `.agy-<name>`,
   anything else -> `antigravity-cli`), never from a `--file-list` label.
4. Conversation folders outside `[A-Za-z0-9_-]` are not indexed, so a folder name cannot forge the
   `agy:<profile>:<id>` encoding.
Sticky ids remove the re-key, so the sharer, partial-parse and carry-forward hazards of rounds 3-6 have no
code left to attach to. Measured on the one affected index (2026-12-07): no agy session id has two watermarks,
and the default and `.agy-sigint` homes share no conversation folder, so no legacy collision exists.

## Failure matrix

| # | State / event | Result | Test |
|---|---|---|---|
| 1 | Isolated file indexed under a legacy `agy:<id>` | Keeps that id; appended turns join it; nothing deleted | E2E `test_indexed_agy_file_keeps_its_session_id` |
| 3 | New isolated file | `agy:<name>:<id>`, distinct from the default profile's `agy:<id>` | E2E `test_discovers_isolated_agy_profile_homes` |
| 4 | `--file-list` with a stale or wrong profile label | Profile and id come from the path | E2E `test_file_list_label_cannot_override_agy_profile_from_path` |
| 5 | Conversation folder named `sigint:conv-1` | Not indexed | E2E `test_agy_conversation_folder_with_colon_is_not_indexed` |
| 6 | Home named `.agy-$(cmd)` or `agy-x` | Not discovered | E2E (existing) |
| 7 | Child session whose parent kept a legacy id | `parent_session_id` names the new-format id; display-only, accepted | none |

## Out of scope

Non-agy harnesses: their ids come from the transcript, not the profile, so they never change.
Shell-quoting of `resume_cmd` (pre-existing, reported in round 5): separate issue.
