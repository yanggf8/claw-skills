---
name: liko-finance-weekly
description: Draft, validate, and publish the weekly liko-finance cross-border wealth signal stream
always: false
---

# liko-finance-weekly

Runs the weekly `weekly-intl-wealth-signals` stream for the
`liko-finance` persona.

The skill delegates durable state and delivery to `persona-core`; it does
not call raw SQL, raw dev.to `curl`, or Telegram APIs directly.

## Script

```
~/.nullclaw/skills/liko-finance-weekly/bin/liko-finance-weekly
```

## Usage

Dry run:

```bash
~/.nullclaw/skills/liko-finance-weekly/bin/liko-finance-weekly --dry-run
```

Live weekly run (`--site-url` is required; the issue is read at
`<site-url>/weekly-intl-wealth-signals/<target_date>/`):

```bash
~/.nullclaw/skills/liko-finance-weekly/bin/liko-finance-weekly --site-url https://wealth.ahexagram.com
```

## Workflow

1. `persona-core streams issues prepare weekly-intl-wealth-signals`
2. `persona-core personas get liko-finance`
3. `persona-core streams get weekly-intl-wealth-signals`
4. The stream-specific source policy is the `source_policy` field of the record
   step 3 already printed — level_1 / level_2 / level_3 with what each may be
   used for. There is no separate file; an earlier version of this line pointed
   at one that never existed.
   The run also fetches this week's headlines itself (Google News RSS, no key;
   the searches are `headlines::SEARCHES`) and adds them to the context as
   `THIS_WEEK_HEADLINES`. If none could be fetched and the draft or the reviewed
   body says 「無顯著訊號」, the news search failed: the issue is marked
   `skipped`, nothing is published, and the run reports failed.
5. Ask the nullclaw agent to draft exactly one issue body in liko's voice,
   plus a one-line headline for the issue (between `BEGIN_ISSUE_TITLE` /
   `END_ISSUE_TITLE`). When `skills.liko_finance_weekly.writer_provider` and
   `writer_model` are both set in the same config, the draft **and** the
   repair pass in step 7 run on that model (`nullclaw agent --provider …`
   `--model …` — only those two flags are added to the usual call; no
   `--isolated`, no `--no-tools`, because this writer may rely on tools and
   memory). Unset, both passes use nullclaw's default model exactly as
   before. The pair follows the reviewer pair's rules — both or neither,
   null/blank is unset, a non-string is an error naming the key — and both
   pairs are read once at start-up, so a bad value fails the run before
   `prepare`, not after an issue exists. The run logs `writer: <p> / <m>` or
   `writer: nullclaw default` beside the reviewer line. Pinning by explicit
   `--provider`/`--model` also turns off nullclaw's own fallback chain for
   that call (`applyFallbackPolicy` in `~/nullclaw/src/agent/cli.zig` clears
   `fallback_providers` and `model_fallbacks` whenever an explicit model is
   given): if the pinned writer is down or rate-limited, the draft fails and
   nothing is published that week, rather than falling back to another model.
   The `checklist_*` reviewer call is the same — there is no second model
   behind the pinned reviewer within that call (the draft simply goes on
   unreviewed, step 6).
