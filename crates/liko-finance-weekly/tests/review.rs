//! The reviewer step: which body goes on, and what the owner is told.
//!
//! Driven through `pipeline::prepare` with a fake [`Steps`], so nothing here
//! runs nullclaw or persona-core. The fake records every body handed to the
//! validator — that body is the one `main.rs` writes back and publishes.

use liko_finance_weekly::config::{reviewer_from, ModelChoice};
use liko_finance_weekly::pipeline::{prepare, Prepared, Steps};
use liko_finance_weekly::proc::{paragraphs, with_disclosure, AI_DISCLOSURE};
use liko_finance_weekly::prompts::REPAIR;
use liko_finance_weekly::review::{citation_markers, veto_summary, Review, Verdict, VETO_MARKER};
use serde_json::json;

const SRC_A: &str = "https://www.ctee.com.tw/news/a";
const SRC_B: &str = "https://www.cna.com.tw/news/b";

fn draft_body() -> String {
    format!(
        "本週訊號
金管會本週公布家族信託新制，稅率將調降至 10%，必然帶動資金回流。{SRC_A}
對應檢視面向
第一個面向是傳承。
本週檢視動作
確認現有信託安排是否一致。"
    )
}

/// The reviewed version: the unsourced number deleted, the certainty softened.
fn reviewed_body() -> String {
    format!(
        "本週訊號
金管會本週公布家族信託新制，可能影響部分家庭的資金配置。{SRC_A}
對應檢視面向
第一個面向是傳承。
本週檢視動作
確認現有信託安排是否一致。"
    )
}

fn draft_reply() -> String {
    format!(
        "BEGIN_ISSUE_TITLE\n家族信託新制必然帶動資金回流\nEND_ISSUE_TITLE\n\
         BEGIN_ISSUE_BODY\n{}\nEND_ISSUE_BODY",
        draft_body()
    )
}

fn review_reply(verdict: &str, problems: &str, body: &str) -> String {
    format!(
        "BEGIN_REVIEW_VERDICT\n{verdict}\nEND_REVIEW_VERDICT\n\
         BEGIN_REVIEW_PROBLEMS\n{problems}\nEND_REVIEW_PROBLEMS\n\
         BEGIN_ISSUE_TITLE\n家族信託新制可能影響資金配置\nEND_ISSUE_TITLE\n\
         BEGIN_ISSUE_BODY\n{body}\nEND_ISSUE_BODY"
    )
}

/// The body as the pipeline shapes a draft or a review: one paragraph per
/// line, the disclosure on top.
fn shaped(body: &str) -> String {
    with_disclosure(&paragraphs(body))
}

struct Fake {
    /// The status `streams issues list` shows.
    status: Option<&'static str>,
    detail: Result<String, String>,
    writes: Vec<String>,
    write_prompts: Vec<String>,
    review: Result<String, String>,
    review_prompts: Vec<String>,
    verdicts: Vec<bool>,
    validated: Vec<String>,
}

impl Fake {
    fn new(review: Result<String, String>) -> Self {
        Fake {
            // A week's first run, as persona-core answers it: `planned`, and no
            // deliverable row for `get` to read.
            status: Some("planned"),
            detail: Err("persona-core streams issues get 42 exited 5: persona-core: \
                         conflict: issue '42' has no deliverable mirror"
                .into()),
            writes: vec![draft_reply()],
            write_prompts: Vec::new(),
            review,
            review_prompts: Vec::new(),
            verdicts: vec![true],
            validated: Vec::new(),
        }
    }
}

impl Steps for Fake {
    fn issue_detail(&mut self) -> Result<String, String> {
        self.detail.clone()
    }
    fn write(&mut self, prompt: &str) -> Result<String, String> {
        self.write_prompts.push(prompt.to_string());
        Ok(self.writes.remove(0))
    }
    fn review(&mut self, prompt: &str, _: &ModelChoice) -> Result<String, String> {
        self.review_prompts.push(prompt.to_string());
        self.review.clone()
    }
    fn validate(&mut self, body: &str) -> Result<(bool, String), String> {
        self.validated.push(body.to_string());
        Ok((self.verdicts.remove(0), "R2: action line".into()))
    }
}

