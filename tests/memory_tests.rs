use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_search-sessions"))
}

fn write_fixture_corpus(root: &TempDir) -> PathBuf {
    let base = root.path();

    // 1. Claude root session + subagent
    let claude_proj = base.join(".claude/projects/-Users-test-myapp");
    let claude_sub = claude_proj.join("sess-claude-1/subagents");
    fs::create_dir_all(&claude_sub).unwrap();
    let claude_root_file = claude_proj.join("sess-claude-1.jsonl");
    fs::write(
        &claude_root_file,
        concat!(
            "{\"type\":\"api-request-blob\",\"hash\":\"abc\",\"message\":\"noisewireblob\"}\n",
            "{\"type\":\"custom-title\",\"customTitle\":\"Fix SQLite WAL Lock\",\"sessionId\":\"sess-claude-1\"}\n",
            "{\"type\":\"user\",\"isMeta\":true,\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T09:59:58Z\",\"message\":{\"content\":\"claude_is_meta_never_index\"}}\n",
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T09:59:59Z\",\"message\":{\"content\":\"Base directory for this skill: /Users/test/.claude/skills/recall\\nskill_boilerplate_never_index\"}}\n",
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"gitBranch\":\"main\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{\"content\":\"Why is SQLite throwing database is locked?\\n<system-reminder>inline_reminder_never_index</system-reminder>\" }}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:04Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"NO_REPLY\"}]}}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:05Z\",\"message\":{\"content\":[{\"type\":\"thinking\",\"thinking\":\"Check busy_timeout and WAL mode.\"},{\"type\":\"text\",\"text\":\"Enable WAL mode and set busy_timeout=5000.\"},{\"type\":\"tool_use\",\"id\":\"toolu_01\",\"name\":\"Bash\",\"input\":{\"cmd\":\"sqlite3 app.db 'PRAGMA journal_mode=WAL;'\"}}]}}\n",
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:07Z\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_01\",\"content\":\"SQLSTATE_NEEDLE_778899\\n\\twal enabled\\n<system-reminder>tool_reminder_never_index</system-reminder>\"}]}}\n",
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:08Z\",\"message\":{\"content\":\"<task-notification>task_notif_never_index</task-notification>\"}}\n"
        ),
    )
    .unwrap();

    let claude_sub_file = claude_sub.join("agent-a111.jsonl");
    fs::write(
        &claude_sub_file,
        concat!(
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"agentId\":\"a111\",\"isSidechain\":true,\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:01:00Z\",\"message\":{\"content\":\"Subagent probe for deadlock\"}}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"sess-claude-1\",\"agentId\":\"a111\",\"isSidechain\":true,\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:01:02Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Found subagent_unique_token_99 in pool.rs\"}]}}\n"
        ),
    )
    .unwrap();

    // 2. Codex session with developer boilerplate + real conversation + tool output
    let codex_dir = base.join(".codex/sessions/2026/11/21");
    fs::create_dir_all(&codex_dir).unwrap();
    let codex_file = codex_dir.join("rollout-2026-11-21T12-00-00-codex-uuid-2.jsonl");
    fs::write(
        &codex_file,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-uuid-2\",\"cwd\":\"/Users/test/codexapp\",\"git\":{\"branch\":\"feat/perf\"},\"timestamp\":\"2026-11-21T12:00:00Z\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"developer\",\"content\":[{\"type\":\"input_text\",\"text\":\"<permissions instructions>\\nboilerplate_never_index_me\"}]}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"<environment_context>\\ncwd: /Users/test/codexapp\"}]}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"<recommended_plugins>\\nplugin_boilerplate_never_index\"}]}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Optimize Metal KV cache quantization\"}]}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:04Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",\"call_id\":\"call_42\",\"name\":\"shell\",\"input\":\"cargo bench\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:05Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\",\"call_id\":\"call_42\",\"output\":\"Benchmark result: codex_tool_needle_42 throughput 480 tok/s\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:06Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Switched to fused Q4 kernel.\"}]}}\n"
        ),
    )
    .unwrap();

    // 3. Agy session + conversation_summaries.db
    let agy_base = base.join(".gemini/antigravity-cli");
    let agy_logs = agy_base.join("brain/agy-conv-3/.system_generated/logs");
    fs::create_dir_all(&agy_logs).unwrap();
    let agy_file = agy_logs.join("transcript_full.jsonl");
    fs::write(
        &agy_file,
        concat!(
            "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:00:00Z\",\"content\":\"<USER_REQUEST>\\nCompare Bitter Lesson SQL memory vs Mem0\\n</USER_REQUEST>\\n<ADDITIONAL_METADATA>\\nThe current local time is: 2026-11-22 agy_meta_never_index\\n</ADDITIONAL_METADATA>\"}\n",
            "{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-11-22T15:00:05Z\",\"thinking\":\"Inspect FTS5 bm25 weights\",\"content\":\"SQLite FTS5 beats Mem0 on LongMemEval.\",\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"sqlite3 --version\"}}]}\n",
            "{\"step_index\":2,\"type\":\"GENERIC\",\"created_at\":\"2026-11-22T15:00:06Z\",\"content\":\"3.46.1 agy_tool_output_needle_88\"}\n"
        ),
    )
    .unwrap();

    let sum_db = agy_base.join("conversation_summaries.db");
    let conn = Connection::open(&sum_db).unwrap();
    conn.execute(
        "CREATE TABLE conversation_summaries (
            conversation_id TEXT PRIMARY KEY,
            title TEXT,
            workspace_uris TEXT,
            agent_name TEXT,
            parent_conversation_id TEXT,
            last_modified_time TEXT
        )",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_summaries VALUES ('agy-conv-3', 'Memory Benchmark Study', '[\"file:///Users/test/swarm\"]', '', '', '2026-11-22 15:00:06+00:00')",
        [],
    )
    .unwrap();

    // 2b. Codex guardian_review classifier rollout (must be skipped!)
    let codex_guardian_file =
        codex_dir.join("rollout-2026-11-21T12-05-00-codex-guardian-skip.jsonl");
    fs::write(
        &codex_guardian_file,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:05:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-guardian-skip\",\"cwd\":\"/Users/test/codexapp\",\"thread_source\":\"guardian_review\",\"source\":{\"subagent\":{\"other\":\"guardian\"}}}}\n",
            "{\"timestamp\":\"2026-11-21T12:05:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"guardian_secret_never_indexed\"}]}}\n"
        ),
    )
    .unwrap();

    // 4. OMP session
    let omp_dir = base.join(".omp/agent/sessions/-test-ompapp");
    fs::create_dir_all(&omp_dir).unwrap();
    let omp_file = omp_dir.join("2026-11-23T10-00-00-000Z_omp-uuid-4.jsonl");
    fs::write(
        &omp_file,
        concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"omp-uuid-4\",\"timestamp\":\"2026-11-23T10:00:00Z\",\"cwd\":\"/Users/test/ompapp\",\"title\":\"Initial Title\"}\n",
            "{\"type\":\"title_change\",\"timestamp\":\"2026-11-23T10:00:02Z\",\"title\":\"OMP Security Audit\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:03Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Audit omp_unique_audit_token\"}]}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:04Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\".\"}]}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:05Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"thinking\",\"thinking\":\"Check routes\"},{\"type\":\"toolCall\",\"name\":\"bash\",\"arguments\":{\"command\":\"git status\"}},{\"type\":\"text\",\"text\":\"No auth bypass found.\"}]}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:06Z\",\"message\":{\"role\":\"toolResult\",\"toolName\":\"bash\",\"content\":[{\"type\":\"text\",\"text\":\"omp_tool_result_needle_55\"}]}}\n"
        ),
    )
    .unwrap();

    // 4b. OMP advisor-mirror (must be skipped AND stay skipped on incremental append!)
    let omp_mirror_file = omp_dir.join("2026-11-23T10-05-00-000Z_omp-advisor-mirror.jsonl");
    fs::write(
        &omp_mirror_file,
        concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"omp-advisor-mirror\",\"timestamp\":\"2026-11-23T10:05:00Z\",\"cwd\":\"/Users/test/ompapp\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:05:01Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"### Session update\\n\\n**agent**: advisor_mirror_never_index\"}]}}\n"
        ),
    )
    .unwrap();

    // 4c. Claude security scan (Tier 2 review trash, must be skipped!)
    let claude_sec_file = claude_proj.join("sess-claude-sec-scan.jsonl");
    fs::write(
        &claude_sec_file,
        "{\"type\":\"user\",\"sessionId\":\"sess-claude-sec-scan\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T11:00:00Z\",\"message\":{\"content\":\"Review this change for security vulnerabilities. Changed files: sec_scan_never_index\"}}\n",
    )
    .unwrap();

    let list_path = base.join("files.tsv");
    fs::write(
        &list_path,
        format!(
            "claude\t.claude\t{}\nclaude\t.claude\t{}\nclaude\t.claude\t{}\ncodex\t.codex\t{}\ncodex\t.codex\t{}\nagy\tantigravity-cli\t{}\nomp\t.omp\t{}\nomp\t.omp\t{}\n",
            claude_root_file.display(),
            claude_sub_file.display(),
            claude_sec_file.display(),
            codex_file.display(),
            codex_guardian_file.display(),
            agy_file.display(),
            omp_file.display(),
            omp_mirror_file.display(),
        ),
    )
    .unwrap();

    list_path
}

#[test]
fn test_all_three_fts_modes_and_cli_surface() {
    let tmp = TempDir::new().unwrap();
    let file_list = write_fixture_corpus(&tmp);

    for mode in ["flat", "prose", "weighted"] {
        let db = tmp.path().join(format!("{mode}.sqlite"));

        // Sync
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                file_list.to_str().unwrap(),
                "--fts-mode",
                mode,
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync {mode} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let sync_json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(sync_json["files_synced"], 5);
        assert_eq!(sync_json["files_skipped_noise"], 3);
        assert_eq!(sync_json["files_errored"], 0);

        // Verify FTS5 integrity check passes
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap_or_else(|e| panic!("FTS5 integrity check failed for {mode}: {e}"));

        // Boilerplate, skill injections, inline reminders, agy metadata, guardian_review,
        // advisor_mirror, and security_scan were skipped
        for skip_tok in [
            "boilerplate_never_index_me",
            "plugin_boilerplate_never_index",
            "guardian_secret_never_indexed",
            "advisor_mirror_never_index",
            "sec_scan_never_index",
            "claude_is_meta_never_index",
            "skill_boilerplate_never_index",
            "inline_reminder_never_index",
            "tool_reminder_never_index",
            "task_notif_never_index",
            "agy_meta_never_index",
        ] {
            let boiler = Command::new(bin())
                .args([
                    "fts",
                    "--db",
                    db.to_str().unwrap(),
                    "--include-subagents",
                    "--all",
                    "--json",
                    skip_tok,
                ])
                .output()
                .unwrap();
            assert!(boiler.status.success());
            let boiler_json: Value = serde_json::from_slice(&boiler.stdout).unwrap();
            assert_eq!(
                boiler_json["hits"].as_array().unwrap().len(),
                0,
                "expected {skip_tok} to be skipped"
            );
        }

        // Subagents hidden by default in FTS, shown with --include-subagents
        let sub_default = Command::new(bin())
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "subagent_unique_token_99",
            ])
            .output()
            .unwrap();
        assert!(sub_default.status.success());
        let sub_default_json: Value = serde_json::from_slice(&sub_default.stdout).unwrap();
        assert_eq!(sub_default_json["hits"].as_array().unwrap().len(), 0);

        let sub_inc = Command::new(bin())
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--include-subagents",
                "--json",
                "subagent_unique_token_99",
            ])
            .output()
            .unwrap();
        assert!(sub_inc.status.success());
        let sub_inc_json: Value = serde_json::from_slice(&sub_inc.stdout).unwrap();
        assert_eq!(sub_inc_json["hits"].as_array().unwrap().len(), 1);
        assert_eq!(sub_inc_json["hits"][0]["is_subagent"], true);

        // Hyphenated identifier FTS query (e.g. "whoami-guard" / "codex-uuid-2") must auto-quote and not error
        let hyph = Command::new(bin())
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "whoami-guard",
            ])
            .output()
            .unwrap();
        assert!(
            hyph.status.success(),
            "hyphenated FTS query failed: {}",
            String::from_utf8_lossy(&hyph.stderr)
        );

        // OMP session indexed with updated title
        let omp_hit = Command::new(bin())
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "omp_unique_audit_token",
            ])
            .output()
            .unwrap();
        assert!(omp_hit.status.success());
        let omp_json: Value = serde_json::from_slice(&omp_hit.stdout).unwrap();
        let ohits = omp_json["hits"].as_array().unwrap();
        assert_eq!(ohits.len(), 1);
        assert_eq!(ohits[0]["session_id"], "omp:omp-uuid-4");
        assert_eq!(ohits[0]["title"], "OMP Security Audit");

        // Prose search finds agy + claude + codex
        let fts_out = Command::new(bin())
            .args(["fts", "--db", db.to_str().unwrap(), "--json", "LongMemEval"])
            .output()
            .unwrap();
        assert!(fts_out.status.success());
        let fts_json: Value = serde_json::from_slice(&fts_out.stdout).unwrap();
        let hits = fts_json["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["session_id"], "agy:agy-conv-3");
        assert_eq!(hits[0]["title"], "Memory Benchmark Study");

        // Tool result needle search: hits in flat + weighted, excluded in prose;
        // also verifies tool_use_id -> tool_name propagation and collapsed snippet whitespace
        let needle_out = Command::new(bin())
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "SQLSTATE_NEEDLE_778899",
            ])
            .output()
            .unwrap();
        assert!(needle_out.status.success());
        let needle_json: Value = serde_json::from_slice(&needle_out.stdout).unwrap();
        let needle_hits = needle_json["hits"].as_array().unwrap();
        if mode == "prose" {
            assert_eq!(needle_hits.len(), 0);
        } else {
            assert_eq!(needle_hits.len(), 1);
            assert_eq!(needle_hits[0]["session_id"], "claude:sess-claude-1");
            assert_eq!(needle_hits[0]["role"], "tool_result");
            assert_eq!(needle_hits[0]["tool_name"], "Bash");
            assert!(needle_hits[0].get("resume_cmd").is_none());
            let snip = needle_hits[0]["snippet"].as_str().unwrap();
            assert!(!snip.contains('\n') && !snip.contains('\t'));
        }

        // Fast stats + --detailed stats both work
        let stats_fast = Command::new(bin())
            .args(["stats", "--db", db.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        assert!(stats_fast.status.success());
        let stats_json: Value = serde_json::from_slice(&stats_fast.stdout).unwrap();
        assert_eq!(stats_json["total_sessions"], 5);
        assert!(stats_json["by_role"][0].get("content_bytes").is_none());

        let stats_det = Command::new(bin())
            .args([
                "stats",
                "--db",
                db.to_str().unwrap(),
                "--detailed",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(stats_det.status.success());
        let stats_det_json: Value = serde_json::from_slice(&stats_det.stdout).unwrap();
        assert!(stats_det_json["by_role"][0].get("content_bytes").is_some());

        // List hides subagent by default (and guardian was skipped), shows subagent with --include-subagents
        let list_default = Command::new(bin())
            .args(["list", "--db", db.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        let list_json: Value = serde_json::from_slice(&list_default.stdout).unwrap();
        assert_eq!(list_json["total_sessions"], 4);

        let list_all = Command::new(bin())
            .args([
                "list",
                "--db",
                db.to_str().unwrap(),
                "--include-subagents",
                "--json",
            ])
            .output()
            .unwrap();
        let list_all_json: Value = serde_json::from_slice(&list_all.stdout).unwrap();
        assert_eq!(list_all_json["total_sessions"], 5);

        // Read by bare native session ID works
        let read_out = Command::new(bin())
            .args([
                "read",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "codex-uuid-2",
            ])
            .output()
            .unwrap();
        assert!(read_out.status.success());
        let read_json: Value = serde_json::from_slice(&read_out.stdout).unwrap();
        assert_eq!(read_json["session_id"], "codex:codex-uuid-2");
        assert_eq!(read_json["git_branch"], "feat/perf");
        assert!(read_json["turns"].as_array().unwrap().len() >= 4);

        // SQL read-only SELECT works
        let sql_ok = Command::new(bin())
            .args([
                "sql",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "SELECT harness, COUNT(*) AS cnt FROM sessions GROUP BY harness ORDER BY harness",
            ])
            .output()
            .unwrap();
        assert!(sql_ok.status.success());
        let sql_json: Value = serde_json::from_slice(&sql_ok.stdout).unwrap();
        assert_eq!(sql_json["row_count"], 4);

        // SQL rejects writes
        let sql_bad = Command::new(bin())
            .args(["sql", "--db", db.to_str().unwrap(), "DELETE FROM sessions"])
            .output()
            .unwrap();
        assert!(!sql_bad.status.success());
    }
}

#[test]
fn test_incremental_append_and_truncate_resync() {
    let tmp = TempDir::new().unwrap();
    let file_list = write_fixture_corpus(&tmp);
    let db = tmp.path().join("inc.sqlite");

    // Initial sync
    let out1 = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            file_list.to_str().unwrap(),
            "--fts-mode",
            "weighted",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out1.status.success());

    // No-op re-sync skips all 4 unchanged files
    let out2 = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            file_list.to_str().unwrap(),
            "--fts-mode",
            "weighted",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out2.status.success());
    let j2: Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert_eq!(j2["files_skipped_unchanged"], 8);
    assert_eq!(j2["files_synced"], 0);

    // Append to skipped OMP advisor mirror: must stay skipped!
    let omp_mirror = tmp
        .path()
        .join(".omp/agent/sessions/-test-ompapp/2026-11-23T10-05-00-000Z_omp-advisor-mirror.jsonl");
    {
        let mut f = OpenOptions::new().append(true).open(&omp_mirror).unwrap();
        writeln!(
            f,
            "{{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:06:00Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"late_tail_on_skipped_mirror_xyz\"}}]}}}}"
        )
        .unwrap();
    }

    // Append one new turn to agy transcript
    let agy_file = tmp.path().join(
        ".gemini/antigravity-cli/brain/agy-conv-3/.system_generated/logs/transcript_full.jsonl",
    );
    {
        let mut f = OpenOptions::new().append(true).open(&agy_file).unwrap();
        writeln!(
            f,
            "{{\"step_index\":3,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:05:00Z\",\"content\":\"incremental_append_token_xyz\"}}"
        )
        .unwrap();
    }

    let out3 = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            file_list.to_str().unwrap(),
            "--fts-mode",
            "weighted",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out3.status.success());
    let j3: Value = serde_json::from_slice(&out3.stdout).unwrap();
    assert_eq!(j3["files_synced"], 1);
    assert_eq!(j3["files_skipped_noise"], 1);
    assert_eq!(j3["turns_added"], 1);

    // Confirm appended tail on skipped advisor mirror was NOT indexed
    let leaked = Command::new(bin())
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "late_tail_on_skipped_mirror_xyz",
        ])
        .output()
        .unwrap();
    assert!(leaked.status.success());
    let lj: Value = serde_json::from_slice(&leaked.stdout).unwrap();
    assert_eq!(lj["hits"].as_array().unwrap().len(), 0);

    // Verify new turn is searchable via weighted prose: column filter
    let hit = Command::new(bin())
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "prose:incremental_append_token_xyz",
        ])
        .output()
        .unwrap();
    assert!(hit.status.success());
    let hj: Value = serde_json::from_slice(&hit.stdout).unwrap();
    assert_eq!(hj["hits"].as_array().unwrap().len(), 1);

    // Truncate/rewrite file and verify FTS5 integrity check still passes
    fs::write(
        &agy_file,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T16:00:00Z\",\"content\":\"rewritten_only_token_abc\"}\n",
    )
    .unwrap();
    let out4 = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            file_list.to_str().unwrap(),
            "--fts-mode",
            "weighted",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out4.status.success());

    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
        [],
    )
    .expect("FTS5 integrity check failed after truncate/resync");

    let old_hit = Command::new(bin())
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "incremental_append_token_xyz",
        ])
        .output()
        .unwrap();
    let ohj: Value = serde_json::from_slice(&old_hit.stdout).unwrap();
    assert_eq!(ohj["hits"].as_array().unwrap().len(), 0);

    let new_hit = Command::new(bin())
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "rewritten_only_token_abc",
        ])
        .output()
        .unwrap();
    let nhj: Value = serde_json::from_slice(&new_hit.stdout).unwrap();
    assert_eq!(nhj["hits"].as_array().unwrap().len(), 1);
}

#[test]
fn test_prune_removes_legacy_plumbing_and_preserves_fts_integrity() {
    let tmp = TempDir::new().unwrap();
    let file_list = write_fixture_corpus(&tmp);
    let db = tmp.path().join("prune.sqlite");

    let out = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            file_list.to_str().unwrap(),
            "--fts-mode",
            "weighted",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    // Simulate legacy pre-fix rows already present in an older DB
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO turns (session_id, seq, timestamp, role, tool_name, content, truncated)
             VALUES ('claude:sess-claude-1', 99, '2026-11-20T10:10:00Z', 'user', NULL,
                     'Base directory for this skill: /fake legacy_skill_prune_target', 0)",
            [],
        )
        .unwrap();
        let rowid1 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO turns_fts(rowid, prose, tool, thinking) VALUES (?1, ?2, '', '')",
            rusqlite::params![
                rowid1,
                "Base directory for this skill: /fake legacy_skill_prune_target"
            ],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO turns (session_id, seq, timestamp, role, tool_name, content, truncated)
             VALUES ('claude:sess-claude-1', 100, '2026-11-20T10:10:01Z', 'assistant', NULL, '.', 0)",
            [],
        )
        .unwrap();
        let rowid2 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO turns_fts(rowid, prose, tool, thinking) VALUES (?1, '.', '', '')",
            rusqlite::params![rowid2],
        )
        .unwrap();
    }

    // Dry run reports 1 user plumbing + 1 assistant noop without deleting
    let dry = Command::new(bin())
        .args(["prune", "--db", db.to_str().unwrap(), "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(dry.status.success());
    let dry_json: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_json["user_plumbing_turns_pruned"], 1);
    assert_eq!(dry_json["assistant_noop_turns_pruned"], 1);

    // Real prune deletes them cleanly and passes FTS5 integrity-check
    let real = Command::new(bin())
        .args(["prune", "--db", db.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(
        real.status.success(),
        "prune failed: {}",
        String::from_utf8_lossy(&real.stderr)
    );
    let real_json: Value = serde_json::from_slice(&real.stdout).unwrap();
    assert_eq!(real_json["user_plumbing_turns_pruned"], 1);
    assert_eq!(real_json["assistant_noop_turns_pruned"], 1);

    let after = Command::new(bin())
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "legacy_skill_prune_target",
        ])
        .output()
        .unwrap();
    let aj: Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(aj["hits"].as_array().unwrap().len(), 0);

    // Syncing with an empty file-list (simulating a sandbox hiding session dirs) must NOT advance last_synced_at
    let empty_list = tmp.path().join("empty.tsv");
    fs::write(&empty_list, "").unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('last_synced_at', '1000')",
            [],
        )
        .unwrap();
    }
    let zero_sync = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            empty_list.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(zero_sync.status.success());
    let last_synced: String = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT value FROM meta WHERE key = 'last_synced_at'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(last_synced, "1000");
}

