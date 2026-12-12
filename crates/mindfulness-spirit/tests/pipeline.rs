//! The two agent passes, and what must never reach a reader.
//!
//! Ported from `mindfulness-spirit/scripts/test_run.py`, whose docstrings still
//! call themselves RED-phase although the behaviour they demanded has long
//! since landed. The claims are what matter and they are kept here: a failed
//! checklist aborts before publish, a degraded run never marks itself
//! validation-ok, harness tokens never reach either the reviewer or the body,
//! and paragraph blank lines survive.

use mindfulness_spirit::agent::{Output, TIMEOUT_RC};
use mindfulness_spirit::config::ModelChoice;
use mindfulness_spirit::pipeline::{reviewer_chain, write_and_review, Draft};
use std::cell::RefCell;
use std::path::Path;

fn ok(stdout: &str) -> Output {
    Output {
        code: 0,
        stdout: stdout.to_string(),
        stderr: String::new(),
    }
}

fn fail(code: i32, stderr: &str) -> Output {
    Output {
        code,
        stdout: String::new(),
        stderr: stderr.to_string(),
    }
}

/// Serves one scripted reply per call and records every prompt it was given.
struct Agent {
    replies: RefCell<Vec<Output>>,
    prompts: RefCell<Vec<String>>,
}

impl Agent {
    fn new(replies: Vec<Output>) -> Agent {
        Agent {
            replies: RefCell::new(replies),
            prompts: RefCell::new(Vec::new()),
        }
    }
    fn call(&self, prompt: &str) -> Output {
        self.prompts.borrow_mut().push(prompt.to_string());
        let mut r = self.replies.borrow_mut();
        if r.is_empty() {
            // Fail closed: an unscripted call is the test not matching the
            // code, and must not read as a pass.
            return fail(99, "unscripted agent call");
        }
        r.remove(0)
    }
    fn calls(&self) -> usize {
        self.prompts.borrow().len()
    }
    fn prompt(&self, i: usize) -> String {
        self.prompts.borrow()[i].clone()
    }
}

/// The work directory the pipeline only names in its messages; the recorders
/// in these tests never touch it.
const WORK: &str = "/tmp/mindfulness-work-test";

fn run(replies: Vec<Output>) -> (Draft, Agent, String) {
    let agent = Agent::new(replies);
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| agent.call(p),
        &[&|p| agent.call(p)],
        Path::new(WORK),
        &|_, _| Ok(()),
        &mut err,
    );
    (draft, agent, String::from_utf8(err).unwrap())
}

#[test]
fn a_clean_pair_of_passes_yields_a_reviewed_body() {
    let (draft, agent, _) = run(vec![ok("乾淨草稿"), ok("乾淨正文。")]);
    assert_eq!(agent.calls(), 2);
    match draft {
        Draft::Reviewed {
            body,
            validation_summary,
        } => {
            assert_eq!(body, "乾淨正文。");
            assert_eq!(validation_summary, "checklist passed");
        }
        Draft::Failed { reason, .. } => panic!("expected a reviewed draft: {reason}"),
    }
}

#[test]
fn a_failed_checklist_aborts_rather_than_shipping_the_draft() {
    // The tempting alternative — publish the unreviewed writer output and
    // label it degraded — makes the label the only difference between
    // reviewed and not.
    let (draft, _, err) = run(vec![ok("文章內容"), fail(1, "boom")]);
    match draft {
        Draft::Failed { code, reason } => {
            assert_ne!(code, 0);
            assert!(reason.contains("checklist phase degraded"), "{reason}");
        }
        Draft::Reviewed { .. } => panic!("an unreviewed draft was accepted"),
    }
    assert!(err.contains("[checklist] degraded"), "{err}");
}

#[test]
fn a_checklist_timeout_aborts_the_same_way_as_a_refusal() {
    let (draft, _, _) = run(vec![ok("文章內容"), fail(TIMEOUT_RC, "")]);
    match draft {
        Draft::Failed { code, reason } => {
            assert_eq!(code, TIMEOUT_RC);
            assert!(reason.contains("timed out after 300s"), "{reason}");
        }
        Draft::Reviewed { .. } => panic!("a timed-out review was accepted"),
    }
}

