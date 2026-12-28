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

/// Two items whose links point back at the stub, which serves a readable page.
fn feed(port: u16) -> String {
    let item = |n: u8| {
        format!("<item><title>Fake headline {n}</title><link>http://127.0.0.1:{port}/page{n}</link><source>Example</source></item>")
    };
    format!(
        r#"<?xml version="1.0"?><rss><channel><title>t</title>{}{}</channel></rss>"#,
        item(1),
        item(2)
    )
}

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

/// A local stub serving the feed for every search and a page for its links. Returns its base URL; the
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
            let _ = reader.read_line(&mut line);
            let body = if line.contains("/page") {
                format!("<p>{}</p>", "readable words ".repeat(100))
            } else {
                feed(port)
            };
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
                    body.len(),
                    body
                )
                .as_bytes(),
            );
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// One full `write` of the real binary against fakes; returns
/// (stdout, stderr, exit code, the writer's nullclaw argv as logged lines).
fn run_pinned(config_section: &str) -> (String, String, i32, Vec<String>) {
    let (stdout, stderr, code, call, ledger) =
        run_with_publish(config_section, "S1 | opinion", "exit 0");
    assert_eq!(ledger, "", "a clean publish leaves no ledger record");
    (stdout, stderr, code, call)
}

/// As `run_pinned`, with `publish` as the shell the fake persona-core runs
/// for `columns installments publish` and `ruling` as the fact checker's reply. Also returns the failure ledger's
/// text, empty when no ledger was written.
fn run_with_publish(
    config_section: &str,
    ruling: &str,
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
        "voice {persona_voice_block}\nstyle {style_block}\nhist {history_block}\ntopic {topic_block}\nWRITE\n{sources}\n",
    )
    .unwrap();
    for (name, body) in [
        ("queries", "QUERIES {{TOPIC}}"),
        ("select", "SELECT {{TOPIC}} {{ITEMS}}"),
        ("factcheck", "FACTCHECK {{SOURCES}} {{ARTICLE}}"),
        ("rewrite", "REWRITE {{PROBLEMS}} {{SOURCES}} {{ARTICLE}}"),
    ] {
        std::fs::write(prompts.join(format!("{name}.md.tmpl")), body).unwrap();
    }
    std::fs::write(
        prompts.join("checklist.md.tmpl"),
        "review this:\n{{SOURCES}}\n{{WRITER_OUTPUT}}\n",
    )
    .unwrap();

    // Fake nullclaw: record argv (one `argN=value` per line, `call-end`
    // between calls), then print the same passable text for writer and
    // reviewer alike (neither may be "too short" against the other). A review
    // call without a raised output cap is cut off, as the real one was.
    write_exe(
        &home.join("nullclaw/zig-out/bin/nullclaw"),
        &format!(
            "#!/bin/sh\n\
             i=0\n\
             for a in \"$@\"; do printf 'arg%s=%s\\n' \"$i\" \"$a\" >> '{log}'; i=$((i + 1)); done\n\
             printf 'call-end\\n' >> '{log}'\n\
             case \"$*\" in\n\
               *QUERIES*) printf 'Q: topic words\\n' ;;\n\
               *SELECT*) printf '1,2\\n' ;;\n\
               *FACTCHECK*) printf '{ruling}\\n' ;;\n\
               *'review this'*) case \"$*\" in *'--max-tokens 32000'*) printf '# {article}。\\n' ;; *) echo ResponseTruncated >&2; exit 1 ;; esac ;;\n\
               *) printf '# {article}。\\n' ;;\n\
             esac\n",
            log = argv_log.display(),
            article = "想".repeat(1300)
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
               *\"columns get\"*) printf 'slug: x\\ntags: ai, ethics\\ninstallments:\\n' ;;\n\
               *\"columns installments update-body\"*) cat \"${{6#@}}\" >&2 ;;\n\
               *\"columns installments update \"*) printf 'HINT-SET\\n' >&2 ;;\n\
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
    let writer_call: Vec<String> = log
        .split("call-end\n")
        .find(|c| c.contains("WRITE\n"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let ledger = std::fs::read_to_string(skill.join("publish-failures.jsonl")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&root);
    (stdout, stderr, code, writer_call, ledger)
}

fn arg_values(call: &[String]) -> Vec<String> {
    call.iter()
        .filter_map(|l| l.split_once('=').map(|(_, v)| v.to_string()))
        .collect()
}

const BASE: &str = r#"{"persona_slug":"ping-w","column_slug":"machine-and-cushion","checklist_provider":"check-provider","checklist_model":"check-model","writer_provider":"pin-provider","writer_model":"pin-model"}"#;

#[test]
fn with_a_writer_configured_the_spawned_argv_carries_provider_and_model() {
    let (stdout, stderr, code, call) = run_pinned(BASE);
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
fn the_stored_article_carries_its_title_and_the_column_tags_in_frontmatter() {
    let (stdout, stderr, code, _) = run_pinned(BASE);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    let title = format!("{}。", "想".repeat(1300));
    assert!(
        stderr.contains(&format!(
            "---\ntitle: \"{title}\"\npublished: true\ntags: ai, ethics\n---\n"
        )),
        "stderr: {stderr}"
    );
    assert!(!stderr.contains("\n# "), "stderr: {stderr}");
    // The hint is the plan's topic: a retry after a failed publish needs it.
    assert!(!stderr.contains("HINT-SET"), "{stderr}");
}

#[test]
fn a_run_without_a_named_writer_refuses_to_start() {
    let (_, stderr, code, call) = run_pinned(
        r#"{"persona_slug":"ping-w","checklist_provider":"check-provider","checklist_model":"check-model"}"#,
    );
    assert_eq!(code, 1);
    assert!(stderr.contains("writer_model are required"), "{stderr}");
    assert!(call.is_empty(), "{call:?}");
}

/// The wiring in `main.rs`: a failed publish is recorded beside
/// `status.json`, and the exit code, the forwarded error and the hint are
/// what they were before the ledger existed.
#[test]
fn a_failed_publish_is_recorded_and_still_exits_with_its_own_code() {
    let (stdout, stderr, code, _, ledger) = run_with_publish(
        BASE,
        "S1 | opinion",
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
        "S1 | opinion",
        "printf 'published: 42\\ntelegram-degraded=Telegram API returned HTTP 502\\n'",
    );
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
    assert_eq!(ledger.lines().count(), 1, "{ledger}");
    let r: serde_json::Value = serde_json::from_str(ledger.trim()).unwrap();
    assert_eq!(r["failure_class"], "telegram_degraded", "{r}");
    assert_eq!(r["exit"], 0, "{r}");
}

/// The point of the whole gate: a sentence nobody could settle, and the
/// article is neither stored nor sent.
#[test]
fn an_article_that_fails_the_check_twice_is_not_published() {
    let (stdout, stderr, code, _, _) = run_with_publish(
        BASE,
        "S1 | bad | wrong name",
        "printf 'publish was called\\n' >&2",
    );
    assert_eq!(code, 1, "stdout: {stdout}\nstderr: {stderr}");
    assert!(stderr.contains("ERROR: not published"), "stderr: {stderr}");
    assert!(!stdout.contains("Prepared installment"), "stdout: {stdout}");
    assert!(!stderr.contains("publish was called"), "stderr: {stderr}");
    assert!(!stdout.contains("[skill-status:ok]"), "stdout: {stdout}");
}

#[test]
fn a_run_without_a_fact_checker_refuses_to_start() {
    let (_, stderr, code, call) =
        run_pinned(r#"{"persona_slug":"ping-w","column_slug":"machine-and-cushion"}"#);
    assert_eq!(code, 1);
    assert!(stderr.contains("checklist_model are required"), "{stderr}");
    assert!(call.is_empty(), "{call:?}");
}

#[test]
fn the_writer_may_not_check_itself() {
    let section = BASE.replace("pin-", "check-");
    let (_, stderr, code, call) = run_pinned(&section);
    assert_eq!(code, 1);
    assert!(stderr.contains("must differ"), "{stderr}");
    assert!(call.is_empty(), "{call:?}");
}
