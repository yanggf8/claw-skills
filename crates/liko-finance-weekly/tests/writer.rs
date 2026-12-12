//! The pinned writer model: config pair rules and the agent argv.
//!
//! The draft and the repair pass go through `Steps::write`, so pinning the
//! writer pins both. What is pinned here is the argv that pin produces — it
//! must differ from the unpinned call (`agent -m <prompt>`) only by
//! `--provider`/`--model`: no `--isolated`, no `--no-tools`, because this
//! writer may rely on tools and memory. The reviewer argv is unchanged.

use liko_finance_weekly::config::{models_from, writer_from, ModelChoice};
use liko_finance_weekly::proc::{failure_text, reviewer_args, writer_agent, writer_args};
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;

fn cfg(section: serde_json::Value) -> serde_json::Value {
    json!({ "skills": { "liko_finance_weekly": section } })
}

fn choice() -> ModelChoice {
    ModelChoice {
        provider: "minimax".into(),
        model: "MiniMax-M3".into(),
    }
}

// ── config: the writer pair ──────────────────────────────────────────────────

#[test]
fn both_writer_keys_set_name_the_writer() {
    let got = writer_from(&cfg(json!({
        "writer_provider": " minimax ", "writer_model": "MiniMax-M3"
    })));
    assert_eq!(got, Ok(Some(choice())));
}

#[test]
fn neither_writer_key_set_means_the_default_writer() {
    assert_eq!(writer_from(&json!({})), Ok(None));
    assert_eq!(
        writer_from(&cfg(
            json!({ "writer_provider": null, "writer_model": "  " })
        )),
        Ok(None)
    );
    assert_eq!(writer_from(&cfg(json!({}))), Ok(None));
}

#[test]
fn a_non_string_writer_key_is_an_error_naming_the_key() {
    let e = writer_from(&cfg(json!({
        "writer_provider": "minimax", "writer_model": 4
    })))
    .unwrap_err();
    assert!(e.contains("writer_model must be a string"), "{e}");
    let e = writer_from(&cfg(json!({
        "writer_provider": true, "writer_model": "MiniMax-M3"
    })))
    .unwrap_err();
    assert!(e.contains("writer_provider must be a string"), "{e}");
}

#[test]
fn half_a_writer_pair_is_an_error_naming_both_keys() {
    for section in [
        json!({ "writer_provider": "minimax" }),
        json!({ "writer_model": "MiniMax-M3" }),
    ] {
        let e = writer_from(&cfg(section)).unwrap_err();
        assert!(e.contains("writer_provider"), "{e}");
        assert!(e.contains("writer_model"), "{e}");
        assert!(e.contains("must be set together"), "{e}");
    }
}

#[test]
fn models_from_reads_reviewer_and_writer_together() {
    let got = models_from(&cfg(json!({
        "checklist_provider": "anthropic", "checklist_model": "claude-x",
        "writer_provider": "minimax", "writer_model": "MiniMax-M3"
    })));
    assert_eq!(
        got,
        Ok((
            Some(ModelChoice {
                provider: "anthropic".into(),
                model: "claude-x".into()
            }),
            Some(choice())
        ))
    );
    // A bad writer pair fails the combined read even when the reviewer is
    // fine: the point of reading both at start-up is to fail before prepare.
    let e = models_from(&cfg(json!({
        "checklist_provider": "anthropic", "checklist_model": "claude-x",
        "writer_provider": "minimax"
    })))
    .unwrap_err();
    assert!(e.contains("writer_model"), "{e}");
}

// ── argv ─────────────────────────────────────────────────────────────────────

#[test]
fn the_pinned_writer_argv_adds_only_provider_and_model() {
    assert_eq!(
        writer_args("P", &choice()),
        [
            "agent",
            "--provider",
            "minimax",
            "--model",
            "MiniMax-M3",
            "-m",
            "P"
        ]
    );
    let argv = writer_args("P", &choice());
    assert!(!argv.iter().any(|a| a == "--isolated"), "{argv:?}");
    assert!(!argv.iter().any(|a| a == "--no-tools"), "{argv:?}");
}