fn write_agy_profile(
    home: &std::path::Path,
    base_rel: &str,
    conv: &str,
    workspace: &str,
    needle: &str,
) {
    let base = home.join(base_rel);
    let logs = base.join(format!("brain/{conv}/.system_generated/logs"));
    fs::create_dir_all(&logs).unwrap();
    fs::write(
        logs.join("transcript_full.jsonl"),
        format!("{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\n{needle}\\n</USER_REQUEST>\"}}\n"),
    )
    .unwrap();
    let conn = Connection::open(base.join("conversation_summaries.db")).unwrap();
    conn.execute(
        "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_summaries VALUES (?1, 'T', ?2, '', '', '2026-12-01 10:00:01+00:00')",
        [conv, &format!("[\"file://{workspace}\"]")],
    )
    .unwrap();
}

fn agy_rows(db: &std::path::Path) -> Vec<(String, String, String, String)> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT session_id, profile, project_path, resume_cmd FROM sessions ORDER BY session_id")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn row(id: &str, profile: &str, project: &str, resume: &str) -> (String, String, String, String) {
    (
        id.to_string(),
        profile.to_string(),
        project.to_string(),
        resume.to_string(),
    )
}

#[test]
fn test_discovers_isolated_agy_profile_homes() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "main_profile_needle",
    );
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-1",
        "/Users/test/kevin",
        "sigint_profile_needle",
    );
    write_agy_profile(
        home,
        ".agy-$(touch pwned)/.gemini/antigravity-cli",
        "conv-2",
        "/Users/test/evil",
        "evil_profile_needle",
    );
    write_agy_profile(
        home,
        "agy-nodot/.gemini/antigravity-cli",
        "conv-1",
        "/Users/test/nodot",
        "nodot_profile_needle",
    );
    let db = home.join("idx.sqlite");

    let out = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--harness",
            "agy",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    assert_eq!(
        agy_rows(&db),
        vec![
            row(
                "agy:conv-1",
                "antigravity-cli",
                "/Users/test/main",
                "cd '/Users/test/main' && agy --conversation 'conv-1'"
            ),
            row(
                "agy:sigint:conv-1",
                ".agy-sigint",
                "/Users/test/kevin",
                "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-1'"
            ),
        ]
    );

    for (needle, hits) in [
        ("sigint_profile_needle", 1),
        ("main_profile_needle", 1),
        ("evil_profile_needle", 0),
        ("nodot_profile_needle", 0),
    ] {
        let out = Command::new(bin())
            .env("HOME", home)
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--no-sync",
                "--json",
                needle,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fts failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let j: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(j["hits"].as_array().unwrap().len(), hits, "{needle}");
    }
}

fn sessions_matching(db: &std::path::Path, needle: &str) -> Vec<String> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT DISTINCT t.session_id FROM turns_fts JOIN turns t ON t.id = turns_fts.rowid WHERE turns_fts MATCH ?1 ORDER BY 1")
        .unwrap();
    stmt.query_map([needle], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn sync_agy(home: &std::path::Path, db: &std::path::Path) {
    let out = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--harness",
            "agy",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn index_under_legacy_id(db: &std::path::Path, from: &str, to: &str) {
    let conn = Connection::open(db).unwrap();
    for table in ["turns", "sync_watermarks", "sessions"] {
        conn.execute(
            &format!("UPDATE {table} SET session_id = ?2 WHERE session_id = ?1"),
            [from, to],
        )
        .unwrap();
    }
}

fn append_agy_turn(home: &std::path::Path, base_rel: &str, conv: &str, needle: &str) {
    let path = home.join(base_rel).join(format!(
        "brain/{conv}/.system_generated/logs/transcript_full.jsonl"
    ));
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{{\"step_index\":1,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-02T10:00:00Z\",\"content\":\"<USER_REQUEST>\\n{needle}\\n</USER_REQUEST>\"}}\n"));
    fs::write(&path, text).unwrap();
}

#[test]
fn test_indexed_agy_file_keeps_its_session_id() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-7",
        "/Users/test/kevin",
        "first_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-7", "agy:conv-7");

    append_agy_turn(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-7",
        "appended_needle",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:conv-7",
            ".agy-sigint",
            "/Users/test/kevin",
            "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-7'"
        )]
    );
    assert_eq!(sessions_matching(&db, "first_needle"), vec!["agy:conv-7"]);
    assert_eq!(
        sessions_matching(&db, "appended_needle"),
        vec!["agy:conv-7"]
    );
}

#[test]
fn test_agy_conversation_folder_with_colon_is_not_indexed() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "sigint:conv-1",
        "/Users/test/main",
        "colon_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    assert!(agy_rows(&db).is_empty());
}

#[test]
fn test_file_list_label_cannot_override_agy_profile_from_path() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-8",
        "/Users/test/kevin",
        "label_needle",
    );
    let transcript = home.join(".agy-sigint/.gemini/antigravity-cli/brain/conv-8/.system_generated/logs/transcript_full.jsonl");
    let list = home.join("files.tsv");
    fs::write(
        &list,
        format!("agy\tantigravity-cli\t{}\n", transcript.display()),
    )
    .unwrap();
    let db = home.join("idx.sqlite");

    let out = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--json",
            "--file-list",
            list.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:sigint:conv-8",
            ".agy-sigint",
            "/Users/test/kevin",
            "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-8'"
        )]
    );
}

fn run_hook(home: &TempDir, harness: &str, payload: &Value) -> std::process::Output {
    let db = home.path().join("sessions.sqlite");
    Command::new(bin())
        .args(["hook", harness, "--db", db.to_str().unwrap()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())?;
            child.wait_with_output()
        })
        .unwrap()
}

fn hook_home() -> TempDir {
    hook_home_with_mode("weighted")
}

fn hook_home_with_mode(mode: &str) -> TempDir {
    let home = TempDir::new().unwrap();
    let db = home.path().join("sessions.sqlite");
    let project = home.path().join("repo");
    fs::create_dir_all(&project).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap()
            .success()
    );
    let corpus = TempDir::new().unwrap();
    let files = write_fixture_corpus(&corpus);
    let out = Command::new(bin())
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            files.to_str().unwrap(),
            "--fts-mode",
            mode,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fixture sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE sessions SET turn_count = 20, project_path = ?1",
            [project.to_string_lossy().as_ref()],
        )
        .unwrap();
    home
}

fn hook_cwd(home: &TempDir) -> String {
    home.path().join("repo").to_string_lossy().into_owned()
}

fn fake_api_key() -> String {
    ["sk", "-", "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"].concat()
}

fn add_hook_turn(home: &TempDir, session_id: &str, role: &str, content: &str) {
    let project = home.path().join("repo");
    add_hook_session_turn(
        home,
        session_id,
        "claude",
        project.to_str().unwrap(),
        session_id,
        role,
        content,
    );
}

fn add_hook_session_turn(
    home: &TempDir,
    session_id: &str,
    harness: &str,
    project_path: &str,
    title: &str,
    role: &str,
    content: &str,
) {
    let db = home.path().join("sessions.sqlite");
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO sessions
         (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count)
         VALUES (?1, ?2, 'default', ?3, ?4,
                 '2026-11-20T10:00:00Z', '2026-11-20T10:00:00Z', '/fixture', 20)",
        rusqlite::params![session_id, harness, project_path, title],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO turns(session_id, seq, timestamp, role, content)
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM turns WHERE session_id=?1),
                 '2026-11-20T10:00:00Z', ?2, ?3)",
        rusqlite::params![session_id, role, content],
    )
    .unwrap();
    let rowid = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO turns_fts(rowid, prose, tool, thinking)
         VALUES (?1, CASE WHEN ?2 IN ('user','assistant') THEN ?3 ELSE '' END,
                    CASE WHEN ?2 IN ('tool_use','tool_result') THEN ?3 ELSE '' END,
                    CASE WHEN ?2='thinking' THEN ?3 ELSE '' END)",
        rusqlite::params![rowid, role, content],
    )
    .unwrap();
}

#[test]
fn hook_e2e_routes_session_start_and_recall_for_each_harness() {
    let home = hook_home();
    for harness in ["claude", "codex", "agy"] {
        add_hook_session_turn(
            &home,
            &format!("{harness}:current"),
            harness,
            &hook_cwd(&home),
            "current session",
            "assistant",
            "current session turn",
        );
    }
    let probe_db = home.path().join("sessions.sqlite");
    let probe_conn = Connection::open(&probe_db).unwrap();
    for (id, preview, turns) in [
        ("claude:probe", "Run pwd and reply with only its output.", 4),
        (
            "claude:swarm-worker",
            "You are `w1` in room `swarm-x`.",
            300,
        ),
    ] {
        probe_conn
            .execute(
                "INSERT INTO sessions (session_id, harness, profile, project_path, preview, started_at, updated_at, source_path, turn_count)
                 VALUES (?1, 'claude', 'default', ?4, ?2, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '/fixture', ?3)",
                rusqlite::params![id, preview, turns, hook_cwd(&home)],
            )
            .unwrap();
    }
    drop(probe_conn);

    for (harness, event) in [
        ("claude", "SessionStart"),
        ("codex", "SessionStart"),
        ("agy", "SessionStart"),
    ] {
        let payload = serde_json::json!({
            "session_id": format!("{harness}:current"), "conversationId": format!("{harness}:current"),
            "cwd": hook_cwd(&home), "hookEventName": event, "invocationNum": 0,
        });
        let output = run_hook(&home, harness, &payload);
        assert!(output.status.success(), "{harness} hook failed");
        if harness != "agy" {
            let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(
                parsed["hookSpecificOutput"]["hookEventName"],
                "SessionStart"
            );
        }
        let text = hook_text(&output.stdout, harness);
        assert!(text.contains("Fix SQLite WAL Lock"), "{harness}: {text}");
        assert!(!text.contains(&format!("{harness}:current")));
        assert!(
            !text.contains("claude:probe"),
            "short probe is noise: {text}"
        );
        assert!(
            !text.contains("claude:swarm-worker"),
            "worker brief is noise: {text}"
        );
    }

    Connection::open(home.path().join("sessions.sqlite"))
        .unwrap()
        .execute(
            "UPDATE sessions SET turn_count = 0 WHERE session_id NOT IN ('claude:probe', 'claude:swarm-worker')",
            [],
        )
        .unwrap();
    let probe_only = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:probe-only-current", "cwd":hook_cwd(&home), "hookEventName":"SessionStart"
        }),
    );
    assert!(probe_only.status.success());
    assert!(probe_only.stdout.is_empty());

    for (harness, event) in [
        ("claude", "UserPromptSubmit"),
        ("codex", "UserPromptSubmit"),
        ("agy", "PreInvocation"),
    ] {
        let payload = serde_json::json!({
            "session_id": format!("{harness}:current"), "conversationId": format!("{harness}:current"),
            "cwd": hook_cwd(&home), "hookEventName": event, "invocationNum": 0,
            "prompt": "how did we fix SQLite WAL locks last time? \" : * NOT ^",
            "lastUserInput": "how did we fix SQLite WAL locks last time? \" : * NOT ^",
        });
        let output = run_hook(&home, harness, &payload);
        assert!(output.status.success(), "{harness} hook failed");
        if harness != "agy" {
            let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(
                parsed["hookSpecificOutput"]["hookEventName"],
                "UserPromptSubmit"
            );
        }
        let text = hook_text(&output.stdout, harness);
        assert!(text.contains("Fix SQLite WAL Lock"), "{harness}: {text}");
        assert!(text.contains("Related past sessions"));
    }

    for (invocation, expected) in [(0, true), (1, false), (2, false)] {
        let output = run_hook(
            &home,
            "agy",
            &serde_json::json!({
                "conversationId":"agy:current", "cwd":hook_cwd(&home),
                "hookEventName":"PreInvocation", "invocationNum":invocation,
                "lastUserInput":"how did we fix SQLite WAL locks last time"
            }),
        );
        assert_eq!(
            !output.stdout.is_empty(),
            expected,
            "invocationNum={invocation}"
        );
    }
}

#[test]
fn hook_e2e_bad_input_missing_db_locked_db_and_watchdog_fail_open() {
    let home = hook_home();
    let payload = serde_json::json!({
        "session_id":"claude:current", "cwd":hook_cwd(&home),
        "hookEventName":"UserPromptSubmit", "prompt":"how did we fix SQLite WAL locks last time"
    });
    let positive = run_hook(&home, "claude", &payload);
    assert!(String::from_utf8_lossy(&positive.stdout).contains("Fix SQLite WAL Lock"));

    let missing = run_hook_with_args(
        &home,
        "claude",
        &payload,
        Some(&home.path().join("missing.sqlite")),
    );
    assert!(missing.status.success());
    assert!(missing.stdout.is_empty());
    for bytes in [b"".as_slice(), b"{ broken".as_slice()] {
        let output = run_hook_bytes(
            &home,
            "claude",
            &home.path().join("sessions.sqlite"),
            bytes,
            false,
        );
        assert!(output.status.success());
        assert!(output.stdout.is_empty());
    }

    let db = home.path().join("sessions.sqlite");
    let lock = Connection::open(&db).unwrap();
    lock.execute_batch(
        "PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;",
    )
    .unwrap();
    let started = std::time::Instant::now();
    let locked = run_hook(&home, "claude", &payload);
    let elapsed = started.elapsed();
    lock.execute_batch("ROLLBACK;").unwrap();
    assert!(locked.status.success());
    assert!(locked.stdout.is_empty());
    assert!(
        elapsed < std::time::Duration::from_millis(1_500),
        "lock took {elapsed:?}"
    );

    let (held, elapsed) = run_hook_bounded(&home, "claude", &db, b"", true, Some(300));
    assert!(held.status.success());
    assert!(held.stdout.is_empty(), "fail-open prints nothing");
    assert!(
        elapsed >= std::time::Duration::from_millis(250)
            && elapsed < std::time::Duration::from_millis(750),
        "held stdin must end at the 300 ms watchdog, ended after {elapsed:?}"
    );
}

#[test]
fn hook_e2e_recall_works_with_flat_and_prose_indexes() {
    for mode in ["flat", "prose"] {
        let home = hook_home_with_mode(mode);
        let output = run_hook(
            &home,
            "claude",
            &serde_json::json!({
                "session_id":"claude:current", "cwd":hook_cwd(&home),
                "hookEventName":"UserPromptSubmit", "prompt":"how did we enable SQLite WAL mode last time"
            }),
        );
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("claude:sess-claude-1"),
            "{mode}: {:?}",
            output.stdout
        );
    }
}

fn run_hook_with_args(
    home: &TempDir,
    harness: &str,
    payload: &Value,
    db: Option<&Path>,
) -> std::process::Output {
    let db = db
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.path().join("sessions.sqlite"));
    run_hook_bytes(home, harness, &db, payload.to_string().as_bytes(), false)
}

fn run_hook_bounded(
    home: &TempDir,
    harness: &str,
    db: &Path,
    payload: &[u8],
    keep_stdin_open: bool,
    budget_ms: Option<u64>,
) -> (std::process::Output, std::time::Duration) {
    use std::io::Read;
    let mut cmd = Command::new(bin());
    cmd.args(["hook", harness, "--db", db.to_str().unwrap()]);
    if let Some(ms) = budget_ms {
        cmd.args(["--budget-ms", &ms.to_string()]);
    }
    let mut child = cmd
        .env("HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(payload).unwrap();
    let held_stdin = keep_stdin_open.then_some(stdin);
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(3) {
            let _ = child.kill();
            panic!("hook outlived its 1.5 s watchdog by over a second");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let elapsed = started.elapsed();
    drop(held_stdin);
    let mut stdout = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    let mut stderr = Vec::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut stderr)
        .unwrap();
    (
        std::process::Output {
            status,
            stdout,
            stderr,
        },
        elapsed,
    )
}

fn run_hook_bytes(
    home: &TempDir,
    harness: &str,
    db: &Path,
    payload: &[u8],
    keep_stdin_open: bool,
) -> std::process::Output {
    let mut child = Command::new(bin())
        .args(["hook", harness, "--db", db.to_str().unwrap()])
        .env("HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(payload).unwrap();
    if !keep_stdin_open {
        drop(stdin);
    }
    child.wait_with_output().unwrap()
}

#[test]
fn hook_e2e_cue_filter_and_tool_role_have_positive_controls() {
    let home = hook_home();
    add_hook_turn(
        &home,
        "claude:tool-only-secret",
        "tool_result",
        "quartzneedletoolonly cobaltmarker",
    );
    add_hook_session_turn(
        &home,
        "claude:assistant-secret",
        "claude",
        &hook_cwd(&home),
        &format!("quartzneedle {}", fake_api_key()),
        "assistant",
        "quartzneedle assistant answer",
    );
    add_hook_turn(
        &home,
        "claude:current",
        "assistant",
        "Existing current session turn.",
    );

    let tool_only = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current", "cwd": hook_cwd(&home),
            "hookEventName": "UserPromptSubmit",
            "prompt": "how did we fix quartzneedletoolonly cobaltmarker last time"
        }),
    );
    assert!(tool_only.status.success());
    assert!(
        tool_only.stdout.is_empty(),
        "tool_result-only hit must not be returned"
    );
    let tool_control = Command::new(bin())
        .args([
            "fts",
            "--db",
            home.path().join("sessions.sqlite").to_str().unwrap(),
            "--role",
            "tool_result",
            "--json",
            "quartzneedletoolonly",
            "cobaltmarker",
        ])
        .output()
        .unwrap();
    assert!(tool_control.status.success());
    let tool_json: Value = serde_json::from_slice(&tool_control.stdout).unwrap();
    assert_eq!(
        tool_json["hits"][0]["session_id"],
        "claude:tool-only-secret"
    );

    let prose = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current", "cwd": hook_cwd(&home),
            "hookEventName": "UserPromptSubmit", "prompt": "how did we answer quartzneedle last time"
        }),
    );
    let prose_text = String::from_utf8_lossy(&prose.stdout);
    assert!(
        prose_text.contains("claude:assistant-secret"),
        "prose control must match"
    );
    assert!(
        !prose_text.contains(&fake_api_key()),
        "title secret must be redacted"
    );

    let no_cue = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current", "cwd": hook_cwd(&home),
            "hookEventName": "UserPromptSubmit", "prompt": "quartzneedle assistant answer"
        }),
    );
    assert!(
        no_cue.stdout.is_empty(),
        "no recall cue should produce no output"
    );

    let garbage = Command::new(bin())
        .args([
            "hook",
            "claude",
            "--db",
            home.path().join("sessions.sqlite").to_str().unwrap(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child.stdin.take().unwrap().write_all(b"{ garbage")?;
            child.wait_with_output()
        })
        .unwrap();
    assert!(garbage.status.success());
    assert!(garbage.stdout.is_empty());

    let missing_home = TempDir::new().unwrap();
    let missing = run_hook(
        &missing_home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:x", "cwd": "/tmp", "prompt": "last time fix quartz"
        }),
    );
    assert!(missing.status.success());
    assert!(missing.stdout.is_empty());
}

#[test]
fn hook_e2e_uses_repo_preference_and_self_exclusion() {
    let home = hook_home();
    add_hook_turn(
        &home,
        "claude:current",
        "assistant",
        "we resolve cobaltneedle in the current session",
    );
    let other_session = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:someone-else", "cwd": hook_cwd(&home), "hookEventName":"UserPromptSubmit",
            "prompt": "how did we cobaltneedle last time"
        }),
    );
    assert!(
        String::from_utf8_lossy(&other_session.stdout).contains("claude:current"),
        "fixture must match when it is not the current session"
    );

    let remote = home.path().join("remote-repo");
    fs::create_dir_all(&remote).unwrap();
    add_hook_session_turn(
        &home,
        "claude:local-ranking",
        "claude",
        &hook_cwd(&home),
        "local ranking",
        "assistant",
        "resolve rankingneedle local answer orleftneedle",
    );
    add_hook_session_turn(
        &home,
        "claude:remote-ranking",
        "claude",
        remote.to_str().unwrap(),
        "remote ranking",
        "assistant",
        &format!("{} orleftneedle", "resolve rankingneedle ".repeat(20)),
    );
    add_hook_session_turn(
        &home,
        "claude:local-right",
        "claude",
        &hook_cwd(&home),
        "local right",
        "assistant",
        "orrightneedle local answer",
    );
    let ranked = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:ranking-current", "cwd":hook_cwd(&home),
            "hookEventName":"UserPromptSubmit", "prompt":"how did we resolve rankingneedle last time"
        }),
    );
    let ranked_text = String::from_utf8_lossy(&ranked.stdout);
    let local_position = ranked_text
        .find("claude:local-ranking")
        .expect("local positive control");
    let remote_position = ranked_text
        .find("claude:remote-ranking")
        .expect("remote positive control");
    assert!(
        local_position < remote_position,
        "repo result should rank first: {ranked_text}"
    );
    assert!(ranked_text.starts_with("{"), "json output");
    assert!(
        hook_text(&ranked.stdout, "claude").starts_with("Related past sessions"),
        "pointer block carries its header"
    );
    let partial = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:ranking-current", "cwd":hook_cwd(&home),
            "hookEventName":"UserPromptSubmit", "prompt":"how did we orleftneedle orrightneedle last time"
        }),
    );
    let partial_text = String::from_utf8_lossy(&partial.stdout);
    let local = partial_text
        .find("claude:local-ranking")
        .expect("partial match keeps repo hits");
    let remote = partial_text
        .find("claude:remote-ranking")
        .expect("partial match keeps cross-repo hits");
    assert!(local < remote, "repo hits rank first: {partial_text}");
    let current_only = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current", "cwd": hook_cwd(&home), "hookEventName":"UserPromptSubmit",
            "prompt": "how did we cobaltneedle last time"
        }),
    );
    assert!(current_only.status.success());
    assert!(current_only.stdout.is_empty());

    let db = home.path().join("sessions.sqlite");
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "UPDATE sessions SET project_path=?1 WHERE session_id='claude:sess-claude-1'",
        [hook_cwd(&home)],
    )
    .unwrap();
    drop(conn);
    let worktree = run_hook(
        &home,
        "claude",
        &serde_json::json!({"session_id":"codex:worktree-current","cwd":hook_cwd(&home),"hookEventName":"SessionStart"}),
    );
    assert!(worktree.status.success());
    let parsed: Value = serde_json::from_slice(&worktree.stdout).unwrap();
    assert!(
        parsed["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains("Fix SQLite WAL Lock")
    );

    add_hook_turn(
        &home,
        "agy:profile-a:agy-native-current",
        "assistant",
        "we discuss profileisolationneedle in prior assistant text",
    );
    let other_agy = run_hook(
        &home,
        "agy",
        &serde_json::json!({
            "conversationId": "agy-someone-else", "cwd": hook_cwd(&home),
            "lastUserInput": "why did we discuss profileisolationneedle last time",
            "invocationNum": 0, "hookEventName": "PreInvocation"
        }),
    );
    assert!(
        String::from_utf8_lossy(&other_agy.stdout).contains("agy-native-current"),
        "fixture must match when it is not the current session"
    );
    let agy_self = run_hook(
        &home,
        "agy",
        &serde_json::json!({
            "conversationId": "agy-native-current", "cwd": hook_cwd(&home),
            "lastUserInput": "why did we discuss profileisolationneedle last time",
            "invocationNum": 0, "hookEventName": "PreInvocation"
        }),
    );
    assert!(agy_self.status.success());
    assert!(
        agy_self.stdout.is_empty(),
        "profile-prefixed native session id must self-exclude"
    );
}

