# Redesign: memory hook repo identity, term selection, prompt filter

Rounds 1-4 of the Codex gate on `feat/memory-hook` (`.git/review-gate/feat_memory-hook/round-*.md`) kept finding the same three mistakes after each patch. Each mistake came from a heuristic standing in for a fact the hook can read. This redesign replaces each heuristic with the fact, or removes the feature that needed it.

## Blocking findings, grouped by the mistake behind them

| Group | Findings (round) | Mistake |
|---|---|---|
| A. Repo membership by path shape | linked worktree paths (1), main root guessed from git dir (2, 3, 4), removed directories lose history (2), parent components in deleted paths (3, P2), `/var` vs `/private/var` aliases (found while fixing 2) | A session belongs to this repo if its path sits under a root computed from cwd. Roots for a separate git dir or a symlinked path cannot be computed from cwd alone. |
| B. Term selection by position | terms spent on cue words (1), long intro words displace subject (2, 3, 4) | A fixed cap picks which words to search, and any cap can drop the subject. |
| C. Prompt provenance by prefix | excluded prompt types reach recall (2), ordinary prompts starting with a path or tag rejected (3, 4) | A prefix guess decides whether a prompt came from the harness. |
| D. Content exposure (closed) | redaction leaks, excerpts from a different row, cropping before redaction, escaped quotes (1, 2) | Closed by the pointer-only design and `closing_quote`; listed for completeness. |
| E. Ranking and fallback (closed) | ordinal sort, row cap before qualification, rounded BM25, self-hit blocking fallback (1, 2) | Closed in rounds 2-3; kept as E2E rows below. |

## Design changes

### A. Repo identity is the git common dir

`repo_key(path)` walks up from `path` (normalized lexically first, so `..` resolves and a deleted directory falls back to its nearest existing ancestor) to the first `.git`. A `.git` directory is its own git dir; a `.git` file points at one. The key is the canonical common dir: the git dir's `commondir` target when present, else the git dir.

A session is in this repo when both keys exist and are equal. A non-absolute stored path (`unknown`, an encoded folder name) has no key, a cwd outside any repo has no key, and no key never matches. The main checkout, every linked worktree, a separate git dir and a symlinked path all share one key, with no root to guess. Keys are memoized per visited directory for the life of the process.

Session start reads sessions newest first (`turn_count >= 10`, not a subagent, has a title or preview) with no path prefilter, keeps those whose key matches, and stops at 5 or at a 1.0 s soft deadline, emitting what matched so far (any prefix of a newest-first list is correct). Recall marks each hit's `repo_match` from the same key.

### B. Recall searches every useful term, rarest first

`query_terms` collects every distinct non-stopword term of 2+ characters. A temp `fts5vocab` table over `turns_fts` gives each term's porter stem and document count; terms that share a stem count once. Every stem found in 1 to 50,000 turns joins one OR query, rarest first, until the stems' document counts sum past 100,000. There is no positional cap and no AND step, so word order cannot crowd out the subject; only terms rarer than the subject can, and only past 100,000 postings; BM25 ranks sessions that match more and rarer terms first. A term above 50,000 turns carries no signal and makes the query outlast the budget: on the 3.9M-turn index "fix" sits in 487,243 turns and "test" in 1,019,260, and a query over them took 1.5 s. A prompt whose terms are all that common gets no recall.

The hook runs its own query: no `snippet()`, best BM25 per session via `GROUP BY session_id`, user and assistant roles only, no row limit, so repo preference applies to every matching session. In weighted mode MATCH is scoped to the `prose` column. Results sort repo sessions first, then by score.

The event and the recall cue are checked before the DB is opened or the filesystem is touched.

### D. What a pointer line may contain

A pointer is `- <date> <harness> "<title>" [<session_id>]`. The title is the session title, or `(untitled)` when there is none; the session preview (first user prompt) is never emitted. Codex sessions carry no title, so they appear as `(untitled)` pointers with date, harness and id. Whitespace collapses to single spaces, so a title cannot start a new line; quotes and backslashes are escaped. Credential detection runs on the original title first: if a key-name field, auth scheme, known key prefix or PEM block appears anywhere, the whole title becomes `(title withheld: looks like it holds a credential)`, so no partial secret can leak. Only then is a single token of 32+ base64 characters (a commit SHA, a blob) masked in place. A session with an id holding any character outside `[A-Za-z0-9:_.-]` is skipped while candidates are collected, before the 3- or 5-pointer cut, so it never takes a slot.

Self-exclusion: a current id with a colon must match exactly; a bare id (Claude's uuid, agy's conversation id) matches the last segment of an indexed id.

### C. No prompt-provenance filter for recall

