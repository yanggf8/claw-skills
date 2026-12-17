//! Binary-level: the configured writer must reach the spawned argv.
//!
//! The `write_fn` selection lives in `main.rs` (the binary crate), so no
//! library test can see it: wiring it to always run the default model would
//! leave every other test green while the pin did nothing. This runs the
//! built binary against a fake persona-core on PATH, a fake nullclaw under
//! a temp `$HOME`, and a local RSS stub (`MINDFULNESS_RSS_BASE`), then reads
//! the argv the fake nullclaw was actually spawned with. The child gets an
//! explicit, cleared environment — no real nullclaw, persona-core, network
//! or Telegram is reachable from here.

use std::io::{BufRead, BufReader, Write as _};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

const FEED: &str = r#"<?xml version="1.0"?><rss><channel><title>t</title><item><title>Fake headline</title><link>https://example.com/1</link><source>Example</source></item></channel></rss>"#;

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

/// A local stub serving `FEED` for every search. Returns its base URL; the
/// listener thread serves until the process ends (each test binds its own
/// ephemeral port, so nothing leaks between tests).
fn serve_feed() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind rss stub");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line == "\r\n" => break,
                    Ok(_) => {}
                }
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    FEED.len(),
                    FEED
                )
                .as_bytes(),
            );
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// One full `write` of the real binary against fakes; returns
/// (stdout, stderr, exit code, first spawned nullclaw argv as logged lines).
fn run_pinned(config_section: &str) -> (String, String, i32, Vec<String>) {
    let (stdout, stderr, code, call, ledger) = run_with_publish(config_section, "exit 0");
    assert_eq!(ledger, "", "a clean publish leaves no ledger record");
    (stdout, stderr, code, call)
}