#[test]
fn a_failed_writer_never_reaches_the_checklist() {
    let (draft, agent, err) = run(vec![fail(1, "boom")]);
    assert_eq!(agent.calls(), 1, "the reviewer was asked about nothing");
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    assert!(err.contains("writer agent failed"), "{err}");
}

#[test]
fn harness_tokens_never_reach_the_reviewer() {
    // The reviewer is asked to judge prose. A leaked protocol block is
    // something it would try to reason about.
    let (_, agent, _) = run(vec![
        ok("好文章\n\n<ncchoices>{\"v\":1}</ncchoices>"),
        ok("通過"),
    ]);
    let checklist_prompt = agent.prompt(1);
    assert!(
        !checklist_prompt.contains("<ncchoices>"),
        "{checklist_prompt}"
    );
    assert!(checklist_prompt.contains("好文章"));
}

#[test]
fn harness_tokens_never_reach_the_body_but_paragraph_breaks_do() {
    // Sanitising in chat mode would collapse the blank lines, and in an
    // article they are the paragraph separators.
    let (draft, _, _) = run(vec![
        ok("草稿"),
        ok("第一段。\n\n<ncchoices>{\"v\":1}</ncchoices>\n\n第二段。"),
    ]);
    let Draft::Reviewed { body, .. } = draft else {
        panic!("expected a reviewed draft");
    };
    assert!(!body.contains("ncchoices"), "{body}");
    assert!(body.starts_with("第一段。"), "{body}");
    assert!(body.ends_with("第二段。"), "{body}");
    assert!(body.contains("\n\n"), "paragraph break lost: {body:?}");
}

#[test]
fn an_unclosed_protocol_block_is_stripped_too() {
    // The model drops the closing tag often enough that only handling the
    // paired form leaves the common case in the article.
    let (draft, _, _) = run(vec![ok("草稿"), ok("正文。\n<ncchoices>{\"v\":1")]);
    let Draft::Reviewed { body, .. } = draft else {
        panic!("expected a reviewed draft");
    };
    assert_eq!(body, "正文。");
}

// ── a configured reviewer, with the default model behind it ─────────────────

fn run_split(
    writer: Vec<Output>,
    primary: Vec<Output>,
    fallback: Vec<Output>,
) -> (Draft, [Agent; 3], String) {
    let agents = [
        Agent::new(writer),
        Agent::new(primary),
        Agent::new(fallback),
    ];
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| agents[0].call(p),
        &[&|p| agents[1].call(p), &|p| agents[2].call(p)],
        Path::new(WORK),
        &|_, _| Ok(()),
        &mut err,
    );
    (draft, agents, String::from_utf8(err).unwrap())
}

#[test]
fn the_draft_goes_to_the_writer_and_only_the_checklist_to_the_reviewer() {
    let (draft, [w, r, f], _) = run_split(vec![ok("草稿")], vec![ok("審過的正文。")], vec![]);
    assert_eq!((w.calls(), r.calls(), f.calls()), (1, 1, 0));
    assert_eq!(w.prompt(0), "WRITER PROMPT");
    assert!(
        r.prompt(0).starts_with("CHECKLIST\n草稿"),
        "{}",
        r.prompt(0)
    );
    match draft {
        Draft::Reviewed { body, .. } => assert_eq!(body, "審過的正文。"),
        Draft::Failed { reason, .. } => panic!("expected a reviewed body, got {reason}"),
    }
}

#[test]
fn a_failed_reviewer_hands_the_same_checklist_to_the_fallback() {
    let (draft, [_, r, f], err) = run_split(
        vec![ok("草稿")],
        vec![fail(1, "credit balance is too low")],
        vec![ok("備援審過的正文。")],
    );
    assert_eq!((r.calls(), f.calls()), (1, 1));
    assert_eq!(r.prompt(0), f.prompt(0));
    assert!(err.contains("credit balance is too low"), "{err}");
    match draft {
        Draft::Reviewed { body, .. } => assert_eq!(body, "備援審過的正文。"),
        Draft::Failed { reason, .. } => panic!("expected the fallback's body, got {reason}"),
    }
}

#[test]
fn when_every_reviewer_fails_the_run_aborts_with_the_last_failure() {
    let (draft, [_, r, f], _) = run_split(
        vec![ok("草稿")],
        vec![fail(1, "first")],
        vec![fail(TIMEOUT_RC, "")],
    );
    assert_eq!((r.calls(), f.calls()), (1, 1));
    match draft {
        Draft::Failed { code, reason } => {
            assert_eq!(code, TIMEOUT_RC);
            assert!(reason.contains("timed out"), "{reason}");
        }
        Draft::Reviewed { .. } => panic!("an unreviewed draft must never be stored"),
    }
}