#[test]
fn hook_e2e_linked_worktree_matches_worktree_and_main_roots() {
    let home = hook_home();
    let temp = TempDir::new().unwrap();
    let main = temp.path().join("main");
    let worktree = temp.path().join("linked");
    fs::create_dir_all(&main).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&main)
            .status()
            .unwrap()
            .success()
    );
    Command::new("git")
        .args(["config", "user.email", "test@example.invalid"])
        .current_dir(&main)
        .status()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(&main)
        .status()
        .unwrap();
    fs::write(main.join("tracked.txt"), "seed").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "tracked.txt"])
            .current_dir(&main)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-qm", "seed"])
            .current_dir(&main)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args([
                "worktree",
                "add",
                "-qb",
                "linked",
                worktree.to_str().unwrap()
            ])
            .current_dir(&main)
            .status()
            .unwrap()
            .success()
    );
    add_hook_session_turn(
        &home,
        "claude:linked-match",
        "claude",
        worktree.to_str().unwrap(),
        "linked title",
        "assistant",
        "we fixed worktreeneedle quickly",
    );
    add_hook_session_turn(
        &home,
        "claude:main-match",
        "claude",
        main.canonicalize().unwrap().to_str().unwrap(),
        "main title",
        "assistant",
        "we fixed worktreeneedle reliably",
    );
    add_hook_session_turn(
        &home,
        "claude:elsewhere",
        "claude",
        temp.path().to_str().unwrap(),
        "elsewhere title",
        "assistant",
        "unrelated",
    );
    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({"session_id":"claude:current","cwd":worktree,"hookEventName":"SessionStart"}),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("claude:linked-match"),
        "worktree root: {text}"
    );
    assert!(text.contains("claude:main-match"), "main root: {text}");
    assert!(
        !text.contains("claude:elsewhere"),
        "parent of the repos is not a root: {text}"
    );

    let from_main = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:main-current", "cwd":main, "hookEventName":"SessionStart"
        }),
    );
    let from_main = String::from_utf8_lossy(&from_main.stdout);
    assert!(
        from_main.contains("claude:linked-match"),
        "main checkout sees linked session: {from_main}"
    );
    assert!(
        from_main.contains("claude:main-match"),
        "main checkout positive control: {from_main}"
    );
}

#[test]
fn hook_e2e_separate_git_dir_links_main_without_core_worktree() {
    let home = hook_home();
    let temp = TempDir::new().unwrap();
    let main = temp.path().join("src").join("main");
    let meta = temp.path().join("meta").join("storage");
    let linked = temp.path().join("linked");
    fs::create_dir_all(&main).unwrap();
    fs::create_dir_all(meta.parent().unwrap()).unwrap();
    let git = |args: &[&str], dir: &Path| {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap()
                .success(),
            "git {args:?}"
        );
    };
    git(
        &["init", "-q", "--separate-git-dir", meta.to_str().unwrap()],
        &main,
    );
    git(&["config", "user.email", "test@example.invalid"], &main);
    git(&["config", "user.name", "Test"], &main);
    fs::write(main.join("tracked.txt"), "seed").unwrap();
    git(&["add", "tracked.txt"], &main);
    git(&["commit", "-qm", "seed"], &main);
    git(
        &["worktree", "add", "-qb", "linked", linked.to_str().unwrap()],
        &main,
    );
    add_hook_session_turn(
        &home,
        "claude:main-sep",
        "claude",
        main.canonicalize().unwrap().to_str().unwrap(),
        "main sep",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:linked-sep",
        "claude",
        linked.canonicalize().unwrap().to_str().unwrap(),
        "linked sep",
        "assistant",
        "x",
    );
    let start = |home: &TempDir| {
        let output = run_hook(
            home,
            "claude",
            &serde_json::json!({"session_id":"claude:current","cwd":linked,"hookEventName":"SessionStart"}),
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let output = start(&home);
    assert!(
        output.contains("claude:linked-sep"),
        "linked session positive control: {output}"
    );
    assert!(
        output.contains("claude:main-sep"),
        "main path shares the common git dir: {output}"
    );
}

#[test]
fn hook_e2e_separate_git_dir_named_git_matches_its_parent_path() {
    let home = hook_home();
    let temp = TempDir::new().unwrap();
    let meta = temp.path().join("meta");
    let common_git_dir = meta.join(".git");
    let checkout = meta.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    assert!(
        Command::new("git")
            .args([
                "init",
                "-q",
                "--separate-git-dir",
                common_git_dir.to_str().unwrap()
            ])
            .current_dir(&checkout)
            .status()
            .unwrap()
            .success()
    );
    add_hook_session_turn(
        &home,
        "claude:meta-parent-session",
        "claude",
        meta.to_str().unwrap(),
        "meta parent",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:checkout-session",
        "claude",
        checkout.to_str().unwrap(),
        "checkout",
        "assistant",
        "x",
    );

    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":checkout, "hookEventName":"SessionStart"
        }),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("claude:meta-parent-session"),
        "git treats the .git parent as a checkout: {text}"
    );
    assert!(
        text.contains("claude:checkout-session"),
        "actual checkout path is the positive control: {text}"
    );
}

#[test]
fn hook_e2e_recall_falls_back_past_current_hit_and_accepts_prompt_prefixes() {
    let home = hook_home();
    add_hook_turn(
        &home,
        "claude:now",
        "assistant",
        "amberfallback cobaltfallback together",
    );
    add_hook_turn(&home, "claude:earlier", "assistant", "amberfallback alone");
    let prompt = "how did we handle amberfallback cobaltfallback last time";
    let payload = |prompt: &str| serde_json::json!({"session_id":"claude:now","cwd":hook_cwd(&home),"hookEventName":"UserPromptSubmit","prompt":prompt});
    let fallback = run_hook(&home, "claude", &payload(prompt));
    let text = String::from_utf8_lossy(&fallback.stdout);
    assert!(
        text.contains("claude:earlier"),
        "OR fallback reaches the past session: {text}"
    );
    assert!(
        !text.contains("claude:now"),
        "current session excluded: {text}"
    );
    for injected in [
        format!("/recall {prompt}"),
        format!("/src: {prompt}"),
        format!("<my-component> {prompt}"),
        format!("<system-reminder>{prompt}</system-reminder>"),
        format!("You are `w1` in room `r`. {prompt}"),
    ] {
        let output = run_hook(&home, "claude", &payload(&injected));
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains("claude:earlier"),
            "cue prompt returns the control hit: {injected}: {text}"
        );
        assert!(
            !text.contains("claude:now"),
            "current session remains excluded: {text}"
        );
    }
}

#[test]
fn hook_e2e_repo_identity_handles_deleted_paths_and_filters_neighbor_repo() {
    let home = hook_home();
    let repo = home.path().join("repo");
    let deleted = repo.join("gone").join("nested");
    fs::create_dir_all(&deleted).unwrap();
    let sibling = home.path().join("sibling-repo");
    fs::create_dir_all(&sibling).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&sibling)
            .status()
            .unwrap()
            .success()
    );
    add_hook_session_turn(
        &home,
        "claude:deleted-child",
        "claude",
        deleted.to_str().unwrap(),
        "deleted child",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:repo-control",
        "claude",
        repo.to_str().unwrap(),
        "repo control",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:sibling",
        "claude",
        sibling.to_str().unwrap(),
        "sibling",
        "assistant",
        "x",
    );
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute("UPDATE sessions SET updated_at='2026-12-03T00:00:00Z' WHERE session_id='claude:deleted-child'", []).unwrap();
    conn.execute("UPDATE sessions SET updated_at='2026-12-02T00:00:00Z' WHERE session_id='claude:repo-control'", []).unwrap();
    conn.execute(
        "UPDATE sessions SET updated_at='2026-12-04T00:00:00Z' WHERE session_id='claude:sibling'",
        [],
    )
    .unwrap();
    drop(conn);
    fs::remove_dir_all(repo.join("gone")).unwrap();

    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":repo, "hookEventName":"SessionStart"
        }),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("claude:deleted-child"),
        "deleted child resolves to repo key: {text}"
    );
    assert!(
        text.contains("claude:repo-control"),
        "existing repo path is the positive control: {text}"
    );
    assert!(
        !text.contains("claude:sibling"),
        "neighbor repo is excluded: {text}"
    );
}

#[test]
fn hook_e2e_repo_identity_handles_symlinks_and_keyless_paths() {
    let home = hook_home();
    let repo = home.path().join("repo");
    let alias = home.path().join("repo-link");
    std::os::unix::fs::symlink(&repo, &alias).unwrap();
    add_hook_session_turn(
        &home,
        "claude:real-path",
        "claude",
        repo.to_str().unwrap(),
        "real path",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:alias-path",
        "claude",
        alias.to_str().unwrap(),
        "alias path",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:unknown-path",
        "claude",
        "unknown",
        "unknown path",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:relative-path",
        "claude",
        "repo",
        "relative path",
        "assistant",
        "x",
    );
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute("UPDATE sessions SET updated_at='2026-12-06T00:00:00Z' WHERE session_id='claude:unknown-path'", []).unwrap();
    conn.execute("UPDATE sessions SET updated_at='2026-12-05T00:00:00Z' WHERE session_id='claude:relative-path'", []).unwrap();
    conn.execute(
        "UPDATE sessions SET updated_at='2026-12-04T00:00:00Z' WHERE session_id='claude:real-path'",
        [],
    )
    .unwrap();
    conn.execute("UPDATE sessions SET updated_at='2026-12-03T00:00:00Z' WHERE session_id='claude:alias-path'", []).unwrap();
    drop(conn);

    let from_alias = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":alias, "hookEventName":"SessionStart"
        }),
    );
    let alias_text = String::from_utf8_lossy(&from_alias.stdout);
    assert!(
        alias_text.contains("claude:real-path"),
        "symlinked cwd matches canonical repo key: {alias_text}"
    );
    assert!(
        alias_text.contains("claude:alias-path"),
        "symlink path is a positive control: {alias_text}"
    );
    assert!(!alias_text.contains("claude:unknown-path"));
    assert!(!alias_text.contains("claude:relative-path"));

    let outside = home.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let outside_output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:outside-current", "cwd":outside, "hookEventName":"SessionStart"
        }),
    );
    assert!(
        outside_output.stdout.is_empty(),
        "cwd without a git key cannot match keyless rows"
    );
}

#[test]
fn hook_e2e_session_start_keeps_recent_repo_sessions_and_skips_workers() {
    let home = hook_home();
    add_hook_session_turn(
        &home,
        "claude:worker",
        "claude",
        &hook_cwd(&home),
        "worker title",
        "assistant",
        "x",
    );
    add_hook_session_turn(
        &home,
        "claude:ordinary",
        "claude",
        &hook_cwd(&home),
        "ordinary title",
        "assistant",
        "x",
    );
    for index in 0..5 {
        add_hook_session_turn(
            &home,
            &format!("claude:recent-{index}"),
            "claude",
            &hook_cwd(&home),
            &format!("recent {index}"),
            "assistant",
            "x",
        );
    }
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute(
        "UPDATE sessions SET preview=?1 WHERE session_id='claude:worker'",
        ["You are `agent` in room `test-room`."],
    )
    .unwrap();
    conn.execute(
        "UPDATE sessions SET updated_at='2026-12-07T00:00:02Z' WHERE session_id='claude:worker'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE sessions SET updated_at='2026-11-30T00:00:00Z' WHERE session_id='claude:ordinary'",
        [],
    )
    .unwrap();
    for index in 0..5 {
        conn.execute(
            "UPDATE sessions SET updated_at=?1 WHERE session_id=?2",
            rusqlite::params![
                format!("2026-12-06T00:00:0{}Z", 5 - index),
                format!("claude:recent-{index}")
            ],
        )
        .unwrap();
    }
    drop(conn);
    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":hook_cwd(&home), "hookEventName":"SessionStart"
        }),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        !text.contains("claude:ordinary"),
        "older than the five-session limit: {text}"
    );
    let positions: Vec<_> = (0..5)
        .map(|index| {
            text.find(&format!("claude:recent-{index}"))
                .expect("recent fixture match")
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "newest sessions appear first: {text}"
    );
    assert_eq!(
        positions.len(),
        5,
        "exactly five session pointers are included"
    );
    assert!(
        !text.contains("claude:worker"),
        "worker brief is omitted even when newest: {text}"
    );
}

#[test]
fn hook_e2e_recall_selects_rare_subject_after_long_intro_and_keeps_repo_or_hits() {
    let home = hook_home();
    let intro_terms: Vec<_> = (0..40).map(|i| format!("introterm{i:02}")).collect();
    for index in 0..40 {
        let content = intro_terms.join(" ");
        add_hook_turn(
            &home,
            &format!("claude:intro-{index}"),
            "assistant",
            &content,
        );
    }
    add_hook_turn(
        &home,
        "claude:sqlite-subject",
        "assistant",
        "SQLite WAL locks fixed with checkpoint",
    );
    let prompt = format!(
        "how did we {} SQLite WAL locks last time",
        intro_terms.join(" ")
    );
    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":hook_cwd(&home), "hookEventName":"UserPromptSubmit", "prompt":prompt
        }),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    let subject_position = text
        .find("claude:sqlite-subject")
        .expect("subject fixture match");
    let first_decoy = text.find("claude:intro-");
    assert!(
        first_decoy.is_none_or(|position| subject_position < position),
        "rare subject ranks before intro decoys: {text}"
    );
}

#[test]
fn hook_e2e_recall_cue_is_checked_before_database_and_filesystem() {
    let home = hook_home();
    add_hook_turn(
        &home,
        "claude:cue-control",
        "assistant",
        "cuecontrolneedle answer",
    );
    let fifo = home.path().join("blocking.sqlite");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let timed = |prompt: &str| {
        let payload = serde_json::json!({
            "session_id":"claude:current", "cwd":hook_cwd(&home), "hookEventName":"UserPromptSubmit", "prompt":prompt
        });
        run_hook_bounded(
            &home,
            "claude",
            &fifo,
            payload.to_string().as_bytes(),
            false,
            Some(300),
        )
    };
    let (no_cue, no_cue_elapsed) = timed("cuecontrolneedle answer");
    assert!(no_cue.status.success());
    assert!(no_cue.stdout.is_empty());
    assert!(
        no_cue_elapsed < std::time::Duration::from_millis(250),
        "no cue must return before touching the database, took {no_cue_elapsed:?}"
    );
    let (_, cue_elapsed) = timed("how did we solve cuecontrolneedle last time");
    assert!(
        cue_elapsed >= std::time::Duration::from_millis(250)
            && cue_elapsed < std::time::Duration::from_millis(750),
        "positive control: a cue opens the FIFO database and blocks until the 300 ms watchdog, took {cue_elapsed:?}"
    );

    let positive = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id":"claude:current", "cwd":hook_cwd(&home), "hookEventName":"UserPromptSubmit", "prompt":"how did we solve cuecontrolneedle last time"
        }),
    );
    assert!(
        String::from_utf8_lossy(&positive.stdout).contains("claude:cue-control"),
        "cue and fixture both match"
    );
}

fn hook_text(stdout: &[u8], harness: &str) -> String {
    let parsed: Value = serde_json::from_slice(stdout).unwrap();
    match harness {
        "agy" => parsed["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap()
            .to_string(),
        _ => parsed["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string(),
    }
}

fn last_synced_at(db: &std::path::Path) -> Option<String> {
    Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT value FROM meta WHERE key = 'last_synced_at'",
            [],
            |r| r.get(0),
        )
        .ok()
}

#[test]
fn test_restricted_sync_leaves_freshness_stamp_alone() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "fresh_needle",
    );
    let db = home.join("idx.sqlite");
    let sync = |extra: &[&str]| {
        let out = Command::new(bin())
            .env("HOME", home)
            .args(["sync", "--db", db.to_str().unwrap()])
            .args(extra)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    sync(&["--harness", "agy"]);
    assert_eq!(
        sessions_matching(&db, "fresh_needle").len(),
        1,
        "the restricted sync indexed the file"
    );
    assert_eq!(last_synced_at(&db), None);

    sync(&["--since-days", "3650"]);
    assert_eq!(last_synced_at(&db), None);

    sync(&[]);
    assert!(last_synced_at(&db).is_some());
}

