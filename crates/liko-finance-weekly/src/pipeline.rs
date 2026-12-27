//! Draft → review → validate → one repair pass, behind a seam.
//!
//! Everything this sequence touches outside the process — the stored issue,
//! the drafting agent, the reviewer, persona-core's `validate-body` — goes
//! through [`Steps`], so
//! the decisions it makes (which body is validated, when the draft goes out
//! unreviewed, when nothing goes out) are tested without running nullclaw or
//! persona-core. Writing the body back and publishing stay in `main.rs`: they
//! act on the [`Prepared::Valid`] body and decide nothing.

use std::io::Write;

use crate::config::ModelChoice;
use crate::headlines::says_no_signal;
use crate::issues::{needs_veto_check, veto_of};
use crate::proc::{body_between, issue_title, paragraphs, with_disclosure};
use crate::prompts;
use crate::review::{self, announce, Review};

/// The outside world, as this sequence sees it.
pub trait Steps {
    /// `streams issues get <id>`: the stored issue, read for a standing veto.
    /// Not called for a `planned` issue ([`needs_veto_check`]).
    fn issue_detail(&mut self) -> Result<String, String>;
    /// The drafting model, for the draft and for the repair pass.
    fn write(&mut self, prompt: &str) -> Result<String, String>;
    /// The configured reviewer model.
    fn review(&mut self, prompt: &str, reviewer: &ModelChoice) -> Result<String, String>;
    /// `validate-body`: `(passed, report)`. `Err` only when it could not run.
    fn validate(&mut self, body: &str) -> Result<(bool, String), String>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prepared {
    /// Passed validation; write it back and publish it.
    Valid {
        body: String,
        title: Option<String>,
        review: Review,
    },
    /// Still failing validation after the repair pass.
    Invalid { report: String, review: Review },
    /// The reviewer found a factual problem it could not fix.
    Rejected { problems: Vec<String> },
    /// No headlines could be fetched and the issue says the week had no
    /// signal: that is a failed news search, not a quiet week.
    NoNews,
    /// An earlier run's reviewer vetoed this issue; nothing was drafted.
    Vetoed { summary: String },
}

fn say(err: &mut impl Write, msg: &str) {
    let _ = writeln!(err, "[liko-finance-weekly] {msg}");
}

/// `status` is the issue's status in this run's `streams issues list`;
/// `have_headlines` is whether `context` carries this week's headlines.
pub fn prepare(
    steps: &mut impl Steps,
    context: &str,
    status: Option<&str>,
    have_headlines: bool,
    reviewer: Option<&ModelChoice>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<Prepared, String> {
    // Before the draft: a vetoed issue must not be redrafted, because a
    // redraft whose review then fails would publish unreviewed.
    if needs_veto_check(status) {
        if let Some(summary) = veto_of(&steps.issue_detail()?) {
            say(
                err,
                &format!("issue vetoed by an earlier review: {summary}"),
            );
            return Ok(Prepared::Vetoed { summary });
        }
    }

    say(err, "stage: draft start (agent call)");
    let reply = steps.write(&prompts::DRAFT.replace("{context}", context))?;
    let draft = with_disclosure(&paragraphs(&body_between(
        &reply,
        "BEGIN_ISSUE_BODY",
        "END_ISSUE_BODY",
    )));
    say(err, &format!("stage: draft done ({} chars)", draft.len()));
    let no_news = |body: &str| !have_headlines && says_no_signal(body);
    if no_news(&draft) {
        return Ok(Prepared::NoNews);
    }
    let draft_title = match issue_title(&reply) {
        Ok(t) => {
            say(err, &format!("title: {t}"));
            Some(t)
        }
        Err(e) => {
            say(
                err,
                &format!("title: none ({e}); publishing with the default title"),
            );
            None
        }
    };

    let (review, mut body, title) = match reviewer {
        None => (Review::NotConfigured, draft, draft_title),
        Some(r) => {
            say(
                err,
                &format!("stage: review start ({} / {})", r.provider, r.model),
            );
            // Context last: it comes from persona-core records, and braces in
            // it must not be taken for this prompt's placeholders.
            let prompt = prompts::REVIEW
                .replace("{title}", draft_title.as_deref().unwrap_or("（無）"))
                .replace("{body}", &review::without_disclosure(&draft))
                .replace("{context}", context);
            let checked = review::check(&draft, draft_title.as_deref(), steps.review(&prompt, r));
            say(
                err,
                &format!("stage: review done ({})", checked.review.summary()),
            );
            announce(&checked.review, out, err);
            (checked.review, checked.body, checked.title)
        }
    };
    if let Review::Rejected { problems } = review {
        return Ok(Prepared::Rejected { problems });
    }

    say(err, "stage: validate start");
    let (mut passed, mut report) = steps.validate(&body)?;
    say(err, &format!("stage: validate done (passed={passed})"));

    if !passed {
        say(
            err,
            "stage: repair start (initial validation failed, one repair pass)",
        );
        let prompt = prompts::REPAIR
            .replace("{body}", &body)
            .replace("{validation_report}", &report);
        let reply = steps.write(&prompt)?;
        let repaired = with_disclosure(&paragraphs(&body_between(
            &reply,
            "BEGIN_ISSUE_BODY",
            "END_ISSUE_BODY",
        )));
        say(
            err,
            &format!("stage: repair done ({} chars)", repaired.len()),
        );
        // The repair pass is the drafting model again, told to fix format
        // only. A source it brings in is a fact nobody reviewed — the review
        // check, applied to the body it was handed.
        let added = review::added_markers(&repaired, &body);
        if !added.is_empty() {
            let report = format!(
                "repair pass added citation marker(s) not in the body it repaired: {}",
                added.join(" ")
            );
            say(err, &report);
            return Ok(Prepared::Invalid { report, review });
        }
        body = repaired;
        say(err, "stage: re-validate start");
        (passed, report) = steps.validate(&body)?;
        say(err, &format!("stage: re-validate done (passed={passed})"));
    }

    // Again on the final body: the review can delete the last signal.
    if no_news(&body) {
        return Ok(Prepared::NoNews);
    }

    Ok(if passed {
        Prepared::Valid {
            body,
            title,
            review,
        }
    } else {
        Prepared::Invalid { report, review }
    })
}
