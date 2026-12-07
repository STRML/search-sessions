use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tempfile::TempDir;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_search-sessions"))
}

fn setup_empty_hook_home() -> TempDir {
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
    let file_list = home.path().join("files.txt");
    fs::write(&file_list, "").unwrap();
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
        "empty sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    home
}

fn hook_cwd(home: &TempDir) -> String {
    home.path().join("repo").to_string_lossy().into_owned()
}

fn add_session_turn(
    home: &TempDir,
    session_id: &str,
    title: &str,
    updated_at: &str,
    role: &str,
    content: &str,
) {
    let db = home.path().join("sessions.sqlite");
    let project = hook_cwd(home);
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO sessions
         (session_id, harness, profile, project_path, title, started_at, updated_at, source_path, turn_count)
         VALUES (?1, 'claude', 'default', ?2, ?3, ?4, ?4, '/fixture', 20)",
        params![session_id, project, title, updated_at],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO turns(session_id, seq, timestamp, role, content)
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM turns WHERE session_id=?1), ?2, ?3, ?4)",
        params![session_id, updated_at, role, content],
    )
    .unwrap();
    let rowid = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO turns_fts(rowid, prose, tool, thinking)
         VALUES (?1, CASE WHEN ?2 IN ('user','assistant') THEN ?3 ELSE '' END,
                    CASE WHEN ?2 IN ('tool_use','tool_result') THEN ?3 ELSE '' END,
                    CASE WHEN ?2='thinking' THEN ?3 ELSE '' END)",
        params![rowid, role, content],
    )
    .unwrap();
}