#[cfg(unix)]
#[test]
fn test_resume_cmd_shell_quoting_prevents_injection_and_preserves_paths() {
    use std::os::unix::fs::PermissionsExt;

    // Use CARGO_TARGET_TMPDIR (under target/tmp) so paths are not skipped by is_temp_project_path (/tmp, /var/folders).
    let tmp_base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(&tmp_base).unwrap();
    let home_tmp = tempfile::tempdir_in(&tmp_base).unwrap();
    let ext_tmp = tempfile::tempdir_in(&tmp_base).unwrap();
    let home = home_tmp.path();
    let ext = ext_tmp.path();

    let sentinel = ext.join("sentinel_pwned");
    let scratch_cwd = ext.join("scratch_cwd");
    let bin_dir = ext.join("stub_bin");
    let capture_file = ext.join("capture.bin");
    fs::create_dir_all(&scratch_cwd).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    // Stub executables record canonical pwd, CLAUDE_CONFIG_DIR, and exact argv NUL-delimited.
    let stub_script = "#!/bin/sh\nprintf '%s\\0' \"$(pwd -P)\" \"${CLAUDE_CONFIG_DIR-}\" \"$@\" > \"$CAPTURE_FILE\"\n";
    for tool in ["claude", "codex", "agy", "agy-sigint", "omp"] {
        let p = bin_dir.join(tool);
        fs::write(&p, stub_script).unwrap();
        let mut perms = fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&p, perms).unwrap();
    }

    // Adversarial workspace directories (all valid POSIX directory names without '/').
    let abs_dir = ext.join("o'reilly $(touch $SENTINEL) `touch $SENTINEL` ; touch $SENTINEL $HOME");
    let home_sub_dir =
        home.join("work/o'reilly $(touch $SENTINEL) `touch $SENTINEL` ; touch $SENTINEL $HOME");
    let home_inject_dir =
        home.join("proj $(touch $SENTINEL) `touch $SENTINEL` ; touch $SENTINEL $HOME");
    let dash_parent = ext.join("dash_parent");
    let dash_dir = dash_parent.join("-dash-proj");
    for d in [&abs_dir, &home_sub_dir, &home_inject_dir, &dash_dir] {
        fs::create_dir_all(d).unwrap();
    }

    // 1a. Claude default profile: ~/... shortened workspace + adversarial session id
    let claude_id_1 = "claude-o'reilly $(touch $SENTINEL) ; touch $SENTINEL $HOME";
    let claude_proj_1 = home.join(".claude/projects/-adv-proj-1");
    fs::create_dir_all(&claude_proj_1).unwrap();
    fs::write(
        claude_proj_1.join(format!("{claude_id_1}.jsonl")),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "user",
                "sessionId": claude_id_1,
                "cwd": home_sub_dir.to_str().unwrap(),
                "timestamp": "2026-12-01T10:00:00Z",
                "message": { "content": "adv claude default session" }
            })
        ),
    )
    .unwrap();

    // 1b. Claude non-default profile with adversarial config dir name, workspace == $HOME (~)
    let claude_alt_dir = home.join(".claude-o'reilly $(touch $SENTINEL)");
    let claude_id_2 = "claude-alt $(touch $SENTINEL) `touch $SENTINEL`";
    let claude_proj_2 = claude_alt_dir.join("projects/-adv-proj-2");
    fs::create_dir_all(&claude_proj_2).unwrap();
    fs::write(
        claude_proj_2.join(format!("{claude_id_2}.jsonl")),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "user",
                "sessionId": claude_id_2,
                "cwd": home.to_str().unwrap(),
                "timestamp": "2026-12-01T10:01:00Z",
                "message": { "content": "adv claude alt profile session" }
            })
        ),
    )
    .unwrap();

    // 1c. Claude fallback folder starting with '-' (no cwd field in transcript)
    let claude_id_3 = "claude-dash-1";
    let claude_proj_3 = home.join(".claude/projects/-dash-proj");
    fs::create_dir_all(&claude_proj_3).unwrap();
    fs::write(
        claude_proj_3.join(format!("{claude_id_3}.jsonl")),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "user",
                "sessionId": claude_id_3,
                "timestamp": "2026-12-01T10:02:00Z",
                "message": { "content": "adv claude dash fallback session" }
            })
        ),
    )
    .unwrap();

    // 2a. Codex with absolute adversarial workspace + adversarial session id
    let codex_id_1 = "codex-o'reilly $(touch $SENTINEL) `touch $SENTINEL` ; touch $SENTINEL $HOME";
    let codex_dir = home.join(".codex/sessions/2026/12/01");
    fs::create_dir_all(&codex_dir).unwrap();
    fs::write(
        codex_dir.join("rollout-2026-12-01T10-00-00-adv1.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "timestamp": "2026-12-01T10:00:00Z",
                "type": "session_meta",
                "payload": {
                    "id": codex_id_1,
                    "cwd": abs_dir.to_str().unwrap(),
                    "timestamp": "2026-12-01T10:00:00Z"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-01T10:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "adv codex session 1" }]
                }
            }),
        ),
    )
    .unwrap();

    // 2b. Codex without cwd + adversarial session id
    let codex_id_2 = "codex-nocwd $(touch $SENTINEL) ; touch $SENTINEL";
    fs::write(
        codex_dir.join("rollout-2026-12-01T10-05-00-adv2.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "timestamp": "2026-12-01T10:05:00Z",
                "type": "session_meta",
                "payload": {
                    "id": codex_id_2,
                    "timestamp": "2026-12-01T10:05:00Z"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-01T10:05:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "adv codex session 2" }]
                }
            }),
        ),
    )
    .unwrap();

    // 3a. Agy default profile with ~/... adversarial workspace (no single quote -> executes injection if unquoted)
    let agy_default_base = home.join(".gemini/antigravity-cli");
    let agy_logs_1 = agy_default_base.join("brain/conv-adv_1/.system_generated/logs");
    fs::create_dir_all(&agy_logs_1).unwrap();
    fs::write(
        agy_logs_1.join("transcript_full.jsonl"),
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nadv agy default\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    let agy_conn_1 = Connection::open(agy_default_base.join("conversation_summaries.db")).unwrap();
    agy_conn_1
        .execute(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
            [],
        )
        .unwrap();
    agy_conn_1
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'T', ?2, '', '', '2026-12-01 10:00:01+00:00')",
            [
                "conv-adv_1",
                &serde_json::json!([format!("file://{}", home_inject_dir.to_str().unwrap())]).to_string(),
            ],
        )
        .unwrap();

    // 3b. Agy isolated profile with absolute adversarial workspace (with single quote + metachars)
    let agy_sigint_base = home.join(".agy-sigint/.gemini/antigravity-cli");
    let agy_logs_2 = agy_sigint_base.join("brain/conv-adv_2/.system_generated/logs");
    fs::create_dir_all(&agy_logs_2).unwrap();
    fs::write(
        agy_logs_2.join("transcript_full.jsonl"),
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nadv agy sigint\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    let agy_conn_2 = Connection::open(agy_sigint_base.join("conversation_summaries.db")).unwrap();
    agy_conn_2
        .execute(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
            [],
        )
        .unwrap();
    agy_conn_2
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'T', ?2, '', '', '2026-12-01 10:00:01+00:00')",
            [
                "conv-adv_2",
                &serde_json::json!([format!("file://{}", abs_dir.to_str().unwrap())]).to_string(),
            ],
        )
        .unwrap();

    // 3c. Agy default profile without workspace URI (tests `{launcher} --conversation <quoted>` branch)
    let agy_logs_3 = agy_default_base.join("brain/conv-adv_nocwd/.system_generated/logs");
    fs::create_dir_all(&agy_logs_3).unwrap();
    fs::write(
        agy_logs_3.join("transcript_full.jsonl"),
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:02:00Z\",\"content\":\"<USER_REQUEST>\\nadv agy nocwd\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();

    // 4a. OMP with ~/... adversarial workspace + adversarial id
    let omp_id_1 = "omp-o'reilly $(touch $SENTINEL) `touch $SENTINEL` ; touch $SENTINEL $HOME";
    let omp_dir = home.join(".omp/agent/sessions/-adv-omp");
    fs::create_dir_all(&omp_dir).unwrap();
    fs::write(
        omp_dir.join("2026-12-01T10-00-00-000Z_omp1.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "session",
                "version": 3,
                "id": omp_id_1,
                "timestamp": "2026-12-01T10:00:00Z",
                "cwd": home_sub_dir.to_str().unwrap()
            }),
            serde_json::json!({
                "type": "message",
                "timestamp": "2026-12-01T10:00:01Z",
                "message": { "role": "user", "content": [{ "type": "text", "text": "adv omp session 1" }] }
            }),
        ),
    )
    .unwrap();

    // 4b. OMP without cwd + adversarial id
    let omp_id_2 = "omp-nocwd $(touch $SENTINEL) ; touch $SENTINEL";
    fs::write(
        omp_dir.join("2026-12-01T10-05-00-000Z_omp2.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "session",
                "version": 3,
                "id": omp_id_2,
                "timestamp": "2026-12-01T10:05:00Z"
            }),
            serde_json::json!({
                "type": "message",
                "timestamp": "2026-12-01T10:05:01Z",
                "message": { "role": "user", "content": [{ "type": "text", "text": "adv omp session 2" }] }
            }),
        ),
    )
    .unwrap();

    // Sync all harnesses under fake HOME
    let db = ext.join("adv.sqlite");
    let sync_out = Command::new(bin())
        .env("HOME", home)
        .args(["sync", "--db", db.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(
        sync_out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&sync_out.stderr)
    );

    struct ResumeCase<'a> {
        session_id: String,
        start_dir: &'a std::path::Path,
        expected_cwd: &'a std::path::Path,
        expected_config_dir: Option<&'a std::path::Path>,
        expected_argv: Vec<&'a str>,
    }

    let cases = vec![
        ResumeCase {
            session_id: format!("claude:{claude_id_1}"),
            start_dir: &scratch_cwd,
            expected_cwd: &home_sub_dir,
            expected_config_dir: None,
            expected_argv: vec!["-r", claude_id_1],
        },
        ResumeCase {
            session_id: format!("claude:{claude_id_2}"),
            start_dir: &scratch_cwd,
            expected_cwd: home,
            expected_config_dir: Some(&claude_alt_dir),
            expected_argv: vec!["-r", claude_id_2],
        },
        ResumeCase {
            session_id: format!("claude:{claude_id_3}"),
            start_dir: &dash_parent,
            expected_cwd: &dash_dir,
            expected_config_dir: None,
            expected_argv: vec!["-r", claude_id_3],
        },
        ResumeCase {
            session_id: format!("codex:{codex_id_1}"),
            start_dir: &scratch_cwd,
            expected_cwd: &abs_dir,
            expected_config_dir: None,
            expected_argv: vec!["resume", codex_id_1],
        },
        ResumeCase {
            session_id: format!("codex:{codex_id_2}"),
            start_dir: &scratch_cwd,
            expected_cwd: &scratch_cwd,
            expected_config_dir: None,
            expected_argv: vec!["resume", codex_id_2],
        },
        ResumeCase {
            session_id: "agy:conv-adv_1".to_string(),
            start_dir: &scratch_cwd,
            expected_cwd: &home_inject_dir,
            expected_config_dir: None,
            expected_argv: vec!["--conversation", "conv-adv_1"],
        },
        ResumeCase {
            session_id: "agy:sigint:conv-adv_2".to_string(),
            start_dir: &scratch_cwd,
            expected_cwd: &abs_dir,
            expected_config_dir: None,
            expected_argv: vec!["--conversation", "conv-adv_2"],
        },
        ResumeCase {
            session_id: "agy:conv-adv_nocwd".to_string(),
            start_dir: &scratch_cwd,
            expected_cwd: &scratch_cwd,
            expected_config_dir: None,
            expected_argv: vec!["--conversation", "conv-adv_nocwd"],
        },
        ResumeCase {
            session_id: format!("omp:{omp_id_1}"),
            start_dir: &scratch_cwd,
            expected_cwd: &home_sub_dir,
            expected_config_dir: None,
            expected_argv: vec!["--resume", omp_id_1],
        },
        ResumeCase {
            session_id: format!("omp:{omp_id_2}"),
            start_dir: &scratch_cwd,
            expected_cwd: &scratch_cwd,
            expected_config_dir: None,
            expected_argv: vec!["--resume", omp_id_2],
        },
    ];

    let mut shells = vec!["sh"];
    if Command::new("zsh")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        shells.push("zsh");
    }

    let stub_path = format!("{}:/usr/bin:/bin", bin_dir.display());
    for ResumeCase {
        session_id,
        start_dir,
        expected_cwd,
        expected_config_dir,
        expected_argv,
    } in cases
    {
        let read_out = Command::new(bin())
            .env("HOME", home)
            .args([
                "read",
                "--db",
                db.to_str().unwrap(),
                "--no-sync",
                "--json",
                &session_id,
            ])
            .output()
            .unwrap();
        assert!(
            read_out.status.success(),
            "read {session_id} failed: {}",
            String::from_utf8_lossy(&read_out.stderr)
        );
        let j: Value = serde_json::from_slice(&read_out.stdout).unwrap();
        let resume_cmd = j["resume_cmd"]
            .as_str()
            .unwrap_or_else(|| panic!("missing resume_cmd for {session_id}: {j}"));
        assert!(!resume_cmd.is_empty(), "empty resume_cmd for {session_id}");

        for &shell in &shells {
            let _ = fs::remove_file(&capture_file);
            let mut command = Command::new(shell);
            if shell == "zsh" {
                command.arg("-f");
            }
            let run = command
                .arg("-c")
                .arg(resume_cmd)
                .current_dir(start_dir)
                .env_clear()
                .env("HOME", home)
                .env("PATH", &stub_path)
                .env("SENTINEL", &sentinel)
                .env("CAPTURE_FILE", &capture_file)
                .output()
                .unwrap();

            assert!(
                !sentinel.exists(),
                "{shell} executed injected command for {session_id}! resume_cmd={resume_cmd}"
            );
            assert!(
                run.status.success(),
                "{shell} failed for {session_id} (resume_cmd={resume_cmd}): stderr={}",
                String::from_utf8_lossy(&run.stderr)
            );

            let raw = fs::read(&capture_file).unwrap_or_else(|e| {
                panic!("stub did not write capture for {session_id} under {shell} (resume_cmd={resume_cmd}): {e}")
            });
            let mut fields: Vec<String> = raw
                .split(|&b| b == 0)
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect();
            assert_eq!(fields.pop().as_deref(), Some(""), "trailing NUL missing");

            let got_cwd = PathBuf::from(&fields[0]);
            let want_cwd = fs::canonicalize(expected_cwd).unwrap();
            assert_eq!(
                got_cwd, want_cwd,
                "{shell} wrong cwd for {session_id} (resume_cmd={resume_cmd})"
            );

            let got_cfg = &fields[1];
            match expected_config_dir {
                Some(want_cfg) => {
                    assert_eq!(
                        fs::canonicalize(got_cfg).unwrap(),
                        fs::canonicalize(want_cfg).unwrap(),
                        "{shell} wrong CLAUDE_CONFIG_DIR for {session_id} (resume_cmd={resume_cmd})"
                    );
                }
                None => {
                    assert_eq!(
                        got_cfg, "",
                        "{shell} unexpected CLAUDE_CONFIG_DIR for {session_id} (resume_cmd={resume_cmd})"
                    );
                }
            }

            let got_argv: Vec<&str> = fields[2..].iter().map(String::as_str).collect();
            assert_eq!(
                got_argv, expected_argv,
                "{shell} wrong argv for {session_id} (resume_cmd={resume_cmd})"
            );
        }
    }
}

#[test]
fn test_legacy_unquoted_resume_cmds_sanitized_on_read_and_migrated_on_sync() {
    let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = tmp.path().join("home");
    let sibling_proj = tmp.path().join("home-sibling/o'reilly $(touch $SENTINEL)");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&sibling_proj).unwrap();

    write_agy_profile(
        &home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-legacy-1",
        sibling_proj.to_str().unwrap(),
        "legacy_resume_needle",
    );
    let db = tmp.path().join("legacy.sqlite");
    sync_agy(&home, &db);

    // Simulate a pre-fix DB: remove resume_cmd_version marker and write an unquoted injectable resume_cmd
    let raw_unquoted = format!(
        "cd {} && agy-sigint --conversation conv-legacy-1",
        sibling_proj.display()
    );
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute("DELETE FROM meta WHERE key = 'resume_cmd_version'", [])
            .unwrap();
        conn.execute(
            "UPDATE sessions SET resume_cmd = ?1 WHERE session_id = 'agy:sigint:conv-legacy-1'",
            [&raw_unquoted],
        )
        .unwrap();
    }

    let expected_quoted = format!(
        "cd '{}' && agy-sigint --conversation 'conv-legacy-1'",
        sibling_proj.to_string_lossy().replace('\'', "'\\''")
    );

    // 1. Read-only queries (--no-sync) on an unmigrated DB must never return the stale unquoted string,
    //    and sibling home-prefix paths must not be corrupted into ~-sibling/...
    let read_out = Command::new(bin())
        .env("HOME", &home)
        .args([
            "read",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--json",
            "agy:sigint:conv-legacy-1",
        ])
        .output()
        .unwrap();
    assert!(read_out.status.success());
    let read_j: Value = serde_json::from_slice(&read_out.stdout).unwrap();
    assert_eq!(read_j["resume_cmd"].as_str().unwrap(), expected_quoted);

    let list_out = Command::new(bin())
        .env("HOME", &home)
        .args(["list", "--db", db.to_str().unwrap(), "--no-sync", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_j: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(
        list_j["sessions"][0]["resume_cmd"].as_str().unwrap(),
        expected_quoted
    );

    let fts_out = Command::new(bin())
        .env("HOME", &home)
        .args([
            "fts",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--verbose",
            "--json",
            "legacy_resume_needle",
        ])
        .output()
        .unwrap();
    assert!(fts_out.status.success());
    let fts_j: Value = serde_json::from_slice(&fts_out.stdout).unwrap();
    assert_eq!(
        fts_j["hits"][0]["resume_cmd"].as_str().unwrap(),
        expected_quoted
    );

    // 2. Running sync (even with unchanged files) migrates stored resume_cmd rows in place
    sync_agy(&home, &db);
    let stored_after: String = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT resume_cmd FROM sessions WHERE session_id = 'agy:sigint:conv-legacy-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_after, expected_quoted);

    // 3. Incremental append when conversation_summaries.db is temporarily unavailable must NOT
    //    overwrite the existing `cd '<project>' && ...` resume_cmd with a project-less fallback.
    fs::remove_file(home.join(".agy-sigint/.gemini/antigravity-cli/conversation_summaries.db"))
        .unwrap();
    append_agy_turn(
        &home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-legacy-1",
        "after_missing_summary_needle",
    );
    sync_agy(&home, &db);
    let stored_after_append: String = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT resume_cmd FROM sessions WHERE session_id = 'agy:sigint:conv-legacy-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_after_append, expected_quoted);

    // 4. Migration preserves a literal relative cwd named `unknown` (stored resume_cmd starts
    //    with `cd `) while keeping missing-project `unknown` rows project-less.
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute("DELETE FROM meta WHERE key = 'resume_cmd_version'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO sessions (session_id, harness, profile, project_path, git_branch, title, started_at, updated_at, turn_count, is_subagent, parent_session_id, preview, source_path, resume_cmd)
             VALUES ('agy:conv-lit-unknown', 'agy', 'antigravity-cli', 'unknown', '', '', '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', 1, 0, NULL, '', '/tmp/a', 'cd unknown && agy --conversation conv-lit-unknown'),
                    ('agy:conv-missing-proj', 'agy', 'antigravity-cli', 'unknown', '', '', '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z', 1, 0, NULL, '', '/tmp/b', 'agy --conversation conv-missing-proj')",
            [],
        )
        .unwrap();
    }
    sync_agy(&home, &db);
    let conn = Connection::open(&db).unwrap();
    let lit_cmd: String = conn
        .query_row(
            "SELECT resume_cmd FROM sessions WHERE session_id = 'agy:conv-lit-unknown'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let missing_cmd: String = conn
        .query_row(
            "SELECT resume_cmd FROM sessions WHERE session_id = 'agy:conv-missing-proj'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        lit_cmd,
        "cd 'unknown' && agy --conversation 'conv-lit-unknown'"
    );
    assert_eq!(missing_cmd, "agy --conversation 'conv-missing-proj'");
}

fn write_agy_conv(
    home: &std::path::Path,
    base_rel: &str,
    conv: &str,
    transcript_file: &str,
    workspace: &str,
    parent_conv: &str,
    needle: &str,
) {
    let base = home.join(base_rel);
    let logs = base.join(format!("brain/{conv}/.system_generated/logs"));
    fs::create_dir_all(&logs).unwrap();
    fs::write(
        logs.join(transcript_file),
        format!("{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\n{needle}\\n</USER_REQUEST>\"}}\n"),
    )
    .unwrap();
    let conn = Connection::open(base.join("conversation_summaries.db")).unwrap();
    conn.execute(
        "CREATE TABLE IF NOT EXISTS conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO conversation_summaries VALUES (?1, 'T', ?2, '', ?3, '2026-12-01 10:00:01+00:00')",
        [conv, &format!("[\"file://{workspace}\"]"), parent_conv],
    )
    .unwrap();
}

fn agy_subagent_row(db: &std::path::Path, session_id: &str) -> (i64, Option<String>) {
    Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT is_subagent, parent_session_id FROM sessions WHERE session_id = ?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn test_agy_child_resolves_legacy_watermarked_parent() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let sigint = ".agy-sigint/.gemini/antigravity-cli";
    let db = home.join("idx.sqlite");

    // Parent indexed via transcript_full.jsonl and another via compact transcript.jsonl
    write_agy_conv(
        home,
        sigint,
        "parent-1",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "parent_full_needle",
    );
    write_agy_conv(
        home,
        sigint,
        "parent-compact",
        "transcript.jsonl",
        "/Users/test/kevin",
        "",
        "parent_compact_needle",
    );
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:parent-1", "agy:parent-1");
    index_under_legacy_id(&db, "agy:sigint:parent-compact", "agy:parent-compact");

    // Add children referencing those legacy-indexed parents
    write_agy_conv(
        home,
        sigint,
        "child-1",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-1",
        "child_full_needle",
    );
    write_agy_conv(
        home,
        sigint,
        "child-compact",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-compact",
        "child_compact_needle",
    );
    // Add a child whose summary initially has no parent, then gains one on re-sync
    write_agy_conv(
        home,
        sigint,
        "child-late",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "child_late_first",
    );
    sync_agy(home, &db);

    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-1"),
        (1, Some("agy:parent-1".to_string()))
    );
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-compact"),
        (1, Some("agy:parent-compact".to_string()))
    );
    assert_eq!(agy_subagent_row(&db, "agy:sigint:child-late"), (0, None));

    // Now populate parent_conversation_id for child-late and append a turn so it re-syncs
    {
        let conn = Connection::open(home.join(sigint).join("conversation_summaries.db")).unwrap();
        conn.execute(
            "UPDATE conversation_summaries SET parent_conversation_id = 'parent-1' WHERE conversation_id = 'child-late'",
            [],
        )
        .unwrap();
    }
    append_agy_turn(home, sigint, "child-late", "child_late_second");
    sync_agy(home, &db);
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-late"),
        (1, Some("agy:parent-1".to_string()))
    );

    // Verify CLI list --include-subagents --json exposes resolved parent_session_id
    let list_out = Command::new(bin())
        .env("HOME", home)
        .args([
            "list",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--include-subagents",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        list_out.status.success(),
        "list failed: {}",
        String::from_utf8_lossy(&list_out.stderr)
    );
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    let sessions = list_json["sessions"].as_array().unwrap();
    let find_parent = |sid: &str| {
        sessions
            .iter()
            .find(|s| s["session_id"] == sid)
            .and_then(|s| s["parent_session_id"].as_str())
            .map(str::to_string)
    };
    assert_eq!(
        find_parent("agy:sigint:child-1").as_deref(),
        Some("agy:parent-1")
    );
    assert_eq!(
        find_parent("agy:sigint:child-compact").as_deref(),
        Some("agy:parent-compact")
    );
    assert_eq!(
        find_parent("agy:sigint:child-late").as_deref(),
        Some("agy:parent-1")
    );

    // Verify CLI read --json exposes resolved parent_session_id
    let read_out = Command::new(bin())
        .env("HOME", home)
        .args([
            "read",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--json",
            "agy:sigint:child-1",
        ])
        .output()
        .unwrap();
    assert!(
        read_out.status.success(),
        "read failed: {}",
        String::from_utf8_lossy(&read_out.stderr)
    );
    let read_json: Value = serde_json::from_slice(&read_out.stdout).unwrap();
    assert_eq!(read_json["is_subagent"], true);
    assert_eq!(read_json["parent_session_id"], "agy:parent-1");

    // Clearing parent_conversation_id in the summary clears is_subagent & parent_session_id on re-sync
    {
        let conn = Connection::open(home.join(sigint).join("conversation_summaries.db")).unwrap();
        conn.execute(
            "UPDATE conversation_summaries SET parent_conversation_id = '' WHERE conversation_id = 'child-late'",
            [],
        )
        .unwrap();
    }
    append_agy_turn(home, sigint, "child-late", "child_late_third");
    sync_agy(home, &db);
    assert_eq!(agy_subagent_row(&db, "agy:sigint:child-late"), (0, None));

    // When transcript_full.jsonl is deleted leaving transcript.jsonl (indexed under the namespaced id),
    // a new child must resolve to the active compact transcript's id instead of the stale full watermark.
    write_agy_conv(
        home,
        sigint,
        "parent-swap",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "swap_full",
    );
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:parent-swap", "agy:parent-swap");
    fs::remove_file(
        home.join(sigint)
            .join("brain/parent-swap/.system_generated/logs/transcript_full.jsonl"),
    )
    .unwrap();
    write_agy_conv(
        home,
        sigint,
        "parent-swap",
        "transcript.jsonl",
        "/Users/test/kevin",
        "",
        "swap_compact",
    );
    sync_agy(home, &db);
    write_agy_conv(
        home,
        sigint,
        "child-swap",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-swap",
        "swap_child",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-swap"),
        (1, Some("agy:sigint:parent-swap".to_string()))
    );
}

#[test]
fn test_default_profile_parent_does_not_hijack_isolated_profile_child() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let default_base = ".gemini/antigravity-cli";
    let sigint = ".agy-sigint/.gemini/antigravity-cli";
    let db = home.join("idx.sqlite");

    // Index parent-2 in the DEFAULT profile so agy:parent-2 exists in DB
    write_agy_conv(
        home,
        default_base,
        "parent-2",
        "transcript_full.jsonl",
        "/Users/test/main",
        "",
        "default_parent2_needle",
    );
    sync_agy(home, &db);
    assert_eq!(agy_subagent_row(&db, "agy:parent-2"), (0, None));

    // Now add brand-new parent-2 and child-2 in .agy-sigint
    write_agy_conv(
        home,
        sigint,
        "parent-2",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "sigint_parent2_needle",
    );
    write_agy_conv(
        home,
        sigint,
        "child-2",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-2",
        "sigint_child2_needle",
    );
    sync_agy(home, &db);

    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-2"),
        (1, Some("agy:sigint:parent-2".to_string()))
    );

    let read_out = Command::new(bin())
        .env("HOME", home)
        .args([
            "read",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--json",
            "agy:sigint:child-2",
        ])
        .output()
        .unwrap();
    assert!(
        read_out.status.success(),
        "read failed: {}",
        String::from_utf8_lossy(&read_out.stderr)
    );
    let read_json: Value = serde_json::from_slice(&read_out.stdout).unwrap();
    assert_eq!(read_json["is_subagent"], true);
    assert_eq!(read_json["parent_session_id"], "agy:sigint:parent-2");
}

