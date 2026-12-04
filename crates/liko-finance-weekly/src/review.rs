//! The reviewer's reply, and what the program refuses to take on trust from it.
//!
//! The reviewer is asked for a verdict, a problem list and a full revised body,
//! and is told it may only delete, soften or correct. Being told is not being
//! bound, so the checks that matter are made here, in code:
//!
//! - the AI disclosure line is removed before review and re-attached after,
//!   by [`with_disclosure`], whatever the reviewer did with it;
//! - the citation markers of the revised body must be a subset of the draft's
//!   — a new marker means the reviewer introduced a source, which is adding a
//!   fact, and the review is discarded;
//! - a reply that does not parse, or parses to an empty body, is a failed
//!   review, never a body.
//!
//! A failed review publishes the unreviewed draft (owner's decision on
//! yanggf8/claw-skills#1); only an `unfixable` verdict stops the issue.

use std::collections::BTreeSet;
use std::io::Write;

use crate::proc::{issue_title, paragraphs, with_disclosure, AI_DISCLOSURE};

pub const SKILL: &str = "liko-finance-weekly";

const VERDICT: (&str, &str) = ("BEGIN_REVIEW_VERDICT", "END_REVIEW_VERDICT");
const PROBLEMS: (&str, &str) = ("BEGIN_REVIEW_PROBLEMS", "END_REVIEW_PROBLEMS");
const BODY: (&str, &str) = ("BEGIN_ISSUE_BODY", "END_ISSUE_BODY");
const TITLE_BEGIN: &str = "BEGIN_ISSUE_TITLE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to change.
    Pass,
    /// Problems found and fixed by deleting, softening or correcting.
    Revised,
    /// A factual problem the reviewer cannot fix by those means.
    Unfixable,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Revised => "revised",
            Verdict::Unfixable => "unfixable",
        }
    }
}

/// A reply that parsed. `body` is the raw revised body, present for
/// `pass` / `revised`; `title` is the title block, if the reply carried one.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub verdict: Verdict,
    pub problems: Vec<String>,
    pub body: Option<String>,
    pub title: Option<Result<String, String>>,
}

/// What came of the review step.
#[derive(Debug, Clone, PartialEq)]
pub enum Review {
    /// No reviewer configured; the step did not run.
    NotConfigured,
    /// The reviewed body replaced the draft.
    Reviewed {
        verdict: Verdict,
        problems: Vec<String>,
    },
    /// The review failed; the unreviewed draft goes on.
    Skipped { reason: String },
    /// The reviewer found a problem it could not fix; nothing is published.
    Rejected { problems: Vec<String> },
}

impl Review {
    /// One line for `--dry-run` and the log.
    pub fn summary(&self) -> String {
        match self {
            Review::NotConfigured => "not configured".into(),
            Review::Reviewed { verdict, problems } => {
                format!("{} ({} problems)", verdict.as_str(), problems.len())
            }
            Review::Skipped { reason } => format!("skipped: {reason}"),
            Review::Rejected { problems } => {
                format!("unfixable ({} problems)", problems.len())
            }
        }
    }
}

/// The text between `begin` and `end`. Both markers are required: unlike the
/// draft (see [`crate::proc::body_between`]), a reviewer reply that was cut
/// off is not a usable answer — the draft it would replace is.
fn block<'a>(reply: &'a str, (begin, end): (&str, &str)) -> Option<&'a str> {
    let start = reply.find(begin)? + begin.len();
    let len = reply[start..].find(end)?;
    Some(reply[start..start + len].trim())
}

/// The draft body as the reviewer sees it: without the disclosure line, which
/// is not the reviewer's to edit.
pub fn without_disclosure(body: &str) -> String {
    body.split("\n\n")
        .filter(|para| para.trim() != AI_DISCLOSURE)
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn parse_reply(reply: &str) -> Result<Reply, String> {
    let verdict_text = block(reply, VERDICT).ok_or("no verdict block")?;
    let verdict = match verdict_text.to_ascii_lowercase().as_str() {
        "pass" => Verdict::Pass,
        "revised" => Verdict::Revised,
        "unfixable" => Verdict::Unfixable,
        other => return Err(format!("unknown verdict {other:?}")),
    };

    let problems: Vec<String> = block(reply, PROBLEMS)
        .ok_or("no problems block")?
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '・', '•']).trim())
        .filter(|l| !l.is_empty() && !matches!(*l, "無" | "（無）" | "(無)" | "none"))
        .map(str::to_string)
        .collect();

    if verdict == Verdict::Unfixable {
        // Stopping an issue is the one outcome the owner must be able to act
        // on, and an unexplained stop is not actionable.
        if problems.is_empty() {
            return Err("unfixable verdict with no problems listed".into());
        }
        return Ok(Reply {
            verdict,
            problems,
            body: None,
            title: None,
        });
    }

    // Completeness is checked as "the body block closed and kept something",
    // not as a length ratio against the draft. mindfulness-spirit rejects a
    // revision shorter than half its draft, which suits an essay; here the
    // right review of an over-claiming finance issue is often to delete most
    // of it (issue #1 §5), and a ratio would throw that review away. A body
    // that is truncated loses its END marker; one that is gutted still has to
    // pass validate-body's three mandatory sections downstream.
    let body = block(reply, BODY).ok_or("no closed issue body block")?;
    if without_disclosure(&paragraphs(body)).trim().is_empty() {
        return Err("empty issue body".into());
    }
    let title = reply.contains(TITLE_BEGIN).then(|| issue_title(reply));
    Ok(Reply {
        verdict,
        problems,
        body: Some(body.to_string()),
        title,
    })
}

