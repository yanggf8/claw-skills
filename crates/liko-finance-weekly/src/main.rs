//! liko-finance-weekly — draft, validate and publish the weekly issue.
//!
//! Ports liko-finance-weekly/scripts/run.py. Almost all of this skill is
//! orchestration: persona-core owns the data and the validator, an agent writes
//! the prose, and this binary sequences them and reports to the scheduler.
//!
//! The sequence, unchanged:
//!
//! ```text
//! doctor → prepare issue → already published? stop
//!        → fetch this week's headlines (headlines.rs)
//!        → load context → vetoed by an earlier review? report failed, stop
//!        → draft → no headlines and "no signal"? mark skipped, report failed
//!        → reviewer configured? review (see review.rs)
//!             unfixable → mark skipped with the veto marker, report failed
//!             call failed / reply unusable → go on with the draft, warn
//!        → validate
//!        → failed? one repair pass → added a citation? treat as failed
//!                                    → validate again
//!        → still failed? mark skipped, report failed
//!        → passed? update-body → set title_hint → publish
//! ```
//!
//! The draft → validate part lives in `pipeline.rs` behind a seam, so it is
//! tested offline; this file supplies the live steps and does the writes.
//!
//! The headline comes from the first draft, softened by the reviewer when one
//! ran (see `review::check`); the repair pass rewrites the body, not the title. A missing or malformed headline is logged and the issue
//! ships without one (persona-core then titles it "<stream title> <date>").
//!
//! One repair pass, not a loop: a validator that rejects the same body twice is
//! reporting something the model cannot fix by trying harder.

use std::io::Write;
use std::time::Duration;

use claw_core::marker::SkillStatus;
use claw_core::outcome::{finish, Finish};
use liko_finance_weekly::config::{load_models, ModelChoice};
use liko_finance_weekly::headlines;
use liko_finance_weekly::issues::{already_done, issue_url, status_of};
use liko_finance_weekly::pipeline::{prepare, Prepared, Steps};
use liko_finance_weekly::proc::{agent, log, reviewer_agent, run, run_ok, writer_agent};
use liko_finance_weekly::review::veto_summary;
use liko_finance_weekly::schedule::next_sunday_taipei;

const STREAM: &str = "weekly-intl-wealth-signals";
const PERSONA: &str = "liko-finance";
const SKILL: &str = "liko-finance-weekly";
const SOURCE_DOC: &str = "docs/superpowers/specs/2026-04-29-liko-finance-weekly-design/sources.md";