#[test]
fn an_empty_reply_with_exit_zero_falls_back_instead_of_publishing() {
    // nullclaw prints a bare newline and exits 0 when Claude refuses.
    let (draft, [_, r, f], err) = run_split(
        vec![ok("草稿")],
        vec![ok("\n")],
        vec![ok("備援審過的正文。")],
    );
    assert_eq!((r.calls(), f.calls()), (1, 1));
    assert!(err.contains("empty reply"), "{err}");
    match draft {
        Draft::Reviewed { body, .. } => assert_eq!(body, "備援審過的正文。"),
        Draft::Failed { reason, .. } => panic!("expected the fallback's body, got {reason}"),
    }
}

#[test]
fn a_reply_far_shorter_than_the_draft_is_not_an_article() {
    let draft_text = "正文".repeat(500);
    let (draft, [_, r, f], _) = run_split(
        vec![ok(&draft_text)],
        vec![ok("看起來沒問題。")],
        vec![ok("好。")],
    );
    assert_eq!((r.calls(), f.calls()), (1, 1));
    match draft {
        Draft::Failed { code, reason } => {
            assert_ne!(code, 0);
            assert!(reason.contains("1000-character draft"), "{reason}");
        }
        Draft::Reviewed { body, .. } => panic!("a short note was published: {body}"),
    }
}

#[test]
fn an_empty_draft_never_reaches_the_checklist() {
    let (draft, [w, r, f], err) = run_split(vec![ok("  \n")], vec![], vec![]);
    assert_eq!((w.calls(), r.calls(), f.calls()), (1, 0, 0));
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    assert!(err.contains("no draft"), "{err}");
}

// ── failure evidence: raw passes saved in the work directory ────────────────

fn raw(code: i32, stdout: &str, stderr: &str) -> Output {
    Output {
        code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

#[test]
fn raw_passes_are_recorded_on_success() {
    let writer = Agent::new(vec![raw(0, "草稿正文", "writer diag\n")]);
    let reviewer = Agent::new(vec![raw(0, "審過正文", "review diag\n")]);
    let recorded = RefCell::new(Vec::<(String, String)>::new());
    let record = |name: &str, body: &str| -> Result<(), String> {
        recorded
            .borrow_mut()
            .push((name.to_string(), body.to_string()));
        Ok(())
    };
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|p| reviewer.call(p)],
        Path::new(WORK),
        &record,
        &mut err,
    );
    assert!(
        matches!(draft, Draft::Reviewed { .. }),
        "expected a reviewed draft"
    );
    assert_eq!(
        *recorded.borrow(),
        vec![
            ("draft.md".to_string(), "草稿正文".to_string()),
            ("writer.stderr".to_string(), "writer diag\n".to_string()),
            ("review-1.md".to_string(), "審過正文".to_string()),
            ("review-1.stderr".to_string(), "review diag\n".to_string()),
        ]
    );
}

#[test]
fn a_writer_failure_records_the_raw_pass_and_dumps_nothing() {
    let writer = Agent::new(vec![raw(
        1,
        "RAWSTDOUT",
        "info(timing)\nerror: NoResponseContent\n",
    )]);
    let recorded = RefCell::new(Vec::<(String, String)>::new());
    let record = |name: &str, body: &str| -> Result<(), String> {
        recorded
            .borrow_mut()
            .push((name.to_string(), body.to_string()));
        Ok(())
    };
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|_p| panic!("the reviewer was asked about nothing")],
        Path::new(WORK),
        &record,
        &mut err,
    );
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    assert_eq!(
        *recorded.borrow(),
        vec![
            ("draft.md".to_string(), "RAWSTDOUT".to_string()),
            (
                "writer.stderr".to_string(),
                "info(timing)\nerror: NoResponseContent\n".to_string()
            ),
        ]
    );
    // The dump is replaced by the saved files: the raw streams do not reach
    // the cron output (there is no stdout to dump to any more), and the last
    // stderr line is one line naming the reason and the work directory the
    // evidence is in.
    let err = String::from_utf8(err).unwrap();
    assert!(!err.contains("RAWSTDOUT"), "{err}");
    assert!(!err.contains("info("), "{err}");
    let last = err.lines().last().unwrap_or("");
    assert!(last.contains("writer agent failed"), "{last}");
    assert!(last.contains("error: NoResponseContent"), "{last}");
    assert!(last.contains(WORK), "{last}");
}