/// `streams issues get <id>` output, as persona-core prints it.
fn issue_detail(status: &str, summary: &str) -> String {
    format!(
        "id: 42\nstream_id: 3\ntarget_date: 2026-12-06\nstatus: {status}\n\
         title_hint: -\nbody: present\nvalidation_ok: no\n\
         validation_summary: {summary}\ndelivered_at: -\ndevto_id: -\n\
         devto_url: -\ncreated_at: 2026-12-04T01:00:00Z\n"
    )
}

fn reviewer() -> ModelChoice {
    ModelChoice {
        provider: "anthropic".into(),
        model: "claude-test".into(),
    }
}

struct Run {
    prepared: Prepared,
    fake: Fake,
    out: String,
    err: String,
}

fn run(fake: Fake, reviewer: Option<ModelChoice>) -> Run {
    run_with(fake, true, reviewer)
}

fn run_with(mut fake: Fake, have_headlines: bool, reviewer: Option<ModelChoice>) -> Run {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = fake.status;
    let prepared = prepare(
        &mut fake,
        "CONTEXT",
        status,
        have_headlines,
        reviewer.as_ref(),
        &mut out,
        &mut err,
    )
    .unwrap();
    Run {
        prepared,
        fake,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn valid_body(p: &Prepared) -> &str {
    match p {
        Prepared::Valid { body, .. } => body,
        other => panic!("expected a valid body, got {other:?}"),
    }
}

/// The fallback line on one stream: one line, carrying the reason.
fn warning_line<'a>(stream: &'a str, reason: &str) -> &'a str {
    let line = stream
        .lines()
        .find(|l| l.starts_with("[skill-event] liko-finance-weekly"))
        .unwrap_or_else(|| panic!("no warning line in {stream:?}"));
    assert!(line.contains(reason), "{line}");
    line
}

// ── reviewer verdict pass / revised ──────────────────────────────────────────

#[test]
fn a_revised_body_is_what_gets_validated_and_published() {
    // The reviewer kept a copy of the disclosure mid-body; it must still end
    // up exactly once, at the top.
    let reply = review_reply(
        "revised",
        "- 稅率 10% 在 CONTEXT 找不到出處，已刪除",
        &format!("{}\n{AI_DISCLOSURE}", reviewed_body()),
    );
    let r = run(Fake::new(Ok(reply)), Some(reviewer()));

    let expected = shaped(&reviewed_body());
    assert_eq!(r.fake.validated, vec![expected.clone()]);
    assert_eq!(valid_body(&r.prepared), expected);
    assert!(expected.starts_with(&format!("{AI_DISCLOSURE}\n\n")));
    assert_eq!(expected.matches(AI_DISCLOSURE).count(), 1);
    match &r.prepared {
        Prepared::Valid { review, title, .. } => {
            assert_eq!(
                review,
                &Review::Reviewed {
                    verdict: Verdict::Revised,
                    problems: vec!["稅率 10% 在 CONTEXT 找不到出處，已刪除".into()],
                }
            );
            assert_eq!(title.as_deref(), Some("家族信託新制可能影響資金配置"));
        }
        _ => unreachable!(),
    }
    assert!(!r.out.contains("[skill-event]"), "{}", r.out);
}

#[test]
fn the_reviewer_never_sees_the_disclosure_line() {
    let r = run(
        Fake::new(Ok(review_reply("pass", "無", &draft_body()))),
        Some(reviewer()),
    );
    let [prompt] = r.fake.review_prompts.as_slice() else {
        panic!("{:?}", r.fake.review_prompts)
    };
    assert!(
        prompt.contains("必然帶動資金回流"),
        "draft missing from prompt"
    );
    assert!(!prompt.contains(AI_DISCLOSURE), "{prompt}");
    assert_eq!(valid_body(&r.prepared), shaped(&draft_body()));
}

#[test]
fn the_repair_pass_works_on_the_reviewed_body_not_the_draft() {
    let mut fake = Fake::new(Ok(review_reply("revised", "- 刪除稅率", &reviewed_body())));
    fake.verdicts = vec![false, true];
    fake.writes.push(format!(
        "BEGIN_ISSUE_BODY\n{}\nEND_ISSUE_BODY",
        reviewed_body()
    ));
    let r = run(fake, Some(reviewer()));
    let repair_prompt = &r.fake.write_prompts[1];
    assert!(
        repair_prompt.contains("可能影響部分家庭"),
        "{repair_prompt}"
    );
    assert!(
        !repair_prompt.contains("稅率將調降至 10%"),
        "{repair_prompt}"
    );
}