struct Args {
    dry_run: bool,
    check: bool,
    agent_timeout: u64,
    /// Base of the public site the issue is read on, e.g.
    /// `https://wealth.ahexagram.com`. Required for a live run.
    site_url: Option<String>,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        dry_run: false,
        check: false,
        agent_timeout: 900,
        site_url: None,
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--dry-run" => {
                a.dry_run = true;
                i += 1;
            }
            "--check" => {
                a.check = true;
                i += 1;
            }
            "--agent-timeout" => {
                a.agent_timeout = argv
                    .get(i + 1)
                    .ok_or("--agent-timeout requires a value")?
                    .parse()
                    .map_err(|_| "--agent-timeout must be a number".to_string())?;
                i += 2;
            }
            "--site-url" => {
                let v = argv.get(i + 1).ok_or("--site-url requires a value")?;
                if !v.starts_with("https://") {
                    return Err("--site-url must be an https:// URL".into());
                }
                a.site_url = Some(v.clone());
                i += 2;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

fn load_context(issue_id: &str, target_date: &str, headlines: &str) -> Result<String, String> {
    let persona = run_ok(&["persona-core", "personas", "get", PERSONA])?;
    let stream = run_ok(&["persona-core", "streams", "get", STREAM])?;

    // History is best-effort: a week should not be lost because the archive is
    // briefly unreadable. The agent is told so rather than shown a silent gap.
    let history = run_ok(&[
        "persona-core", "history", "list", "--skill", SKILL, "--stream", STREAM, "--limit", "8",
    ])
    .unwrap_or_else(|e| format!("(history unavailable: {e})"));

    let style = run_ok(&["persona-core", "style", "show", "default", "--as-prompt-block"])?;

    let source_path = format!("{}/{SOURCE_DOC}", liko_finance_weekly::proc::repo());
    let source_policy = std::fs::read_to_string(&source_path)
        .map_err(|e| format!("cannot read {source_path}: {e}"))?;

    Ok([
        format!("ISSUE_ID:\n{issue_id}"),
        format!("TARGET_DATE:\n{target_date}"),
        format!("PERSONA:\n{persona}"),
        format!("STREAM:\n{stream}"),
        format!("RECENT_HISTORY:\n{history}"),
        format!("THIS_WEEK_HEADLINES:\n{headlines}"),
        format!("WRITING_STYLE:\n{style}"),
        format!("SOURCE_POLICY_DOC:\n{source_policy}"),
    ]
    .join("\n\n"))
}

/// Write the body somewhere persona-core can read back with `@path`.
fn write_temp(prefix: &str, body: &str) -> Result<String, String> {
    let path = format!(
        "{}/{prefix}{}.md",
        std::env::temp_dir().display(),
        std::process::id()
    );
    std::fs::write(&path, body).map_err(|e| format!("cannot write {path}: {e}"))?;
    Ok(path)
}

/// `validate-body` signals pass/fail by exit code and prints the violations.
fn validate(path: &str) -> (bool, String) {
    let at = format!("@{path}");
    let o = run(&["persona-core", "streams", "issues", "validate-body", &at]);
    let report = if o.stdout.trim().is_empty() {
        o.stderr.trim().to_string()
    } else {
        o.stdout.trim().to_string()
    };
    (o.ok(), report)
}

/// The live [`Steps`]: the nullclaw agent, the configured reviewer, and
/// persona-core's validator reading the body from a temp file. The path of the
/// last body validated is kept, because a passing body is written back from it.
struct LiveSteps {
    issue_id: String,
    timeout: Duration,
    prefix: String,
    attempt: u32,
    path: Option<String>,
    /// The pinned writer model, when configured. `write` serves both the
    /// draft and the repair pass, so pinning it here pins both.
    writer: Option<ModelChoice>,
}

impl Steps for LiveSteps {
    fn issue_detail(&mut self) -> Result<String, String> {
        run_ok(&["persona-core", "streams", "issues", "get", &self.issue_id])
    }

    fn write(&mut self, prompt: &str) -> Result<String, String> {
        match &self.writer {
            Some(w) => writer_agent(prompt, self.timeout, w),
            None => agent(prompt, self.timeout),
        }
    }

    fn review(&mut self, prompt: &str, reviewer: &ModelChoice) -> Result<String, String> {
        reviewer_agent(prompt, self.timeout, reviewer)
    }

    fn validate(&mut self, body: &str) -> Result<(bool, String), String> {
        let prefix = match self.attempt {
            0 => self.prefix.clone(),
            _ => format!("{}repair-", self.prefix),
        };
        self.attempt += 1;
        let path = write_temp(&prefix, body)?;
        let result = validate(&path);
        self.path = Some(path);
        Ok(result)
    }
}

/// Record that this week's issue will not go out.
fn mark_skipped(issue_id: &str, summary: &str) -> Result<String, String> {
    run_ok(&[
        "persona-core", "streams", "issues", "update-body", issue_id,
        "--no-validation-ok",
        "--validation-summary", summary,
        "--status", "skipped",
    ])
}

fn run_skill(args: &Args) -> Result<(), String> {
    // Before any write: a live run that could not link its issue would
    // publish a Telegram summary pointing nowhere.
    if !args.dry_run && !args.check && args.site_url.is_none() {
        return Err("--site-url is required for a live run".into());
    }
    // Read before anything runs: a broken reviewer or writer setting must
    // fail the run up front, not after an issue was prepared.
    let (reviewer, writer) = load_models(&claw_core::config::resolve_config_path(None))?;
    log(&match &reviewer {
        Some(r) => format!("reviewer: {} / {}", r.provider, r.model),
        None => "reviewer: not configured".into(),
    });
    log(&match &writer {
        Some(w) => format!("writer: {} / {}", w.provider, w.model),
        None => "writer: nullclaw default".into(),
    });
    run_ok(&["persona-core", "doctor"])?;
    run_ok(&["persona-core", "streams", "issues", "--help"])?;
    if args.check {
        return Ok(());
    }

    let target_date = next_sunday_taipei(jiff::Timestamp::now());
    // `prepare --print-id` emits the bare id. target_date is the value just
    // passed in, so it is reused rather than parsed back out.
    let issue_id = run_ok(&[
        "persona-core", "streams", "issues", "prepare", STREAM,
        "--target-date", &target_date, "--print-id",
    ])?;

    let listing = run_ok(&["persona-core", "streams", "issues", "list", STREAM])?;
    let status = status_of(&listing, &issue_id);
    log(&format!(
        "issue_id={issue_id} target_date={target_date} status={status:?}"
    ));

    if already_done(status.as_deref()) {
        log("issue already published or delivered; no-op");
        return Ok(());
    }

    log("stage: load_context start");
    let headlines = headlines::block(&headlines::fetch());
    log(&match &headlines {
        Some(b) => format!("headlines: {}", b.lines().filter(|l| l.starts_with("- ")).count()),
        None => "headlines: none could be fetched".into(),
    });
    let context = load_context(
        &issue_id,
        &target_date,
        headlines.as_deref().unwrap_or(headlines::UNAVAILABLE),
    )?;

    let mut steps = LiveSteps {
        issue_id: issue_id.clone(),
        timeout: Duration::from_secs(args.agent_timeout),
        prefix: format!("liko-{target_date}-"),
        attempt: 0,
        path: None,
        writer,
    };
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let prepared = prepare(
        &mut steps,
        &context,
        status.as_deref(),
        headlines.is_some(),
        reviewer.as_ref(),
        &mut out,
        &mut err,
    )?;

    let (path, title, review) = match prepared {
        Prepared::Valid {
            body: _,
            title,
            review,
        } => (
            steps
                .path
                .clone()
                .ok_or("validated body was never written")?,
            title,
            review,
        ),
        Prepared::Invalid { report, review } => {
            log("validation failed after repair pass");
            log(&report);
            if args.dry_run {
                println!("review: {}", review.summary());
            } else {
                mark_skipped(
                    &issue_id,
                    "R1/R2/R3 validation failed after one repair pass; issue skipped",
                )?;
            }
            // The first line names the cause — the validator's first
            // violation, or a citation the repair pass brought in.
            let cause = report.lines().next().unwrap_or("").trim();
            return Err(format!("validation failed after repair pass: {cause}"));
        }
        Prepared::Rejected { problems } => {
            // The problems are already on stdout and stderr (review::announce).
            if args.dry_run {
                println!("review: unfixable ({} problems)", problems.len());
            } else {
                // The marker makes the veto stick: a retry of this run, or
                // next week's run for the same date, stops here instead of
                // redrafting (see review::VETO_MARKER).
                mark_skipped(&issue_id, &veto_summary(&problems))?;
            }
            return Err("reviewer verdict unfixable; issue not published".into());
        }
        Prepared::NoNews => {
            if !args.dry_run {
                mark_skipped(
                    &issue_id,
                    "no headlines could be fetched and the draft found no news; issue skipped",
                )?;
            }
            return Err("抓不到本週新聞（標題清單與搜尋都沒有結果），本期未發布".into());
        }
        Prepared::Vetoed { summary } => {
            let reason = format!(
                "issue {issue_id} was vetoed by an earlier review and is not redrafted; \
                 lift with `persona-core streams issues update-body {issue_id} --reset`. {summary}"
            );
            // stdout too: it is the cron output the owner is sent.
            println!("[{SKILL}] {reason}");
            if args.dry_run {
                println!("review: vetoed earlier");
            }
            return Err(reason);
        }
    };
    log(&format!("review: {}", review.summary()));

    if args.dry_run {
        println!("dry_run: yes");
        println!("issue_id: {issue_id}");
        println!("target_date: {target_date}");
        println!("body_path: {path}");
        println!("validation: passed");
        println!("review: {}", review.summary());
        println!("title: {}", title.as_deref().unwrap_or("-"));
        println!("would_update_body: yes");
        println!("would_publish: yes");
        if let Some(base) = &args.site_url {
            println!("public_url: {}", issue_url(base, STREAM, &target_date));
        }
        return Ok(());
    }

    log("stage: update-body start");
    // The review outcome rides along in the issue record, so an unreviewed
    // week stays visible in persona-core after the cron output scrolls away.
    let validation_summary = format!("R1/R2/R3 validation passed; review: {}", review.summary());
    let body_arg = format!("@{path}");
    run_ok(&[
        "persona-core", "streams", "issues", "update-body", &issue_id,
        "--body", &body_arg,
        "--validation-ok",
        "--validation-summary", &validation_summary,
        "--status", "validated",
    ])?;

    if let Some(t) = &title {
        log("stage: title start");
        run_ok(&[
            "persona-core", "streams", "issues", "update", &issue_id, "--title-hint", t,
        ])?;
    }

    let public_url = issue_url(
        args.site_url.as_deref().ok_or("--site-url is required for a live run")?,
        STREAM,
        &target_date,
    );
    log(&format!("stage: publish start ({public_url})"));
    let out = run_ok(&[
        "persona-core", "streams", "issues", "publish", &issue_id,
        "--kind", "issue", "--target", "telegram", "--public-url", &public_url,
    ])?;
    log("stage: publish done");
    println!("{out}");
    Ok(())
}

fn main() {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();

    claw_core::env::load_env(None);

    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "[ERROR: {e}]");
            std::process::exit(2);
        }
    };

    match run_skill(&args) {
        Ok(()) => std::process::exit(finish(
            Finish::Marked {
                status: SkillStatus::Ok,
                exit: 0,
            },
            &mut out,
        )),
        Err(e) => {
            log(&format!("ERROR {e}"));
            // Marked failed with exit 0, not a non-zero exit: nullclaw's
            // exit_code != 0 branch overrides marker parsing, and the marker is
            // the more precise signal. This skill publishes nothing on failure,
            // so there is no delivery to suppress.
            std::process::exit(finish(
                Finish::Marked {
                    status: SkillStatus::Failed,
                    exit: 0,
                },
                &mut out,
            ))
        }
    }
}