/// The citation markers in `text`: persona-core's `[來源 #N]` placeholders
/// and every http(s) URL. Either one appearing in the revised body without
/// being in the draft means the reviewer brought in a source.
///
/// Both kinds are normalised, so a marker that only changed its spelling is
/// still the same marker — and a marker the reviewer added in another spelling
/// is still caught:
///
/// - placeholders are matched by their grammar, `來源` + optional spaces +
///   `#` + digits, inside `[ ]`, `［ ］` or `【 】` (and `＃` for `#`), and
///   come back as `[來源#N]` with N read as a number (`#03` is `#3`).
///   `[來源政策]` is prose, not a marker;
/// - a URL starts at `http://` or `https://` in any case, recorded with the
///   scheme lowercased;
/// - a URL ends at whitespace, a double quote or bracket, CJK punctuation, or a `)`
///   that closes nothing inside the URL — `…/a_(b)` keeps its `(b)` — and
///   trailing prose punctuation (`.` `,` `！` `。` …) is not part of it.
pub fn citation_markers(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    placeholders(text, &mut out);
    urls(text, &mut out);
    out
}

/// The markers in `new` that are not in `base`, in order.
pub fn added_markers(new: &str, base: &str) -> Vec<String> {
    citation_markers(new)
        .difference(&citation_markers(base))
        .cloned()
        .collect()
}

fn placeholders(text: &str, out: &mut BTreeSet<String>) {
    let chars: Vec<char> = text
        .chars()
        .map(|c| match c {
            '［' | '【' => '[',
            '］' | '】' => ']',
            '＃' => '#',
            c => c,
        })
        .collect();
    let at = |i: usize| chars.get(i).copied();
    let skip_spaces = |mut i: usize| {
        while at(i).is_some_and(char::is_whitespace) {
            i += 1;
        }
        i
    };
    for open in (0..chars.len()).filter(|&i| chars[i] == '[') {
        let mut i = skip_spaces(open + 1);
        if at(i) != Some('來') || at(i + 1) != Some('源') {
            continue;
        }
        i = skip_spaces(i + 2);
        if at(i) != Some('#') {
            continue;
        }
        i += 1;
        let digits_start = i;
        while at(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        if i == digits_start {
            continue;
        }
        // The number, not its spelling: persona-core parses `#03` as source
        // 3, so `[來源 #03]` and `[來源 #3]` are one marker.
        let digits: String = chars[digits_start..i].iter().collect();
        let n = match digits.trim_start_matches('0') {
            "" => "0",
            n => n,
        };
        if at(skip_spaces(i)) == Some(']') {
            out.insert(format!("[來源#{n}]"));
        }
    }
}

/// Prose punctuation that may follow a URL but is never its last character.
/// `'` is here and not in [`ends_url`]: inside a path it is part of the URL
/// (`/O'Reilly/a`), and only a closing quote after it is prose.
const TRAILING: &[char] = &[
    '.', ',', ';', ':', '!', '?', '\'', '。', '，', '、', '；', '：', '！', '？', '）', '」', '』',
];

/// Characters that end a URL wherever they appear.
fn ends_url(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            ']' | '>'
                | '<'
                | '"'
                | '「'
                | '」'
                | '『'
                | '』'
                | '，'
                | '。'
                | '、'
                | '；'
                | '：'
                | '！'
                | '？'
                | '（'
                | '）'
                | '【'
                | '】'
                | '［'
                | '］'
        )
}

fn urls(text: &str, out: &mut BTreeSet<String>) {
    // The scheme is case-insensitive: `HTTPS://x` is the same source as
    // `https://x`, and must not slip past as no URL at all. ASCII lowering
    // keeps every byte offset, so positions found in `lower` index `text`.
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(k) = lower[from..].find("http") {
        let i = from + k;
        let scheme_len = ["https://", "http://"]
            .iter()
            .find(|s| lower[i..].starts_with(**s))
            .map(|s| s.len());
        let Some(scheme_len) = scheme_len else {
            from = i + "http".len();
            continue;
        };
        let tail = &text[i..];
        let mut depth = 0usize;
        let mut end = tail.len();
        for (j, c) in tail.char_indices() {
            if ends_url(c) {
                end = j;
                break;
            }
            match c {
                '(' => depth += 1,
                // A `)` that closes nothing opened inside the URL belongs
                // to the prose around it: `(見 https://x/a)`.
                ')' if depth == 0 => {
                    end = j;
                    break;
                }
                ')' => depth -= 1,
                _ => {}
            }
        }
        let url = tail[..end].trim_end_matches(TRAILING);
        if url.len() > scheme_len {
            out.insert(format!(
                "{}{}",
                &lower[i..i + scheme_len],
                &url[scheme_len..]
            ));
        }
        from = i + end.max(scheme_len);
    }
}