// ── reviewer failure → the unreviewed draft, with a warning ─────────────────

fn assert_fell_back(r: &Run, reason: &str) {
    assert_eq!(valid_body(&r.prepared), shaped(&draft_body()));
    assert_eq!(r.fake.validated, vec![shaped(&draft_body())]);
    warning_line(&r.out, reason);
    warning_line(&r.err, reason);
    match &r.prepared {
        Prepared::Valid { review, title, .. } => {
            assert!(matches!(review, Review::Skipped { .. }), "{review:?}");
            // The draft's own title, not the reviewer's.
            assert_eq!(title.as_deref(), Some("家族信託新制必然帶動資金回流"));
        }
        _ => unreachable!(),
    }
}

#[test]
fn a_failed_reviewer_call_publishes_the_draft_and_warns_on_both_streams() {
    let r = run(
        Fake::new(Err("exit code 1: quota exhausted".into())),
        Some(reviewer()),
    );
    assert_fell_back(&r, "quota exhausted");
}

#[test]
fn a_reviewer_that_adds_a_citation_is_a_failed_review() {
    let added = format!("{}\n另見 {SRC_B}", reviewed_body());
    let r = run(
        Fake::new(Ok(review_reply("revised", "- 補上出處", &added))),
        Some(reviewer()),
    );
    assert_fell_back(&r, SRC_B);
}

#[test]
fn a_reviewer_that_adds_a_source_placeholder_is_a_failed_review() {
    let added = format!("{}\n依據 [來源 #3]", reviewed_body());
    let r = run(
        Fake::new(Ok(review_reply("revised", "- 補上出處", &added))),
        Some(reviewer()),
    );
    assert_fell_back(&r, "[來源#3]");
}

#[test]
fn deleting_a_citation_is_allowed() {
    let fewer = reviewed_body().replace(SRC_A, "");
    let r = run(
        Fake::new(Ok(review_reply("revised", "- 刪除未證實段落", &fewer))),
        Some(reviewer()),
    );
    assert_eq!(valid_body(&r.prepared), shaped(&fewer));
}

#[test]
fn an_unparseable_reply_publishes_the_draft_and_warns() {
    let r = run(
        Fake::new(Ok("I reviewed it and it looks fine overall.".into())),
        Some(reviewer()),
    );
    assert_fell_back(&r, "reviewer reply unusable");
}

#[test]
fn a_truncated_or_empty_body_is_unusable() {
    let truncated = review_reply("revised", "- x", &reviewed_body()).replace("END_ISSUE_BODY", "");
    let empty = review_reply("revised", "- x", &format!("\n{AI_DISCLOSURE}\n"));
    for reply in [truncated, empty] {
        let r = run(Fake::new(Ok(reply)), Some(reviewer()));
        assert_fell_back(&r, "reviewer reply unusable");
    }
}

#[test]
fn a_much_shorter_revision_is_still_accepted() {
    // No length ratio: deleting most of an over-claiming issue is a valid
    // review (issue #1 §5).
    let long = draft_body().replace(
        "第一個面向是傳承。",
        &"第一個面向是傳承，新制將使所有高資產家庭必須重新安排信託。".repeat(6),
    );
    let short = "本週訊號\n本週無顯著訊號。\n對應檢視面向\n無。\n本週檢視動作\n確認現有安排。";
    // The premise, checked: this revision is well under half the draft.
    assert!(short.chars().count() * 2 < long.chars().count());
    let mut fake = Fake::new(Ok(review_reply("revised", "- 主要訊號無出處，刪除", short)));
    fake.writes = vec![format!("BEGIN_ISSUE_BODY\n{long}\nEND_ISSUE_BODY")];
    let r = run(fake, Some(reviewer()));
    assert_eq!(valid_body(&r.prepared), shaped(short));
}

// ── unfixable → nothing goes out ─────────────────────────────────────────────