#[test]
fn two_failing_reviewers_end_in_one_line_with_both_reasons_and_the_path() {
    let writer = Agent::new(vec![ok("草稿")]);
    let primary = Agent::new(vec![raw(1, "first raw", "first boom")]);
    let fallback = Agent::new(vec![raw(2, "second raw", "second boom")]);
    let recorded = RefCell::new(Vec::<(String, String)>::new());
    let record = |name: &str, body: &str| -> Result<(), String> {
        recorded
            .borrow_mut()
            .push((name.to_string(), body.to_string()));
        Ok(())
    };
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|p| primary.call(p), &|p| fallback.call(p)],
        Path::new(WORK),
        &record,
        &mut err,
    );
    // The exit code stays the last reviewer's, as before.
    match &draft {
        Draft::Failed { code, reason } => {
            assert_eq!(*code, 2);
            assert!(reason.contains("first boom"), "{reason}");
            assert!(reason.contains("second boom"), "{reason}");
            assert!(
                reason.find("first boom").unwrap() < reason.find("second boom").unwrap(),
                "{reason}"
            );
        }
        Draft::Reviewed { .. } => panic!("an unreviewed draft must never be stored"),
    }
    // Both attempts' evidence is kept, numbered in the order tried.
    let borrowed = recorded.borrow();
    let names: Vec<&str> = borrowed.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "draft.md",
            "writer.stderr",
            "review-1.md",
            "review-1.stderr",
            "review-2.md",
            "review-2.stderr"
        ]
    );
    // The operator preview is the first 200 bytes of the LAST stderr line,
    // so that line is self-contained: path first, every reviewer's reason
    // (cut to its tail) in order.
    let err_text = String::from_utf8(err).unwrap();
    let last = err_text.lines().last().unwrap_or("");
    assert!(last.starts_with("[checklist] degraded:"), "{last}");
    assert!(last.contains("first boom"), "{last}");
    assert!(last.contains("second boom"), "{last}");
    assert!(
        last.find("first boom").unwrap() < last.find("second boom").unwrap(),
        "{last}"
    );
    assert!(last.contains(WORK), "{last}");
}

#[test]
fn a_failing_recorder_warns_and_never_changes_the_outcome() {
    // Success: a recorder that cannot write must not turn a good draft into a
    // failed run.
    let (draft, _, err) = {
        let agent = Agent::new(vec![ok("草稿"), ok("審過正文")]);
        let mut err = Vec::new();
        let failing = |_: &str, _: &str| -> Result<(), String> { Err("disk full".into()) };
        let draft = write_and_review(
            "WRITER PROMPT",
            "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
            &|p| agent.call(p),
            &[&|p| agent.call(p)],
            Path::new(WORK),
            &failing,
            &mut err,
        );
        (draft, agent, String::from_utf8(err).unwrap())
    };
    assert!(
        matches!(draft, Draft::Reviewed { .. }),
        "recorder failure lost a good draft"
    );
    assert!(err.contains("disk full"), "{err}");

    // Failure: same outcome, same code, and the final one-line reason (with
    // the path) is still the last line — the warning precedes it.
    let agent = Agent::new(vec![fail(1, "boom")]);
    let mut err = Vec::new();
    let failing = |_: &str, _: &str| -> Result<(), String> { Err("disk full".into()) };
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| agent.call(p),
        &[&|p| agent.call(p)],
        Path::new(WORK),
        &failing,
        &mut err,
    );
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    let err = String::from_utf8(err).unwrap();
    let last = err.lines().last().unwrap_or("");
    assert!(last.contains("writer agent failed"), "{last}");
    assert!(last.contains(WORK), "{last}");
    assert!(err.contains("disk full"), "{err}");
}

// ── the final failure line must survive nullclaw's 200-byte preview ──────────
//
// gateway.zig sends the operator only the FIRST 200 BYTES of the LAST stderr
// line, so the work directory goes first and each reason is cut to its last
// bytes; the full reasons ride on their own earlier lines.

