//! mindfulness-spirit — the weekly 身心靈 × AI column.
//!
//! Ports `mindfulness-spirit/scripts/run.py`. The skill itself is thin: it
//! gathers the week's material, renders two prompts from blocks persona-core
//! owns, runs the writer and the checklist, and hands the result back to
//! persona-core to store and publish.
//!
//! One thing the Python did not do: emit the scheduler markers. Its cron is on
//! `verification_mode = skill_contract`, which reads two literal stdout lines,
//! so even a run that published perfectly was recorded as `content_invalid`.
//! Everything this binary prints before the markers is diagnostic — the
//! article goes out through persona-core, never through stdout — so the
//! markers are safe to emit here.

use std::io::Write;
use std::path::PathBuf;

use claw_core::delivery::{deliver, DeliverOptions, DeliveryOutcome};
use claw_core::env::load_env;
use claw_core::marker::SkillStatus;
use claw_core::outcome::{finish, Finish};

use mindfulness_spirit::agent;
use mindfulness_spirit::cli::{self, Command, USAGE};
use mindfulness_spirit::config::{self, Settings, HISTORY_LIMIT, SKILL_NAME};
use mindfulness_spirit::fulltext;
use mindfulness_spirit::ledger::{self, PublishOutcome};
use mindfulness_spirit::material;
use mindfulness_spirit::personacore::{self, exit as pc_exit, CallFailed};
use mindfulness_spirit::pipeline::{self, factcheck, Draft};
use mindfulness_spirit::prompt;
use mindfulness_spirit::verify;

/// One agent pass (writer or reviewer) as a boxed closure.
type AgentFn = dyn Fn(&str) -> agent::Output;

/// Where `prompts/` lives, relative to the published binary at
/// `<skill>/bin/<name>`.
fn skill_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(|b| b.parent()).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main() {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();

    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = match cli::parse_args(&argv) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "[ERROR: {e}]\n{USAGE}");
            std::process::exit(2);
        }
    };

    load_env(None);
    std::process::exit(run(command, &mut out, &mut err));
}

fn run(command: Command, out: &mut impl Write, err: &mut impl Write) -> i32 {
    let settings = match config::load_settings(err) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(err, "ERROR: {e}");
            return finish(Finish::Unmarked { exit: 1 }, out);
        }
    };

    let code = match command {
        Command::FixSignature { devto_id, dry_run } => {
            fix_signature(&settings, devto_id, dry_run, out, err)
        }
        Command::Write {
            dry_run,
            draft_only,
        } => write(&settings, dry_run, draft_only, out, err),
        Command::Check { article, sources } => check(&settings, &article, &sources, out, err),
    };

    // A non-zero exit wins over every marker in nullclaw's classification, so
    // a failed run says nothing and lets the exit code speak.
    if code != 0 {
        return finish(Finish::Unmarked { exit: code }, out);
    }
    finish(
        Finish::Marked {
            status: SkillStatus::Ok,
            exit: 0,
        },
        out,
    )
}

fn report(e: &CallFailed, err: &mut impl Write) -> i32 {
    let _ = writeln!(err, "ERROR: {e}");
    if e.code == pc_exit::NOT_FOUND {
        // The season ran out. Six weeks of Friday failures once looked like a
        // broken skill because nothing said this.
        let _ = writeln!(
            err,
            "HINT: no planned installment left — the column's season is finished. \
             Add the next one with `persona-core columns installments add`, or point \
             skills.mindfulness_spirit.column_slug at a new column."
        );
    }
    if e.code == pc_exit::TRANSIENT {
        let _ = writeln!(
            err,
            "HINT: transient dependency failure. A write that exits 75 may have \
             partly applied — check the installment before re-running."
        );
    }
    e.code
}