#[test]
fn an_unfixable_verdict_stops_the_issue_and_lists_the_problems() {
    let reply = "BEGIN_REVIEW_VERDICT\nunfixable\nEND_REVIEW_VERDICT\n\
                 BEGIN_REVIEW_PROBLEMS\n- 核心訊號「新制已三讀」與 CONTEXT 矛盾\nEND_REVIEW_PROBLEMS";
    let r = run(Fake::new(Ok(reply.into())), Some(reviewer()));
    assert_eq!(
        r.prepared,
        Prepared::Rejected {
            problems: vec!["核心訊號「新制已三讀」與 CONTEXT 矛盾".into()]
        }
    );
    assert!(
        r.fake.validated.is_empty(),
        "nothing may be validated or published"
    );
    for stream in [&r.out, &r.err] {
        assert!(stream.contains("unfixable"), "{stream}");
        assert!(
            stream.contains("- 核心訊號「新制已三讀」與 CONTEXT 矛盾"),
            "{stream}"
        );
    }
}

#[test]
fn an_unfixable_verdict_without_problems_is_an_unusable_reply() {
    let reply = "BEGIN_REVIEW_VERDICT\nunfixable\nEND_REVIEW_VERDICT\n\
                 BEGIN_REVIEW_PROBLEMS\n無\nEND_REVIEW_PROBLEMS";
    let r = run(Fake::new(Ok(reply.into())), Some(reviewer()));
    assert_fell_back(&r, "no problems listed");
}

// ── no reviewer configured ───────────────────────────────────────────────────

#[test]
fn without_a_reviewer_the_reviewer_is_never_called() {
    let r = run(Fake::new(Err("must not be called".into())), None);
    assert!(r.fake.review_prompts.is_empty());
    assert_eq!(r.fake.validated, vec![shaped(&draft_body())]);
    assert!(r.out.is_empty(), "{}", r.out);
    match &r.prepared {
        Prepared::Valid { review, .. } => assert_eq!(review, &Review::NotConfigured),
        other => panic!("{other:?}"),
    }
}

// ── config ───────────────────────────────────────────────────────────────────

fn cfg(section: serde_json::Value) -> serde_json::Value {
    json!({ "skills": { "liko_finance_weekly": section } })
}

#[test]
fn both_keys_set_name_the_reviewer() {
    let got = reviewer_from(&cfg(json!({
        "checklist_provider": " anthropic ", "checklist_model": "claude-x"
    })));
    assert_eq!(
        got,
        Ok(Some(ModelChoice {
            provider: "anthropic".into(),
            model: "claude-x".into()
        }))
    );
}

#[test]
fn neither_key_set_means_no_reviewer() {
    assert_eq!(reviewer_from(&json!({})), Ok(None));
    assert_eq!(
        reviewer_from(&cfg(
            json!({ "checklist_provider": null, "checklist_model": "  " })
        )),
        Ok(None)
    );
}

#[test]
fn a_non_string_key_is_an_error_not_unset() {
    let e = reviewer_from(&cfg(json!({
        "checklist_provider": "anthropic", "checklist_model": 4
    })))
    .unwrap_err();
    assert!(e.contains("checklist_model must be a string"), "{e}");
}

#[test]
fn half_a_pair_is_an_error() {
    for section in [
        json!({ "checklist_provider": "anthropic" }),
        json!({ "checklist_model": "claude-x" }),
    ] {
        let e = reviewer_from(&cfg(section)).unwrap_err();
        assert!(e.contains("must be set together"), "{e}");
    }
}

// ── repair prompt ────────────────────────────────────────────────────────────

#[test]
fn the_repair_prompt_fixes_format_only_and_keeps_the_facts() {
    assert!(REPAIR.contains("只修正驗證器指出的格式違規"), "{REPAIR}");
    assert!(REPAIR.contains("不得改動任何事實陳述"), "{REPAIR}");
    assert!(
        !REPAIR.contains("請只修格式與違規句"),
        "old scope sentence still there"
    );
}

// ── an unfixable verdict sticks to the issue ────────────────────────────────

const UNFIXABLE: &str = "BEGIN_REVIEW_VERDICT\nunfixable\nEND_REVIEW_VERDICT\n\
                         BEGIN_REVIEW_PROBLEMS\n- 核心訊號「新制已三讀」與 CONTEXT 矛盾\nEND_REVIEW_PROBLEMS";