6. **Review (optional).** When `skills.liko_finance_weekly.checklist_provider`
   and `checklist_model` are both set in the nullclaw config (`$CLAW_CONFIG`,
   default `~/.nullclaw/config.json`), the draft — without the AI disclosure
   line — goes to `nullclaw agent --isolated --provider … --model …` with the
   finance checklist (traceable numbers, source-level compliance, no
   certainty or personal advice, jurisdiction and date for tax/legal claims,
   headline no stronger than the body, liko's own voice). The reply is
   `BEGIN_REVIEW_VERDICT` (`pass` / `revised` / `unfixable`),
   `BEGIN_REVIEW_PROBLEMS`, `BEGIN_ISSUE_TITLE`, `BEGIN_ISSUE_BODY` blocks; the
   reviewer may only delete, soften or correct. Writer and reviewer share two
   rules: every signal carries its event date, one more than seven days before
   the target date is marked as not this week's news, and ordinary wording is
   Chinese, not English. For the first the reviewer may add a date found in the
   context. The program re-attaches the
   disclosure line and rejects a revision that adds any citation marker
   not in the draft. Markers are normalised before comparing: `[來源 #N]`
   also in `［ ］` / `【 】` brackets (`[來源政策]` is prose, not a marker), and
   URLs keep a balanced `(…)` but not trailing prose punctuation (ASCII or
   full-width). No length floor: deleting most of an over-claiming issue is a
   valid review.
   - `pass` / `revised` → the reviewed body goes on to validation.
   - Call failed, timed out (`--agent-timeout` bounds the reviewer's exit
     and the draining of its output together), unparseable, or a new
     citation marker → the
     unreviewed draft goes on, and a `[skill-event] liko-finance-weekly skill
     fell back from the reviewed body to the unreviewed draft because …` line
     is printed on **both** stderr and stdout.
   - `unfixable` → nothing is published; the issue is marked `skipped` with a
     validation summary that opens with `[reviewer-veto]` and lists the
     problems, the problem list is printed on stdout and stderr, and the run
     reports `[skill-status:failed]`.
   - **The veto sticks.** Unless the issue is `planned`, a
     run reads it back with `streams issues get <id>` before drafting (a
     freshly prepared issue is `planned` and has no deliverable for `get` to
     read); an issue that is `skipped`
     with a `[reviewer-veto]` summary is not redrafted, reviewed or
     published, and the run reports `[skill-status:failed]` naming the veto.
     Without this, running the job again would redraft the same issue and,
     if that review failed, publish it unreviewed. An issue skipped for
     failing validation carries no marker and is retried as before. The
     veto lives in those two fields — `status=skipped` and the
     `[reviewer-veto]` summary — so any manual change of either lifts it;
     that is the owner's override. The documented way is
     `persona-core streams issues update-body <id> --reset`.
   - Neither key set → no review; one key set, a non-string value, or
     `skills` / `skills.liko_finance_weekly` present but not an object → the
     run fails before touching the issue.
7. `persona-core streams issues validate-body @<draft>`; on failure one repair
   pass that may fix format violations only, never factual statements. A
   repair that adds a citation marker not in the body it was given (the
   reviewed body, or the draft when there was no review) counts as failing
   validation: the issue is marked `skipped` and the run reports failed.
8. The drafting context already includes the default style prompt block
   (`persona-core style show default --as-prompt-block`).
9. If valid, write back with `streams issues update-body` (the validation
   summary records the review outcome), then store the
   headline with `streams issues update <id> --title-hint`. A missing or
   malformed headline is logged and skipped; persona-core then titles the issue
   `<stream title> <date>`.
10. Publish with `streams issues publish <id> --target telegram --public-url <issue url>`.
   The issue is read on the owner's site (persona-core `workers/wealth-site-rs`,
   which reads published issues straight from the DB), not on dev.to: the
   dev.to account was flagged read-only on 2026-11-27. Every body opens with
   the AI-assistance disclosure line (`proc::AI_DISCLOSURE`).

## Safety

- `--dry-run` drafts, reviews and validates only; it does not write the issue
  body and does not publish. It prints `review: not configured | pass (N
  problems) | revised (N problems) | skipped: <reason> | unfixable (N problems)
  | vetoed earlier`.
- The publish step is entirely handled by `persona-core`, which loads the
  Telegram bot token internally.
- Failed-run body snapshots under `liko-finance-weekly/failed/` are local
  diagnostics and are ignored by git.
- The skill emits `[skill-status:ok|failed]` and `[trace:<job_id>]` for
  nullclaw `skill_contract` verification.

## Cron

Sunday 09:00 Asia/Taipei:

```bash
nullclaw cron add-skill "0 9 * * 0" liko-finance-weekly \
  --timeout 1800 --tz +08:00 --verify skill_contract --repair alert_only
```

`skill_contract` is what makes a run that marks itself failed count as failed
and alert the owner. `alert_only`, not `retry_once`: a publish step that failed
half-way may already have sent the Telegram message, which cannot be unsent.
To run a week again after an alert, start the job by hand.