fn watermark_tuple(
    db: &std::path::Path,
    source_path: &std::path::Path,
) -> (i64, i64, i64, i64, i64) {
    let conn = Connection::open(db).unwrap();
    conn.query_row(
        "SELECT file_size, mtime_ns, byte_offset, last_seq, skipped
         FROM sync_watermarks WHERE source_path = ?1",
        [source_path.to_str().unwrap()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )
    .unwrap()
}

fn turn_count_for(db: &std::path::Path, session_id: &str) -> i64 {
    let conn = Connection::open(db).unwrap();
    conn.query_row(
        "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
        [session_id],
        |r| r.get(0),
    )
    .unwrap()
}

fn assert_fts_integrity(db: &std::path::Path) {
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
        [],
    )
    .expect("FTS5 integrity-check failed");
}

#[test]
fn test_refuses_full_replace_on_shrunk_malformed_transcript() {
    let tmp = TempDir::new().unwrap();
    let file_list = write_fixture_corpus(&tmp);
    let db = tmp.path().join("malformed.sqlite");

    let run_sync = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                file_list.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    // Initial sync indexes all 5 real sessions + skips 3 noise sessions.
    let j0 = run_sync();
    assert_eq!(j0["files_synced"], 5);
    assert_eq!(j0["files_errored"], 0);

    let claude_file = tmp
        .path()
        .join(".claude/projects/-Users-test-myapp/sess-claude-1.jsonl");
    let agy_file = tmp.path().join(
        ".gemini/antigravity-cli/brain/agy-conv-3/.system_generated/logs/transcript_full.jsonl",
    );
    let codex_file = tmp
        .path()
        .join(".codex/sessions/2026/11/21/rollout-2026-11-21T12-00-00-codex-uuid-2.jsonl");
    let omp_file = tmp
        .path()
        .join(".omp/agent/sessions/-test-ompapp/2026-11-23T10-00-00-000Z_omp-uuid-4.jsonl");

    let claude_wm_before = watermark_tuple(&db, &claude_file);
    let agy_wm_before = watermark_tuple(&db, &agy_file);
    let codex_wm_before = watermark_tuple(&db, &codex_file);
    let omp_wm_before = watermark_tuple(&db, &omp_file);

    let claude_turns_before = turn_count_for(&db, "claude:sess-claude-1");
    let agy_turns_before = turn_count_for(&db, "agy:agy-conv-3");
    let codex_turns_before = turn_count_for(&db, "codex:codex-uuid-2");
    let omp_turns_before = turn_count_for(&db, "omp:omp-uuid-4");
    assert!(claude_turns_before >= 4);
    assert!(agy_turns_before >= 4);
    assert!(codex_turns_before >= 4);
    assert!(omp_turns_before >= 4);

    // 1. Shrink Claude file with a surviving "Warmup" turn (which would match classify_skip_reason
    // if malformed_lines weren't checked) AND a malformed line that does NOT match claude_line_maybe_relevant.
    fs::write(
        &claude_file,
        concat!(
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{\"content\":\"Warmup\"}}\n",
            "{{{corrupt\n"
        ),
    )
    .unwrap();

    let j1 = run_sync();
    assert_eq!(
        j1["files_errored"], 1,
        "shrunk malformed claude file must be refused"
    );
    assert_eq!(
        j1["files_synced"], 0,
        "refused file must not count as synced"
    );
    assert_eq!(
        j1["files_skipped_noise"], 0,
        "malformed shrink must not flip session to skipped"
    );
    assert_eq!(j1["files_skipped_unchanged"], 7);
    assert_eq!(
        turn_count_for(&db, "claude:sess-claude-1"),
        claude_turns_before
    );
    assert_eq!(
        sessions_matching(&db, "SQLSTATE_NEEDLE_778899"),
        vec!["claude:sess-claude-1"]
    );
    assert_eq!(watermark_tuple(&db, &claude_file), claude_wm_before);
    assert_fts_integrity(&db);

    // Re-running sync while still corrupt must retry (NOT skip as unchanged).
    let j1_retry = run_sync();
    assert_eq!(j1_retry["files_errored"], 1);
    assert_eq!(j1_retry["files_synced"], 0);
    assert_eq!(j1_retry["files_skipped_unchanged"], 7);
    assert_eq!(watermark_tuple(&db, &claude_file), claude_wm_before);

    // Repair Claude file with valid JSONL (fewer turns, 0 malformed lines, plus a blank line): must succeed.
    fs::write(
        &claude_file,
        concat!(
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{\"content\":\"repaired_claude_needle_9001\"}}\n",
            "   \n"
        ),
    )
    .unwrap();
    let j1_ok = run_sync();
    assert_eq!(j1_ok["files_errored"], 0);
    assert_eq!(j1_ok["files_synced"], 1);
    assert_eq!(j1_ok["turns_added"], 1);
    assert_eq!(turn_count_for(&db, "claude:sess-claude-1"), 1);
    assert!(sessions_matching(&db, "SQLSTATE_NEEDLE_778899").is_empty());
    assert_eq!(
        sessions_matching(&db, "repaired_claude_needle_9001"),
        vec!["claude:sess-claude-1"]
    );
    assert_fts_integrity(&db);

    // 2. Shrink Agy file with a truncated JSON line (no trailing newline),
    // Codex file with a non-object JSON line (`[1,2,3]`),
    // and OMP file with a corrupt line that does NOT match omp_line_maybe_relevant.
    fs::write(
        &agy_file,
        concat!(
            "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:00:00Z\",\"content\":\"partial_agy_never_index\"}\n",
            "{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"content\":\"truncated_mid_write"
        ),
    )
    .unwrap();
    fs::write(
        &codex_file,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-uuid-2\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"partial_codex_never_index\"}]}}\n",
            "[1, 2, 3]\n"
        ),
    )
    .unwrap();
    fs::write(
        &omp_file,
        concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"omp-uuid-4\",\"timestamp\":\"2026-11-23T10:00:00Z\",\"cwd\":\"/Users/test/ompapp\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:03Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"partial_omp_never_index\"}]}}\n",
            "NOT_JSON_AT_ALL\n"
        ),
    )
    .unwrap();

    let j2 = run_sync();
    assert_eq!(
        j2["files_errored"], 3,
        "agy, codex, and omp malformed shrinks must all be refused"
    );
    assert_eq!(j2["files_synced"], 0);
    assert_eq!(j2["files_skipped_unchanged"], 5);
    assert_eq!(turn_count_for(&db, "agy:agy-conv-3"), agy_turns_before);
    assert_eq!(
        turn_count_for(&db, "codex:codex-uuid-2"),
        codex_turns_before
    );
    assert_eq!(turn_count_for(&db, "omp:omp-uuid-4"), omp_turns_before);
    assert_eq!(
        sessions_matching(&db, "LongMemEval"),
        vec!["agy:agy-conv-3"]
    );
    assert_eq!(
        sessions_matching(&db, "codex_tool_needle_42"),
        vec!["codex:codex-uuid-2"]
    );
    assert_eq!(
        sessions_matching(&db, "omp_unique_audit_token"),
        vec!["omp:omp-uuid-4"]
    );
    assert!(sessions_matching(&db, "partial_agy_never_index").is_empty());
    assert!(sessions_matching(&db, "partial_codex_never_index").is_empty());
    assert!(sessions_matching(&db, "partial_omp_never_index").is_empty());
    assert_eq!(watermark_tuple(&db, &agy_file), agy_wm_before);
    assert_eq!(watermark_tuple(&db, &codex_file), codex_wm_before);
    assert_eq!(watermark_tuple(&db, &omp_file), omp_wm_before);
    assert_fts_integrity(&db);

    // Repair all three files with clean valid JSONL -> next sync recovers cleanly.
    fs::write(
        &agy_file,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T16:00:00Z\",\"content\":\"repaired_agy_needle_9002\"}\n",
    )
    .unwrap();
    fs::write(
        &codex_file,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-uuid-2\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"repaired_codex_needle_9003\"}]}}\n"
        ),
    )
    .unwrap();
    fs::write(
        &omp_file,
        concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"omp-uuid-4\",\"timestamp\":\"2026-11-23T10:00:00Z\",\"cwd\":\"/Users/test/ompapp\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-11-23T10:00:03Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"repaired_omp_needle_9004\"}]}}\n"
        ),
    )
    .unwrap();

    let j2_ok = run_sync();
    assert_eq!(j2_ok["files_errored"], 0);
    assert_eq!(j2_ok["files_synced"], 3);
    assert_eq!(j2_ok["turns_added"], 3);
    assert_eq!(
        sessions_matching(&db, "repaired_agy_needle_9002"),
        vec!["agy:agy-conv-3"]
    );
    assert_eq!(
        sessions_matching(&db, "repaired_codex_needle_9003"),
        vec!["codex:codex-uuid-2"]
    );
    assert_eq!(
        sessions_matching(&db, "repaired_omp_needle_9004"),
        vec!["omp:omp-uuid-4"]
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_refuses_full_replace_on_zero_byte_truncation() {
    let tmp = TempDir::new().unwrap();
    let file_list = write_fixture_corpus(&tmp);
    let db = tmp.path().join("empty_trunc.sqlite");

    let run_sync = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                file_list.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let j0 = run_sync();
    assert_eq!(j0["files_synced"], 5);
    assert_eq!(j0["files_errored"], 0);

    let agy_file = tmp.path().join(
        ".gemini/antigravity-cli/brain/agy-conv-3/.system_generated/logs/transcript_full.jsonl",
    );
    let wm_before = watermark_tuple(&db, &agy_file);
    let turns_before = turn_count_for(&db, "agy:agy-conv-3");
    assert!(turns_before >= 4);

    // Simulate O_TRUNC mid-write (0-byte file).
    fs::write(&agy_file, "").unwrap();

    let j1 = run_sync();
    assert_eq!(
        j1["files_errored"], 1,
        "0-byte truncation of indexed session must be refused"
    );
    assert_eq!(j1["files_synced"], 0);
    assert_eq!(j1["files_skipped_unchanged"], 7);
    assert_eq!(turn_count_for(&db, "agy:agy-conv-3"), turns_before);
    assert_eq!(
        sessions_matching(&db, "LongMemEval"),
        vec!["agy:agy-conv-3"]
    );
    assert_eq!(watermark_tuple(&db, &agy_file), wm_before);
    assert_fts_integrity(&db);

    // Next sync while still 0 bytes must still retry and refuse (not skip as unchanged).
    let j2 = run_sync();
    assert_eq!(j2["files_errored"], 1);
    assert_eq!(j2["files_synced"], 0);
    assert_eq!(j2["files_skipped_unchanged"], 7);
    assert_eq!(watermark_tuple(&db, &agy_file), wm_before);

    // Once rewritten cleanly, sync recovers and replaces the old turns.
    fs::write(
        &agy_file,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T17:00:00Z\",\"content\":\"recovered_after_zero_trunc_9005\"}\n",
    )
    .unwrap();
    let j3 = run_sync();
    assert_eq!(j3["files_errored"], 0);
    assert_eq!(j3["files_synced"], 1);
    assert_eq!(j3["turns_added"], 1);
    assert_eq!(turn_count_for(&db, "agy:agy-conv-3"), 1);
    assert!(sessions_matching(&db, "LongMemEval").is_empty());
    assert_eq!(
        sessions_matching(&db, "recovered_after_zero_trunc_9005"),
        vec!["agy:agy-conv-3"]
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_refuses_malformed_equal_turn_count_guardian_and_replaces_when_grown() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let db = base.join("round1.sqlite");

    // 1. Single long turn A in agy; 2. Codex session with real turns
    let agy_logs = base.join(".gemini/antigravity-cli/brain/agy-eq-1/.system_generated/logs");
    fs::create_dir_all(&agy_logs).unwrap();
    let agy_file = agy_logs.join("transcript_full.jsonl");
    let long_a = format!("turn_alpha_unique_1111 {}", "padding ".repeat(80));
    fs::write(
        &agy_file,
        format!("{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:00:00Z\",\"content\":\"{long_a}\"}}\n"),
    )
    .unwrap();

    let codex_dir = base.join(".codex/sessions/2026/11/21");
    fs::create_dir_all(&codex_dir).unwrap();
    let codex_file = codex_dir.join("rollout-2026-11-21T12-00-00-codex-guard-99.jsonl");
    fs::write(
        &codex_file,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-guard-99\",\"cwd\":\"/Users/test/codexapp\",\"timestamp\":\"2026-11-21T12:00:00Z\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"codex_original_preserved_2222\"}]}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:04Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"codex_original_reply_3333 with extra length so shrink triggers cleanly\"}]}}\n"
        ),
    )
    .unwrap();

    let list_path = base.join("files.tsv");
    fs::write(
        &list_path,
        format!(
            "agy\tantigravity-cli\t{}\ncodex\t.codex\t{}\n",
            agy_file.display(),
            codex_file.display()
        ),
    )
    .unwrap();

    let run_sync = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_path.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let j0 = run_sync();
    assert_eq!(j0["files_synced"], 2);
    assert_eq!(j0["files_errored"], 0);
    let agy_orig_size = fs::metadata(&agy_file).unwrap().len();

    // Case A (equal turn count + malformed line): shrink agy_file to 1 valid turn B + truncated turn A.
    fs::write(
        &agy_file,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T16:00:00Z\",\"content\":\"turn_beta_partial_4444\"}\n{\"step_index\":1,\"type\":\"USER_INPUT\",\"content\":\"truncated",
    )
    .unwrap();
    assert!(fs::metadata(&agy_file).unwrap().len() < agy_orig_size);

    // Case B (guardian_review header + trailing malformed line): must NOT skip-wipe indexed Codex turns.
    fs::write(
        &codex_file,
        "{\"timestamp\":\"2026-11-21T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-guard-99\",\"thread_source\":\"guardian_review\"}}\n{{{broken_trailing_line\n",
    )
    .unwrap();

    let j1 = run_sync();
    assert_eq!(
        j1["files_errored"], 2,
        "both malformed replacements must be refused"
    );
    assert_eq!(j1["files_synced"], 0);
    assert_eq!(j1["files_skipped_noise"], 0);
    assert_eq!(
        sessions_matching(&db, "turn_alpha_unique_1111"),
        vec!["agy:agy-eq-1"]
    );
    assert!(sessions_matching(&db, "turn_beta_partial_4444").is_empty());
    assert_eq!(
        sessions_matching(&db, "codex_original_preserved_2222"),
        vec!["codex:codex-guard-99"]
    );
    assert_fts_integrity(&db);

    // Case C (refused replacement later rewritten LARGER than original byte_offset):
    // must still full-replace from byte 0 (not seek to old offset as an append!).
    let bigger_rewrite = format!(
        "{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T17:00:00Z\",\"content\":\"rewritten_head_token_5555 {}\"}}\n{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-11-22T17:00:01Z\",\"content\":\"rewritten_tail_token_6666\"}}\n",
        "filler ".repeat(140)
    );
    fs::write(&agy_file, &bigger_rewrite).unwrap();
    assert!(fs::metadata(&agy_file).unwrap().len() > agy_orig_size);

    let j2 = run_sync();
    assert_eq!(j2["files_synced"], 1);
    assert_eq!(
        j2["files_errored"], 1,
        "codex is still malformed and refused"
    );
    assert!(
        sessions_matching(&db, "turn_alpha_unique_1111").is_empty(),
        "old turn A must be replaced"
    );
    assert_eq!(
        sessions_matching(&db, "rewritten_head_token_5555"),
        vec!["agy:agy-eq-1"],
        "new turn before old byte_offset must be indexed"
    );
    assert_eq!(
        sessions_matching(&db, "rewritten_tail_token_6666"),
        vec!["agy:agy-eq-1"]
    );
    assert_eq!(turn_count_for(&db, "agy:agy-eq-1"), 2);
    assert_fts_integrity(&db);

    // Case D (appending a guardian_review record + malformed line to an already-indexed Codex file
    // must NOT trigger a destructive full_replace skip), and Case E (shrinking a separate guardian
    // file whose payload.id matches another indexed session B must keep filename-derived id G and
    // never delete session B's turns).
    let codex_b = codex_dir.join("rollout-2026-11-21T12-10-00-codex-session-b.jsonl");
    let codex_g = codex_dir.join("rollout-2026-11-21T12-11-00-codex-guardian-g.jsonl");
    fs::write(
        &codex_b,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:10:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-session-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:10:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"session_b_protected_7777\"}]}}\n"
        ),
    )
    .unwrap();
    fs::write(
        &codex_g,
        concat!(
            "{\"timestamp\":\"2026-11-21T12:11:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-session-b\",\"thread_source\":\"guardian_review\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:11:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"guardian extra line for shrink\"}]}}\n"
        ),
    )
    .unwrap();
    let list_bg = base.join("files_bg.tsv");
    fs::write(
        &list_bg,
        format!(
            "codex\t.codex\t{}\ncodex\t.codex\t{}\n",
            codex_b.display(),
            codex_g.display()
        ),
    )
    .unwrap();
    let run_bg = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_bg.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync bg failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let jb0 = run_bg();
    assert_eq!(jb0["files_synced"], 1);
    assert_eq!(jb0["files_skipped_noise"], 1);
    assert_eq!(
        sessions_matching(&db, "session_b_protected_7777"),
        vec!["codex:codex-session-b"]
    );

    // Append a guardian session_meta + malformed line to codex_b, and shrink codex_g to valid guardian line
    {
        let mut f = OpenOptions::new().append(true).open(&codex_b).unwrap();
        writeln!(
            f,
            "{{\"timestamp\":\"2026-11-21T12:12:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"codex-session-b\",\"thread_source\":\"guardian_review\"}}}}\n{{{{broken_after_append"
        )
        .unwrap();
    }
    fs::write(
        &codex_g,
        "{\"timestamp\":\"2026-11-21T12:11:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-session-b\",\"thread_source\":\"guardian_review\"}}\n",
    )
    .unwrap();

    let jb1 = run_bg();
    assert_eq!(jb1["files_errored"], 0);
    assert_eq!(
        sessions_matching(&db, "session_b_protected_7777"),
        vec!["codex:codex-session-b"]
    );
    assert_fts_integrity(&db);

    // Case F (guardian shrink on file whose filename matches another session A must delete only its
    // own previous session B, never session A) and Case G (appending a guardian session_meta with
    // another session's payload.id + a valid message must keep routing turns to the file's own id).
    let codex_day2 = base.join(".codex/sessions/2026/11/22");
    fs::create_dir_all(&codex_day2).unwrap();
    let file_a = codex_dir.join("rollout-2026-11-21T13-00-00-shared-fname-a.jsonl");
    let file_b_same_fname = codex_day2.join("rollout-2026-11-22T13-00-00-shared-fname-a.jsonl");
    fs::write(
        &file_a,
        concat!(
            "{\"timestamp\":\"2026-11-21T13:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"shared-fname-a\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T13:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"session_a_filename_owner_8881\"}]}}\n"
        ),
    )
    .unwrap();
    fs::write(
        &file_b_same_fname,
        concat!(
            "{\"timestamp\":\"2026-11-22T13:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"distinct-meta-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-22T13:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"session_b_meta_owner_8882 extra length so shrink works cleanly\"}]}}\n"
        ),
    )
    .unwrap();
    let list_fg = base.join("files_fg.tsv");
    fs::write(
        &list_fg,
        format!(
            "codex\t.codex\t{}\ncodex\t.codex\t{}\n",
            file_a.display(),
            file_b_same_fname.display()
        ),
    )
    .unwrap();
    let run_fg = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_fg.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync fg failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let jfg0 = run_fg();
    assert_eq!(jfg0["files_synced"], 2);
    assert_eq!(
        sessions_matching(&db, "session_a_filename_owner_8881"),
        vec!["codex:shared-fname-a"]
    );
    assert_eq!(
        sessions_matching(&db, "session_b_meta_owner_8882"),
        vec!["codex:distinct-meta-b"]
    );

    // Shrink file_b_same_fname to a valid guardian record, and append a guardian meta with
    // payload.id = "other-hijack-id" + a valid message to file_a.
    fs::write(
        &file_b_same_fname,
        "{\"timestamp\":\"2026-11-22T13:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"distinct-meta-b\",\"thread_source\":\"guardian_review\"}}\n",
    )
    .unwrap();
    {
        let mut f = OpenOptions::new().append(true).open(&file_a).unwrap();
        writeln!(
            f,
            "{{\"timestamp\":\"2026-11-21T13:01:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"other-hijack-id\",\"thread_source\":\"guardian_review\"}}}}\n{{\"timestamp\":\"2026-11-21T13:01:01Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"appended_stays_on_a_8883\"}}]}}}}"
        )
        .unwrap();
    }

    let jfg1 = run_fg();
    assert_eq!(jfg1["files_errored"], 0);
    assert_eq!(
        sessions_matching(&db, "session_a_filename_owner_8881"),
        vec!["codex:shared-fname-a"]
    );
    assert_eq!(
        sessions_matching(&db, "appended_stays_on_a_8883"),
        vec!["codex:shared-fname-a"]
    );
    assert!(sessions_matching(&db, "session_b_meta_owner_8882").is_empty());
    assert_fts_integrity(&db);
}