#[test]
fn a_retry_after_an_unfixable_verdict_neither_redrafts_nor_publishes() {
    // Run 1: the reviewer vetoes. main.rs stores veto_summary(problems) as the
    // skipped issue's validation summary.
    let first = run(Fake::new(Ok(UNFIXABLE.into())), Some(reviewer()));
    let Prepared::Rejected { problems } = &first.prepared else {
        panic!("{:?}", first.prepared)
    };
    let stored = veto_summary(problems);

    // Run 2 (nullclaw's retry_once, same issue): this time the reviewer call
    // would fail — the case that used to publish the unreviewed redraft.
    let mut fake = Fake::new(Err("exit code 1: quota exhausted".into()));
    fake.status = Some("skipped");
    fake.detail = Ok(issue_detail("skipped", &stored));
    let r = run(fake, Some(reviewer()));

    assert_eq!(
        r.prepared,
        Prepared::Vetoed {
            summary: stored.clone()
        }
    );
    assert!(r.fake.write_prompts.is_empty(), "redrafted a vetoed issue");
    assert!(r.fake.review_prompts.is_empty());
    assert!(r.fake.validated.is_empty(), "validated a vetoed issue");
    assert!(r.err.contains("vetoed"), "{}", r.err);

    // A listing that does not show the issue must not let the veto through.
    let mut fake = Fake::new(Err("exit code 1: quota exhausted".into()));
    fake.status = None;
    fake.detail = Ok(issue_detail("skipped", &stored));
    let r = run(fake, Some(reviewer()));
    assert_eq!(r.prepared, Prepared::Vetoed { summary: stored });
}

#[test]
fn a_weeks_first_run_drafts_although_the_issue_cannot_be_read_back() {
    // 2026-12-06: `get` exited 5 on the fresh issue and no issue went out.
    let r = run(
        Fake::new(Ok(review_reply("pass", "無", &draft_body()))),
        Some(reviewer()),
    );
    assert!(r.fake.detail.is_err());
    assert_eq!(valid_body(&r.prepared), shaped(&draft_body()));
}

