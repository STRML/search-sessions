use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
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
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"gitBranch\":\"main\",\"timestamp\":\"2026-11-20T10:00:00Z\",\"message\":{\"content\":\"Why is SQLite throwing database is locked?\" }}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:05Z\",\"message\":{\"content\":[{\"type\":\"thinking\",\"thinking\":\"Check busy_timeout and WAL mode.\"},{\"type\":\"text\",\"text\":\"Enable WAL mode and set busy_timeout=5000.\"},{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{\"cmd\":\"sqlite3 app.db 'PRAGMA journal_mode=WAL;'\"}}]}}\n",
            "{\"type\":\"user\",\"sessionId\":\"sess-claude-1\",\"cwd\":\"/Users/test/myapp\",\"timestamp\":\"2026-11-20T10:00:07Z\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"SQLSTATE_NEEDLE_778899 wal enabled\"}]}}\n"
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
            "{\"timestamp\":\"2026-11-21T12:00:04Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",\"name\":\"shell\",\"input\":\"cargo bench\"}}\n",
            "{\"timestamp\":\"2026-11-21T12:00:05Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\",\"output\":\"Benchmark result: codex_tool_needle_42 throughput 480 tok/s\"}}\n",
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
            "{\"step_index\":0,\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-22T15:00:00Z\",\"content\":\"Compare Bitter Lesson SQL memory vs Mem0\"}\n",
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
    let codex_guardian_file = codex_dir.join("rollout-2026-11-21T12-05-00-codex-guardian-skip.jsonl");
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
        conn.execute("INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')", [])
            .unwrap_or_else(|e| panic!("FTS5 integrity check failed for {mode}: {e}"));

        // Boilerplate, guardian_review, advisor_mirror, and security_scan were skipped
        for skip_tok in [
            "boilerplate_never_index_me",
            "plugin_boilerplate_never_index",
            "guardian_secret_never_indexed",
            "advisor_mirror_never_index",
            "sec_scan_never_index",
        ] {
            let boiler = Command::new(bin())
                .args(["fts", "--db", db.to_str().unwrap(), "--json", skip_tok])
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
            .args([
                "fts",
                "--db",
                db.to_str().unwrap(),
                "--json",
                "LongMemEval",
            ])
            .output()
            .unwrap();
        assert!(fts_out.status.success());
        let fts_json: Value = serde_json::from_slice(&fts_out.stdout).unwrap();
        let hits = fts_json["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["session_id"], "agy:agy-conv-3");
        assert_eq!(hits[0]["title"], "Memory Benchmark Study");

        // Tool result needle search: hits in flat + weighted, excluded in prose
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
        }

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
            .args(["read", "--db", db.to_str().unwrap(), "--json", "codex-uuid-2"])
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
            .args([
                "sql",
                "--db",
                db.to_str().unwrap(),
                "DELETE FROM sessions",
            ])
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
    let agy_file = tmp
        .path()
        .join(".gemini/antigravity-cli/brain/agy-conv-3/.system_generated/logs/transcript_full.jsonl");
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
    conn.execute("INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')", [])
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