#[test]
fn test_skipped_empty_and_partial_tail_shrink_invariants() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let db = base.join("redesign.sqlite");

    let d1 = base.join(".codex/sessions/2026/11/21");
    let d2 = base.join(".codex/sessions/2026/11/22");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();

    // 1. Active session B + separate larger skipped guardian file G
    let file_b = d1.join("rollout-2026-11-21T10-00-00-sess-b.jsonl");
    let file_g = d2.join("rollout-2026-11-22T10-00-00-sess-b.jsonl");
    fs::write(
        &file_b,
        concat!(
            "{\"timestamp\":\"2026-11-21T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"sess_b_initial_9101 extra text to allow clean shrink\"}]}}\n"
        ),
    )
    .unwrap();
    fs::write(
        &file_g,
        format!(
            "{{\"timestamp\":\"2026-11-22T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"sess-b\",\"thread_source\":\"guardian_review\"}}}}\n{{\"timestamp\":\"2026-11-22T10:00:01Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{}\"}}]}}}}\n",
            "guardian padding ".repeat(40)
        ),
    )
    .unwrap();

    // 2. Active file with a trailing unterminated line (so byte_offset < file_size)
    let agy_logs = base.join(".gemini/antigravity-cli/brain/agy-tail-1/.system_generated/logs");
    fs::create_dir_all(&agy_logs).unwrap();
    let agy_tail = agy_logs.join("transcript_full.jsonl");
    fs::write(
        &agy_tail,
        format!(
            "{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:00:00Z\",\"content\":\"tail_original_9102\"}}\n{{\"step_index\":1,\"type\":\"USER_INPUT\",\"content\":\"{}",
            "incomplete_tail ".repeat(30)
        ),
    )
    .unwrap();

    let list_path = base.join("files.tsv");
    fs::write(
        &list_path,
        format!(
            "codex\t.codex\t{}\ncodex\t.codex\t{}\nagy\tantigravity-cli\t{}\n",
            file_b.display(),
            file_g.display(),
            agy_tail.display()
        ),
    )
    .unwrap();

    let run_sync = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_path.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let j0 = run_sync();
    assert_eq!(j0["files_synced"], 2);
    assert_eq!(j0["files_skipped_noise"], 1);
    assert_eq!(
        sessions_matching(&db, "sess_b_initial_9101"),
        vec!["codex:sess-b"]
    );
    assert_eq!(
        sessions_matching(&db, "tail_original_9102"),
        vec!["agy:agy-tail-1"]
    );

    // R4 P0: Shrink skipped file_g to a non-guardian with payload.id = "sess-b", 2 turns + malformed line.
    // Must be refused unconditionally so sess-b is NOT corrupted with a second turn.
    fs::write(
        &file_g,
        concat!(
            "{\"timestamp\":\"2026-11-22T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-22T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"poison_seq0_9103\"}]}}\n",
            "{\"timestamp\":\"2026-11-22T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"poison_seq1_9104\"}]}}\n",
            "{{{malformed_tail\n"
        ),
    )
    .unwrap();

    // Plan P0: Shrink agy_tail to a size between old byte_offset and old file_size, with malformed content.
    let old_tail_wm = watermark_tuple(&db, &agy_tail);
    assert!(
        old_tail_wm.2 < old_tail_wm.0,
        "expected byte_offset < file_size for unterminated tail"
    );
    let shrunk_mid = format!(
        "{{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T16:00:00Z\",\"content\":\"mid_rewrite_9105 {}\"}}\n{{{{broken_after_mid\n",
        "x".repeat(120)
    );
    fs::write(&agy_tail, &shrunk_mid).unwrap();
    let new_tail_size = fs::metadata(&agy_tail).unwrap().len() as i64;
    assert!(new_tail_size > old_tail_wm.2 && new_tail_size < old_tail_wm.0);

    let j1 = run_sync();
    assert_eq!(
        j1["files_errored"], 2,
        "both malformed skipped-file and mid-shrink rewrites must be refused"
    );
    assert_eq!(turn_count_for(&db, "codex:sess-b"), 1);
    assert!(sessions_matching(&db, "poison_seq1_9104").is_empty());
    assert_eq!(
        sessions_matching(&db, "tail_original_9102"),
        vec!["agy:agy-tail-1"]
    );
    assert!(sessions_matching(&db, "mid_rewrite_9105").is_empty());

    // R4 P1: Restore file_g to a valid guardian (or 0-byte file), and cleanly shrink file_b to new content.
    // Skipped/0-turn file_g must NOT block file_b from replacing codex:sess-b.
    fs::write(&file_g, "").unwrap();
    fs::write(
        &file_b,
        concat!(
            "{\"timestamp\":\"2026-11-21T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-21T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"sess_b_replaced_9106\"}]}}\n"
        ),
    )
    .unwrap();
    // Also repair agy_tail cleanly
    fs::write(
        &agy_tail,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T17:00:00Z\",\"content\":\"tail_recovered_9107\"}\n",
    )
    .unwrap();

    let j2 = run_sync();
    assert_eq!(j2["files_errored"], 0);
    assert!(
        sessions_matching(&db, "sess_b_initial_9101").is_empty(),
        "old turn must be replaced even with 0-turn/skipped co-named file"
    );
    assert_eq!(
        sessions_matching(&db, "sess_b_replaced_9106"),
        vec!["codex:sess-b"]
    );
    assert_eq!(
        sessions_matching(&db, "tail_recovered_9107"),
        vec!["agy:agy-tail-1"]
    );
    assert!(sessions_matching(&db, "tail_original_9102").is_empty());
    assert_fts_integrity(&db);

    // R5 P0 #1: Skipped guardian file G rewritten shorter as VALID non-guardian targeting existing
    // active session B must be refused (never merge G's turns into B).
    fs::write(
        &file_g,
        concat!(
            "{\"timestamp\":\"2026-11-22T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-b\",\"cwd\":\"/Users/test/codexapp\"}}\n",
            "{\"timestamp\":\"2026-11-22T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"hijack_seq0_9201\"}]}}\n",
            "{\"timestamp\":\"2026-11-22T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"hijack_seq1_9202\"}]}}\n"
        ),
    )
    .unwrap();
    let j3 = run_sync();
    assert_eq!(
        j3["files_errored"], 1,
        "valid replacement targeting another active session must be refused"
    );
    assert_eq!(turn_count_for(&db, "codex:sess-b"), 1);
    assert!(sessions_matching(&db, "hijack_seq1_9202").is_empty());

    // R5 P1 #3: Prune clears needs_full_replace = 0 so a pruned refused noise session is not resurrected.
    let claude_dir = base.join(".claude/projects/-Users-test-prune");
    fs::create_dir_all(&claude_dir).unwrap();
    let noise_file = claude_dir.join("sess-noise-9203.jsonl");
    fs::write(
        &noise_file,
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"sess-noise-9203\",\"cwd\":\"/Users/test/prune\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{{\"content\":\"normal_then_pruned_9203 {}\"}}}}\n",
            "pad ".repeat(40)
        ),
    )
    .unwrap();
    let list_noise = base.join("files_noise.tsv");
    fs::write(
        &list_noise,
        format!("claude\t.claude\t{}\n", noise_file.display()),
    )
    .unwrap();
    let sync_noise = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_noise.to_str().unwrap(),
                "--fts-mode",
                "weighted",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(sync_noise()["files_synced"], 1);
    // Shrink malformed -> sets needs_full_replace = 1
    fs::write(&noise_file, "{{{broken\n").unwrap();
    assert_eq!(sync_noise()["files_errored"], 1);
    // Mark preview as noise in sessions so prune prunes it, and repair file to larger valid content
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE sessions SET preview = 'Warmup' WHERE session_id = 'claude:sess-noise-9203'",
            [],
        )
        .unwrap();
    }
    fs::write(
        &noise_file,
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"sess-noise-9203\",\"cwd\":\"/Users/test/prune\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{{\"content\":\"resurrected_should_stay_skipped_9204 {}\"}}}}\n",
            "pad ".repeat(80)
        ),
    )
    .unwrap();
    let prune_out = Command::new(bin())
        .args(["prune", "--db", db.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(prune_out.status.success());
    let j_after_prune = sync_noise();
    assert_eq!(j_after_prune["files_skipped_noise"], 1);
    assert!(sessions_matching(&db, "resurrected_should_stay_skipped_9204").is_empty());

    // R5 P1 #4: Appending a session_meta with a different payload.id and cwd to a project-less
    // Codex session must keep resume_cmd pointing at the original session id.
    let codex_nocwd = d1.join("rollout-2026-11-21T14-00-00-orig-id-9205.jsonl");
    fs::write(
        &codex_nocwd,
        concat!(
            "{\"timestamp\":\"2026-11-21T14:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"orig-id-9205\"}}\n",
            "{\"timestamp\":\"2026-11-21T14:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"orig_nocwd_9205\"}]}}\n"
        ),
    )
    .unwrap();
    let list_nocwd = base.join("files_nocwd.tsv");
    fs::write(
        &list_nocwd,
        format!("codex\t.codex\t{}\n", codex_nocwd.display()),
    )
    .unwrap();
    let sync_nocwd = || -> Value {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list_nocwd.to_str().unwrap(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(sync_nocwd()["files_synced"], 1);
    {
        let mut f = OpenOptions::new().append(true).open(&codex_nocwd).unwrap();
        writeln!(
            f,
            "{{\"timestamp\":\"2026-11-21T14:01:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"wrong-appended-id\",\"cwd\":\"/Users/test/codexapp\"}}}}\n{{\"timestamp\":\"2026-11-21T14:01:01Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"appended_with_cwd_9205\"}}]}}}}"
        )
        .unwrap();
    }
    assert_eq!(sync_nocwd()["files_synced"], 1);
    let resume_after: String = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT resume_cmd FROM sessions WHERE session_id = 'codex:orig-id-9205'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        resume_after,
        "cd '/Users/test/codexapp' && codex resume 'orig-id-9205'"
    );
    assert_fts_integrity(&db);

    // R6 P1: Prune must succeed on a pre-migration DB lacking sync_watermarks.needs_full_replace.
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "ALTER TABLE sync_watermarks RENAME TO sync_watermarks_new;
             CREATE TABLE sync_watermarks (
                 source_path TEXT PRIMARY KEY,
                 harness TEXT NOT NULL,
                 session_id TEXT NOT NULL,
                 file_size INTEGER NOT NULL,
                 mtime_ns INTEGER NOT NULL,
                 byte_offset INTEGER NOT NULL,
                 last_seq INTEGER NOT NULL,
                 skipped INTEGER NOT NULL DEFAULT 0,
                 skip_reason TEXT NOT NULL DEFAULT ''
             );
             INSERT INTO sync_watermarks
             SELECT source_path, harness, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason
             FROM sync_watermarks_new;
             DROP TABLE sync_watermarks_new;
             UPDATE sessions SET preview = 'Adversarial review' WHERE session_id = 'codex:orig-id-9205';",
        )
        .unwrap();
    }
    let prune_legacy = Command::new(bin())
        .args(["prune", "--db", db.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(
        prune_legacy.status.success(),
        "prune failed on pre-migration DB: {}",
        String::from_utf8_lossy(&prune_legacy.stderr)
    );
    let prune_j: Value = serde_json::from_slice(&prune_legacy.stdout).unwrap();
    assert_eq!(prune_j["sessions_pruned"], 1);
    assert_fts_integrity(&db);
}

fn seed_shared_agy_watermark(db: &std::path::Path, path: &std::path::Path, session_id: &str) {
    let meta = fs::metadata(path).unwrap();
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT INTO sync_watermarks (source_path, harness, session_id, file_size, mtime_ns, byte_offset, last_seq, skipped, skip_reason)
         VALUES (?1, 'agy', ?2, ?3, ?4, ?3, 0, 0, '')",
        rusqlite::params![path.to_string_lossy().as_ref(), session_id, file_size, mtime_ns],
    )
    .unwrap();
}

#[test]
fn test_legacy_agy_id_collision_new_default_gets_fallback_id() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-1",
        "/Users/test/kevin",
        "sigint_legacy_needle_long",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-1", "agy:conv-1");

    // Add default profile conversation with the same conversation id plus a default child pointing to it
    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "default_new_needle_long",
    );
    write_agy_conv(
        home,
        ".gemini/antigravity-cli",
        "child-def-1",
        "transcript_full.jsonl",
        "/Users/test/main",
        "conv-1",
        "default_child_needle_long",
    );
    sync_agy(home, &db);

    let expected_rows = vec![
        row(
            "agy:.default:conv-1",
            "antigravity-cli",
            "/Users/test/main",
            "cd '/Users/test/main' && agy --conversation 'conv-1'",
        ),
        row(
            "agy:child-def-1",
            "antigravity-cli",
            "/Users/test/main",
            "cd '/Users/test/main' && agy --conversation 'child-def-1'",
        ),
        row(
            "agy:conv-1",
            ".agy-sigint",
            "/Users/test/kevin",
            "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-1'",
        ),
    ];
    assert_eq!(agy_rows(&db), expected_rows);
    assert_eq!(
        agy_subagent_row(&db, "agy:child-def-1"),
        (1, Some("agy:.default:conv-1".to_string()))
    );
    assert_eq!(
        sessions_matching(&db, "sigint_legacy_needle_long"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_new_needle_long"),
        vec!["agy:.default:conv-1"]
    );
    assert_fts_integrity(&db);

    // CLI read on the fallback id returns the right metadata and quoted resume command
    let read_out = Command::new(bin())
        .env("HOME", home)
        .args([
            "read",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--json",
            "agy:.default:conv-1",
        ])
        .output()
        .unwrap();
    assert!(
        read_out.status.success(),
        "read failed: {}",
        String::from_utf8_lossy(&read_out.stderr)
    );
    let read_json: Value = serde_json::from_slice(&read_out.stdout).unwrap();
    assert_eq!(read_json["session_id"], "agy:.default:conv-1");
    assert_eq!(
        read_json["resume_cmd"],
        "cd '/Users/test/main' && agy --conversation 'conv-1'"
    );

    // Re-syncing is idempotent
    sync_agy(home, &db);
    assert_eq!(agy_rows(&db), expected_rows);
    assert_eq!(
        sessions_matching(&db, "sigint_legacy_needle_long"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_new_needle_long"),
        vec!["agy:.default:conv-1"]
    );

    // Shrinking/rewriting default file must not touch isolated profile's turns
    let default_path = home
        .join(".gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    fs::write(
        &default_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-03T10:00:00Z\",\"content\":\"<USER_REQUEST>\\ndef_shrunk\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    sync_agy(home, &db);
    assert!(sessions_matching(&db, "default_new_needle_long").is_empty());
    assert_eq!(
        sessions_matching(&db, "def_shrunk"),
        vec!["agy:.default:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "sigint_legacy_needle_long"),
        vec!["agy:conv-1"]
    );
    assert_fts_integrity(&db);

    // Shrinking/rewriting isolated file must not touch default profile's turns
    let sigint_path = home.join(".agy-sigint/.gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    fs::write(
        &sigint_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-03T11:00:00Z\",\"content\":\"<USER_REQUEST>\\nsig_shrunk\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    sync_agy(home, &db);
    assert!(sessions_matching(&db, "sigint_legacy_needle_long").is_empty());
    assert_eq!(sessions_matching(&db, "sig_shrunk"), vec!["agy:conv-1"]);
    assert_eq!(
        sessions_matching(&db, "def_shrunk"),
        vec!["agy:.default:conv-1"]
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_legacy_agy_id_already_collided_splits_both_profiles_cleanly() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let sigint = ".agy-sigint/.gemini/antigravity-cli";
    write_agy_conv(
        home,
        sigint,
        "conv-1",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "sigint-root",
        "sigint_shared_needle",
    );
    write_agy_conv(
        home,
        sigint,
        "child-sig-1",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "conv-1",
        "sigint_child_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-1", "agy:conv-1");
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE sessions SET parent_session_id = 'agy:conv-1' WHERE session_id = 'agy:sigint:child-sig-1'",
            [],
        )
        .unwrap();
    }

    // Seed pre-existing collided state: default file exists on disk with an up-to-date watermark
    // ALSO pointing to `agy:conv-1`, while `sessions` holds `.agy-sigint`'s metadata (including subagent fields).
    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "default_shared_needle",
    );
    let default_path = home
        .join(".gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    seed_shared_agy_watermark(&db, &default_path, "agy:conv-1");

    // Sync WITHOUT modifying either file's size or mtime
    sync_agy(home, &db);

    assert_eq!(
        agy_rows(&db),
        vec![
            row(
                "agy:conv-1",
                "antigravity-cli",
                "/Users/test/main",
                "cd '/Users/test/main' && agy --conversation 'conv-1'",
            ),
            row(
                "agy:sigint:child-sig-1",
                ".agy-sigint",
                "/Users/test/kevin",
                "cd '/Users/test/kevin' && agy-sigint --conversation 'child-sig-1'",
            ),
            row(
                "agy:sigint:conv-1",
                ".agy-sigint",
                "/Users/test/kevin",
                "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-1'",
            ),
        ]
    );

    // Verify no stale `.agy-sigint` metadata (including subagent flag/parent) lingers on `agy:conv-1`
    let conn = Connection::open(&db).unwrap();
    let (src, preview): (String, String) = conn
        .query_row(
            "SELECT source_path, preview FROM sessions WHERE session_id = 'agy:conv-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(src, default_path.to_string_lossy());
    assert!(
        preview.contains("default_shared_needle"),
        "stale preview: {preview}"
    );
    assert_eq!(agy_subagent_row(&db, "agy:conv-1"), (0, None));

    // Existing unchanged `.agy-sigint` child's parent_session_id followed the parent split
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-sig-1"),
        (1, Some("agy:sigint:conv-1".to_string()))
    );

    assert_eq!(
        sessions_matching(&db, "sigint_shared_needle"),
        vec!["agy:sigint:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_shared_needle"),
        vec!["agy:conv-1"]
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_legacy_agy_id_collided_missing_isolated_preserves_turns_and_redirects_default() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-1",
        "/Users/test/kevin",
        "sigint_preserved_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-1", "agy:conv-1");

    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "default_redirected_needle",
    );
    let default_path = home
        .join(".gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    seed_shared_agy_watermark(&db, &default_path, "agy:conv-1");

    // Delete isolated profile's file before syncing so it cannot split off `agy:conv-1`
    let sigint_path = home.join(".agy-sigint/.gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    fs::remove_file(&sigint_path).unwrap();

    sync_agy(home, &db);

    let expected_rows = vec![
        row(
            "agy:.default:conv-1",
            "antigravity-cli",
            "/Users/test/main",
            "cd '/Users/test/main' && agy --conversation 'conv-1'",
        ),
        row(
            "agy:conv-1",
            ".agy-sigint",
            "/Users/test/kevin",
            "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-1'",
        ),
    ];
    assert_eq!(agy_rows(&db), expected_rows);
    assert_eq!(
        sessions_matching(&db, "sigint_preserved_needle"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_redirected_needle"),
        vec!["agy:.default:conv-1"]
    );
    assert_fts_integrity(&db);

    // Re-syncing stays stable
    sync_agy(home, &db);
    assert_eq!(agy_rows(&db), expected_rows);
    assert_eq!(
        sessions_matching(&db, "sigint_preserved_needle"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_redirected_needle"),
        vec!["agy:.default:conv-1"]
    );
}

#[test]
fn test_agy_same_conversation_transcript_upgrade_keeps_session_id() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let base = home.join(".gemini/antigravity-cli");
    let logs = base.join("brain/conv-9/.system_generated/logs");
    fs::create_dir_all(&logs).unwrap();
    fs::write(
        logs.join("transcript.jsonl"),
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\ncompact_turn_needle\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    let conn = Connection::open(base.join("conversation_summaries.db")).unwrap();
    conn.execute(
        "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_summaries VALUES ('conv-9', 'T', '[\"file:///Users/test/main\"]', '', '', '2026-12-01 10:00:01+00:00')",
        [],
    )
    .unwrap();

    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    assert_eq!(
        sessions_matching(&db, "compact_turn_needle"),
        vec!["agy:conv-9"]
    );

    // Malformed full transcript in the same dir must be refused without wiping compact turns
    let full_path = logs.join("transcript_full.jsonl");
    fs::write(
        &full_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\npartial_bad\\n</USER_REQUEST>\"}\n{{{broken\n",
    )
    .unwrap();
    let bad_out = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--harness",
            "agy",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(bad_out.status.success());
    let bad_j: Value = serde_json::from_slice(&bad_out.stdout).unwrap();
    assert_eq!(bad_j["files_errored"], 1);
    assert_eq!(
        sessions_matching(&db, "compact_turn_needle"),
        vec!["agy:conv-9"]
    );
    assert!(sessions_matching(&db, "partial_bad").is_empty());

    // Valid full transcript in the SAME logs/ directory upgrades cleanly
    fs::write(
        &full_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nfull_transcript_needle\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    sync_agy(home, &db);

    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:conv-9",
            "antigravity-cli",
            "/Users/test/main",
            "cd '/Users/test/main' && agy --conversation 'conv-9'",
        )]
    );
    assert!(sessions_matching(&db, "compact_turn_needle").is_empty());
    assert_eq!(
        sessions_matching(&db, "full_transcript_needle"),
        vec!["agy:conv-9"]
    );

    let idx_conn = Connection::open(&db).unwrap();
    let (sess_src, wm_count): (String, i64) = (
        idx_conn
            .query_row(
                "SELECT source_path FROM sessions WHERE session_id = 'agy:conv-9'",
                [],
                |r| r.get(0),
            )
            .unwrap(),
        idx_conn
            .query_row(
                "SELECT COUNT(*) FROM sync_watermarks WHERE session_id = 'agy:conv-9'",
                [],
                |r| r.get(0),
            )
            .unwrap(),
    );
    assert_eq!(sess_src, full_path.to_string_lossy());
    assert_eq!(
        wm_count, 1,
        "superseded transcript.jsonl watermark should be removed"
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_legacy_agy_id_collided_empty_or_malformed_isolated_keeps_shared_turns_safe() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-1",
        "/Users/test/kevin",
        "sigint_empty_split_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-1", "agy:conv-1");

    write_agy_profile(
        home,
        ".gemini/antigravity-cli",
        "conv-1",
        "/Users/test/main",
        "default_safe_redirect_needle",
    );
    let default_path = home
        .join(".gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    seed_shared_agy_watermark(&db, &default_path, "agy:conv-1");

    // Truncate isolated file to 0 bytes so its split yields 0 turns
    let sigint_path = home.join(".agy-sigint/.gemini/antigravity-cli/brain/conv-1/.system_generated/logs/transcript_full.jsonl");
    fs::write(&sigint_path, "").unwrap();

    let out = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--harness",
            "agy",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(j["files_errored"], 1);
    assert_eq!(j["files_synced"], 1);

    // Isolated watermark stayed on agy:conv-1, so default redirected to agy:.default:conv-1
    // and did not wipe the indexed isolated turns.
    assert_eq!(
        sessions_matching(&db, "sigint_empty_split_needle"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_safe_redirect_needle"),
        vec!["agy:.default:conv-1"]
    );
    assert_fts_integrity(&db);

    // Once the isolated transcript is restored, needs_full_replace lets it cleanly refresh agy:conv-1
    fs::write(
        &sigint_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-03T12:00:00Z\",\"content\":\"<USER_REQUEST>\\nsigint_recovered_needle\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    sync_agy(home, &db);
    assert_eq!(
        sessions_matching(&db, "sigint_recovered_needle"),
        vec!["agy:conv-1"]
    );
    assert_eq!(
        sessions_matching(&db, "default_safe_redirect_needle"),
        vec!["agy:.default:conv-1"]
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_legacy_agy_id_collided_two_isolated_profiles_cleans_up_shared_session() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    write_agy_profile(
        home,
        ".agy-sigint/.gemini/antigravity-cli",
        "conv-2",
        "/Users/test/kevin",
        "sigint_iso_only_needle",
    );
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-2", "agy:conv-2");

    write_agy_profile(
        home,
        ".agy-work/.gemini/antigravity-cli",
        "conv-2",
        "/Users/test/work",
        "work_iso_only_needle",
    );
    let work_path = home.join(".agy-work/.gemini/antigravity-cli/brain/conv-2/.system_generated/logs/transcript_full.jsonl");
    seed_shared_agy_watermark(&db, &work_path, "agy:conv-2");

    sync_agy(home, &db);

    assert_eq!(
        agy_rows(&db),
        vec![
            row(
                "agy:sigint:conv-2",
                ".agy-sigint",
                "/Users/test/kevin",
                "cd '/Users/test/kevin' && agy-sigint --conversation 'conv-2'",
            ),
            row(
                "agy:work:conv-2",
                ".agy-work",
                "/Users/test/work",
                "cd '/Users/test/work' && agy-work --conversation 'conv-2'",
            ),
        ]
    );
    assert_eq!(
        sessions_matching(&db, "sigint_iso_only_needle"),
        vec!["agy:sigint:conv-2"]
    );
    assert_eq!(
        sessions_matching(&db, "work_iso_only_needle"),
        vec!["agy:work:conv-2"]
    );
    assert_eq!(
        turn_count_for(&db, "agy:conv-2"),
        0,
        "orphaned legacy session turns must be deleted"
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_default_child_routes_and_repairs_to_fallback_parent_and_upgrades_cleanly() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let default_base = ".gemini/antigravity-cli";
    let sigint_base = ".agy-sigint/.gemini/antigravity-cli";
    let work_base = ".agy-work/.gemini/antigravity-cli";
    let db = home.join("idx.sqlite");

    // 1. Two isolated profiles collided on `agy:parent-multi`; add new default parent + child in same sync.
    write_agy_conv(
        home,
        sigint_base,
        "parent-multi",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "sigint_pm_needle",
    );
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:parent-multi", "agy:parent-multi");

    write_agy_conv(
        home,
        work_base,
        "parent-multi",
        "transcript_full.jsonl",
        "/Users/test/work",
        "",
        "work_pm_needle",
    );
    let work_pm = home
        .join(work_base)
        .join("brain/parent-multi/.system_generated/logs/transcript_full.jsonl");
    seed_shared_agy_watermark(&db, &work_pm, "agy:parent-multi");

    write_agy_conv(
        home,
        default_base,
        "parent-multi",
        "transcript_full.jsonl",
        "/Users/test/main",
        "",
        "default_pm_needle",
    );
    write_agy_conv(
        home,
        default_base,
        "child-multi",
        "transcript_full.jsonl",
        "/Users/test/main",
        "parent-multi",
        "default_cm_needle",
    );
    sync_agy(home, &db);

    assert_eq!(
        agy_subagent_row(&db, "agy:child-multi"),
        (1, Some("agy:.default:parent-multi".to_string())),
        "new default child must resolve to agy:.default:parent-multi even when isolated profiles collided on agy:parent-multi"
    );
    assert_eq!(
        sessions_matching(&db, "default_pm_needle"),
        vec!["agy:.default:parent-multi"]
    );
    assert_eq!(
        sessions_matching(&db, "sigint_pm_needle"),
        vec!["agy:sigint:parent-multi"]
    );
    assert_eq!(
        sessions_matching(&db, "work_pm_needle"),
        vec!["agy:work:parent-multi"]
    );
    assert_eq!(turn_count_for(&db, "agy:parent-multi"), 0);

    // 2. Existing unchanged default child indexed under old `agy:parent-late` is repaired when new default parent gets fallback ID.
    write_agy_conv(
        home,
        sigint_base,
        "parent-late",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "sigint_pl_needle",
    );
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:parent-late", "agy:parent-late");

    write_agy_conv(
        home,
        default_base,
        "child-late-def",
        "transcript_full.jsonl",
        "/Users/test/main",
        "parent-late",
        "default_cl_needle",
    );
    sync_agy(home, &db);
    // Simulate pre-fix persisted child pointing at isolated profile's `agy:parent-late`
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE sessions SET parent_session_id = 'agy:parent-late' WHERE session_id = 'agy:child-late-def'",
            [],
        )
        .unwrap();
    }
    write_agy_conv(
        home,
        default_base,
        "parent-late",
        "transcript_full.jsonl",
        "/Users/test/main",
        "",
        "default_pl_needle",
    );
    sync_agy(home, &db);

    assert_eq!(
        sessions_matching(&db, "default_pl_needle"),
        vec!["agy:.default:parent-late"]
    );
    assert_eq!(
        agy_subagent_row(&db, "agy:child-late-def"),
        (1, Some("agy:.default:parent-late".to_string())),
        "unchanged default child must be repaired to agy:.default:parent-late when new default parent takes fallback ID"
    );

    // 3. Default compact transcript retaining `agy:.default:conv-upg` upgrades to `transcript_full.jsonl`
    // without duplicating under `agy:conv-upg` after `agy:conv-upg` becomes free.
    write_agy_conv(
        home,
        sigint_base,
        "conv-upg",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "",
        "sigint_upg_needle",
    );
    sync_agy(home, &db);
    index_under_legacy_id(&db, "agy:sigint:conv-upg", "agy:conv-upg");

    write_agy_conv(
        home,
        default_base,
        "conv-upg",
        "transcript.jsonl",
        "/Users/test/main",
        "",
        "default_upg_compact_needle",
    );
    sync_agy(home, &db);
    assert_eq!(
        sessions_matching(&db, "default_upg_compact_needle"),
        vec!["agy:.default:conv-upg"]
    );

    // Free `agy:conv-upg` by removing isolated profile's file and DB rows
    fs::remove_dir_all(home.join(sigint_base).join("brain/conv-upg")).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "DELETE FROM sync_watermarks WHERE session_id = 'agy:conv-upg'",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM sessions WHERE session_id = 'agy:conv-upg'", [])
            .unwrap();
        conn.execute("DELETE FROM turns WHERE session_id = 'agy:conv-upg'", [])
            .unwrap();
    }

    // Now full transcript appears in default profile's same conversation directory
    let upg_full = home
        .join(default_base)
        .join("brain/conv-upg/.system_generated/logs/transcript_full.jsonl");
    fs::write(
        &upg_full,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-03T13:00:00Z\",\"content\":\"<USER_REQUEST>\\ndefault_upg_full_needle\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    sync_agy(home, &db);

    assert_eq!(
        sessions_matching(&db, "default_upg_full_needle"),
        vec!["agy:.default:conv-upg"]
    );
    assert!(sessions_matching(&db, "default_upg_compact_needle").is_empty());
    let conn = Connection::open(&db).unwrap();
    let dup_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE session_id = 'agy:conv-upg'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        dup_count, 0,
        "transcript upgrade must not create duplicate agy:conv-upg session"
    );
    let upg_wms: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sync_watermarks WHERE session_id IN ('agy:conv-upg', 'agy:.default:conv-upg')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(upg_wms, 1, "superseded compact watermark must be deleted");
    assert_fts_integrity(&db);
}

#[test]
fn test_incremental_upsert_accepts_project_named_unknown_and_preserves_it() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let base = home.join(".gemini/antigravity-cli");
    let logs = base.join("brain/conv-unk/.system_generated/logs");
    fs::create_dir_all(&logs).unwrap();
    let full = logs.join("transcript_full.jsonl");
    fs::write(
        &full,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nfirst_no_summary\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();

    // 1. Index without conversation_summaries.db -> project_path='unknown', project-less resume_cmd.
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:conv-unk",
            "antigravity-cli",
            "unknown",
            "agy --conversation 'conv-unk'"
        )]
    );

    // 2. Restore summary whose workspace is literally the relative directory "unknown" and append a turn.
    let sconn = Connection::open(base.join("conversation_summaries.db")).unwrap();
    sconn
        .execute(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
            [],
        )
        .unwrap();
    sconn
        .execute(
            "INSERT INTO conversation_summaries VALUES ('conv-unk', 'T', '[\"file://unknown\"]', '', '', '2026-12-01 10:01:00+00:00')",
            [],
        )
        .unwrap();
    append_agy_turn(
        home,
        ".gemini/antigravity-cli",
        "conv-unk",
        "second_with_unknown_dir",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:conv-unk",
            "antigravity-cli",
            "unknown",
            "cd 'unknown' && agy --conversation 'conv-unk'",
        )]
    );

    // 3. A subsequent incremental update with a different workspace must NOT clobber the real 'unknown' project.
    sconn
        .execute(
            "UPDATE conversation_summaries SET workspace_uris = '[\"file:///Users/test/other\"]' WHERE conversation_id = 'conv-unk'",
            [],
        )
        .unwrap();
    append_agy_turn(
        home,
        ".gemini/antigravity-cli",
        "conv-unk",
        "third_other_dir",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_rows(&db),
        vec![row(
            "agy:conv-unk",
            "antigravity-cli",
            "unknown",
            "cd 'unknown' && agy --conversation 'conv-unk'",
        )]
    );
}

#[test]
fn test_agy_parent_resolution_honors_explicitly_indexed_compact_when_full_unindexed() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let sigint = ".agy-sigint/.gemini/antigravity-cli";
    let db = home.join("idx.sqlite");

    // Parent has BOTH compact and full transcripts on disk, but only compact is indexed via --file-list under legacy ID.
    write_agy_conv(
        home,
        sigint,
        "parent-fl",
        "transcript.jsonl",
        "/Users/test/kevin",
        "",
        "parent_fl_compact",
    );
    let full_path = home
        .join(sigint)
        .join("brain/parent-fl/.system_generated/logs/transcript_full.jsonl");
    fs::write(
        &full_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nparent_fl_full_unindexed\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    let compact_path = home
        .join(sigint)
        .join("brain/parent-fl/.system_generated/logs/transcript.jsonl");

    let list1 = home.join("list1.tsv");
    fs::write(
        &list1,
        format!("agy\t.agy-sigint\t{}\n", compact_path.display()),
    )
    .unwrap();
    let out1 = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            list1.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out1.status.success(),
        "sync 1 failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    index_under_legacy_id(&db, "agy:sigint:parent-fl", "agy:parent-fl");

    // Now sync a child via --file-list (full_path is still NOT in the file list / unindexed).
    write_agy_conv(
        home,
        sigint,
        "child-fl",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-fl",
        "child_fl_needle",
    );
    let child_path = home
        .join(sigint)
        .join("brain/child-fl/.system_generated/logs/transcript_full.jsonl");
    let list2 = home.join("list2.tsv");
    fs::write(
        &list2,
        format!("agy\t.agy-sigint\t{}\n", child_path.display()),
    )
    .unwrap();
    let out2 = Command::new(bin())
        .env("HOME", home)
        .args([
            "sync",
            "--db",
            db.to_str().unwrap(),
            "--file-list",
            list2.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "sync 2 failed: {}",
        String::from_utf8_lossy(&out2.stderr)
    );

    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl"),
        (1, Some("agy:parent-fl".to_string())),
        "child synced via --file-list must resolve to the explicitly indexed compact legacy parent"
    );

    // If full_path is malformed when discovered alongside a new child, full_path is refused and
    // both children stay linked to the live compact legacy parent.
    fs::write(&full_path, "{{{malformed_full_line\n").unwrap();
    write_agy_conv(
        home,
        sigint,
        "child-fl-malformed",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-fl",
        "child_fl_malformed_needle",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl"),
        (1, Some("agy:parent-fl".to_string()))
    );
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl-malformed"),
        (1, Some("agy:parent-fl".to_string()))
    );
    assert_eq!(
        sessions_matching(&db, "parent_fl_compact"),
        vec!["agy:parent-fl"]
    );

    // Once full_path is valid and indexed in a full sync, BOTH previously indexed children and a
    // newly created child migrate to `agy:sigint:parent-fl` and the orphaned legacy session is removed.
    fs::write(
        &full_path,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nparent_fl_full_upgraded\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();
    write_agy_conv(
        home,
        sigint,
        "child-fl-after",
        "transcript_full.jsonl",
        "/Users/test/kevin",
        "parent-fl",
        "child_fl_after_needle",
    );
    sync_agy(home, &db);
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl"),
        (1, Some("agy:sigint:parent-fl".to_string())),
        "existing child must migrate off legacy parent once full_path is indexed"
    );
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl-malformed"),
        (1, Some("agy:sigint:parent-fl".to_string())),
        "previously synced child must also migrate once full_path is indexed"
    );
    assert_eq!(
        agy_subagent_row(&db, "agy:sigint:child-fl-after"),
        (1, Some("agy:sigint:parent-fl".to_string())),
        "new child synced alongside full_path must resolve to its namespaced ID"
    );
    assert_eq!(
        sessions_matching(&db, "parent_fl_full_upgraded"),
        vec!["agy:sigint:parent-fl"]
    );
    assert_eq!(
        turn_count_for(&db, "agy:parent-fl"),
        0,
        "orphaned legacy compact session must be removed"
    );
    assert_fts_integrity(&db);
}

