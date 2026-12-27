//! Binary-level: the configured writer must reach the spawned argv.
//!
//! `LiveSteps::write` lives in `main.rs` (the binary crate), so no library
//! test can see it: pinning the writer there to always call the default
//! `agent()` would leave every other test green while the pin did nothing.
//! This runs the built binary `--dry-run` against a fake persona-core on
//! PATH and a fake nullclaw under a temp `$HOME`, and reads the argv the
//! fake nullclaw was actually spawned with. The child gets an explicit,
//! cleared environment — no real nullclaw, persona-core, network or
//! Telegram is reachable from here.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn chmod755(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn write_exe(path: &Path, script: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, script).unwrap();
    chmod755(path);
}

/// One `--dry-run` of the real binary against fakes; returns
/// (stdout, stderr, exit code, first spawned nullclaw argv as logged lines).
fn run_pinned(config_section: &str) -> (String, String, i32, Vec<String>) {
    run_writing(config_section, "第一行內文")
}

/// [`run_pinned`] with the draft's first line given.
fn run_writing(config_section: &str, first_line: &str) -> (String, String, i32, Vec<String>) {
    let root = std::env::temp_dir().join(format!(
        "liko-binary-writer-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let fakebin = root.join("fakebin");
    let repo = root.join("repo");
    let argv_log = root.join("argv.log");

    // Fake nullclaw: record argv (one `argN=value` per line, `call-end`
    // between calls), then print a draft that passes the title rules and
    // the fake validator below.
    write_exe(
        &home.join("nullclaw/zig-out/bin/nullclaw"),
        &format!(
            "#!/bin/sh\n\
             i=0\n\
             for a in \"$@\"; do printf 'arg%s=%s\\n' \"$i\" \"$a\" >> '{log}'; i=$((i + 1)); done\n\
             printf 'call-end\\n' >> '{log}'\n\
             printf 'BEGIN_ISSUE_TITLE\\n本週跨境財富管理訊號觀察\\nEND_ISSUE_TITLE\\nBEGIN_ISSUE_BODY\\n{first_line}\\n第二行內文\\nEND_ISSUE_BODY\\n'\n",
            log = argv_log.display()
        ),
    );

    // Fake persona-core: just enough of the CLI surface a --dry-run walks.
    write_exe(
        &fakebin.join("persona-core"),
        "#!/bin/sh\n\
         case \"$*\" in\n\
           *\"streams issues prepare\"*) printf 'issue-1\\n' ;;\n\
           *\"streams issues list\"*) printf 'id=issue-1 status=planned\\n' ;;\n\
           *) printf 'fake persona-core ok\\n' ;;\n\
         esac\n\
         exit 0\n",
    );

    // load_context reads the source-policy doc out of the persona-core repo.
    let doc = repo.join("docs/superpowers/specs/2026-04-29-liko-finance-weekly-design/sources.md");
    std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
    std::fs::write(&doc, "fake source policy\n").unwrap();

    std::fs::create_dir_all(root.join("tmp")).unwrap();
    let config = root.join("config.json");
    std::fs::write(
        &config,
        format!(r#"{{"skills":{{"liko_finance_weekly":{config_section}}}}}"#),
    )
    .unwrap();

    let path_env = format!("{}:/usr/bin:/bin", fakebin.display());
    let out = Command::new(env!("CARGO_BIN_EXE_liko-finance-weekly"))
        .arg("--dry-run")
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("CLAW_CONFIG", &config)
        .env("CLAW_ENV", "/dev/null")
        .env("PERSONA_CORE_REPO", &repo)
        .env("TMPDIR", root.join("tmp"))
        // Not http: every headline search fails before any connection.
        .env("LIKO_NEWS_BASE", "offline://test")
        .env("NULLCLAW_JOB_ID", "test-trace:1")
        .output()
        .expect("run liko-finance-weekly");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let code = out.status.code().unwrap_or(-1);
    let log = std::fs::read_to_string(&argv_log).unwrap_or_default();
    let first_call: Vec<String> = log
        .lines()
        .take_while(|l| *l != "call-end")
        .map(str::to_string)
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    (stdout, stderr, code, first_call)
}

fn arg_values(call: &[String]) -> Vec<String> {
    call.iter()
        .filter_map(|l| l.split_once('=').map(|(_, v)| v.to_string()))
        .collect()
}

#[test]
fn with_a_writer_configured_the_spawned_argv_carries_provider_and_model() {
    let (stdout, stderr, code, call) = run_pinned(
        r#"{"writer_provider":"pin-provider","writer_model":"pin-model"}"#,
    );
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    let args = arg_values(&call);
    assert!(args.iter().any(|a| a == "--provider"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "pin-provider"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "--model"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "pin-model"), "argv: {args:?}");
}

#[test]
fn without_a_writer_the_spawned_argv_carries_no_provider_or_model() {
    let (stdout, stderr, code, call) = run_pinned("{}");
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    let args = arg_values(&call);
    assert!(!args.iter().any(|a| a == "--provider"), "argv: {args:?}");
    assert!(!args.iter().any(|a| a == "--model"), "argv: {args:?}");
    assert!(!args.iter().any(|a| a == "pin-provider"), "argv: {args:?}");
}

#[test]
fn no_headlines_and_no_news_marks_the_run_failed_with_the_reason_last() {
    let (stdout, stderr, code, call) = run_writing("{}", "本週無顯著訊號");
    assert_eq!(code, 0, "stderr: {stderr}");
    assert!(stdout.contains("[skill-status:failed]"), "stdout: {stdout}");
    // The scheduler's alert quotes the last stderr line.
    let last = stderr.lines().last().unwrap_or_default();
    assert!(last.contains("抓不到本週新聞"), "last line: {last}");
    assert!(call.iter().any(|l| l.contains("抓取失敗")), "argv: {call:?}");
}