/// As `run_pinned`, with `publish` as the shell the fake persona-core runs
/// for `columns installments publish`. Also returns the failure ledger's
/// text, empty when no ledger was written.
fn run_with_publish(
    config_section: &str,
    publish: &str,
) -> (String, String, i32, Vec<String>, String) {
    let root = std::env::temp_dir().join(format!(
        "mindfulness-binary-writer-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let fakebin = root.join("fakebin");
    let skill = root.join("skill");
    let argv_log = root.join("argv.log");

    // The binary resolves prompts/ relative to <skill>/bin/<name>, so run a
    // copy of the built binary from a fake skill layout.
    let bin_dir = skill.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let copied = bin_dir.join("mindfulness-spirit");
    std::fs::copy(env!("CARGO_BIN_EXE_mindfulness-spirit"), &copied).unwrap();
    chmod755(&copied);
    let prompts = skill.join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        prompts.join("writer.md.tmpl"),
        "voice {persona_voice_block}\nstyle {style_block}\nsig {signature_block}\nhist {history_block}\ntopic {topic_block}\nitems\n{prompt_items}\n",
    )
    .unwrap();
    std::fs::write(
        prompts.join("checklist.md.tmpl"),
        "review this:\n{{WRITER_OUTPUT}}\n",
    )
    .unwrap();

    // Fake nullclaw: record argv (one `argN=value` per line, `call-end`
    // between calls), then print the same passable text for writer and
    // reviewer alike (neither may be "too short" against the other).
    write_exe(
        &home.join("nullclaw/zig-out/bin/nullclaw"),
        &format!(
            "#!/bin/sh\n\
             i=0\n\
             for a in \"$@\"; do printf 'arg%s=%s\\n' \"$i\" \"$a\" >> '{log}'; i=$((i + 1)); done\n\
             printf 'call-end\\n' >> '{log}'\n\
             printf '這是假文章內容，長度足夠通過審查。\\n第二行假文章內容。\\n'\n",
            log = argv_log.display()
        ),
    );

    // Fake persona-core: prompt blocks, then prepare/update-body/publish.
    write_exe(
        &fakebin.join("persona-core"),
        &format!(
            "#!/bin/sh\n\
             case \"$*\" in\n\
               *\"columns installments prepare\"*) printf '42\\n' ;;\n\
               *\"columns installments publish\"*) {publish} ;;\n\
               *) printf 'fake persona-core block\\n' ;;\n\
             esac\n\
             exit 0\n"
        ),
    );

    let nullclaw_cfg = home.join(".nullclaw/config.json");
    std::fs::create_dir_all(nullclaw_cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &nullclaw_cfg,
        format!(r#"{{"skills":{{"mindfulness_spirit":{config_section}}}}}"#),
    )
    .unwrap();
    std::fs::create_dir_all(root.join("tmp")).unwrap();

    let path_env = format!("{}:/usr/bin:/bin", fakebin.display());
    let out = Command::new(&copied)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("CLAW_ENV", "/dev/null")
        .env("TMPDIR", root.join("tmp"))
        .env("MINDFULNESS_RSS_BASE", serve_feed())
        .env("NULLCLAW_JOB_ID", "test-trace:1")
        .output()
        .expect("run mindfulness-spirit");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let code = out.status.code().unwrap_or(-1);
    let log = std::fs::read_to_string(&argv_log).unwrap_or_default();
    let first_call: Vec<String> = log
        .lines()
        .take_while(|l| *l != "call-end")
        .map(str::to_string)
        .collect();
    let ledger = std::fs::read_to_string(skill.join("publish-failures.jsonl")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&root);
    (stdout, stderr, code, first_call, ledger)
}

fn arg_values(call: &[String]) -> Vec<String> {
    call.iter()
        .filter_map(|l| l.split_once('=').map(|(_, v)| v.to_string()))
        .collect()
}

const BASE: &str = r#"{"persona_slug":"ping-w","column_slug":"machine-and-cushion"}"#;

#[test]
fn with_a_writer_configured_the_spawned_argv_carries_provider_and_model() {
    let section = BASE.replace(
        "}",
        r#","writer_provider":"pin-provider","writer_model":"pin-model"}"#,
    );
    let (stdout, stderr, code, call) = run_pinned(&section);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    assert!(
        stdout.contains("Writer: pin-provider/pin-model"),
        "stdout: {stdout}"
    );
    let args = arg_values(&call);
    assert!(args.iter().any(|a| a == "--isolated"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "--provider"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "pin-provider"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "--model"), "argv: {args:?}");
    assert!(args.iter().any(|a| a == "pin-model"), "argv: {args:?}");
}

#[test]
fn without_a_writer_the_spawned_argv_carries_no_provider_or_model() {
    let (stdout, stderr, code, call) = run_pinned(BASE);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    assert!(stdout.contains("Writer: default model"), "stdout: {stdout}");
    let args = arg_values(&call);
    assert!(args.iter().any(|a| a == "--isolated"), "argv: {args:?}");
    assert!(!args.iter().any(|a| a == "--provider"), "argv: {args:?}");
    assert!(!args.iter().any(|a| a == "--model"), "argv: {args:?}");
    assert!(!args.iter().any(|a| a == "pin-provider"), "argv: {args:?}");
}

/// The wiring in `main.rs`: a failed publish is recorded beside
/// `status.json`, and the exit code, the forwarded error and the hint are
/// what they were before the ledger existed.
#[test]
fn a_failed_publish_is_recorded_and_still_exits_with_its_own_code() {
    let (stdout, stderr, code, _, ledger) = run_with_publish(
        BASE,
        "printf 'persona-core: transient: dev.to API returned HTTP 503\\n' >&2; exit 75",
    );
    assert_eq!(code, 75, "stdout: {stdout}\nstderr: {stderr}");
    assert!(
        stderr.contains("persona-core: transient: dev.to API returned HTTP 503"),
        "stderr: {stderr}"
    );
    assert!(
        stderr.contains("HINT: transient dependency failure"),
        "stderr: {stderr}"
    );
    assert_eq!(ledger.lines().count(), 1, "{ledger}");
    let r: serde_json::Value = serde_json::from_str(ledger.trim()).unwrap();
    assert_eq!(
        r["operation_id"],
        "columns:machine-and-cushion:installment:42"
    );
    assert_eq!(r["exit"], 75, "{r}");
    assert_eq!(r["http_status"], 503, "{r}");
    assert_eq!(r["stage"], "devto", "{r}");
    assert_eq!(r["attempt_no"], 1, "{r}");
}

#[test]
fn a_telegram_degraded_publish_is_recorded_and_still_succeeds() {
    let (stdout, stderr, code, _, ledger) = run_with_publish(
        BASE,
        "printf 'published: 42\\ntelegram-degraded=Telegram API returned HTTP 502\\n'",
    );
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    assert_eq!(ledger.lines().count(), 1, "{ledger}");
    let r: serde_json::Value = serde_json::from_str(ledger.trim()).unwrap();
    assert_eq!(r["failure_class"], "telegram_degraded", "{r}");
    assert_eq!(r["exit"], 0, "{r}");
}