const REAL_WORK: &str = "/tmp/mindfulness-spirit-767125-18f006b2e47fa2b5-0";

#[test]
fn two_long_reviewer_reasons_fit_the_200_byte_preview_with_both_tails() {
    let first = format!(
        "info(agent)\n{} error: FirstReviewerBoom\n",
        "a".repeat(600)
    );
    let second = format!(
        "info(agent)\n{} error: SecondReviewerBoom\n",
        "b".repeat(600)
    );
    let writer = Agent::new(vec![ok("草稿")]);
    let primary = Agent::new(vec![raw(1, "", &first)]);
    let fallback = Agent::new(vec![raw(2, "", &second)]);
    let recorded = RefCell::new(Vec::<(String, String)>::new());
    let record = |name: &str, body: &str| -> Result<(), String> {
        recorded
            .borrow_mut()
            .push((name.to_string(), body.to_string()));
        Ok(())
    };
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|p| primary.call(p), &|p| fallback.call(p)],
        Path::new(REAL_WORK),
        &record,
        &mut err,
    );
    // The full reasons (padding and all) survive in `Draft::Failed.reason`
    // and on their own earlier stderr lines — the last reviewer included.
    match &draft {
        Draft::Failed { code, reason } => {
            assert_eq!(*code, 2);
            assert!(reason.contains("error: FirstReviewerBoom"), "{reason}");
            assert!(reason.contains("error: SecondReviewerBoom"), "{reason}");
            assert!(reason.contains(&"a".repeat(400)), "{reason}");
            assert!(reason.contains(&"b".repeat(400)), "{reason}");
        }
        Draft::Reviewed { .. } => panic!("an unreviewed draft must never be stored"),
    }
    let err_text = String::from_utf8(err).unwrap();
    assert!(
        err_text.contains("[checklist] reviewer 1 failed: exit code 1:"),
        "{err_text}"
    );
    assert!(
        err_text.contains("[checklist] reviewer 2 failed: exit code 2:"),
        "{err_text}"
    );
    assert!(err_text.contains("error: FirstReviewerBoom"), "{err_text}");
    let last = err_text.lines().last().unwrap_or("");
    // Each reason is cut to its LAST 55 bytes.
    let tail1 = {
        let r = format!("exit code 1: {} error: FirstReviewerBoom", "a".repeat(600));
        r[r.len() - 55..].to_string()
    };
    let tail2 = {
        let r = format!("exit code 2: {} error: SecondReviewerBoom", "b".repeat(600));
        r[r.len() - 55..].to_string()
    };
    assert_eq!(
        last,
        format!("[checklist] degraded: {REAL_WORK} | 1: {tail1} | 2: {tail2}")
    );
    assert!(last.len() <= 200, "{} bytes: {last}", last.len());
    assert!(last.contains(REAL_WORK), "{last}");
    assert!(last.contains("error: FirstReviewerBoom"), "{last}");
    assert!(last.contains("error: SecondReviewerBoom"), "{last}");
    assert!(
        last.find("FirstReviewerBoom").unwrap() < last.find("SecondReviewerBoom").unwrap(),
        "{last}"
    );
}

#[test]
fn a_long_writer_reason_fits_the_200_byte_preview_with_its_tail() {
    let stderr = format!(
        "info(memory): {}\n{} error: WriterBoomTail\n",
        "i".repeat(400),
        "w".repeat(600)
    );
    let writer = Agent::new(vec![raw(1, "partial", &stderr)]);
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|_p| panic!("the reviewer was asked about nothing")],
        Path::new(REAL_WORK),
        &|_, _| Ok(()),
        &mut err,
    );
    // The full reason stays in `Draft::Failed.reason`.
    match &draft {
        Draft::Failed { reason, .. } => {
            assert!(reason.contains("error: WriterBoomTail"), "{reason}");
            assert!(reason.contains(&"w".repeat(400)), "{reason}");
        }
        Draft::Reviewed { .. } => panic!("a failed writer must not be reviewed"),
    }
    let err_text = String::from_utf8(err).unwrap();
    assert!(!err_text.contains("info("), "{err_text}");
    let last = err_text.lines().last().unwrap_or("");
    assert!(
        last.starts_with(&format!("ERROR: writer agent failed: {REAL_WORK} | ")),
        "{last}"
    );
    assert!(last.len() <= 200, "{} bytes: {last}", last.len());
    assert!(last.contains("error: WriterBoomTail"), "{last}");
    // The reason part is the last 110 bytes of the full reason.
    let reason_part = last.rsplit(" | ").next().unwrap();
    assert!(reason_part.len() <= 110, "{}: {last}", reason_part.len());
}