fn run_hook(home: &TempDir, harness: &str, payload: &Value) -> String {
    let db = home.path().join("sessions.sqlite");
    let out = Command::new(bin())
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
        .unwrap();
    assert!(
        out.status.success(),
        "hook failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn e2e_issue_17_recall_prefers_subject_over_40_intro_decoys() {
    let home = setup_empty_hook_home();
    let intro_terms: Vec<_> = (0..40).map(|i| format!("introterm{i:02}")).collect();
    let intro_content = intro_terms.join(" ");
    for index in 0..40 {
        add_session_turn(
            &home,
            &format!("claude:intro-{index:02}"),
            "Intro decoy session",
            "2026-11-20T10:00:00Z",
            "assistant",
            &intro_content,
        );
    }
    for index in 0..41 {
        add_session_turn(
            &home,
            &format!("claude:subject-{index:02}"),
            "SQLite WAL locks",
            "2026-11-20T10:00:00Z",
            "assistant",
            "Fixed SQLite WAL locks by tuning busy_timeout and checkpointing.",
        );
    }

    let prompt = format!(
        "how did we {} SQLite WAL locks last time",
        intro_terms.join(" ")
    );
    let stdout = run_hook(
        &home,
        "claude",
        &json!({
            "session_id": "claude:current",
            "cwd": hook_cwd(&home),
            "hookEventName": "UserPromptSubmit",
            "prompt": prompt
        }),
    );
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
fn e2e_issue_17_recall_keeps_rare_subject_near_start_of_prompt() {
    let home = setup_empty_hook_home();
    let filler_terms: Vec<_> = (0..20).map(|i| format!("fillerterm{i:02}")).collect();
    let filler_content = filler_terms.join(" ");
    for index in 0..20 {
        add_session_turn(
            &home,
            &format!("claude:filler-{index:02}"),
            "Filler session",
            "2026-11-20T10:00:00Z",
            "assistant",
            &filler_content,
        );
    }
    add_session_turn(
        &home,
        "claude:rare-subject",
        "Rare subject",
        "2026-11-20T10:00:00Z",
        "assistant",
        "Resolved quuxblorf deadlock in worker pool.",
    );

    let prompt = format!(
        "how did we fix quuxblorf when {} last time",
        filler_terms.join(" ")
    );
    let stdout = run_hook(
        &home,
        "claude",
        &json!({
            "session_id": "claude:current",
            "cwd": hook_cwd(&home),
            "hookEventName": "UserPromptSubmit",
            "prompt": prompt
        }),
    );
    let rare_pos = stdout
        .find("claude:rare-subject")
        .expect("rare subject should appear in recall output");
    if let Some(filler_pos) = stdout.find("claude:filler-") {
        assert!(
            rare_pos < filler_pos,
            "rare subject should rank before filler sessions: {stdout}"
        );
    }
}

#[test]
fn e2e_issue_20_pointer_titles_keep_ordinary_words_and_withhold_tokens() {
    let home = setup_empty_hook_home();
    let ordinary_cases = [
        (
            "claude:ord-1",
            "Fix task-runner crash",
            "2026-11-25T10:00:00Z",
        ),
        (
            "claude:ord-2",
            "ask-answer-required mod",
            "2026-11-24T10:00:00Z",
        ),
        ("claude:ord-3", "disk-usage report", "2026-11-23T10:00:00Z"),
        ("claude:ord-4", "Add risk-score", "2026-11-22T10:00:00Z"),
        ("claude:ord-5", "Basic auth setup", "2026-11-21T10:00:00Z"),
    ];
    for (id, title, ts) in ordinary_cases {
        add_session_turn(&home, id, title, ts, "user", "ordinarysessionneedle");
    }

    let ordinary_out = run_hook(
        &home,
        "claude",
        &json!({
            "session_id": "claude:current",
            "cwd": hook_cwd(&home),
            "hookEventName": "SessionStart"
        }),
    );
    for (_, title, _) in ordinary_cases {
        assert!(
            ordinary_out.contains(title),
            "ordinary title {title:?} was unexpectedly withheld: {ordinary_out}"
        );
    }
    assert!(
        !ordinary_out.contains("title withheld"),
        "ordinary titles should not be withheld: {ordinary_out}"
    );

    let token_home = setup_empty_hook_home();
    add_session_turn(
        &token_home,
        "claude:ord-6",
        "token budget for hook",
        "2026-11-25T10:00:00Z",
        "user",
        "ordinarytokenbudget",
    );
    let token_out = run_hook(
        &token_home,
        "claude",
        &json!({
            "session_id": "claude:current",
            "cwd": hook_cwd(&token_home),
            "hookEventName": "SessionStart"
        }),
    );
    assert!(
        token_out.contains("token budget for hook"),
        "ordinary title with 'token budget' was withheld: {token_out}"
    );
    assert!(!token_out.contains("title withheld"), "{token_out}");

    let secret_home = setup_empty_hook_home();
    let short_basic = ["Basic ", "dT", "pw"].concat();
    let secret_tokens = [
        ["glpat-", "abcdefghij1234567890"].concat(),
        ["npm_", "abcdefghijklmnop1234"].concat(),
        ["hf_", "abcdefghij1234567890"].concat(),
        ["shpat_", "abcdefghij1234567890"].concat(),
        short_basic,
    ];
    for (idx, token) in secret_tokens.iter().enumerate() {
        add_session_turn(
            &secret_home,
            &format!("claude:sec-{idx}"),
            &format!("Use {token} in env"),
            &format!("2026-11-2{idx}T10:00:00Z"),
            "user",
            "secret",
        );
    }
    let secret_out = run_hook(
        &secret_home,
        "claude",
        &json!({
            "session_id": "claude:current",
            "cwd": hook_cwd(&secret_home),
            "hookEventName": "SessionStart"
        }),
    );
    assert!(
        secret_out.contains("title withheld"),
        "secret titles should be withheld: {secret_out}"
    );
    for token in &secret_tokens {
        assert!(
            !secret_out.contains(token),
            "secret token {token} leaked: {secret_out}"
        );
    }
    let withheld_count = secret_out.matches("title withheld").count();
    assert_eq!(
        withheld_count,
        secret_tokens.len(),
        "every secret fixture (including short Basic auth) must be withheld: {secret_out}"
    );
}