/// The gate a scheduled run applies, on a finished article. Exit 1 when
/// anything is left unsettled; the marker line stays silent then.
fn check(
    settings: &Settings,
    article: &str,
    sources: &str,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let result = std::fs::read_to_string(article)
        .map_err(|e| format!("cannot read {article}: {e}"))
        .and_then(|a| Ok((a, fulltext::load(std::path::Path::new(sources))?)))
        .and_then(|(a, s)| {
            let tmpl = std::fs::read_to_string(
                prompt::prompts_dir(&skill_dir()).join("factcheck.md.tmpl"),
            )
            .map_err(|e| format!("cannot read factcheck template: {e}"))?;
            let checker = settings
                .reviewer
                .clone()
                .ok_or("check needs checklist_provider and checklist_model")?;
            factcheck(&tmpl, &a, &s, &pipeline::run_checker_on(checker)).map(|(p, _)| p)
        });
    match result {
        Err(e) => {
            let _ = writeln!(err, "ERROR: {e}");
            1
        }
        Ok(p) if p.is_empty() => {
            let _ = writeln!(out, "factcheck: passed");
            0
        }
        Ok(p) => {
            let _ = writeln!(out, "factcheck: {} problem(s)\n{}", p.len(), verify::list(&p));
            1
        }
    }
}

fn fix_signature(
    settings: &Settings,
    devto_id: i64,
    dry_run: bool,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let id = devto_id.to_string();
    let mut args = vec![
        "columns",
        "installments",
        "repair-signature",
        &id,
        "--persona",
        &settings.persona_slug,
    ];
    if dry_run {
        args.push("--dry-run");
    }
    match personacore::call(&args, true, out, err) {
        Ok(_) => 0,
        Err(e) => report(&e, err),
    }
}

/// Fewer readable reports than this is not enough to write from.
const MIN_SOURCES: usize = 2;

/// Why a run stopped before there was an article to store.
enum Stop {
    /// Already reported; exit with this code.
    Exit(i32),
    /// No article passed. The supervisor is told, nothing is stored.
    Held(String),
}

fn template(name: &str, err: &mut impl Write) -> Result<String, Stop> {
    std::fs::read_to_string(prompt::prompts_dir(&skill_dir()).join(name)).map_err(|e| {
        let _ = writeln!(err, "ERROR: cannot read {name}: {e}");
        Stop::Exit(1)
    })
}

/// Tell the supervisor that this run published nothing. Best effort: the
/// non-zero exit is what the scheduler records.
fn notify(settings: &Settings, reason: &str, out: &mut impl Write, err: &mut impl Write) {
    let (Some(chat), Some(account)) = (&settings.notify_chat_id, &settings.notify_account) else {
        let _ = writeln!(
            err,
            "WARNING: skills.mindfulness_spirit.notify_chat_id / notify_account not set; nobody was told"
        );
        return;
    };
    let clipped: String = reason.chars().take(1500).collect();
    let text = format!(
        "正念專欄（{}）這一次沒有順利發布。排程可能會自動再跑一次，成功的話會照常收到文章。\n\n{clipped}",
        settings.column_slug
    );
    let opts = DeliverOptions {
        account: account.clone(),
        fail_on_delivery_error: false,
        // The reason quotes model text; Markdown would choke on it.
        parse_mode: None,
        ..Default::default()
    };
    if deliver(Some(chat), &text, &opts, out, err) != DeliveryOutcome::Sent {
        let _ = writeln!(err, "WARNING: the supervisor could not be told");
    }
}

fn write(
    settings: &Settings,
    dry_run: bool,
    draft_only: bool,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let quiet = dry_run || draft_only;
    match compose(settings, dry_run, out, err) {
        Err(Stop::Exit(code)) => {
            if code != 0 && !quiet {
                notify(settings, &format!("程式在文章完成前停止（代碼 {code}），原因在排程紀錄裡。"), out, err);
            }
            code
        }
        Err(Stop::Held(reason)) => {
            if !quiet {
                notify(settings, &reason, out, err);
            }
            let first = reason.lines().next().unwrap_or_default();
            let _ = writeln!(err, "ERROR: not published: {first}");
            1
        }
        Ok((body, material)) if draft_only => {
            let _ = writeln!(out, "[Draft-only] Checked article: {}", body.display());
            let _ = writeln!(out, "[Draft-only] Material: {}", material.display());
            0
        }
        Ok((body, material)) => {
            let code = store_and_publish(settings, &body, &material, out, err);
            if code != 0 {
                let why = format!(
                    "文章通過查核，但存檔或發布時出錯（代碼 {code}）。可能已經發出一部分，重發前請先看 dev.to 和 Telegram。"
                );
                notify(settings, &why, out, err);
            }
            code
        }
    }
}