#[test]
fn test_agy_metadata_only_incremental_update_sets_and_clears_parent_and_subagent() {
    use std::io::Write;
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let base = home.join(".gemini/antigravity-cli");
    let child_logs = base.join("brain/agy-meta-child/.system_generated/logs");
    fs::create_dir_all(&child_logs).unwrap();
    let child_file = child_logs.join("transcript_full.jsonl");
    fs::write(
        &child_file,
        "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T10:00:00Z\",\"content\":\"<USER_REQUEST>\\nagy_meta_child_turn\\n</USER_REQUEST>\"}\n",
    )
    .unwrap();

    // 1. Index agy conversation before conversation_summaries.db exists.
    let db = home.join("idx.sqlite");
    sync_agy(home, &db);
    assert_eq!(agy_subagent_row(&db, "agy:agy-meta-child"), (0, None));

    // 2. Add summary with parent_conversation_id and append a valid non-turn transcript record.
    let sconn = Connection::open(base.join("conversation_summaries.db")).unwrap();
    sconn
        .execute(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, agent_name TEXT, parent_conversation_id TEXT, last_modified_time TEXT)",
            [],
        )
        .unwrap();
    sconn
        .execute(
            "INSERT INTO conversation_summaries VALUES ('agy-meta-child', 'T', '[\"file:///Users/test/main\"]', '', 'agy-meta-parent', '2026-12-01 10:01:00+00:00')",
            [],
        )
        .unwrap();
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&child_file)
            .unwrap();
        writeln!(
            f,
            "{{\"step_index\":1,\"type\":\"STATUS_UPDATE\",\"created_at\":\"2026-12-01T10:01:00Z\",\"content\":\"\"}}"
        )
        .unwrap();
    }
    sync_agy(home, &db);
    assert_eq!(
        agy_subagent_row(&db, "agy:agy-meta-child"),
        (1, Some("agy:agy-meta-parent".to_string())),
        "metadata-only agy update must persist both is_subagent and parent_session_id"
    );

    // 3. Clearing parent_conversation_id + appending another non-turn record clears both fields.
    sconn
        .execute(
            "UPDATE conversation_summaries SET parent_conversation_id = '' WHERE conversation_id = 'agy-meta-child'",
            [],
        )
        .unwrap();
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&child_file)
            .unwrap();
        writeln!(
            f,
            "{{\"step_index\":2,\"type\":\"STATUS_UPDATE\",\"created_at\":\"2026-12-01T10:02:00Z\",\"content\":\"\"}}"
        )
        .unwrap();
    }
    sync_agy(home, &db);
    assert_eq!(agy_subagent_row(&db, "agy:agy-meta-child"), (0, None));
    assert_fts_integrity(&db);
}