// ── pinned-call error text ───────────────────────────────────────────────────

#[test]
fn failure_text_drops_info_lines_and_keeps_the_trailing_error() {
    // A real nullclaw failure: more than 300 chars of `info(...)` lines come
    // first, so taking the first 300 chars of stderr lost the cause entirely.
    let stderr = "\
nullclaw: fallbacks disabled (--no-fallback)
info(memory): memory plan resolved: backend=sqlite retrieval=hybrid vector=none rollout=off hygiene=true snapshot=false cache=false semantic_cache=false summarizer=false sources=1
info(mcp): MCP server 'playwright': 21 tools registered
info(agent): system prompt rebuild session=0x0 timezone=UTC
nullclaw: provider error: anthropic: invalid params, unknown model 'no-such-model' (2013)
error: ApiError
";
    let text = failure_text(stderr);
    assert!(!text.contains('\n'), "{text}");
    assert!(!text.contains("info("), "{text}");
    assert!(text.chars().count() <= 300, "{text}");
    assert!(
        text.contains("unknown model 'no-such-model' (2013)"),
        "{text}"
    );
    assert!(text.ends_with("error: ApiError"), "{text}");
}

#[test]
fn failure_text_keeps_the_last_300_chars() {
    // Multi-byte on purpose: the cut is by chars, and it is the tail that is
    // kept — the head here would be the part that got lost before.
    let stderr = format!("info(x)\n{}尾巴", "頭".repeat(400));
    let text = failure_text(&stderr);
    assert_eq!(text.chars().count(), 300, "{text}");
    assert!(text.ends_with("頭尾巴"), "{text}");
    assert!(!text.contains("info("), "{text}");
}

// ── the pinned call itself: non-zero exit and empty reply are errors ─────────
//
// `HOME` is process-global and `agent_binary_path()` reads it on every call,
// so these cases run sequentially inside one test under a lock, each with its
// own fake nullclaw at `$HOME/nullclaw/zig-out/bin/nullclaw`. Every other
// test in this binary is pure and never reads `HOME`.

static HOME_LOCK: Mutex<()> = Mutex::new(());

fn install_fake_nullclaw(home: &std::path::Path, script: &str) {
    let bin = home.join("nullclaw/zig-out/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join("nullclaw");
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_nonzero_exit_or_an_empty_reply_from_the_pinned_writer_is_an_error() {
    let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = std::env::temp_dir().join(format!("liko-writer-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let saved_home = std::env::var_os("HOME");
    std::env::set_var("HOME", &home);

    // A partial draft on stdout must not rescue a non-zero exit: the reply
    // was cut off mid-thought, and publishing it would ship half an issue.
    install_fake_nullclaw(
        &home,
        "#!/bin/sh\nprintf 'BEGIN_ISSUE_BODY\\n半截草稿不能當成稿\\n'\nprintf 'error: ApiError\\n' >&2\nexit 1\n",
    );
    let e = writer_agent("P", Duration::from_secs(10), &choice()).unwrap_err();
    assert!(e.contains("exit code 1"), "{e}");
    assert!(e.contains("error: ApiError"), "{e}");

    // Exit 0 with nothing to show is the same failure, named as such.
    install_fake_nullclaw(&home, "#!/bin/sh\nexit 0\n");
    let e = writer_agent("P", Duration::from_secs(10), &choice()).unwrap_err();
    assert!(e.contains("writer returned nothing"), "{e}");

    // And the fake itself works: exit 0 with a reply is the reply.
    install_fake_nullclaw(
        &home,
        "#!/bin/sh\nprintf '完整的草稿內容\\n'\nexit 0\n",
    );
    let got = writer_agent("P", Duration::from_secs(10), &choice()).unwrap();
    assert!(got.contains("完整的草稿內容"), "{got}");

    match saved_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_reviewer_argv_is_unchanged() {
    assert_eq!(
        reviewer_args("P", &choice()),
        [
            "agent",
            "--isolated",
            "--provider",
            "minimax",
            "--model",
            "MiniMax-M3",
            "-m",
            "P"
        ]
    );
}