/// Everything up to a checked, signed article on disk: `(body, material)`.
fn compose(
    settings: &Settings,
    dry_run: bool,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<(PathBuf, PathBuf), Stop> {
    let writer_tmpl = template("writer.md.tmpl", err)?;
    let checklist_tmpl = template("checklist.md.tmpl", err)?;
    let queries_tmpl = template("queries.md.tmpl", err)?;
    let select_tmpl = template("select.md.tmpl", err)?;
    let factcheck_tmpl = template("factcheck.md.tmpl", err)?;
    let rewrite_tmpl = template("rewrite.md.tmpl", err)?;

    // The model that checks must not be the one that wrote, so there is no
    // default to fall back to.
    let Some(checker_choice) = settings.reviewer.clone() else {
        let _ = writeln!(
            err,
            "ERROR: skills.mindfulness_spirit.checklist_provider and checklist_model are required: they name the fact checker"
        );
        return Err(Stop::Exit(1));
    };
    let Some(writer_choice) = settings.writer.clone() else {
        let _ = writeln!(
            err,
            "ERROR: skills.mindfulness_spirit.writer_provider and writer_model are required: an unnamed writer could be the fact checker itself"
        );
        return Err(Stop::Exit(1));
    };
    if writer_choice == checker_choice {
        let _ = writeln!(
            err,
            "ERROR: the fact checker (checklist_model) must differ from writer_model"
        );
        return Err(Stop::Exit(1));
    }
    let checker = pipeline::run_checker_on(checker_choice.clone());

    let blocks = personacore::blocks(
        &settings.persona_slug,
        SKILL_NAME,
        &settings.column_slug,
        HISTORY_LIMIT,
        out,
        err,
    )
    .map_err(|e| Stop::Exit(report(&e, err)))?;

    // `MINDFULNESS_RSS_BASE` points the searches at a stub host instead of
    // Google News; unset (production) the base is `None` and nothing changes.
    // It exists so the binary-level writer tests can run offline.
    let rss_base = std::env::var("MINDFULNESS_RSS_BASE")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let work = scratch_dir().map_err(|e| {
        let _ = writeln!(err, "ERROR: cannot create work directory: {e}");
        Stop::Exit(1)
    })?;
    let _ = writeln!(out, "Work directory: {}", work.display());
    let record = |name: &str, body: &str| -> Result<(), String> {
        std::fs::write(work.join(name), body).map_err(|e| e.to_string())
    };
    let ask = |what: &str, prompt: Result<String, String>| -> Result<String, Stop> {
        let reply = checker(&prompt.map_err(|e| Stop::Held(format!("{what}: {e}")))?);
        let _ = record(&format!("{what}.txt"), &reply.stdout);
        if reply.code != 0 {
            return Err(Stop::Held(format!("{what} failed: {}", reply.failure_reason())));
        }
        Ok(reply.stdout)
    };

    // Dry-run calls no model, so it reads the standing searches in feed order.
    let topic_queries = if dry_run {
        Vec::new()
    } else {
        material::parse_queries(&ask(
            "queries",
            prompt::splice(&queries_tmpl, &[("TOPIC", &blocks.topic)]),
        )?)
    };
    for q in &topic_queries {
        let _ = writeln!(out, "Topic search: {q}");
    }
    let items = material::collect(&topic_queries, rss_base.as_deref(), err);
    let _ = writeln!(out, "RSS items: {}", items.len());
    if items.is_empty() {
        let _ = writeln!(err, "ERROR: No RSS results found.");
        return Err(Stop::Held("搜尋不到任何新聞".into()));
    }
    let picked = if dry_run {
        items
    } else {
        let reply = ask(
            "select",
            prompt::splice(
                &select_tmpl,
                &[
                    ("TOPIC", &blocks.topic),
                    ("ITEMS", &material::prompt_items(&items)),
                ],
            ),
        )?;
        material::parse_selection(&reply, &items)
    };
    let sources = fulltext::read_all(&picked, err);
    for s in &sources {
        let _ = writeln!(
            out,
            "Source #{}: {} ({} chars) {}",
            s.item.id,
            s.item.source,
            s.text.chars().count(),
            s.item.url
        );
    }
    if let Err(e) = fulltext::save(&work.join("sources"), &sources) {
        let _ = writeln!(err, "ERROR: cannot save sources: {e}");
        return Err(Stop::Exit(1));
    }
    if sources.len() < MIN_SOURCES {
        return Err(Stop::Held(format!(
            "挑出 {} 則報導，只有 {} 則讀得到全文",
            picked.len(),
            sources.len()
        )));
    }
    let cited: Vec<material::Item> = sources.iter().map(|s| s.item.clone()).collect();

    let mut values = std::collections::BTreeMap::new();
    values.insert("persona_voice_block", blocks.persona_voice);
    values.insert("style_block", blocks.style);
    values.insert("history_block", blocks.history);
    values.insert("topic_block", blocks.topic);
    values.insert("sources", fulltext::prompt_block(&sources));
    let writer_prompt = prompt::render(&writer_tmpl, &values).map_err(|e| {
        let _ = writeln!(err, "ERROR: {e}");
        Stop::Exit(1)
    })?;

    let material_path = work.join("material.tsv");
    for (path, body) in [
        (&work.join("writer.md"), &writer_prompt),
        (&material_path, &material::material_text(&cited)),
    ] {
        if let Err(e) = std::fs::write(path, body) {
            let _ = writeln!(err, "ERROR: cannot write {}: {e}", path.display());
            return Err(Stop::Exit(1));
        }
    }
    let _ = writeln!(out, "Persona: {}", settings.persona_slug);
    let _ = writeln!(out, "Column: {}", settings.column_slug);
    let _ = writeln!(
        out,
        "Legacy publish config: {}; main_image_url: {}",
        settings.publish,
        settings.main_image_url.as_deref().unwrap_or("(none)")
    );
    if dry_run {
        let _ = writeln!(
            out,
            "[Dry-run] Skip agent, prepare, update-body, and publish."
        );
        return Err(Stop::Exit(0));
    }

    // Behind the reviewer stands the writer's model, for the editing pass only
    // (see `pipeline::reviewer_chain`).
    let writer_name = format!("{}/{}", writer_choice.provider, writer_choice.model);
    let _ = writeln!(out, "Writer: {writer_name}");
    let _ = writeln!(
        out,
        "Checklist reviewer and fact checker: {}/{} (checklist fallback: {writer_name})",
        checker_choice.provider, checker_choice.model
    );
    let write_fn = pipeline::run_agent_on(writer_choice);
    let mut reviewer_fns: Vec<Box<AgentFn>> = Vec::new();
    for choice in pipeline::reviewer_chain(settings.reviewer.as_ref(), settings.writer.as_ref()) {
        reviewer_fns.push(match choice {
            Some(c) => Box::new(pipeline::run_checker_on(c.clone())),
            None => Box::new(pipeline::run_agent),
        });
    }
    let reviewers: Vec<&AgentFn> = reviewer_fns.iter().map(|f| f.as_ref()).collect();
    // The editor corrects against the same texts before the gate judges.
    let checklist_tmpl = prompt::splice(
        &checklist_tmpl,
        &[
            ("SOURCES", &fulltext::prompt_block(&sources)),
            ("WRITER_OUTPUT", prompt::WRITER_OUTPUT),
        ],
    )
    .map_err(Stop::Held)?;
    let body = match pipeline::write_and_review(
        &writer_prompt,
        &checklist_tmpl,
        &write_fn,
        &reviewers,
        &work,
        &record,
        err,
    ) {
        Draft::Reviewed { body, .. } => body,
        // Nothing is prepared, stored or published — the installment stays
        // planned, so next week's run picks up the same one.
        Draft::Failed { reason, .. } => return Err(Stop::Held(reason)),
    };

    let checked = pipeline::verified(
        &body,
        &sources,
        &factcheck_tmpl,
        &rewrite_tmpl,
        &checker,
        &write_fn,
        &record,
    )
    .map_err(Stop::Held)?;
    let _ = writeln!(out, "Fact check: passed");

    let body_path = work.join("body.md");
    let signed = pipeline::sign(&checked, &blocks.signature, &checker_choice);
    if let Err(e) = std::fs::write(&body_path, signed) {
        let _ = writeln!(err, "ERROR: cannot write body: {e}");
        return Err(Stop::Exit(1));
    }
    Ok((body_path, material_path))
}

fn store_and_publish(
    settings: &Settings,
    body_path: &std::path::Path,
    material_path: &std::path::Path,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let id = match personacore::call(
        &[
            "columns",
            "installments",
            "prepare",
            &settings.column_slug,
            "--print-id",
        ],
        false,
        out,
        err,
    ) {
        Ok(s) => s.trim().to_string(),
        Err(e) => return report(&e, err),
    };
    let id = match id.parse::<i64>() {
        Ok(n) => n.to_string(),
        Err(_) => {
            let _ = writeln!(err, "ERROR: prepare returned a non-numeric id: {id:?}");
            return 1;
        }
    };
    let _ = writeln!(out, "Prepared installment: {id}");

    // Read before anything is stored: a failure here leaves the row as it was.
    let column = match personacore::call(
        &["columns", "get", &settings.column_slug],
        false,
        out,
        err,
    ) {
        Ok(s) => s,
        Err(e) => return report(&e, err),
    };
    let tags = pipeline::column_tags(&column);
    if tags.is_none() {
        let _ = writeln!(err, "[tags] the column has no tags; publishing without them");
    }
    // A separate file: `check` can still be run on the article itself.
    let publish_path = body_path.with_file_name("publish.md");
    let written = std::fs::read_to_string(body_path)
        .map_err(|e| e.to_string())
        .and_then(|article| pipeline::with_frontmatter(&article, tags))
        .and_then(|text| std::fs::write(&publish_path, text).map_err(|e| e.to_string()));
    if let Err(e) = written {
        let _ = writeln!(err, "ERROR: cannot prepare the article for dev.to: {e}");
        return 1;
    }

    let body_arg = format!("@{}", publish_path.display());
    let material_arg = format!("@{}", material_path.display());
    if let Err(e) = personacore::call(
        &[
            "columns",
            "installments",
            "update-body",
            &id,
            "--body",
            &body_arg,
            "--material",
            &material_arg,
            "--restore-source-links",
            "--derive-key-links",
            "--validation-ok",
            "--validation-summary",
            "checklist passed; every sentence checked against source text",
        ],
        true,
        out,
        err,
    ) {
        return report(&e, err);
    }

    // Record the publish outcome in the local failure ledger (stage 0a;
    // no ilogpipe call, no retry). Recording only ever warns — `report`
    // below still owns the exit code and the hints, exactly as before.
    let ledger_dir = skill_dir();
    match personacore::call(
        &[
            "columns",
            "installments",
            "publish",
            &id,
            "--skill-id",
            SKILL_NAME,
        ],
        true,
        out,
        err,
    ) {
        Ok(stdout) => {
            ledger::record_publish(
                &ledger_dir,
                &settings.column_slug,
                &id,
                &PublishOutcome {
                    exit: 0,
                    stdout,
                    stderr: String::new(),
                },
                err,
            );
        }
        Err(e) => {
            ledger::record_publish(
                &ledger_dir,
                &settings.column_slug,
                &id,
                &PublishOutcome {
                    exit: e.code,
                    stdout: e.stdout.clone(),
                    stderr: e.stderr.clone(),
                },
                err,
            );
            return report(&e, err);
        }
    }
    0
}

/// A per-run directory under the system temp dir, matching `mkdtemp`'s prefix
/// so an operator can still find last week's prompts by name.
fn scratch_dir() -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let stamp = jiff_nanos();
    for n in 0..64 {
        let dir = base.join(format!("mindfulness-spirit-{}{n}", stamp));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(
        "could not create a unique work directory",
    ))
}

fn jiff_nanos() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{n:x}-", std::process::id())
}