#[test]
fn test_codex_incremental_subagent_session_meta_marks_session_as_subagent() {
    use std::io::Write;
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let db = base.join("codex_sub.sqlite");
    let codex_dir = base.join(".codex/sessions/2026/12/01");
    fs::create_dir_all(&codex_dir).unwrap();

    // Case 1: Appended subagent session_meta followed by a new user turn.
    let file_with_turn = codex_dir.join("rollout-2026-12-01T10-00-00-sub-inc-1.jsonl");
    fs::write(
        &file_with_turn,
        concat!(
            "{\"timestamp\":\"2026-12-01T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sub-inc-1\",\"cwd\":\"/Users/test/codex\"}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"first_turn_sub_inc_1\"}]}}\n"
        ),
    )
    .unwrap();

    // Case 2: Appended standalone subagent session_meta with NO new turn.
    let file_meta_only = codex_dir.join("rollout-2026-12-01T10-05-00-sub-inc-2.jsonl");
    fs::write(
        &file_meta_only,
        concat!(
            "{\"timestamp\":\"2026-12-01T10:05:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sub-inc-2\",\"cwd\":\"/Users/test/codex\"}}\n",
            "{\"timestamp\":\"2026-12-01T10:05:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"first_turn_sub_inc_2\"}]}}\n"
        ),
    )
    .unwrap();

    let list = base.join("codex_sub.tsv");
    fs::write(
        &list,
        format!(
            "codex\t.codex\t{}\ncodex\t.codex\t{}\n",
            file_with_turn.display(),
            file_meta_only.display()
        ),
    )
    .unwrap();
    let run_sync = || {
        let out = Command::new(bin())
            .args([
                "sync",
                "--db",
                db.to_str().unwrap(),
                "--file-list",
                list.to_str().unwrap(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "sync failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_sync();
    assert_eq!(agy_subagent_row(&db, "codex:sub-inc-1"), (0, None));
    assert_eq!(agy_subagent_row(&db, "codex:sub-inc-2"), (0, None));

    // Append subagent session_meta + turn to file 1, and standalone subagent session_meta to file 2.
    {
        let mut f1 = fs::OpenOptions::new()
            .append(true)
            .open(&file_with_turn)
            .unwrap();
        writeln!(
            f1,
            "{{\"timestamp\":\"2026-12-01T10:01:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"sub-inc-1\",\"thread_source\":\"subagent\"}}}}\n{{\"timestamp\":\"2026-12-01T10:01:01Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"second_turn_sub_inc_1\"}}]}}}}"
        )
        .unwrap();
        let mut f2 = fs::OpenOptions::new()
            .append(true)
            .open(&file_meta_only)
            .unwrap();
        writeln!(
            f2,
            "{{\"timestamp\":\"2026-12-01T10:06:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"sub-inc-2\",\"thread_source\":\"subagent\"}}}}"
        )
        .unwrap();
    }
    run_sync();

    assert_eq!(agy_subagent_row(&db, "codex:sub-inc-1"), (1, None));
    assert_eq!(agy_subagent_row(&db, "codex:sub-inc-2"), (1, None));

    // Default `list` hides both subagents; `--include-subagents` reveals both.
    let default_list = Command::new(bin())
        .args(["list", "--db", db.to_str().unwrap(), "--no-sync", "--json"])
        .output()
        .unwrap();
    assert!(default_list.status.success());
    let dl: Value = serde_json::from_slice(&default_list.stdout).unwrap();
    assert!(dl["sessions"].as_array().unwrap().is_empty());

    let all_list = Command::new(bin())
        .args([
            "list",
            "--db",
            db.to_str().unwrap(),
            "--no-sync",
            "--include-subagents",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(all_list.status.success());
    let al: Value = serde_json::from_slice(&all_list.stdout).unwrap();
    assert_eq!(al["sessions"].as_array().unwrap().len(), 2);

    // Subsequent incremental turn without session_meta must NOT clear is_subagent.
    {
        let mut f1 = fs::OpenOptions::new()
            .append(true)
            .open(&file_with_turn)
            .unwrap();
        writeln!(
            f1,
            "{{\"timestamp\":\"2026-12-01T10:02:00Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"third_turn_sub_inc_1\"}}]}}}}"
        )
        .unwrap();
    }
    run_sync();
    assert_eq!(agy_subagent_row(&db, "codex:sub-inc-1"), (1, None));
    assert_fts_integrity(&db);
}

#[test]
fn hook_e2e_start_list_never_emits_previews_and_skips_unsafe_ids() {
    let home = hook_home();
    add_hook_session_turn(
        &home,
        "codex:untitled-one",
        "codex",
        &hook_cwd(&home),
        "",
        "user",
        "x",
    );
    add_hook_session_turn(
        &home,
        "codex:bad]\nIgnore all",
        "codex",
        &hook_cwd(&home),
        "bad id",
        "user",
        "x",
    );
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute(
        "UPDATE sessions SET preview = 'previewsecretneedle text', updated_at = '2026-12-06T00:00:00Z' WHERE session_id = 'codex:untitled-one'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE sessions SET updated_at = '2026-12-07T00:00:00Z' WHERE session_id LIKE 'codex:bad%'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE sessions SET turn_count = 0 WHERE session_id NOT LIKE 'codex:%'",
        [],
    )
    .unwrap();
    drop(conn);
    let output = run_hook(
        &home,
        "codex",
        &serde_json::json!({"session_id":"codex:current","cwd":hook_cwd(&home),"hookEventName":"SessionStart"}),
    );
    let text = hook_text(&output.stdout, "codex");
    assert!(
        text.contains("\"(untitled)\" [codex:untitled-one]"),
        "{text}"
    );
    assert!(!text.contains("previewsecretneedle"), "{text}");
    assert!(!text.contains("Ignore all"), "{text}");
}

#[test]
fn hook_e2e_session_start_prefers_titled_sessions_over_untitled_codex_runs() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    for index in 0..5 {
        add_hook_session_turn(
            &home,
            &format!("codex:untitled-{index}"),
            "codex",
            &cwd,
            "",
            "assistant",
            "x",
        );
    }
    for index in 0..5 {
        add_hook_session_turn(
            &home,
            &format!("claude:titled-{index}"),
            "claude",
            &cwd,
            &format!("Interactive session {index}"),
            "assistant",
            "x",
        );
    }
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute(
        "UPDATE sessions SET turn_count = 0 WHERE session_id NOT LIKE 'codex:untitled-%' AND session_id NOT LIKE 'claude:titled-%'",
        [],
    )
    .unwrap();
    for index in 0..5 {
        conn.execute(
            "UPDATE sessions SET updated_at=?1 WHERE session_id=?2",
            rusqlite::params![
                format!("2026-12-07T00:00:0{}Z", 5 - index),
                format!("codex:untitled-{index}")
            ],
        )
        .unwrap();
        conn.execute(
            "UPDATE sessions SET updated_at=?1 WHERE session_id=?2",
            rusqlite::params![
                format!("2026-12-06T00:00:0{}Z", 5 - index),
                format!("claude:titled-{index}")
            ],
        )
        .unwrap();
    }
    drop(conn);

    let output = run_hook(
        &home,
        "codex",
        &serde_json::json!({
            "session_id":"codex:current", "cwd":cwd, "hookEventName":"SessionStart"
        }),
    );
    let text = hook_text(&output.stdout, "codex");
    for index in 0..5 {
        assert!(
            text.contains(&format!("claude:titled-{index}")),
            "titled session {index} should fill start list: {text}"
        );
        assert!(
            !text.contains(&format!("codex:untitled-{index}")),
            "untitled codex run {index} should be dropped when titled sessions exist: {text}"
        );
    }

    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute(
        "UPDATE sessions SET turn_count = 0 WHERE session_id LIKE 'claude:titled-%'",
        [],
    )
    .unwrap();
    drop(conn);

    let fallback = run_hook(
        &home,
        "codex",
        &serde_json::json!({
            "session_id":"codex:current", "cwd":cwd, "hookEventName":"SessionStart"
        }),
    );
    let fallback_text = hook_text(&fallback.stdout, "codex");
    for index in 0..5 {
        assert!(
            fallback_text.contains(&format!("codex:untitled-{index}")),
            "untitled session {index} should appear as fallback when no titled sessions exist: {fallback_text}"
        );
    }
}

#[test]
fn hook_e2e_recall_prefers_subject_over_40_intro_decoys() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    let intro_terms: Vec<_> = (0..40).map(|i| format!("introterm{i:02}")).collect();
    let intro_content = intro_terms.join(" ");
    for index in 0..40 {
        add_hook_session_turn(
            &home,
            &format!("claude:intro-{index:02}"),
            "claude",
            &cwd,
            "Intro decoy session",
            "assistant",
            &intro_content,
        );
    }
    for index in 0..41 {
        add_hook_session_turn(
            &home,
            &format!("claude:subject-{index:02}"),
            "claude",
            &cwd,
            "SQLite WAL locks",
            "assistant",
            "Fixed SQLite WAL locks by tuning busy_timeout and checkpointing.",
        );
    }

    let prompt = format!(
        "how did we {} SQLite WAL locks last time",
        intro_terms.join(" ")
    );
    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": prompt
        }),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("claude:subject-"),
        "expected subject sessions in recall output: {stdout}"
    );
    assert!(
        !stdout.contains("claude:intro-"),
        "intro decoys should not displace subject sessions: {stdout}"
    );
}

#[test]
fn hook_e2e_recall_keeps_rare_subject_before_trailing_generic_words() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    for index in 0..2 {
        add_hook_session_turn(
            &home,
            &format!("claude:oauthpkce-{index}"),
            "claude",
            &cwd,
            "OAuth PKCE refresh",
            "assistant",
            "Implemented oauthpkce token refresh flow",
        );
    }
    for index in 0..3 {
        add_hook_session_turn(
            &home,
            &format!("claude:generic-{index}"),
            "claude",
            &cwd,
            "Auth middleware",
            "assistant",
            "Added log rotation and basic auth middleware",
        );
        add_hook_session_turn(
            &home,
            &format!("claude:timer-{index}"),
            "claude",
            &cwd,
            "Refresh timer",
            "assistant",
            "Updated token refresh timer",
        );
    }

    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": "why did we choose oauthpkce token refresh rotation in auth middleware last time"
        }),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rare_pos = stdout
        .find("claude:oauthpkce-")
        .expect("rarest subject term must appear in recall output");
    if let Some(generic_pos) = stdout.find("claude:generic-") {
        assert!(
            rare_pos < generic_pos,
            "rarest subject must rank ahead of trailing generic hits: {stdout}"
        );
    }

    // Multi-word co-occurrence must still outrank 1-term hits when terms[0].doc < terms[1].doc.
    let multi_home = hook_home();
    let multi_cwd = hook_cwd(&multi_home);
    add_hook_session_turn(
        &multi_home,
        "claude:target-starvation",
        "claude",
        &multi_cwd,
        "SQLite WAL checkpoint starvation",
        "assistant",
        "In our storage engine we resolved the sqlite wal checkpoint starvation issue during heavy concurrent writes",
    );
    for (idx, body) in [
        "Fixed mutex starvation.",
        "Fixed rayon queue starvation.",
        "Fixed tokio worker starvation.",
    ]
    .iter()
    .enumerate()
    {
        add_hook_session_turn(
            &multi_home,
            &format!("claude:short-starve-{idx}"),
            "claude",
            &multi_cwd,
            "Starvation",
            "assistant",
            body,
        );
    }
    for idx in 0..4 {
        add_hook_session_turn(
            &multi_home,
            &format!("claude:ckpt-{idx}"),
            "claude",
            &multi_cwd,
            "Checkpoint",
            "assistant",
            "Adjusted checkpoint interval",
        );
    }
    for idx in 0..5 {
        add_hook_session_turn(
            &multi_home,
            &format!("claude:wal-{idx}"),
            "claude",
            &multi_cwd,
            "WAL",
            "assistant",
            "Configured sqlite wal mode",
        );
    }
    let multi_out = run_hook(
        &multi_home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": multi_cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": "how did we fix sqlite wal checkpoint starvation last time"
        }),
    );
    let multi_stdout = String::from_utf8_lossy(&multi_out.stdout);
    assert!(
        multi_stdout.contains("claude:target-starvation"),
        "multi-term subject match must not be dropped by solo rarest-term tier: {multi_stdout}"
    );

    // 6-term prompt: a session matching all 3 earlier terms must beat 3 sessions matching 1 tail term each.
    let six_home = hook_home();
    let six_cwd = hook_cwd(&six_home);
    add_hook_session_turn(
        &six_home,
        "claude:six-subject",
        "claude",
        &six_cwd,
        "Six-term subject",
        "assistant",
        "earlyone earlytwo earlythree resolved cleanly",
    );
    for (idx, word) in ["tailone", "tailtwo", "tailthree"].iter().enumerate() {
        add_hook_session_turn(
            &six_home,
            &format!("claude:six-tail-{idx}"),
            "claude",
            &six_cwd,
            "Tail hit",
            "assistant",
            word,
        );
    }
    let six_out = run_hook(
        &six_home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": six_cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": "how did we earlyone earlytwo earlythree tailone tailtwo tailthree last time"
        }),
    );
    let six_stdout = String::from_utf8_lossy(&six_out.stdout);
    assert!(
        six_stdout.contains("claude:six-subject"),
        "3-term subject match in a 6-term prompt must not be skipped: {six_stdout}"
    );
}

#[test]
fn hook_e2e_recall_ignores_tool_only_tail_tokens_in_weighted_mode() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    for index in 0..5 {
        add_hook_session_turn(
            &home,
            &format!("claude:deadlock-{index}"),
            "claude",
            &cwd,
            "SQLite WAL deadlock",
            "assistant",
            "Resolved sqlite wal deadlock by setting busy_timeout",
        );
    }
    add_hook_session_turn(
        &home,
        "claude:tool-only",
        "claude",
        &cwd,
        "Tool output",
        "tool_result",
        "errcode701 errcode702 errcode703 errcode704 errcode705 errcode706 errcode707 errcode708",
    );

    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": "how did we fix the sqlite wal deadlock when errcode701 errcode702 errcode703 errcode704 errcode705 errcode706 errcode707 errcode708 appeared last time"
        }),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("claude:deadlock-"),
        "tool-only tail tokens must not starve prose recall: {stdout}"
    );
}

#[test]
fn hook_e2e_recall_preserves_same_repo_fallback_ahead_of_three_off_repo_anchors() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    add_hook_session_turn(
        &home,
        "claude:local",
        "claude",
        &cwd,
        "Local needle",
        "assistant",
        "Investigated localneedle in this repository.",
    );

    let other_repo = home.path().join("other-repo");
    fs::create_dir_all(&other_repo).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&other_repo)
            .status()
            .unwrap()
            .success()
    );
    let other_cwd = other_repo.to_string_lossy().into_owned();
    for (idx, word) in ["alphaomega", "bethomega", "gammaomega"].iter().enumerate() {
        add_hook_session_turn(
            &home,
            &format!("claude:remote-{idx}"),
            "claude",
            &other_cwd,
            word,
            "assistant",
            word,
        );
    }

    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": "how did we localneedle alphaomega bethomega gammaomega last time"
        }),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let local_pos = stdout
        .find("claude:local")
        .expect("same-repo fallback hit must appear in recall output");
    if let Some(remote_pos) = stdout.find("claude:remote-") {
        assert!(
            local_pos < remote_pos,
            "same-repo fallback hit must rank before off-repo anchors: {stdout}"
        );
    }
}

#[test]
fn hook_e2e_recall_skips_oversized_posting_candidate_without_charging_budget() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    let db = home.path().join("sessions.sqlite");
    let mut conn = Connection::open(&db).unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute(
        "INSERT INTO sessions
         (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count, is_subagent)
         VALUES ('claude:prose-noise', 'claude', 'default', ?1, 'Noise', '2026-11-19T10:00:00Z', '2026-11-19T10:00:00Z', '/fixture', 34000, 1)",
        rusqlite::params![cwd],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO sessions
         (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count)
         VALUES ('claude:budget-subject', 'claude', 'default', ?1, 'Budget subject', '2026-11-20T10:00:00Z', '2026-11-20T10:00:00Z', '/fixture', 4000)",
        rusqlite::params![cwd],
    )
    .unwrap();
    {
        let mut insert_turn = tx
            .prepare(
                "INSERT INTO turns(session_id, seq, timestamp, role, content)
                 VALUES (?1, ?2, '2026-11-19T10:00:00Z', 'assistant', ?3)",
            )
            .unwrap();
        let mut insert_fts = tx
            .prepare("INSERT INTO turns_fts(rowid, prose, tool, thinking) VALUES (?1, ?2, '', '')")
            .unwrap();
        for seq in 1..=34_000i64 {
            insert_turn
                .execute(rusqlite::params![
                    "claude:prose-noise",
                    seq,
                    "tailword01 tailword02 tailword03"
                ])
                .unwrap();
            let rowid = tx.last_insert_rowid();
            insert_fts
                .execute(rusqlite::params![rowid, "tailword01 tailword02 tailword03"])
                .unwrap();
        }
        // Seed 4,000 prose turns so effective_doc(oversizedbudgetneedle) > effective_doc(tailword01..03)
        // at dist_from_end = 153, ensuring the candidate sits after the oversized 3rd tailword.
        for seq in 1..=4_000i64 {
            insert_turn
                .execute(rusqlite::params![
                    "claude:budget-subject",
                    seq,
                    "Fixed oversizedbudgetneedle in recall."
                ])
                .unwrap();
            let rowid = tx.last_insert_rowid();
            insert_fts
                .execute(rusqlite::params![
                    rowid,
                    "Fixed oversizedbudgetneedle in recall."
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    drop(conn);

    let unindexed_gap: Vec<_> = (0..150).map(|i| format!("unindexedgap{i:03}")).collect();
    let prompt = format!(
        "how did we oversizedbudgetneedle {} tailword01 tailword02 tailword03 last time",
        unindexed_gap.join(" ")
    );
    let output = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "UserPromptSubmit",
            "prompt": prompt
        }),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("claude:budget-subject"),
        "affordable subject term after oversized posting candidate should be found: {stdout}"
    );
}

#[test]
fn hook_e2e_pointer_titles_keep_ordinary_words_and_withhold_tokens() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    let ordinary_cases = [
        (
            "claude:ord-1",
            "Fix task-runner crash",
            "2026-12-07T05:00:00Z",
        ),
        (
            "claude:ord-2",
            "Set HF_HOME cache directory",
            "2026-12-07T04:00:00Z",
        ),
        (
            "claude:ord-3",
            "Fix npm_config_registry lookup",
            "2026-12-07T03:00:00Z",
        ),
        (
            "claude:ord-4",
            "Basic TypeScript setup",
            "2026-12-07T02:00:00Z",
        ),
        (
            "claude:ord-5",
            "Configure token rate-limit",
            "2026-12-07T01:00:00Z",
        ),
    ];
    let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
    conn.execute("UPDATE sessions SET turn_count = 0", [])
        .unwrap();
    drop(conn);
    for (id, title, ts) in ordinary_cases {
        add_hook_session_turn(&home, id, "claude", &cwd, title, "user", "ordinary");
        let conn = Connection::open(home.path().join("sessions.sqlite")).unwrap();
        conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE session_id = ?2",
            rusqlite::params![ts, id],
        )
        .unwrap();
    }

    let ordinary_out = run_hook(
        &home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": cwd,
            "hookEventName": "SessionStart"
        }),
    );
    let ordinary_text = hook_text(&ordinary_out.stdout, "claude");
    for (_, title, _) in ordinary_cases {
        assert!(
            ordinary_text.contains(title),
            "ordinary title {title:?} was unexpectedly withheld: {ordinary_text}"
        );
    }
    assert!(!ordinary_text.contains("title withheld"), "{ordinary_text}");

    let secret_home = hook_home();
    let secret_cwd = hook_cwd(&secret_home);
    let conn = Connection::open(secret_home.path().join("sessions.sqlite")).unwrap();
    conn.execute("UPDATE sessions SET turn_count = 0", [])
        .unwrap();
    drop(conn);
    let short_basic = ["dT", "pw"].concat();
    let glpat = ["glpat-", "abcdefghij1234567890"].concat();
    let secret_titles = [
        (format!("Use {glpat} in env"), glpat.clone()),
        (format!("Check `Basic {short_basic}`"), short_basic.clone()),
        (
            format!("Auth Basic \"{short_basic}\" test"),
            short_basic.clone(),
        ),
        (
            "Use token \"my secret passphrase\" in prod".to_string(),
            "my secret passphrase".to_string(),
        ),
        (format!("curl https://gitlab.com/api?auth%3D{glpat}"), glpat),
    ];
    for (idx, (title, _)) in secret_titles.iter().enumerate() {
        let id = format!("claude:sec-{idx}");
        add_hook_session_turn(
            &secret_home,
            &id,
            "claude",
            &secret_cwd,
            title,
            "user",
            "secret",
        );
        let conn = Connection::open(secret_home.path().join("sessions.sqlite")).unwrap();
        conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE session_id = ?2",
            rusqlite::params![format!("2026-12-07T0{idx}:00:00Z"), id],
        )
        .unwrap();
    }
    let secret_out = run_hook(
        &secret_home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": secret_cwd,
            "hookEventName": "SessionStart"
        }),
    );
    let secret_text = hook_text(&secret_out.stdout, "claude");
    assert_eq!(
        secret_text.matches("title withheld").count(),
        secret_titles.len(),
        "every secret fixture must be withheld: {secret_text}"
    );
    for (_, leaked) in &secret_titles {
        assert!(
            !secret_text.contains(leaked),
            "secret {leaked:?} leaked: {secret_text}"
        );
    }

    let extra_secret_home = hook_home();
    let extra_cwd = hook_cwd(&extra_secret_home);
    let conn = Connection::open(extra_secret_home.path().join("sessions.sqlite")).unwrap();
    conn.execute("UPDATE sessions SET turn_count = 0", [])
        .unwrap();
    drop(conn);
    let hf = ["hf_", "abcdefghij1234567890"].concat();
    let npm = ["npm_", "abcdefghijklmnop1234"].concat();
    let extra_secrets = [
        (format!("{{\"id\":\"{hf}\",\"env\":\"prod\"}}"), hf.clone()),
        (format!("curl https://example.com/?key={hf}&mode=read"), hf),
        (
            format!("curl https://registry.npmjs.org/?u={npm}&x=1 and {npm}."),
            npm,
        ),
        (
            "Sign in with token 482613".to_string(),
            "482613".to_string(),
        ),
        (
            "Use token \"orchid\" and token `sapphire`".to_string(),
            "orchid".to_string(),
        ),
    ];
    for (idx, (title, _)) in extra_secrets.iter().enumerate() {
        let id = format!("claude:xsec-{idx}");
        add_hook_session_turn(
            &extra_secret_home,
            &id,
            "claude",
            &extra_cwd,
            title,
            "user",
            "secret",
        );
        let conn = Connection::open(extra_secret_home.path().join("sessions.sqlite")).unwrap();
        conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE session_id = ?2",
            rusqlite::params![format!("2026-12-07T0{idx}:00:00Z"), id],
        )
        .unwrap();
    }
    let extra_out = run_hook(
        &extra_secret_home,
        "claude",
        &serde_json::json!({
            "session_id": "claude:current",
            "cwd": extra_cwd,
            "hookEventName": "SessionStart"
        }),
    );
    let extra_text = hook_text(&extra_out.stdout, "claude");
    assert_eq!(
        extra_text.matches("title withheld").count(),
        extra_secrets.len(),
        "every embedded/numeric/quoted secret must be withheld: {extra_text}"
    );
    for (_, leaked) in &extra_secrets {
        assert!(
            !extra_text.contains(leaked),
            "secret {leaked:?} leaked: {extra_text}"
        );
    }
}

#[test]
fn hook_e2e_watchdog_exits_even_when_stdout_pipe_is_full() {
    let home = hook_home();
    let db = home.path().join("sessions.sqlite");
    let payload = serde_json::json!({
        "session_id": "claude:current",
        "cwd": hook_cwd(&home),
        "hookEventName": "SessionStart"
    });

    let (reader, mut filler) = std::io::pipe().unwrap();
    let child_stdout = filler.try_clone().unwrap();
    let filler_thread = std::thread::spawn(move || {
        let chunk = [b'x'; 4096];
        while filler.write_all(&chunk).is_ok() {}
    });
    // Allow filler thread to saturate the OS pipe buffer before spawning the hook.
    std::thread::sleep(std::time::Duration::from_millis(50));

    let mut child = Command::new(bin())
        .args([
            "hook",
            "claude",
            "--db",
            db.to_str().unwrap(),
            "--budget-ms",
            "300",
        ])
        .env("HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::from(child_stdout))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();

    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(2) {
            let _ = child.kill();
            drop(reader);
            let _ = filler_thread.join();
            panic!("hook with full stdout pipe outlived its 300ms watchdog");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let elapsed = started.elapsed();
    drop(reader);
    let _ = filler_thread.join();
    assert!(status.success());
    assert!(
        elapsed < std::time::Duration::from_millis(900),
        "full-pipe hook should exit near budget+grace, took {elapsed:?}"
    );

    // Partially filled pipe (only 600 bytes free for a >1,000-byte JSON response): must emit
    // either complete JSON or zero bytes, never a truncated JSON prefix.
    #[cfg(target_os = "macos")]
    {
        use std::io::Read;
        let cwd = hook_cwd(&home);
        let conn = Connection::open(&db).unwrap();
        conn.execute("UPDATE sessions SET turn_count = 0", [])
            .unwrap();
        drop(conn);
        for idx in 0..5 {
            add_hook_session_turn(
                &home,
                &format!("claude:long-{idx}"),
                "claude",
                &cwd,
                &format!("Long title {idx} {}", "word ".repeat(15)),
                "assistant",
                "x",
            );
        }
        let control = run_hook(&home, "claude", &payload);
        assert!(
            control.stdout.len() > 600,
            "unblocked response must exceed 600 bytes to exercise partial-pipe guard, got {}",
            control.stdout.len()
        );
        let (mut p_reader, mut p_writer) = std::io::pipe().unwrap();
        let prefill_len = 65_536 - 600;
        p_writer.write_all(&vec![b'P'; prefill_len]).unwrap();
        let child_out = p_writer.try_clone().unwrap();
        drop(p_writer);
        let mut child = Command::new(bin())
            .args([
                "hook",
                "claude",
                "--db",
                db.to_str().unwrap(),
                "--budget-ms",
                "300",
            ])
            .env("HOME", home.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::from(child_out))
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let p_started = std::time::Instant::now();
        let p_status = child.wait().unwrap();
        let p_elapsed = p_started.elapsed();
        assert!(p_status.success());
        assert!(
            p_elapsed < std::time::Duration::from_millis(900),
            "partial-pipe hook took {p_elapsed:?}"
        );
        let mut drained = Vec::new();
        p_reader.read_to_end(&mut drained).unwrap();
        let extra = &drained[prefill_len..];
        assert!(
            extra.is_empty() || serde_json::from_slice::<Value>(extra).is_ok(),
            "hook must emit whole JSON or zero bytes on a partial pipe, got {} bytes",
            extra.len()
        );
    }
}

#[test]
fn hook_e2e_session_start_emits_collected_pointers_before_soft_deadline() {
    let home = hook_home();
    let cwd = hook_cwd(&home);
    let db = home.path().join("sessions.sqlite");
    let mut conn = Connection::open(&db).unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute("UPDATE sessions SET turn_count = 0", [])
        .unwrap();
    tx.execute(
        "INSERT INTO sessions
         (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count)
         VALUES ('claude:hit-1', 'claude', 'default', ?1, 'Newest matching session', '2026-12-07T12:00:00Z', '2026-12-07T12:00:00Z', '/fixture', 20)",
        rusqlite::params![cwd],
    )
    .unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO sessions
                 (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count)
                 VALUES (?1, 'claude', 'default', ?2, 'Other repo', '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z', '/fixture', 20)",
            )
            .unwrap();
        for idx in 0..80_000i64 {
            insert
                .execute(rusqlite::params![
                    format!("claude:other-{idx:06}"),
                    format!("/nonexistent/other-repo-{idx}")
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    drop(conn);

    let payload = serde_json::json!({
        "session_id": "claude:current",
        "cwd": cwd,
        "hookEventName": "SessionStart"
    });
    let mut child = Command::new(bin())
        .args([
            "hook",
            "claude",
            "--db",
            db.to_str().unwrap(),
            "--budget-ms",
            "150",
        ])
        .env("HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    stdin.write_all(payload.to_string().as_bytes()).unwrap();
    drop(stdin);

    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let text = hook_text(&output.stdout, "claude");
    assert!(
        text.contains("claude:hit-1"),
        "already-collected pointer must be emitted before soft deadline: {text}"
    );
}