The filter existed so harness-generated prompts would not pull excerpts into context. Output is now pointers only (date, harness, redacted title, id), so a slash command or worker brief that contains a recall cue gets at most three harmless pointers. The filter and its heuristics are deleted, and the old plan's promise of it is removed. The recall cue stays as the only trigger. `is_worker_brief` stays, for the session-start list only, where worker sessions would crowd out real ones.

## Failure matrix

| # | State / event | Result | Test |
|---|---|---|---|
| 1 | linked worktree and main checkout, each listing the other's session | listed both ways | E2E SessionStart, real `git worktree add` |
| 2 | separate git dir, no `core.worktree`, cwd in linked worktree, session from main checkout | listed | E2E SessionStart, `git init --separate-git-dir` |
| 3 | separate git dir named `/meta/.git`, session under `/meta` | listed (git treats `/meta` as a checkout; see limits) | E2E SessionStart |
| 4 | session path is a deleted subdirectory of this repo | listed | E2E SessionStart |
| 5 | session path `<repo>/gone/../../other` | not listed | unit |
| 6 | session path reached through a symlink to this repo | listed | E2E SessionStart |
| 7 | session from a different repo beside this one | not listed | E2E SessionStart |
| 8 | stored path `unknown` or relative | not listed, even when the hook's own cwd is a repo | E2E SessionStart |
| 9 | cwd outside any repo, sessions with keyless paths | no output | E2E SessionStart |
| 10 | 40 intro words then the subject, intro words spread across unrelated sessions | subject session listed | E2E recall |
| 11 | slash command or tag-prefixed prompt with a cue | pointers returned like any prompt | E2E recall |
| 12 | worker brief session in the repo | not in the start list | E2E SessionStart |
| 13 | current session is the only AND hit | OR fallback still runs | E2E (kept) |
| 14 | prompt with no cue | returns at once with a FIFO as the DB; the same FIFO with a cue blocks until the watchdog (positive control) | E2E |
| 18 | title with a quoted or scheme-prefixed credential, or a key field whose value is a long run | whole title withheld | unit |
| 19 | title with a commit SHA | SHA masked in place, rest kept | unit |
| 20 | session id containing a newline | skipped before the cut; a later valid session still fills the slot | unit + E2E |
| 22 | untitled session | `(untitled)` pointer, preview never emitted | E2E |
| 21 | two agy profiles share a native id, current id is the full id of one | the other stays listed | unit |
| 15 | 2-character subject term (`CI`, `DB`) | usable as a term | unit |
| 16 | bad stdin, missing DB, locked DB, held pipe | no output, exit 0 within budget | E2E (kept) |
| 17 | title holding a quoted secret with escaped quotes | redacted before truncation | unit (kept) |

## Plan gate: real-index timing

Before review, record wall time against the real index (read-only, `--db ~/Library/Caches/search-sessions/sessions.sqlite`, cwd this repo) for: SessionStart; the round-4 prompt (32 intro words then "SQLite WAL locks"); "how did we fix the test last time". Each must finish under 1.0 s warm. Put the numbers in the PR body.

## Measured (real index, 3.9M turns, read-only, cwd this repo)

| Event | First | Warm | Output |
|---|---:|---:|---|
| SessionStart | 849 ms | 106 ms | 4 pointers |
| "how did we fix the test last time" | 418 ms | 120 ms | none (all terms over the ceiling) |
| round-4 prompt, 32 intro words then "SQLite WAL locks" | 673 ms | 66 ms | none (no repo hit) |
| "did we decide on sticky agy session ids" | 185 ms | 42 ms | 3 pointers |
| "how did we fix the codex review gate Sweep-Keep trailers last time" | 681 ms | 199 ms | 3 pointers |

## Accepted limits

- A prompt whose every term sits in more than 50,000 turns gets no recall.
- The first call after the page cache is cold can reach the 1.5 s watchdog and print nothing (measured once at 1.52 s for a long prompt); warm calls run in 100-300 ms.
- Recall lists repo sessions before better-scoring sessions from other repos.
- If a prompt's terms rarer than its subject already sum past 100,000 postings, the subject is left out. Without the budget, a long prompt ran past the watchdog on every call (measured 1.52 s), which loses recall for every long prompt instead.
- BM25 ranks a session that matches many prompt terms above one that matches a few rare ones. If several repo sessions each contain most of a long prompt's intro words, they can fill all 3 recall slots ahead of the subject session. Telling the subject apart from the intro needs a model, which the 1.5 s hook budget cannot hold.
- A repo whose sessions are all Codex gets `(untitled)` pointers only.

- A deleted linked worktree that lived outside the main checkout has no key and is not listed. A deleted nested repo is attributed to the repo that enclosed it.
- A separate git dir named `.git` with no `core.worktree` makes its parent look like a checkout. Git's own `git worktree list` reports the same, so the hook agrees with git.
- OR fallback is repo-only, so a long prompt whose rare terms never co-occur loses cross-repo recall.