#[test]
fn an_issue_that_must_be_read_back_but_cannot_stops_the_run() {
    for status in [Some("skipped"), Some("drafted"), None] {
        let mut fake = Fake::new(Ok(review_reply("pass", "無", &draft_body())));
        let r = prepare(
            &mut fake,
            "CONTEXT",
            status,
            true,
            None,
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert!(r.unwrap_err().contains("exited 5"), "{status:?}");
        assert!(fake.write_prompts.is_empty(), "{status:?} was drafted");
    }
}

// ── no news to be had ────────────────────────────────────────────────────────

const QUIET: &str = "本週訊號\n本週無顯著訊號。\n對應檢視面向\n傳承。\n本週檢視動作\n確認遺囑版本。";

fn quiet_reply() -> String {
    format!("BEGIN_ISSUE_BODY\n{QUIET}\nEND_ISSUE_BODY")
}

#[test]
fn a_quiet_draft_without_headlines_stops_before_the_review() {
    // 2026-12-27: the search was blocked and an empty issue went out.
    let mut fake = Fake::new(Ok(review_reply("pass", "無", QUIET)));
    fake.writes = vec![quiet_reply()];
    let r = run_with(fake, false, Some(reviewer()));
    assert_eq!(r.prepared, Prepared::NoNews);
    assert!(r.fake.review_prompts.is_empty() && r.fake.validated.is_empty());
}

#[test]
fn a_review_that_leaves_no_signal_without_headlines_stops_too() {
    let fake = Fake::new(Ok(review_reply("revised", "刪除無出處的訊號", QUIET)));
    let r = run_with(fake, false, Some(reviewer()));
    assert_eq!(r.prepared, Prepared::NoNews);
}

#[test]
fn a_quiet_draft_with_headlines_is_a_quiet_week() {
    let mut fake = Fake::new(Ok(review_reply("pass", "無", QUIET)));
    fake.writes = vec![quiet_reply()];
    let r = run_with(fake, true, Some(reviewer()));
    assert_eq!(valid_body(&r.prepared), shaped(QUIET));
}

#[test]
fn news_the_writer_found_itself_goes_out_without_headlines() {
    let fake = Fake::new(Ok(review_reply("pass", "無", &draft_body())));
    let r = run_with(fake, false, Some(reviewer()));
    assert_eq!(valid_body(&r.prepared), shaped(&draft_body()));
}

#[test]
fn the_veto_summary_carries_the_marker_and_the_problems() {
    let s = veto_summary(&["數字 A 無出處".into(), "日期\n與 CONTEXT 不符".into()]);
    assert!(s.starts_with(VETO_MARKER), "{s}");
    assert!(s.contains("數字 A 無出處 | 日期 與 CONTEXT 不符"), "{s}");
}

#[test]
fn only_a_skipped_issue_with_the_marker_is_vetoed() {
    let stored = veto_summary(&["x".into()]);
    for detail in [
        // Skipped for failing validation: retried as before.
        issue_detail(
            "skipped",
            "R1/R2/R3 validation failed after one repair pass; issue skipped",
        ),
        // The owner lifted the veto (`update-body --reset` → planned, summary
        // cleared), or set the status back by hand.
        issue_detail("planned", "-"),
        issue_detail("planned", &stored),
    ] {
        let mut fake = Fake::new(Ok(review_reply("pass", "無", &draft_body())));
        // Read back because the listing did not settle it.
        fake.status = None;
        fake.detail = Ok(detail.clone());
        let r = run(fake, Some(reviewer()));
        assert_eq!(valid_body(&r.prepared), shaped(&draft_body()), "{detail}");
    }
}

// ── citation marker spelling ────────────────────────────────────────────────

#[test]
fn full_width_brackets_are_the_same_placeholder() {
    for spelling in ["［來源 #3］", "【來源 #3】", "[ 來源＃3 ]", "【來源#3】"] {
        assert_eq!(
            citation_markers(&format!("依據{spelling}。"))
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["[來源#3]".to_string()],
            "{spelling}"
        );
    }
}

#[test]
fn a_reviewer_that_adds_a_full_width_placeholder_is_a_failed_review() {
    let added = format!("{}\n依據【來源 #3】", reviewed_body());
    let r = run(
        Fake::new(Ok(review_reply("revised", "- 補上出處", &added))),
        Some(reviewer()),
    );
    assert_fell_back(&r, "[來源#3]");
}

#[test]
fn bracketed_prose_is_not_a_placeholder() {
    for prose in [
        "[來源政策]",
        "【來源說明】",
        "[來源 #]",
        "[來源 #3a]",
        "[來源 #3",
    ] {
        assert!(citation_markers(prose).is_empty(), "{prose}");
    }
}

#[test]
fn a_balanced_parenthesis_is_part_of_the_url() {
    let a = "https://en.wikipedia.org/wiki/Trust_(law)_a";
    let b = "https://en.wikipedia.org/wiki/Trust_(law)_b";
    assert_ne!(citation_markers(a), citation_markers(b));
    assert_eq!(
        citation_markers(&format!("見 {a}。"))
            .into_iter()
            .collect::<Vec<_>>(),
        vec![a]
    );
    // The prose's own closing parenthesis is not.
    let wrapped = "（見 (https://en.wikipedia.org/wiki/Trust_(law))）";
    assert_eq!(
        citation_markers(wrapped).into_iter().collect::<Vec<_>>(),
        vec!["https://en.wikipedia.org/wiki/Trust_(law)"]
    );
}

#[test]
fn trailing_prose_punctuation_is_not_part_of_the_url() {
    for tail in [
        "！", "。", "，", "；", "？", "）", "」", "!", ".", ",", ";", ":", "?", ".」",
    ] {
        assert_eq!(
            citation_markers(&format!("出處 {SRC_A}{tail}")),
            citation_markers(SRC_A),
            "{tail:?}"
        );
    }
}

#[test]
fn a_reviewer_that_adds_an_upper_case_url_is_a_failed_review() {
    let added = format!("{}\n另見 HTTPS://example.com/new", reviewed_body());
    let r = run(
        Fake::new(Ok(review_reply("revised", "- 補上出處", &added))),
        Some(reviewer()),
    );
    assert_fell_back(&r, "https://example.com/new");
}

#[test]
fn the_scheme_is_matched_in_any_case() {
    for spelling in ["HTTP://example.com/a", "Https://example.com/a"] {
        assert_eq!(
            citation_markers(spelling),
            citation_markers(&spelling.to_ascii_lowercase()),
            "{spelling}"
        );
    }
    assert_eq!(citation_markers("HTTPS://example.com/a").len(), 1);
}

#[test]
fn an_apostrophe_inside_a_url_does_not_end_it() {
    let a = "https://example.com/O'Reilly/a";
    let b = "https://example.com/O'Reilly/b";
    assert_ne!(citation_markers(a), citation_markers(b));
    assert_eq!(
        citation_markers(&format!("見 '{a}'。"))
            .into_iter()
            .collect::<Vec<_>>(),
        vec![a]
    );
}

#[test]
fn a_placeholder_number_is_read_as_a_number() {
    assert_eq!(
        citation_markers("[來源 #03]"),
        citation_markers("[來源 #3]")
    );
    assert_eq!(
        citation_markers("【來源＃007】")
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["[來源#7]"]
    );
    assert_ne!(
        citation_markers("[來源 #30]"),
        citation_markers("[來源 #3]")
    );
    assert_eq!(
        citation_markers("[來源 #0]")
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["[來源#0]"]
    );
}

#[test]
fn a_url_that_lost_its_exclamation_mark_is_not_a_new_citation() {
    let draft = draft_body().replace(&format!("{SRC_A}\n"), &format!("{SRC_A}！\n"));
    let mut fake = Fake::new(Ok(review_reply("revised", "- 降級語氣", &reviewed_body())));
    fake.writes = vec![format!("BEGIN_ISSUE_BODY\n{draft}\nEND_ISSUE_BODY")];
    let r = run(fake, Some(reviewer()));
    assert_eq!(valid_body(&r.prepared), shaped(&reviewed_body()));
}

// ── the repair pass may not bring in a source ───────────────────────────────

#[test]
fn a_repair_that_adds_a_citation_is_a_failed_validation() {
    let mut fake = Fake::new(Ok(review_reply("revised", "- 刪除稅率", &reviewed_body())));
    fake.verdicts = vec![false, true];
    fake.writes.push(format!(
        "BEGIN_ISSUE_BODY\n{}\n補充 {SRC_B}\nEND_ISSUE_BODY",
        reviewed_body()
    ));
    let r = run(fake, Some(reviewer()));
    match &r.prepared {
        Prepared::Invalid { report, .. } => {
            assert!(report.contains("repair pass added citation"), "{report}");
            assert!(report.contains(SRC_B), "{report}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(r.fake.validated.len(), 1, "the repaired body was validated");
    assert!(r.err.contains(SRC_B), "{}", r.err);
}

#[test]
fn without_a_review_the_repair_is_held_to_the_draft() {
    let mut fake = Fake::new(Err("unused".into()));
    fake.verdicts = vec![false, true];
    fake.writes.push(format!(
        "BEGIN_ISSUE_BODY\n{}\n依據 ［來源 #9］\nEND_ISSUE_BODY",
        draft_body()
    ));
    let r = run(fake, None);
    assert!(
        matches!(&r.prepared, Prepared::Invalid { report, .. } if report.contains("[來源#9]")),
        "{:?}",
        r.prepared
    );
}

#[test]
fn a_repair_that_keeps_or_drops_citations_goes_on_to_validation() {
    let mut fake = Fake::new(Ok(review_reply("revised", "- 刪除稅率", &reviewed_body())));
    fake.verdicts = vec![false, true];
    let fewer = reviewed_body().replace(SRC_A, "");
    fake.writes
        .push(format!("BEGIN_ISSUE_BODY\n{fewer}\nEND_ISSUE_BODY"));
    let r = run(fake, Some(reviewer()));
    assert_eq!(valid_body(&r.prepared), shaped(&fewer));
    assert_eq!(r.fake.validated.len(), 2);
}

// ── config shape ────────────────────────────────────────────────────────────

#[test]
fn a_section_that_is_not_an_object_is_an_error() {
    for section in [json!([]), json!("anthropic"), json!(4), json!(true)] {
        let e = reviewer_from(&cfg(section.clone())).unwrap_err();
        assert!(
            e.contains("skills.liko_finance_weekly must be an object"),
            "{section}: {e}"
        );
    }
}

#[test]
fn skills_that_is_not_an_object_is_an_error() {
    for skills in [json!([]), json!("x")] {
        let e = reviewer_from(&json!({ "skills": skills })).unwrap_err();
        assert!(e.contains("skills must be an object"), "{skills}: {e}");
    }
}

#[test]
fn a_null_section_or_skills_is_unset() {
    assert_eq!(reviewer_from(&json!({ "skills": null })), Ok(None));
    assert_eq!(reviewer_from(&cfg(json!(null))), Ok(None));
    assert_eq!(reviewer_from(&json!({ "skills": {} })), Ok(None));
}