#[test]
fn a_multibyte_reason_is_cut_on_a_char_boundary() {
    // 頭/尾 are 3 bytes each; a 55-byte cut landing mid-character must back
    // off to a boundary rather than splitting one (or panicking).
    let stderr = format!("{}尾巴錯誤", "頭".repeat(200));
    let writer = Agent::new(vec![ok("草稿")]);
    let reviewer = Agent::new(vec![raw(1, "", &stderr)]);
    let mut err = Vec::new();
    let _draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[&|p| reviewer.call(p)],
        Path::new(REAL_WORK),
        &|_, _| Ok(()),
        &mut err,
    );
    let err_text = String::from_utf8(err).unwrap();
    let last = err_text.lines().last().unwrap_or("");
    assert!(last.len() <= 200, "{} bytes: {last}", last.len());
    assert!(last.ends_with("尾巴錯誤"), "{last}");
    let segment = last.rsplit(" | 1: ").next().unwrap();
    assert!(segment.len() <= 55, "{} bytes: {segment}", segment.len());
    // Every remaining character is 3 bytes, so the cut segment's length is a
    // multiple of 3 — it started on a character, not inside one.
    assert_eq!(segment.len() % 3, 0, "{segment}");
    assert!(
        segment.chars().all(|c| "頭尾巴錯誤".contains(c)),
        "{segment}"
    );
}

#[test]
fn an_empty_draft_line_puts_the_work_directory_first() {
    let (draft, _, err) = {
        let writer = Agent::new(vec![ok("  \n")]);
        let mut err = Vec::new();
        let draft = write_and_review(
            "WRITER PROMPT",
            "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
            &|p| writer.call(p),
            &[&|_p| panic!("the reviewer was asked about nothing")],
            Path::new(REAL_WORK),
            &|_, _| Ok(()),
            &mut err,
        );
        (draft, writer, String::from_utf8(err).unwrap())
    };
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    let last = err.lines().last().unwrap_or("");
    assert!(
        last.starts_with(&format!("ERROR: writer agent failed: {REAL_WORK} | ")),
        "{last}"
    );
    assert!(last.contains("no draft"), "{last}");
}

#[test]
fn no_reviewer_configured_keeps_its_text_with_the_path_first() {
    let writer = Agent::new(vec![ok("草稿")]);
    let mut err = Vec::new();
    let draft = write_and_review(
        "WRITER PROMPT",
        "CHECKLIST\n{{WRITER_OUTPUT}}\nEND",
        &|p| writer.call(p),
        &[],
        Path::new(REAL_WORK),
        &|_, _| Ok(()),
        &mut err,
    );
    assert!(matches!(draft, Draft::Failed { code: 1, .. }));
    let err_text = String::from_utf8(err).unwrap();
    let last = err_text.lines().last().unwrap_or("");
    assert_eq!(
        last,
        format!("[checklist] degraded: {REAL_WORK} | no reviewer configured")
    );
}

// ── the fallback reviewer is the pinned writer's model ──────────────────────

#[test]
fn the_fallback_reviewer_is_the_writer_choice_when_one_is_pinned() {
    let reviewer = ModelChoice {
        provider: "anthropic".into(),
        model: "claude-opus-5-5".into(),
    };
    let writer = ModelChoice {
        provider: "minimax".into(),
        model: "MiniMax-M3".into(),
    };
    assert_eq!(
        reviewer_chain(Some(&reviewer), Some(&writer)),
        vec![Some(&reviewer), Some(&writer)],
        "the writer's model stands behind the configured reviewer"
    );
    assert_eq!(
        reviewer_chain(Some(&reviewer), None),
        vec![Some(&reviewer), None],
        "no pinned writer: nullclaw's default stands behind it"
    );
    assert_eq!(
        reviewer_chain(None, Some(&writer)),
        vec![Some(&writer)],
        "no configured reviewer: the pinned writer is the only reviewer"
    );
    assert_eq!(
        reviewer_chain(None, None),
        vec![None],
        "nothing pinned: the default model reviews"
    );
}