/// The outcome of a review, with the body and title that go on.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub review: Review,
    pub body: String,
    pub title: Option<String>,
}

/// Apply the program's checks to the reviewer's `reply`.
///
/// `draft` is the body as drafted, disclosure included; `draft_title` is the
/// headline the draft produced. On any failure the draft and its title come
/// back unchanged, with the reason.
pub fn check(draft: &str, draft_title: Option<&str>, reply: Result<String, String>) -> Checked {
    let skipped = |reason: String| Checked {
        review: Review::Skipped { reason },
        body: draft.to_string(),
        title: draft_title.map(str::to_string),
    };
    let reply = match reply {
        Ok(r) => r,
        Err(e) => return skipped(format!("reviewer call failed: {e}")),
    };
    let parsed = match parse_reply(&reply) {
        Ok(p) => p,
        Err(e) => return skipped(format!("reviewer reply unusable: {e}")),
    };
    if parsed.verdict == Verdict::Unfixable {
        return Checked {
            review: Review::Rejected {
                problems: parsed.problems,
            },
            body: draft.to_string(),
            title: draft_title.map(str::to_string),
        };
    }

    let body = with_disclosure(&paragraphs(parsed.body.as_deref().unwrap_or_default()));
    let added = added_markers(&body, draft);
    if !added.is_empty() {
        return skipped(format!(
            "reviewer added citation marker(s) not in the draft: {}",
            added.join(" ")
        ));
    }

    // The checklist asks the reviewer to tone down a headline the body cannot
    // support, so a softened title is taken. A draft that had no title does
    // not get one from the reviewer (that would be adding, not revising), and
    // a title block the reviewer garbled drops the title rather than keeping
    // the one it objected to: persona-core then uses the stream's own title.
    let title = match (draft_title, parsed.title) {
        (None, _) => None,
        (Some(t), None) => Some(t.to_string()),
        (Some(_), Some(Ok(t))) => Some(t),
        (Some(_), Some(Err(_))) => None,
    };
    Checked {
        review: Review::Reviewed {
            verdict: parsed.verdict,
            problems: parsed.problems,
        },
        body,
        title,
    }
}

/// Make the outcome visible where the owner will see it.
///
/// A skipped review goes to **both** streams: stderr is what the cron DB
/// records, stdout is the cron output the owner is sent. It is a
/// `[skill-event]` fallback line, the format `claw_core::marker` already uses
/// for "ran on the fallback path", so one grep finds every degraded run.
/// Leaving it out of either stream is how a quota that ran dry would turn into
/// weeks of silently unreviewed issues (issue #1 §5).
///
/// An unfixable verdict lists the reviewer's problems on both, since that list
/// is the only thing the owner can act on.
pub fn announce(review: &Review, out: &mut impl Write, err: &mut impl Write) {
    match review {
        Review::Skipped { reason } => {
            let reason = one_line(reason);
            for w in [out as &mut dyn Write, err as &mut dyn Write] {
                let _ = claw_core::marker::emit_fallback(
                    SKILL,
                    "the reviewed body",
                    "the unreviewed draft",
                    &reason,
                    "this week's issue, which was published without review",
                    None,
                    &mut &mut *w,
                );
            }
        }
        Review::Rejected { problems } => {
            for w in [out as &mut dyn Write, err as &mut dyn Write] {
                let _ = writeln!(
                    w,
                    "[{SKILL}] reviewer verdict: unfixable; issue not published. Problems:"
                );
                for p in problems {
                    let _ = writeln!(w, "- {}", one_line(p));
                }
                let _ = w.flush();
            }
        }
        Review::NotConfigured | Review::Reviewed { .. } => {}
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Opens the validation summary of an issue the reviewer vetoed.
///
/// The veto has to outlive the run. nullclaw's `retry_once` re-runs a failed
/// job, `streams issues prepare` hands back the same issue whatever its
/// status, and a redraft whose review then *failed* would publish unreviewed
/// — the one thing the owner ruled out for an unfixable problem
/// (yanggf8/claw-skills#1). The veto is `status=skipped` plus this marker
/// opening the summary, and nothing else: ordinary `update-body` calls keep
/// the summary, but any manual change of either field lifts the veto. That is
/// the owner's override path, deliberately; `update-body <id> --reset` is the
/// documented way. See [`crate::issues::veto_of`] for the read side.
pub const VETO_MARKER: &str = "[reviewer-veto]";

/// The validation summary stored on an issue the reviewer vetoed.
pub fn veto_summary(problems: &[String]) -> String {
    let listed: Vec<String> = problems.iter().map(|p| one_line(p)).collect();
    format!(
        "{VETO_MARKER} reviewer found an unfixable factual problem; issue skipped. Problems: {}",
        listed.join(" | ")
    )
}
