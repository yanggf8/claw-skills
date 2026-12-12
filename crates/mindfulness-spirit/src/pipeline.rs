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
/// API credits) first, the fallback behind it (see [`reviewer_chain`]), so a
/// reviewer that is out of credit or down costs a retry, not the week's
/// article. Only when every reviewer fails does the run abort as above.
///
/// Each pass's raw stdout and stderr are handed to `record` as it finishes —
/// `draft.md`/`writer.stderr` for the writer, `review-N.md`/`review-N.stderr`
/// for the Nth reviewer — on success and on failure alike, because the
/// operator preview is only the first 200 bytes of the last stderr line
/// (nullclaw's `gateway.zig` `stderr_preview`) and a lost draft is otherwise
/// unrecoverable. `record` is the seam that keeps this testable without the
/// real work directory; a record that fails warns on stderr and never
/// changes the outcome. `work_dir` is only named in the failure lines, which
/// is where an operator goes looking for those files.
pub fn write_and_review(
    writer_prompt: &str,
    checklist_template: &str,
    write: &dyn Fn(&str) -> Output,
    reviewers: &[&dyn Fn(&str) -> Output],
    work_dir: &std::path::Path,
    record: &dyn Fn(&str, &str) -> Result<(), String>,
    err: &mut impl std::io::Write,
) -> Draft {
    let writer = write(writer_prompt);
    save(record, work_dir, "draft.md", &writer.stdout, err);
    save(record, work_dir, "writer.stderr", &writer.stderr, err);
    if writer.code != 0 {
        // No dump of the raw streams to the cron output: they are in the
        // work directory now. The operator sees only the first 200 bytes of
        // the last stderr line, so the path goes first and the reason is cut
        // to its last 110 bytes — the whole line fits the preview, tail and
        // all. The full reason stays in `Draft::Failed::reason`.
        let reason = writer.failure_reason();
        let _ = writeln!(
            err,
            "ERROR: writer agent failed: {} | {}",
            work_dir.display(),
            tail_bytes(&reason, 110)
        );
        return Draft::Failed { code: 1, reason };
    }

    let draft = strip_agent_artifacts(&writer.stdout, false);
    if draft.trim().is_empty() {
        let reason = "writer agent exited 0 with no draft".to_string();
        let _ = writeln!(
            err,
            "ERROR: writer agent failed: {} | {}",
            work_dir.display(),
            tail_bytes(&reason, 110)
        );
        return Draft::Failed { code: 1, reason };
    }
    let prompt = crate::prompt::checklist(checklist_template, &draft);
    let mut last: Option<Output> = None;
    let mut reasons: Vec<String> = Vec::new();
    for (i, review) in reviewers.iter().enumerate() {
        let checklist = review(&prompt);
        save(
            record,
            work_dir,
            &format!("review-{}.md", i + 1),
            &checklist.stdout,
            err,
        );
        save(
            record,
            work_dir,
            &format!("review-{}.stderr", i + 1),
            &checklist.stderr,
            err,
        );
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
        let reason = checklist.failure_reason();
        // Every reviewer's FULL reason gets its own earlier line — the last
        // one included — because the final line below can carry only the
        // last 55 bytes of each. `; trying the next` when there is a next.
        if i + 1 < reviewers.len() {
            let _ = writeln!(
                err,
                "[checklist] reviewer {} failed: {reason}; trying the next",
                i + 1
            );
        } else {
            let _ = writeln!(err, "[checklist] reviewer {} failed: {reason}", i + 1);
        }
        reasons.push(reason);
        last = Some(checklist);
    }

    let code = last.map(|c| c.code).unwrap_or(1);
    // One line, last on stderr, shaped to survive the operator preview (the
    // first 200 bytes of the last line): the work directory first, then each
    // reviewer's reason cut to its last 55 bytes. The full reasons are the
    // earlier lines above and stay whole in `Draft::Failed::reason`.
    let combined = if reasons.is_empty() {
        "no reviewer configured".to_string()
    } else {
        reasons
            .iter()
            .enumerate()
            .map(|(i, r)| format!("reviewer {}: {r}", i + 1))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let degraded = if reasons.is_empty() {
        format!(
            "[checklist] degraded: {} | no reviewer configured",
            work_dir.display()
        )
    } else {
        let parts: Vec<String> = reasons
            .iter()
            .enumerate()
            .map(|(i, r)| format!("{}: {}", i + 1, tail_bytes(r, 55)))
            .collect();
        format!(
            "[checklist] degraded: {} | {}",
            work_dir.display(),
            parts.join(" | ")
        )
    };
    let _ = writeln!(err, "{degraded}");
    Draft::Failed {
        code,
        reason: format!(
            "checklist phase degraded: {combined}; work directory: {}",
            work_dir.display()
        ),
    }
}

/// The last `max` bytes of `s`, never starting inside a UTF-8 character:
/// the cut advances to the next char boundary, so a multi-byte reason is
/// shortened, never split.
fn tail_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

/// Hand one raw pass stream to the recorder. A failure to save warns and
/// goes no further: the evidence is a diagnostic, and must never change
/// whether a draft was written, reviewed or shipped.
fn save(
    record: &dyn Fn(&str, &str) -> Result<(), String>,
    work_dir: &std::path::Path,
    name: &str,
    body: &str,
    err: &mut impl std::io::Write,
) {
    if let Err(e) = record(name, body) {
        let _ = writeln!(
            err,
            "Warning: could not save {name} in {}: {e}",
            work_dir.display()
        );
    }
}

/// The reviewer chain as model choices, tried in order: a configured reviewer
/// first, then the fallback behind it — the pinned writer's model when one is
/// set, else nullclaw's default (`None`). With no configured reviewer the
/// fallback is the only reviewer.
pub fn reviewer_chain<'a>(
    reviewer: Option<&'a ModelChoice>,
    writer: Option<&'a ModelChoice>,
) -> Vec<Option<&'a ModelChoice>> {
    let mut chain = Vec::new();
    if let Some(r) = reviewer {
        chain.push(Some(r));
    }
    chain.push(writer);
    chain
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

pub fn run_agent_on(choice: ModelChoice) -> impl Fn(&str) -> Output {
    move |prompt| agent::run(prompt, agent::TIMEOUT, Some(&choice))
}
