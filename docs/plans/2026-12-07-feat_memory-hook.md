> Superseded in part by `2026-12-07-feat_memory-hook-redesign.md` (repo identity, term selection, no prompt filter). Where they differ, the redesign holds.

# Plan: `search-sessions hook`, past-session pointers in every harness

## Goal

Agents rarely query the session index on their own (14 days to 2026-12-07, sessions with 20+ turns:
claude 26/221, codex 36/346, agy 19/138). Push pointers to related past sessions into the agent's
context so it knows they exist and can open one with `search-sessions read <id>`.

## Design

One subcommand, `search-sessions hook <claude|codex|agy> [--db PATH]`, reads a hook payload on stdin
and prints the harness's injection JSON or nothing. It always exits 0.

| Event | Claude | Codex | agy | Output |
|---|---|---|---|---|
| Session start | `SessionStart` | `SessionStart` | `SessionStart` | up to 5 recent sessions in this repo |
| Prompt with a recall cue | `UserPromptSubmit` | `UserPromptSubmit` | `PreInvocation` with `invocationNum == 0` | up to 3 FTS-matched sessions |

Each line is a pointer, never transcript text: `- <date> <harness> "<title>" [<session_id>]`. The title
is redacted first, then cut to 80 characters, and the block is cut at whole lines to 1200 characters,
so every emitted line ends with a full session id.

Session start uses the harness's own event, so there is no first-prompt detection, no transcript
scan and no `session_exists` lookup. Recent sessions need 10+ turns and a title or preview, and skip
subagents and swarm worker briefs (`You are \`...\` in room`).

Recall runs only on an explicit cue ("last time", "did we", "why did we", "how did we", "we decided",
"we tried", "remember when", "previous session", "yesterday", "last week"). Term selection, the recall query and repo matching are specified in the redesign plan
(`2026-12-07-feat_memory-hook-redesign.md`): the 4 rarest prompt terms by document frequency, a
hook-specific grouped query, and repo identity by git common dir. Any prompt with a cue is eligible;
there is no prompt-provenance filter.

Fail-open: a watchdog thread exits the process with status 0 at 1.5 s; stdout is written once and
a write error is ignored; a missing cache dir, DB, or bad payload prints nothing.

## Failure matrix

| # | State / event | Result | Test |
|---|---|---|---|
| 1 | Bad JSON, empty stdin, stdin held open | No output, exit 0 (watchdog for the held pipe) | E2E |
| 2 | DB missing or locked | No output within budget | E2E |
| 3 | Slow query or slow filesystem | Watchdog exits 0 at 1.5 s | E2E with a held lock |
| 4 | Session start in a repo with history | Pointer list, current session excluded | E2E per harness |
| 5 | Session start, history only from probes or swarm workers | No output | E2E |
| 6 | Prompt with no recall cue | No output | E2E |
| 7 | Prompt with a cue and matching history | Up to 3 pointers, current session excluded, repo sessions first | E2E |
| 8 | Prompt text with FTS syntax (`"`, `:`, `*`, `NOT`, `^`) | Quoted terms, no SQL error | E2E |
| 9 | A hit only in a tool_result or thinking turn | Not returned | E2E with a two-term fixture |
| 10 | A title holding a secret | Redacted before truncation | unit |
| 11 | flat and prose `fts_mode` indexes | Recall works | E2E per mode |
| 12 | Linked worktree cwd | Matches sessions from the worktree and the main checkout | E2E with a real `git worktree` |
| 13 | agy `PreInvocation` after the first invocation of a turn (`invocationNum > 0`) | No output | E2E |
| 14 | Output over 1200 chars | Cut at a line boundary; each line keeps its id | unit |
| 15 | Injected block reaches a transcript and is indexed | Pointers carry no excerpt, so re-indexing adds only titles and ids | live check per harness |

## Probed payloads (agy 2026-12-07, `agy --print` from ~/git/oss/kevin)

- SessionStart: `conversationId`, `rootConversationId`, `cwd`, `workspacePaths`, `transcriptPath`, `lastUserInput`, `hookEventName`.
- PreInvocation: the same plus `invocationNum` (0 on the first model call) and `initialNumSteps`.
- Claude SessionStart/UserPromptSubmit output: `{"hookSpecificOutput":{"hookEventName":<event>,"additionalContext":<text>}}`.

## Accepted limits

- Codex's `SessionStart` and `UserPromptSubmit` shapes come from its docs; verified live after merge.
- A linked worktree whose main checkout uses a separate git dir with no `core.worktree` gets no main root. `git worktree list` reports the git dir itself as the main worktree in that case, so the location of the main checkout is not recorded anywhere.
- A session whose title is generic gets a generic pointer; the agent opens it to learn more.
- Swarm workers in the same repo do not see the start list; the brief filter treats them as noise.
