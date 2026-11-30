//! Draft, review, store, publish.

use crate::agent::{self, Output};
use crate::config::ModelChoice;
use claw_core::sanitize::strip_agent_artifacts;

/// The outcome of the two agent passes.
pub enum Draft {
    /// A body worth storing, plus the line recorded as `validation_summary`.
    Reviewed {
        body: String,
        validation_summary: String,
    },
    /// Neither pass produced something publishable.
    Failed { code: i32, reason: String },
}

/// Write, then review.
///
/// A failed checklist aborts. It is tempting to publish the unreviewed draft
/// and mark it degraded — an earlier version of this skill did, and its own
/// tests were written to forbid it. The checklist is the only thing standing
/// between a first draft and the reader; skipping it and labelling the result
/// makes the label the only difference between reviewed and not.
///
/// Both passes are sanitised. The writer's output is cleaned *before* it goes
/// into the checklist prompt, so a stray `<ncchoices>` block cannot become
/// something the reviewer is asked to reason about; and the checklist's own
/// output is cleaned again before it is stored. Neither pass collapses blank
/// lines: this is an article body, where they are paragraph breaks.
///
/// `reviewers` are tried in order on the same prompt, and the first that
/// succeeds supplies the body: a configured reviewer (Claude on the monthly
/// API credits) first, nullclaw's default model behind it, so a reviewer that
/// is out of credit or down costs a retry, not the week's article. Only when
/// every reviewer fails does the run abort as above.
pub fn write_and_review(
    writer_prompt: &str,
    checklist_template: &str,
    write: &dyn Fn(&str) -> Output,
    reviewers: &[&dyn Fn(&str) -> Output],
    out: &mut impl std::io::Write,
    err: &mut impl std::io::Write,
) -> Draft {
    let writer = write(writer_prompt);
    if writer.code != 0 {
        let _ = write!(out, "{}", writer.stdout);
        let _ = write!(err, "{}", writer.stderr);
        let reason = writer.failure_reason();
        let _ = writeln!(err, "ERROR: writer agent failed: {reason}");
        return Draft::Failed { code: 1, reason };
    }

    let draft = strip_agent_artifacts(&writer.stdout, false);
    if draft.trim().is_empty() {
        let reason = "writer agent exited 0 with no draft".to_string();
        let _ = writeln!(err, "ERROR: {reason}");
        return Draft::Failed { code: 1, reason };
    }
    let prompt = crate::prompt::checklist(checklist_template, &draft);
    let mut last: Option<Output> = None;
    for (i, review) in reviewers.iter().enumerate() {
        let checklist = review(&prompt);
        let checklist = if checklist.code == 0 {
            let body = strip_agent_artifacts(&checklist.stdout, false);
            match too_short(&body, &draft) {
                None => {
                    return Draft::Reviewed {
                        body,
                        validation_summary: "checklist passed".to_string(),
                    }
                }
                Some(why) => Output {
                    code: 1,
                    stdout: checklist.stdout,
                    stderr: why,
                },
            }
        } else {
            checklist
        };
        if i + 1 < reviewers.len() {
            let _ = writeln!(
                err,
                "[checklist] reviewer {} failed: {}; trying the next",
                i + 1,
                checklist.failure_reason()
            );
        }
        last = Some(checklist);
    }

    let (code, reason) = match last {
        Some(c) => (c.code, c.failure_reason()),
        None => (1, "no reviewer configured".to_string()),
    };
    let _ = writeln!(err, "[checklist] degraded: {reason}");
    Draft::Failed {
        code,
        reason: format!("checklist phase degraded: {reason}"),
    }
}

/// Exit code 0 is not proof of a review. nullclaw exits 0 with an empty reply
/// on a refusal and on several of its own config errors, and the checklist's
/// output *is* the article: a reply far shorter than the draft it was given
/// is a note about the article, not the article, and must not be published.
fn too_short(body: &str, draft: &str) -> Option<String> {
    let (got, given) = (body.trim().chars().count(), draft.trim().chars().count());
    if got == 0 {
        return Some("exited 0 with an empty reply".to_string());
    }
    if got * 2 < given {
        return Some(format!(
            "exited 0 but returned {got} characters for a {given}-character draft"
        ));
    }
    None
}

pub fn run_agent(prompt: &str) -> Output {
    agent::run(prompt, agent::TIMEOUT, None)
}

pub fn run_agent_on(choice: &ModelChoice) -> impl Fn(&str) -> Output + '_ {
    move |prompt| agent::run(prompt, agent::TIMEOUT, Some(choice))
}
