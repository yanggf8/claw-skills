# HISTORY.md — retirements, migrations and post-mortems

Narrative **evicted from `CLAUDE.md`**: retired skills, the Python→Rust migration, and "how we found
out" write-ups. `CLAUDE.md` is loaded into every session in this repo, so it keeps only present-tense
rules — current config, live footguns, decision rules. This file is not loaded automatically.

Design specs live in `docs/specs/` and remain the authority for how a thing is *supposed* to work;
this file is only the record of what changed and why.

---

## mindfulness-spirit: practice in the article, and three false stops (2026-12-28)

A full rehearsal of the W7 topic read like a technology column: all four searches looked for news,
so no source spoke for any tradition, and the writer may not claim what no source says. Two of the
four searches now look for how a tradition practises the subject, the picks alternate, and a third
of the article is practice.

Rehearsing that found three ways a sound article could be held. The editing pass ran on nullclaw's
default output cap, so a long draft came back truncated and the fallback model edited it instead;
it now has the fact check's cap. Evidence had to be twelve characters in any language, which refused
an eleven-character Chinese clause copied word for word; eight Chinese characters are now enough.
And one correction round was all an article got; it now gets two, each followed by the full check.
The second deletes instead of rewriting: a rehearsal was held because the replacement sentence was
itself a new unsupported claim. Review then showed that a deletion can leave half a
quotation standing as the author's own advice, so an unpaired 「」 mark is a problem too.

## mindfulness-spirit: title and tags in frontmatter (2026-12-28)

A generated article reached dev.to without tags and with its title as the first line of the text,
beside dev.to's own title. The operator had been adding both by hand. Tags now live on the
persona-core column (migration 023) and the program writes them. The first version also set the
installment's `title_hint` to the final title; review showed that a failed publish would then hand
the retry a headline instead of the planned topic, so persona-core reads the title from the
frontmatter instead.

## mindfulness-spirit: nothing goes out unchecked (2026-12-28)

The first four articles of 有情之問 went out with source errors: a wrong pope, two unrelated
reports told as one event, a quote linked to a paper that does not contain it, a series of
meetings told as a single one. The writer had only ever seen headlines and Google News redirect
links; the checklist pass edited style and could not have known. Asking the operator to read each
article first was rejected: that is the work the job exists to remove.

The writer now gets the full text of up to five reports chosen for the week's topic, and every
sentence is checked against them (see `mindfulness-spirit/SKILL.md`, Flow). Accepted against the
four original articles, each with the sources it had cited: all four were refused and each known
error was named. An independent review then found ways past the gate (a missing title replaced by the unchecked plan
title, contradictory or half-parsed rulings read as passes), now closed. An article that passed was given eight planted errors (names, numbers, a
swapped speaker, a reversed finding, an invented scripture quote): eight of eight were caught,
and the unaltered text passed again.

- Evidence was first looked up in the body text alone, so every correctly quoted headline failed.
- The one correction was first a whole-article rewrite, which fixed old errors and added new ones
  (3 of 8 drafts passed). Per-sentence corrections applied by the program: 5 of 5 on the same topics.
- The checklist demanded a memorable sentence, which is what made the text read as machine-written.
- nullclaw's default output cap cut the checker's reply; a cut reply is a failed check, not a pass.

## Finance alerts: fewer messages, tied to the written review (2026-12-24)

About 41 finance messages a week went out and the weekly review used almost none of them.
Re-scoring 731 cct predictions against Yahoo prices gave a 52.5% hit rate from open to close
(95% CI 48.4 to 56.6): most of the apparent edge was the overnight gap, already priced in when
the report arrived. The operator paused cct, cct2, chipcon, oilcon and the two watchdogs
(paused, not deleted), and `fin-watch` replaced them.

- cds-con repeated one monthly number every weekday; it now sends once per observation.
- The monthly CPI agent job ended after its opening lines on 2026-12-16 and was still recorded
  `ok`: agent jobs carry no completion marker. fin-watch computes that check instead.
- EWT's 7.452 distribution on 2026-12-15 made a 26.1% drawdown look like 32.9% on plain closes.

cct's second model has been retired by Cloudflare since 2026-11-20 (error 5028). It was left
unfixed; fix it before resuming cct.

## doughcon: retired (2026-12-22)

pizzint.watch, its only source, answered 402 `DEPLOYMENT_DISABLED` on every path from
2026-12-19 on, after its popularity index had already been null since 2026-09-26. The
operator chose to retire the skill rather than wait for the site. Removed: the crate, the
skill directory and its four cron jobs. Kept: the recorded levels in
`~/.nullclaw/doughcon-history.log`. The source is in git history before this commit.

`crates/doughcon/tests/cli.rs` also held the only end-to-end measurement that a skill's
fetch bounds a hanging connect. That is not a doughcon rule, so it moved to
`crates/stock/tests/timeout.rs`. Moving it showed that it had stopped measuring anything
on this host: 203.0.113.1 is answered "unreachable" after about 4 s, so it passed with
the wrapper removed too. The new test makes the connect hang on a full local listen queue.

## mindfulness-spirit + liko-finance-weekly: pin the writer model, keep the failure evidence (2026-12-11)

nullclaw's default model had been moved between 2026-12-04 and 2026-12-08 (MiniMax-M3 → M4 →
M3.1-Flash) and both writers followed it, because neither named a model. mindfulness-spirit's
2026-12-11 cron run got a draft, but both reviews of it were rejected; re-running that day's
prompt afterwards, Flash with tools timed out 3/3 (browsing, and leaking tool-call text to
stdout) and Flash with `--no-tools` ran out of output tokens 3/3, while MiniMax-M3 succeeded
every time in about 45 s. The draft was not saved, and the operator preview is only the first
200 bytes of the last stderr line, so the first reviewer's failure reason was gone. liko did
not fail that day; it was exposed to the same change. Both skills now take a
`writer_provider`/`writer_model` pair under the same rules as their checklist pairs (one shared
`model_pair` helper per crate): mindfulness passes `--no-tools` right after `--isolated` in
every agent call, runs its writer (and the fallback reviewer behind a configured reviewer) on
the pinned model, and saves each pass's raw stdout/stderr in the per-run work directory
(`draft.md`, `writer.stderr`, `review-N.md` / `review-N.stderr` — on a timeout only the
first 10,000 characters of each stream survive `clip`, so that case's evidence is
truncated, not full raw output); `failure_reason` drops
`info(` lines, joins the rest to one line and keeps the last 500 chars, each reviewer's full
reason goes on its own earlier stderr line, and the final writer/checklist lines put the work
directory first and cut each reason to its last bytes (110 for the writer, 55 per reviewer) so
the line fits the 200-byte preview. liko's pinned writer — draft and repair alike — differs
from the old `call_agent` call only by `--provider`/`--model` (no `--isolated`, no
`--no-tools`), and only liko's writer call is unchanged when unset; mindfulness now always
passes `--no-tools` and reports failures differently either way. Pinning by explicit
`--provider`/`--model` also turns off nullclaw's own fallback chain for that call
(`applyFallbackPolicy` clears `fallback_providers`/`model_fallbacks`): a pinned model that
is down or rate-limited fails the pass with nothing behind it — for mindfulness that
includes the last-resort reviewer, which is the same pinned writer model.

---

## news: a three-character headline, and links a phone could not open (2026-11-17)

Two operator reports on one day. First, the 2026-11-13 digest's 重大新聞 shipped `- 川普喊 [🔗]`
— a headline cut to three characters. The cause could not be proved: the trace kept neither the
model's stdout nor the feed titles it was given, and a refetch hours later hit Google's 429. Every
step downstream of the model was read and none truncates (the RSS parser accumulates text
events; `neutralize_markdown` only swaps `*`/`_`; Telegram does not swallow text after `[`), so
the model writing `#5 川普喊` is the standing explanation. The real defect was that nothing
checked a model headline against its source. Now a body under 6 ideographs whose source has 10+
is replaced by the source title — but only when the source is provably Traditional Chinese
(no kana, no Simplified marker, at least one Traditional marker). The first cut said "10+
ideographs means Chinese"; review showed a Japanese or Simplified title passes that, and a
blacklist of Simplified characters still failed open (`人工智能图像识别`, all-kanji Japanese), so the
gate fails closed: unsure means the model's line ships as written. `section_picks` now records
source and written text per pick, so the next one is provable.

Second, the operator tapped a digest link on a phone (mobile network, then a second phone) and
got Google's "automated queries" page: every link was a `news.google.com/rss/articles/…`
redirect. Tier-2 precheck had always decoded each pick to its publisher URL — and thrown it away
after the paywall/deny checks. It is now rendered, with the Google link as fallback. Two
consequences the first version missed, both found in review: the `protected_name_lost`
observation joins digest lines to sources *by link*, so it would have gone silently blind
(fixed by preferring the publisher URL the digest actually contains), and on a cache hit the
precheck never runs, so every later run of the day was blind again (fixed by a
`<entry>.links.json` sidecar written before, and required by, each cache entry).

**What this does not fix.** Decoding is itself a Google call (`batchexecute`). The same afternoon
the NUC's own address was being 429'd by Google intermittently, and a manual resend at 15:43
decoded only 9 of 18 links (tech 5/5, general 0/3, AI 4/10) — the other 9 still go through
Google and still fail on a phone. Whether the NUC's own volume (three runs, seventeen custom
topics, decodes and paywall searches within minutes) is what earns the 429 is not established.
`links_decoded` per section is the number to watch.

Reviews: Muse was unavailable (402 billing), so K3.1 Pro reviewed the backend in its place —
four rounds, every finding verified against source before it was fixed. The tests had also
been writing ~10 fake events into the real `~/.nullclaw/skill-traces.jsonl` per run (render and
select tests without HOME isolation); both now run under a scratch HOME, and the 72 stray lines
written on 2026-11-17 were removed.

---

## cct: every Friday went dark, and the alarm that knew never left the box (2026-10-13)

Three reader degradations landed in Telegram on the evening of 2026-10-13: pre-market stale by a
day, intraday and eod finding nothing for 2026-10-09. It looked exactly like the 09-25 hole —
which the earlier investigation had closed as "one day, permanently missing, not recurring". That
conclusion was the first thing to fall: querying the worker's D1 for the days *around* the
suspected one showed 2026-10-02 and 2026-09-18 equally empty. **Every Friday since the 2026-09-14
cutover to Cloudflare cron triggers had produced zero generator runs — 09-18, 09-25, 10-02,
10-09 — while every Monday-through-Thursday had all three slots within a minute of schedule.**
A failure that periodic is not platform weather; it is config semantics.

**The semantics.** The deploy log from 09-14 (`~/.wrangler/logs/wrangler-2026-09-14_03-11-00_793.log`)
shows Cloudflare accepted `schedule: 30 12 * * 1-5` with a 200 and echoed it back — *registered
verbatim* is not *parsed as written*. The effective day set was Mon–Thu: the range behaves
half-open, `[1,5)`. The discriminating evidence: Sundays carry exactly one row (weekly, `SUN`
by name), which falsifies the Quartz reading (`1=SUN`, which would have fired the weekday jobs
on Sundays too); `0` as a day-of-week was rejected on 09-14 with error 10100 while names are
accepted. Zero rows means the trigger never began executing — `startJobRun`
(`~/a/cct/src/modules/d1-job-storage.ts`) writes a `running` row as its first act, and even a
failed start leaves a completion row — while the worker served HTTP fine on hole days, ruling
out account limits and crashes.

**The alarm that knew.** Box-side detection worked at both layers, every time: the three readers
degraded as designed, and `cct-check` exited 1 for four consecutive mornings naming the missing
triggers ("the expected 12:30Z trigger left no attributable run"). None of that reached Telegram,
because scheduled *shell* jobs alert only on `repair_policy = alert_only`
(nullclaw `gateway.zig:4445`) and the watchdog job sat on `none` — its diagnosis was written into
`cron.db` for an operator who does not read `cron.db`. The skill jobs' alerts arrived and were
still easy to misread as one bad day, because the watchdog's precise version of the same story
was silenced.

Fixes, all applied 2026-10-13:

- `~/a/cct` `7391ae3` — the three weekday crons become explicit `MON,TUE,WED,THU,FRI` lists;
  deployed, `schedule:` lines checked per the standing rule. First real test is Friday
  2026-10-16 (D1 should gain three rows that evening); the watchdog going quiet on 10-17 00:05Z
  is the passive confirmation.
- Same day, one step further: the three weekday expressions consolidate onto **one multiplexed
  expression**, `0,5,30 12,16,20 * * MON,TUE,WED,THU,FRI` — nine firings per weekday, three real
  tuples, six side-effect-free 400s. The push was the cron-trigger cap (5 per account on Free;
  the account was at 4), and the observation that unlocks it: dispatch lives in `scheduler.ts`,
  not in the cron syntax, so an expression is a delivery vehicle, not a schedule — slots cost
  tuples, not trigger entries. The account goes from one spare slot to three (cct `77a709f`).
- `nullclaw cron update … --repair alert_only` on both `cct-check` and `cct2-check` — the same
  one-field defect, fixed together.
- This entry; the CLAUDE.md cron gotcha now carries the no-ranges rule.

**Worth keeping from how it went.** The 09-25 post-mortem was honest and wrong: it concluded
"not recurring" from a single occurrence, and periodicity is invisible at n=1 — any
single-hole investigation should ask "does this day-of-week shape repeat?" before closing.
"Registered with 200" tests acceptance, not meaning; the deploy-output check this repo already
prescribes catches half-applied changes but cannot catch a misparse, and only a fired-or-not
probe (D1 rows, the watchdog) tests semantics. And an alarm wired only into a database the
operator never opens is detection theater — the watcher must be able to reach the watched-for
human, or it exists to feel safe.

---

## chipcon: reviewing a docs commit — accurate prose, three things riding along (2026-10-07)

`9fe5fa8` ("docs(chipcon): explain trace based delivery diagnostics") got reviewed while it was
still the tip of master, which is the only kind of review worth running. Three-way — my own pass,
then kimi-review, then its cross-model companion pass — and all three converged, each against the
nullclaw/claw-core source rather than the diff.

**The new SKILL.md section is accurate.** Every claim checked out against the implementation:
`nullclaw cron run-by-trace <trace_id> [--json]` exists (`main.zig:1789`, `:2195`);
`cron_runs.diagnostic` is written only by `dbSetRunDiagnostic` (`cron.zig:8450`), whose
`safeSkillRunDiagnostic` (`cron.zig:404`) accepts a single ≤256-char
`[telegram] trace=… send failed (attempts=… last=… total_elapsed=…s)` line — the fixed alphabet
excludes URL and bot-token punctuation, so the "omits the bot token" claim is structural, not
aspirational. "A retry that succeeds logs its successful attempt" is claw-core's
`send recovered on attempt N/M` (`telegram.rs:137`). `nullclaw.service` exists as a user unit.

**The defect was in what else the commit carried.** Under a `docs(chipcon)` title:

- **It promoted an orphan instead of removing it.** `examples/probe.rs` is a differential probe
  whose opening line says it compares against `mindfulness-spirit/scripts/run.py` — Python deleted
  2026-08-02, and mindfulness-spirit is not among the skills whose oracles were frozen into
  fixtures. Nothing in the repo references the example under either name. With edition 2021's
  default `autoexamples`, the file had been compiled by every `cargo test`/clippy run since August
  anyway, so the new `[[example]]` stanza's only real effect was renaming the target
  `probe` → `mindfulness_probe`. The correct action was `git rm`.
- **An unrelated warning fix.** The `_err` rename in `crates/inflation-con/tests/braking.rs:515`
  is correct — that binding is genuinely unused (the `err` asserts at `:532` belong to a different
  `go()` call) — but the unused variable was introduced five days earlier by `65b2662` and belongs
  in that story, not this one.
- **One sentence overclaimed.** "New failed runs store a bounded Telegram terminal summary" reads
  as if every new failed run gets one; a run that never attempted a send (chipcon's SMH fetch
  failure) has no `[telegram]` line for `safeSkillRunDiagnostic` to accept, and its `diagnostic`
  stays NULL even on new runs.

The review also caught a **pre-existing** contradiction in the same file: the intro and
`## Data Store` still cited `lib/oil_fetch.py` `fetch_history(range=1y)` — `lib/` died with the
Python, and chipcon has fetched through the shared `market_fetch` crate since the port
(`chart_url` / `parse_yahoo_chart`, wired in `crates/chipcon/src/fetch.rs`).

Fixes, one commit each, verified fresh before pushing (`cargo test --workspace`, clippy
`--all-targets` zero warnings, `tools/lint-http.sh`); the push itself 403'd on `lisyanggf` until
`gh auth switch -u yanggf8`:

- `98475b0` — delete probe.rs and the stanza
- `1d0f597` — SKILL.md points at `market_fetch`
- `e7a9a9b` — the diagnostic sentence scoped to "whose Telegram delivery failed"

The pattern worth keeping: vestigial Python references surface long after the deletion — probe.rs
sat compiled-but-unreferenced for two months, and the stale `lib/oil_fetch.py` citations sat in the
very file this commit touched. When a commit's scope doesn't match its message, the extra hunks
are where the review should look first.

## inflation-con: the fed-braking watch, and what the test-first order caught (2026-10-02)

The slot-5 hedge research (finance-engineering doc 191) ended in a composite watch condition —
「泡沫語境持續(人讀)× EFFR 6 個月 +100bp」 — with the owner's approval to automate **only the
mechanical half**. That half now lives in inflation-con as `--mode braking` (daily cron `skill-f0543a3c…`,
06:40 +08, between the cds-con store write and its delivery) plus a `──── Fed braking` section on the
monthly report.

Codex reviewed the design before any code (its review, verified line-by-line, reshaped three things):

- **The change detector needed a persisted cursor.** My first sketch compared "latest vs previous
  distinct value" — which re-alerts every single day after a change. The cursor records the last
  delivered (date, value); first run is a silent baseline (history is not news), and the cursor
  advances **only after a successful delivery** so a failed send re-reports instead of swallowing
  the move.
- **DFEDTAR is discontinued (2008).** My spec called it "target lower" — the lower bound is
  DFEDTARL; the watch uses DFEDTARU, the upper bound, as its daily timeliness series.
- **The +100bp rule is month-index arithmetic on FEDFUNDS**, never a daily-series approximation
  dressed up as the same measure — and never asserted as a condition: the render shows
  「參考線:+100bp」 and the human compares.

Two things the test-first order caught that I would otherwise have shipped:

- `detect()`'s change predicate was written `!neq(to, cursor)` — **inverted**. Five tests failed in
  a pattern that read as nonsense (the unchanged case delivered, the changed case no-op'd) until the
  single stray `!` was found. The pure tests failed before any run-level test could mask it.
- The monthly omission note I wrote to stderr broke
  `contract.rs::a_secondary_failure_is_degraded_but_still_delivers_and_exits_zero`, which pins
  "stderr is empty on a degraded-but-successful run". That pin is right — stderr means *failed* in
  the run.py contract — so the omission is now silent-and-visible-as-absence, and the daily braking
  run (where DFEDTARU is a hard-fail primary, like core_pce) is the real detector.

One mechanical change to `emit` beyond the braking work: `DeliverOptions.config_path` is now
resolved CLAW_CONFIG-first, else `Env.home/.nullclaw/config.json`. In the binary `Env.home` **is**
HOME, so production resolves exactly claw-core's default; in contract tests a temp home has no
telegram config, so the failed-delivery path (cursor must NOT advance) is exercisable without
touching a real account or the network.

Output discipline, held by test (`tests/braking.rs`, `FORBIDDEN` list): the braking render carries
no OK/WATCH/YELLOW/RED, no 成立/觸發/警戒, no advice — arithmetic plus a stated reference line,
「泡沫語境由人判讀;本工具不判讀。」. Same reasoning as cds-con's ladder-free design: the monthly
rule over a 6-month window is a rank whose conclusion the window choice flips (doc 190 §三.2:
75bp/100bp/150bp each select different marker sets), so the tool states numbers and stops.

## news: the paywall fallback searched for a phrase nobody writes, in the wrong language (2026-09-16)

The 00:30 run delivered this bullet and nothing under it:

```
- 獨家：美國施壓墨西哥阻擋中國 AI 硬體出口 [🔗](…)  ⚠️ 付費牆（原文需訂閱）
```

The story is the WSJ's *Exclusive | U.S. Pressures Mexico to Box Out China's AI Hardware
Exports*. Two independent defects, both in the free-replacement search, and both silent —
each one produces "no replacement found", which is a designed degradation with its own
trace event, so neither raised an alert.

**1. The query was the whole headline, and a lead-in is not a label to Google News — it is
a required term.** Google splits a query on whitespace and on `：`/`|` and ANDs the pieces,
so `獨家：美國施壓墨西哥阻擋中國 AI 硬體出口` asks for articles containing *獨家* **and**
the rest. Only the outlet that ran the exclusive writes 獨家. Measured 2026-09-16, zh-TW
edition, the same day:

| query | items |
|---|---|
| `獨家：台積電2奈米提前量產` | 0 |
| `台積電2奈米提前量產` | 7 |
| `獨家：美國施壓墨西哥阻擋中國` | 0 |
| `美國施壓墨西哥阻擋中國` | 5 |

The first Bing attempt under `mkt=en-US` agreed: 0 items. `Exclusive |` behaves the same
way in English.

**2. The Google edition was hard-coded to zh-TW, which cannot answer an English query.** An
edition is a *language* filter, not a region preference; the two return near-disjoint sets.
Across 25 real English headlines from the same morning's `ai_*` feeds, **22 of 25 returned 0
items in the zh-TW edition** and 1 of 25 in en-US. Bing's `mkt` had the mirror-image defect:
its default was a fixed `en-US`, which returned 0 for the stripped Chinese query that
returned 9 under `zh-TW`.

**The fix, and the part that was not obvious.** `text::replacement_query` strips the source
suffix and then any standing lead-in, repeatedly — `Video: Opinion | …` stacks two. The
search then goes to en-US for a Latin query and zh-TW for a CJK one. But an English query
gets **both** editions, because zh-TW is where the *Chinese rewrite* of an English story is
indexed, and that is the replacement `judge_cross_language_candidate` exists to accept —
`Anthropic Claude enterprise` returns 45 English items in en-US and 0 Chinese ones, then 3
items in zh-TW and all 3 Chinese. Sending English queries to en-US alone would have retired
the cross-language path while looking like a fix.

Brackets are gated on the label being *known*, because a bracket is also how a headline
names the work it is about: `《Apex英雄》9/22聯動《快打旋風6》` stripped blindly becomes
`9/22聯動《快打旋風6》`, losing the only distinctive token. Market furniture (`台股：`,
`盤中：`) is deliberately **not** in the label list — it reads like a label but it is also a
term the coverage uses, so stripping it *loses* results (37 → 10 and 31 → 5 measured).

**What the checks caught.** The label list was measured, not guessed: each candidate label
was prepended to a known-good body and only the ones that reliably emptied the query were
kept. Two bugs in the fix were found this way before shipping — the work-title strip above,
and a first draft of the dangling-close rule that also fired mid-headline until it was
gated on there being no opener in the prefix.

Traces to watch: `paywall_replacement_found` (and its `cross_lang` flag),
`paywall_summary_skipped` — where `words=0` with `error=true` is the hard-paywall stub and
the signal that a *summary* was never going to work either (WSJ answers any crawler with a
401). The host list is still the only thing that can know a metered publisher is metered;
this entry is about the two failures downstream of it.

---

## cct: the day the worker's crons didn't fire, and the box could only watch (2026-09-25)

Three degraded pushes about one trading day — and this time every scheduled
witness on the box fired exactly on schedule:

```
[cron] skill 'cct' degraded: failure=contract_degraded repair=none trace=…:4915
[WARN: CCT pre-market carries no analysis] stale: payload date=2026-09-24 today=2026-09-25 age=1d
```

**What happened.** All three of the worker's daily Cloudflare cron triggers —
12:30 / 16:00 / 20:05 UTC on Friday 2026-09-25 — left no run. The runs history
goes from 09-24 end-of-day straight to the 09-27 weekly, and
`?date=2026-09-25` on `/api/v1/jobs/runs` returns `count: 0` to this day, so
the hole is permanent rather than a late catch-up. The reader saw it as
designed: pre-market at 15:35Z delivered the 09-24 snapshot under the
staleness warning above, intraday degraded the same way at 19:05Z, and eod at
23:45Z found no 09-25 content at all — "first fetch unusable, retrying once
after 60s", then "the worker has no eod content for 2026-09-25". The rebuilt
watchdog flagged the hole on four consecutive 00:05Z runs (09-26 through
09-29, both weekend-bridging vantages included) and went quiet from 09-30
once the calendar carried 09-25 out of its backward window — the first live
firing of the 09-14 backward check against a real producer hole, and it
behaved as its replay tests predicted.

**Ruled out, each with evidence.** *No deploy*: the worker's last push is
09-14 (the cutover itself), and the same deployed code ran on time on
09-22…24 and 09-28…30. *No holiday gate*: 09-25 is in no holiday table —
the worker's `trading-calendar.ts` 2026 NYSE list carries only 09-07, the
box's `calendar.rs` agrees, and firing into NYSE holidays is the design
(`cct-trigger.rs`: "the worker's own crons still fire on NYSE holidays"); the
Mid-Autumn date is coincidence. *No box involvement*: every box-side job ran
on schedule all day, so nothing on this host even paused. One latent drift
surfaced while checking, unrelated to this day but worth recording: the
worker's holiday table omits Juneteenth (2026-06-19), which the box's
carries — the two copies of the calendar have already diverged.

**What the box cannot know.** The run row is written by `startJobRun`, so
the worker's log separates "ran and failed" from nothing — a handler that
dies before that line and a trigger that never fired leave identical
silence. Cloudflare does not retry a failed scheduled execution, and its
status page shows no cron-trigger incident in the window — only a minor
Asia-Pacific network-degradation event spanning 09-23…29, correlation at
best. The candidates (a CF-side trigger miss, an early crash on all three
slots, a manual trigger pause in the dashboard) are indistinguishable from
here, and nothing on the worker retains the answer. Settling the *why* needs
CF-side telemetry — the dashboard's cron past-events, or Workers Logs / a
record on every early-exit path in `scheduled()` — and none of those was
added.

**Handling: none, deliberately.** 09-28 onward is clean, so there is nothing
to repair; the missing day has no backfill path (`cct-trigger` fires the
current ET day only, and back-filling a past date is the 09-12 ghost-report
shape), no second writer was added, and no code changed in any repo. This is
the residual risk of the 09-14 trade made explicit: moving the producer to
Cloudflare ended the shared-fate problem, and bought in exchange a producer
whose *failures* leave the box holding evidence of the hole but never of the
cause. Replay: `cct-check --date 2026-09-25` still exits 1 today;
`--date 2026-09-24` and `--date 2026-09-30` stay green.

Side note from the same weekend, since closed: the doughcon deliver jobs
degraded daily from 09-26 because PizzINT's popularity field went null
(history log: index 21 → 9 → −1, exactly at 09-26). The alerts were faithful
— the level stayed real — and on 2026-10-01 the owner delegated the call:
deliver now accepts a `NO_DATA` index (renders `指數：暫缺`, ships `ok`),
reserves `degraded` for a payload without a real level, and the record log
keeps the `-1` sentinel.

---

## cct: the box died with the watchdog in its lap, and the producer moved home again (2026-09-14)

Three Telegram degradations on a Saturday morning, about the previous day:

```
[cron] skill 'cct' degraded: failure=contract_degraded repair=none trace=…:4633
[WARN: CCT pre-market carries no analysis] stale: payload date=2026-09-10 today=2026-09-12 age=2d
```

**What happened.** The box crashed around 2026-09-11 01:00 UTC — wtmp ends in
`crash` after the morning's login activity — and came back through 57
one-minute reboot loops, stable at 09-12 06:23 UTC. The 29.4 h window
covered all three of Friday's generation slots (12:30 / 16:00 / 20:05 UTC),
all three Friday reads, *and* the Sat 00:05Z watchdog run that was the only
scheduled check able to see Friday's hole. On recovery nullclaw drained the
missed slots: the readers ran first — that is where the three degradations
came from — and the triggers then POSTed at 06:28–06:32Z, generating content
stamped **2026-09-12, a Saturday**, which the pre-market route then served
as its latest snapshot. The W37 weekly's daily ledger lists 09-12 and skips
09-11. The worker's own status endpoint had marked 09-11 `missed` from the
start; nothing read it.

**Three defects, not one.**
1. *Producer and watchdog shared one reliability domain.* The 09-02 migration
   put generation on the box that reads the reports (an explicit trade —
   "producer and consumer share one clock"), and the watchdog moved with it.
   One box death took out the producer *and* the only witness.
2. *The watchdog only ever asked about its own day.* Once the calendar rolled
   past 09-11, every later run said green
   (`no scheduled reports for 2026-09-12 (Sat)`). A hole behind a missed
   check stayed a hole forever.
3. *The catch-up drain had no trading-day gate.* The trigger POSTed whatever
   day it woke up on, the worker generated a Saturday report, and the
   reader's freshness rules — built for exactly this shape — correctly called
   it stale. The pipeline converted a dead day into noise plus a ghost
   report.

**The strategy change (owner's ruling): stop post-mortem handling; when the
cause is knowable, act immediately.** The producer moved to the worker
itself: `yanggf8/cct` `wrangler.toml [triggers]` now carries the four UTC
crons that `scheduler.ts` had kept matching since the CF era — the fallback
CLAUDE.md had pre-approved for "this box ever misses its minutes", enabled
the day that case actually happened (the 08-31 decision to tolerate GH drift
predated the box era and did not cover it). Two deployment facts worth
keeping: Cloudflare's cron parser wants `SUN`, not `0` (error 10100,
"invalid cron string"), and a failed trigger change **half-applies** rather
than rolling back — verify the deploy output's `schedule:` lines, not its
exit code.

The box kept the reads and gained a rebuilt watchdog. `crates/cct` ships
three binaries: `cct` (reader, contract unchanged), `cct-check` (the
watchdog), `cct-trigger` (the manual fallback). The Python originals
(`tools/check-cct-generator.py`, `tools/trigger-cct-job.py`, and the
`cct_calendar.py` helper) were deleted at the port: they were twelve days
old, and the standing instruction is that the whole stack is Rust — the
09-02 pair had been written in Python inside that instruction's shadow. The
port upgraded two things structurally rather than mechanically: the HTTP
calls went through `claw_core::http::agent`, so `tools/lint-http.sh` now
actually reaches the watchdog; and ET dates come from jiff's bundled tzdb,
so the checker's `UTC − 4h` fallback — off by an hour in EST, a variant of
the ET rule this repo already holds — is gone because no such fallback
exists to port.

**The watchdog looks backward now.** The backward check covers the previous
trading day's dailies, plus the Sunday weekly from a Monday/Tuesday vantage
(weekly's only other witness was the Monday 00:05Z run — the same
single-witness shape that hid 09-11). It reports the two hard verdicts only:
never ran, ended non-success. Rows are attributed by nearest nominal
trigger, not by the `scheduled_date` stamp — the worker stamps by fire time
and a late trigger crosses the boundary (adversarial-review finding;
`evaluate` had already learned this). An unresolved miss alerts on
consecutive runs until the calendar carries it out of range — deliberate;
the repeat is the recovery net. The reader grew the weekend gate
(`freshness::is_weekend`): a drained slot landing on an ET Saturday now
answers `市場休市` with `ok` markers, no fetch, no Telegram. The gate needed a
frozen clock for tests, so `CCT_TEST_NOW` exists — honored only when
`NULLCLAW_JOB_ID` is absent or the tests' `test-trace:1`, because dotenv
fills absent keys and a stray paste into `~/.nullclaw/.env` must not freeze
production's clock.

**The replay is the oracle.** Against the live runs history captured on
09-14: `cct-check --date 2026-09-12` flags the hole, `--date 2026-09-10`
stays green. One differential against the retired Python is recorded rather
than hidden: strict-stamp found three findings for 09-11, nearest-nominal
finds two — the Sat 06:32Z catch-up eod sits 10.5 h from Friday's nominal
and 13.5 h from Saturday's, so it attributes to Friday and the verdict
becomes "the slot got a run, 10.5 h late" where the Python's stamp reading
said "never ran". That semantics change is deliberate and the ghost content
it looked past is exactly what the trigger gate now prevents.

**Single-writer discipline.** The four box shell jobs were deleted, not
paused — a paused job is one cron.db restore away from a second trigger row
and a rewound day. Re-adding them is two commands in `cct/SKILL.md` if the
worker ever loses the schedule. The adversarial review also ordered the
cutover: deploy → verify the four `schedule:` lines → then delete the box
jobs, leaving no zero-writer window and no overlap before the 12:30Z slot
that would prove the new producer.

---

## The two side alerts, closed while the producer moved (2026-09-14)

Both fired alongside the cct incident; neither was caused by it.

- **`price cds fetch`: exit 127 for eight scheduled nights (09-02…09-12).**
  `/bin/sh: …/gwebcdb/target/release/price: not found` — the gwebcdb binary
  was gone, not the data path. It is back (rebuilt 2026-09-14), `price
  doctor` is green, and a manual `cds fetch` pulled every series current:
  the daily OAS/yield series to 2026-09-10, the monthly Moody's `baa`/`aaa`
  to 2026-08-01, which is that series' normal lag, not staleness. No code
  changed for this in any repo. The standing hazard is the job command
  itself: a cron entry pointing into another repo's `target/` dies the day
  that tree is cleaned, and the alert — perfectly truthful — repeated the
  same two lines for eight nights before anyone opened the file system.
- **`check-cct2-models.py` became `crates/cct2`'s `cct2-check`.** The Python
  violated the standing all-Rust instruction, and it shared the generator
  watchdog's blind spot: it re-evaluated the journal's last business date
  forever, so 09-10's genuine "primary went quiet" kept re-alerting after
  the outage stopped the journal. The port names staleness explicitly
  (`journal is stale: last entry X, expected Y`; expected = last ET weekday
  from jiff's bundled tzdb, with no holiday table because cct2's own
  weekday schedule fires on holidays and writes the row). The 09-10 primary
  miss itself is the known MiniMax thinking-exhaustion class and stays a
  finding until a clean day lands — that is the check working, not a bug
  in it.

---

## oilcon: the defect rode in with a rebuild, and the probe caught a second one (2026-09-11)

Four identical alerts, four trading nights:

```
thread 'main' panicked at ~/.cargo/registry/.../libsql-0.6.0/src/hrana/mod.rs:307:55:
called `Option::unwrap()` on a `None` value
```

`exec_error` at 22:00 on 09-07, 09-08, 09-09 and 09-10, each run dead about two
seconds in, `repair=none` so the alert was the only noise. The last ok run was
09-04 22:00. The first failure came hours after the day's `oilcon` redeploy.

**The bug was never in this repo's diff.** gwebcdb's `f2c29ab` (08-25) taught
every price-store reader to fetch `adj_close` at column index 4 while leaving
five SELECTs naming four columns — `SELECT ticker, date, close, source`. libsql
diverges by transport on that mistake:

- **local** (`Builder::new_local`, every test): an out-of-range index reads as
  NULL, `FromValue for Option<f64>` turns it into `Ok(None)` — adj_close
  silently `None`, suite green. (The `Err(InvalidColumnIndex)` path exists only
  in `BatchedRow`, which serves `execute_batch`, not `conn.query`.)
- **hrana** (the remote Turso path the cron actually speaks): `Row::column_value`
  does `self.inner.get(idx).cloned().unwrap()` — panic, exit 101.

The suite stayed green for a specific reason worth naming:
`adj_close_round_trips` verified writes with its own raw `SELECT adj_close`
and only ever asserted `close` through the readers — the readers' adj_close
field was never asserted by anything. The red-then-green test that shipped with
the fix (`readers_surface_the_stored_adjustment_instead_of_a_silent_none`)
round-trips a stored adjustment through all five readers.

**Why 09-07 and not 08-26.** The 09-07 rebuild existed for this repo's own
one-line fix `5a954da` (adj_close: None at the StoredPrice initializer), but a
path dependency is a snapshot of the *dependency repo's* working tree at build
time: the rebuild pulled in every gwebcdb change since the previous binary,
defective readers included. A claw-skills commit is not the only thing that
changes a deployed skill — any rebuild ships the current gwebcdb tree with it.
The old binary ran clean through 09-04 because it predated f2c29ab entirely.

Fixed in gwebcdb `0557b56`: name `adj_close` fifth in every price SELECT (the
column list is the real guard), propagate get failures instead of swallowing
them, pin the round trip through every reader. The live registry was never at
risk of the missing-column error — the 09-07 runs died *after* `ensure_schema`
had already migrated it.

**Act two: the install probe refused the publish, and it was right twice.**
`tools/install-skill.sh` smoke-probes the staged binary with an unknown flag
and demands exit 2. From this session's shell it got exit 0 and the skill body
instead. Cause: `main()` connected to the price registry *before* `run()`'s
strict `parse_args` could refuse, and the no-registry path
(`dispatch_warning`) re-parses argv with a lenient `_ => {}` loop. No
credentials in the environment → connect fails → lenient parse → unknown flag
ignored → the body runs and exits 0. The 07-31 probe catch ("parser silently
ignored unknown flags") had only ever been fixed on the credentialed path —
the 09-07 install passed the probe because that shell held Turso tokens, not
because the contract held. The probe's verdict was environment-dependent all
along, which is itself the defect: the exit-2 contract must not depend on the
operator's shell. Fixed in `6884336`: strict argv validation before the
connect, and `tests/cli.rs` pins it offline by running the binary with the
credential env stripped — the probe can no longer pass for the wrong reason.

**The rules.** First: when a scheduled skill starts failing right after a
rebuild, diff the dependency repo's log against the old binary's mtime —
`git -C ~/b/gwebcdb log` explains failures no claw-skills diff can. Second: a
test gate over local connections cannot see hrana-only behavior; a reader
indexing past its SELECT is green offline and fatal on Turso, so round-trip
assertions must go through the readers, not around them. Third: a probe that
can pass for an environmental reason is not yet a probe — make the contract
hold with the environment stripped.

Verification 2026-09-11 10:15: deployed binary over real Turso + Yahoo, full
report, `rc=0` — first complete run since 09-04. `price` rebuilt from the same
fix (its `latest/at/history` carried the same mine). Declined for scope: Grok's
suggestion to read columns by name instead of index (the structural cure for
this drift class — worth its own task), and gwebcdb's pre-existing clippy debt.

## cct: the producer moved eight hours and the reader had no idea (2026-09-02)

Two alerts, four mornings apart from the same cause:

```
9/1 15:35Z  pre-market  [WARN: CCT pre-market carries no analysis] stale: payload date=2026-08-31 today=2026-09-01 age=1d
9/1 19:05Z  intraday    [cct] first fetch unusable, retrying once after 60s...
                         [WARN: CCT intraday carries no analysis] the worker has no intraday content for 2026-09-01
```

**The skill was right and nothing in it needed changing.** From 2026-08-27
through 09-01 cct degraded on every pre-market and intraday read — four
consecutive non-ok scheduled runs each — while `eod` went green on 08-31 and
09-01. Over the same days cct2, same box, same network, same Telegram route but
a generator it runs itself, recorded both modes answered by both models. The
fault is in neither the skill, the scheduler, nor the host.

**The producer started late.** Joining the worker's own `job_run_results`
(`GET /api/v1/jobs/runs`) against the four `schedule:` crons in
`~/a/cct/.github/workflows/trading-system.yml` (12:30 / 16:00 / 20:05 UTC
weekdays, 14:00 Sunday) gives each trigger's drift, in hours:

| UTC date | pre-market | intraday | end-of-day |
|---|---|---|---|
| 08-24 … 08-26 | +0.9 … +1.1 | +0.6 … +0.9 | +0.6 (08-26: **+3.3**) |
| 08-27 | **+10.0** | +8.8 | +8.3 (failed) |
| 08-28 | **+10.1** | +8.5 (partial) | +6.7 (failed) |
| 08-31 | **+6.7** | +5.4 | +3.7 |
| 09-01 | **+4.3** | +3.3 | +2.5 |

GitHub created each late run at its own start time (`created_at ==
run_started_at`, `run_attempt: 1`, no queueing; jobs lasted 0.4–10 min, so they
were not waiting on one another), and the repo is public, so Actions minutes are
not involved. This is `schedule:` behaving as documented — best effort, delayed
during high load, community reports of 8–14 hour delays, one GitHub staff reply
confirming a multi-hour backlog — decaying back toward its ~1 h baseline over
the week.

**Why the reads then fail.** The pre-market read sits 3 h 05 m after the
generator's cron, so it absorbs drift up to about 3 h; 09-01 needed 4 h 20 m.
The intraday read absorbs 3 h and 09-01 needed 3 h 19 m. `eod` reads 3 h 40 m
after its cron and that drift had already decayed under the margin — which is
exactly why `eod` looked healthy while its two siblings degraded: one incident,
three different buffers. The 60 s in-run retry is sized for the 10-minute race
it was written for (08-26: `eod` written 10 m 12 s after the read) and cannot
cross a gap measured in hours, nor was it meant to.

**The rule, third time.** `2026-08-27` ended with "a fixed time is a buffer, not
a bound". This is that sentence's full invoice: **a time-bounded consumer cannot
be paired with a best-effort producer.** The pre-market briefing has to be in
the reader's hands before 13:30Z (09:30 ET open); delivered at 16:52Z it is a
mid-session report wearing a 盤前 header, and the freshness contract — which is
what caught this — is the only reason four days of it did not read as silence.

**What changed here: `tools/check-cct-generator.py`.** Every number above came
from a hand-join across three sources, and the skill can only report what it saw
at read time — it cannot know that the row it wanted is being written right now.
The watchdog reports the drift itself and exits non-zero when a trigger is
missing, its status is not `success`, it lands later than `--grace` (2 h
default, against a ~1 h baseline), or it lands after the read that needed it.
The read times come out of `cron.db`, not a copy in the script: the cct schedule
has already drifted out of `SKILL.md` once, and a second place to keep current
is a second place to be wrong. Verified against a live capture — 2026-09-01
returns three findings naming both missed reads, 2026-08-25 returns green.

Two things it had to learn. The WAF in front of the worker answers **403** to
urllib's default `Python-urllib/3.x` and 200 to the skill's own
`nullclaw-cct/1.0` — same URL, same key, same minute — so a watchdog has to
carry a UA the path accepts. And when a trigger lands after midnight UTC the row
is filed under the *next* day's `scheduled_date` (08-28's 00:49Z intraday row is
08-27's 16:00Z trigger), so drift is measured against the nearest nominal
trigger and the output says which one it picked; a `-15.2 h` drift would read
like a clock bug instead of an eight-hour-late cron.

**Not fixed, by decision rather than oversight.** The trigger still has no bound
on its start time. Three ways to close it, all upstream or operator-side, none
of them a skill change:

1. Move generation off `schedule:` onto a Cloudflare cron trigger. `src/index.ts`
   already implements `scheduled()` → `handleScheduledEvent`, and `wrangler.toml`
   carries `crons = []` with a "3-schedule limit" comment that is still true on
   the free tier — so it fits as one folded trigger with hour-matching, or as a
   separate ticker worker.
2. Trigger from this box, whose cron demonstrably fires on the minute: all four
   cct reads ran at their scheduled minute on 09-01 (44 jobs, 40 enabled).
3. Move the reads later to absorb the drift — cheap, and it spends the one thing
   the report exists to provide. Not recommended.

**Follow-up (same day, evening): option B is the pick and it is in.** The box's
nullclaw cron now fires the four `/api/v1/jobs/trigger` POSTs at the same times
the Actions `schedule:` used — `tools/trigger-cct-job.py`, four shell jobs
(`job-6e97b576` / `job-c46b1ed4` / `job-d44da309` / `job-6236fec4`), verified
`exit_only` against the same pattern as the cct2 durable-check job, with the
trigger source header set to `nullclaw-cron`. `yanggf8/cct@c663fa8` removed the
`schedule:` block from `trading-system.yml` and kept `workflow_dispatch`, so a
day cannot get two trigger rows; the removal rationale lives in the workflow's
own header comment, and re-integration requires turning the box triggers off
first. The drift watchdog is scheduled as `job-e05f83c8`
(`5 0 * * *` UTC). Separately, the six `news` jobs disagreed on `tz_offset_s`:
the four `--account-topics` jobs stored Taipei hours as UTC and shipped at
16:33/16:36 Taipei; `nullclaw cron update --tz +08:00` makes it 08:33/08:36
(weekend 13:03), matching the two already-correct jobs.

**Open question worth a look.** `scheduler.alert_streak` is configured (3 →
`8768462400` via `nunu`) and the running binary postdates `2ae675fe`, so 08-31 —
the third consecutive non-ok scheduled pre-market run — should have escalated to
the operator chat independently of the job-first alerts. If it did not, the
streak path has a gap the scratch-daemon acceptance would not have caught: that
run exercised one synthetic missing-skill job, not four real sessions of a skill
that degrades *and* still delivers.

## news: by-topic theming graduated from shadow to render (2026-09-01)

The AI-section theming experiment (layer 6, `crates/news/src/theme.rs`) shipped
on 2026-07-23 with its own exit clause: run in `shadow` — classify, trace,
deliver byte-flat — and revisit the `ai_theme` trace once a few days of data
existed. The decision rule was written down then, before the data existed:
`其他` share median ≲ 25–30%; on days with ≥8 AI blocks, ≥1 theme with ≥2
stories at least ~half the time; shadow never perturbing delivery. Met →
`render`; not met → `off` and conclude.

Shadow ran 2026-07-23 .. 2026-08-31 and produced 44 `ai_theme` events:
28 classified, 10 `invalid_labels`, 4 `bad_result`, 2 `too_few_blocks`.

**Verdict: go.** `其他` share median **22.3%** (range 6–54%; the high tail is
real — six days sat at 38%+ — but the gate is on the median). Every classified
day carried 8–17 blocks, and **28 of 28** had at least one theme with ≥2
stories — the gate asked for half. The shape of the data also matches the
design's bet: 政策監管 is the workhorse (2–7 stories most days), while
研究突破 and 產品發表 arrive in bursts, exactly the kind of grouping a flat
digest cannot show. `NEWS_AI_THEME=render` was set on 2026-09-01 (host
`~/.nullclaw/.env`), effective from the next cron run; the binary is unchanged
and no redeploy was needed.

**The caveat that survived into render:** the classifier failed on 14 of the
44 events (10 `invalid_labels`, 4 `bad_result` ≈ 32%). Render fails open —
those days deliver the flat digest, unthemed but complete — so roughly a third
of days should be expected without `▸` headings. If `invalid_labels` clusters
after the flip, the classifier prompt or `parse_theme_response` is the place
to look, not the layout guards: the layout already proved itself on every
successful day.

The deferred optimization stays deferred: folding the classifier into the
existing half-select LLM calls (Codex's "Approach B", needing an
`AI_SUBSTAGE_CACHE_VARIANT` bump) is only worth doing if render sticks.

## news: the model's "nothing relevant today" answer was treated as a protocol violation (2026-09-01)

Six alerting runs between 2026-08-07 and 2026-08-31 — every one on 頂端客戶群
or 新品牌發表 — had the same shape, and the model had done nothing wrong.

The custom-topic prompt is alone among the four in offering an explicit escape
hatch: reply exactly 「- 今日無相關新聞」 when nothing qualifies. A model that
takes it emits zero news bullets, so `marker_stats` read `total == 0`, and
`run_custom_topic` returned that as a protocol violation. The caller
(`digest.rs`) then fell back to a raw listing of every candidate and alerted
the operator — publishing the very items the model had just rejected. Nothing
repairs it, either: the digest still shipped `ok`, so no scheduler retry ever
fired, and the same correct answer kept falling on the next thin day.

Counting honestly, because the first read was an undercount: the trace holds
79 `custom_topic_fell_back` events since it begins (2026-05-11) — 24 timeouts,
12 shape failures, 4 language failures, 38 marker failures. Only the marker
failures include the sentinel shape: 18 of them carry `marked=0/0` (頂端客戶群
×9, 財富傳承管理 ×3, 新品牌發表 ×2, 非營利組織/節稅/港股 ×1 each). The six
since 2026-08-07 were verified single-candidate (`items_numbered=1`), where
the sentinel is the only sensible reply; the earlier twelve — including 港股
on 2026-07-25 with eight candidates — share the shape in the trace but their
reply text was never recorded, so they cannot be classified retroactively.
The fix does not need the classification: a sentinel reply is honoured, and
anything else keeps falling back.

Two defects stacked. The first was the gate; the second was invisibility —
the custom-topic path returned its `Err` without ever calling
`log_validation_failed`, so the fallback event carried only the topic and the
error string. Diagnosing meant inferring the reply from the offered item
count instead of reading it.

**Fix, in `crates/news`:**

- `is_no_news_answer()` (`validate.rs`) recognises the sentinel and
  `run_custom_topic` honours it *before* the marker gate. The gate is
  deliberately narrow: every content line must be gone — a reply that answers
  and then argues has not answered the question and still falls back — and
  one line must reduce to exactly the sentinel body after peeling quotes,
  bullets and full stops, iteratively, because the prompt quotes the dash
  along with the body and one pass only removes the outer layer.
- A rejected reply is now logged verbatim (`llm_validation_failed` carries
  `stdout_sample`), so the next diagnosis reads the reply instead of
  inferring it.
- `NO_NEWS` moved beside the gates that filter it: `news_bullet_lines`,
  `content_lines` and `is_no_news_answer` all key off one definition, so the
  gate cannot drift from the filters — the failure mode where one counted the
  sentinel as content and the other dropped it is closed by construction.

**Follow-up (2026-09-02): the verbatim log paid for itself on its first day, and
the alert was still mute.** The 09-01 16:37 alert for 富人 was *not* the sentinel
class. `shape_validation`, with the reply now in the trace: `讓我分析這些候選新聞：`
followed by thirteen `- #N` lines that are editorial reasoning ("#1 和 #6 是同一
事件（同一篇「成功人士、富人有6個共同點」文章的不同來源）"), not the
`- #N 新聞標題` the prompt asks for. Every one of those bullets carries a legal
marker, so the marker gate passed and only the shape gate — the one pinned by
`reasoning_prose_is_invisible_to_the_bullet_list_but_visible_to_the_shape_gate` —
caught it. Right verdict, undiagnosable alert.

Counting the class turns one sentence into four diseases: 81
`custom_topics_fell_back` events since 2026-05-06 are 39 `marker_validation`,
24 `timeout`, 13 `shape_validation`, 4 `language_validation`, and the operator
has read all of them as "(LLM failed)" behind a single 30-day cluster counter.
The alert detail is now `富人=shape_validation; 節稅=timeout after 60s` (`98b5f08`).

Closed the same session, because the 09-01 alert proved it was a wrong shape,
not a non-answer: a `shape_validation` rejection (every bullet carrying a legal
marker) is retried once with a **rewritten** prompt — "你上次輸出的是分析與
評論，而不是選取結果；只輸出 - #N 標題" — under the same wall-clock budget
guard as the timeout retry (`crates/news/src/agent.rs::try_reformat_retry`;
traces `llm_agent_reformat_retry`, `custom_topic_reformat_retry_ok`). A second
bad answer still falls through to the same raw-listing fallback with the
original reply logged, so the gate's verdict is unchanged; the retry only
rescues the case the model can actually produce. `marker_validation
marked=N<M` (partial selections) and `language_validation` remain deterministic
same-prompt failures and are still not retried. The fallback's cost — it
publishes every candidate the model was asked to exclude — is unchanged.

## cct2: the timeout, and the primary model that was answering only sometimes (2026-08-27)

A `[cron] skill 'cct2' degraded: failure=timeout repair=retried_failed` alert on
2026-08-25 turned out to have two separate causes stacked on one job, and
finding the second one required not trusting the first fix.

**The timeout was a race the scheduler always wins.** `LLM_TIMEOUT_S = 120`
(`crates/cct2/src/llm.rs`) is the budget for *one* LLM call; the four cct2 cron
jobs carried `timeout_secs = 120` for the *whole run*. Equal budgets mean the
scheduler kills the skill at the exact moment the inner call is still entitled
to be waiting, so any slow upstream day is fatal. Nothing had changed in the
job settings — every cron-seed backup shows the same 120 — and runs from 08-13
to 08-24 all finished ok in 57–83 s. The 08-25 run took 241 s, which is
120 + 120 plus change: the original and the `retry_once` retry, both killed.

Two details worth keeping. The retry actually *completed its work* — the
journal for that day was written at `made_at 08:32 EDT` — and died before
delivery, so option A did its job and no half-finished report reached Telegram.
And resizing the budget was not possible without churn: `nullclaw cron update`
had no `--timeout`, so changing it meant remove + `add-skill`, which mints a new
job id and orphans that job's `cron_runs` history. That gap was closed on the
nullclaw side (`2d01f18f`, plus `84671712` / `a50560a2` bounding the value
everywhere it is parsed or loaded — `sqlite3_bind_int` takes a `c_int`, so an
over-range value used to trap mid-write rather than validate). The four jobs
now hold 300 s.

**The second cause was hiding behind an honest degradation.** Manual runs
showed `WARN primary: no text block (stop_reason=max_tokens, blocks=["thinking"])`
— MiniMax-M2.7 spending its entire `MAX_TOKENS = 4096` output budget on its
thinking block and returning no text at all. The report still shipped, footed
`單一模型回應` instead of `雙模型對照` (`render.rs:224`), rows non-empty,
`[skill-status:ok]`, no retry, no alert. The WARN is stderr-only and
`cron_runs.output` keeps just the ~74 bytes of marker lines, so none of this is
visible after the fact.

Measuring the frequency needed two tricks, because the obvious source is empty:

- **Live sampling.** Three `--mode eod` runs on 2026-08-27 gave 1 WARN in 3.
  So the first read — "reports have been backup-only since 08-26" — was
  overstated; it is intermittent, and an intermittent quality loss is exactly
  the kind that survives a spot check.
- **The journal, read sideways.** A consensus confidence can only end in `.xx5`
  if `merge.rs:94` averaged two models, so scanning `cct2/journal/*.json` for
  three-decimal values proves dual-voice on a past day at zero API cost. Five of
  the last ten trading days prove it, 2026-08-26 among them. Two-decimal values
  prove nothing either way — the heuristic has one direction only.

**Fix: primary switched to MiniMax-M3.** Raising `MAX_TOKENS` was the tempting
move and the wrong one — it had already gone 2048 → 4096 for this same symptom
during the port (the reasoning is still in the comment above the constant), and
thinking length has no ceiling to buy headroom against. The nullclaw agents had
moved to M3 on 2026-06-30 against the same thinking-stall symptom, so the
precedent was same model family, same failure, already resolved. Downside was
bounded: a model name the endpoint rejects degrades to backup-only, which was
the status quo.

Three runs after the switch: no WARN, `雙模型對照` all three times, and a real
divergence (NVDA, primary 看漲 85% vs backup 中性 65%) proving the primary was
genuinely answering rather than both paths falling to the backup. Runs also
dropped from 35–49 s to 9–11 s, which retires the original timeout race on its
own — the runaway thinking pass *was* the slow part.

`DEFAULT_PRIMARY_MODEL` moved with the config. It is only read when
`config.json` is missing, but leaving it on M2.7 would have quietly reinstated
the defect on any host without one (a fresh install, the nanoclaw container).

**The measurement problem is fixed too, which matters more than the model.**
Every run now appends a line to `journal/models.jsonl` naming each model and
whether it answered, so the next silent half-outage is a `grep` rather than the
`.xx5` inference above — that trick reads a past day at zero cost, but it can
only ever prove dual-voice, never its absence. The record went in the journal
directory and not in the day's prediction file: the close would have had to
read-modify-write that file to add its own line, and a crash in that window
trades a real prediction for "no review available". `answered` and per-model
`tickers` are separate fields because a model can reply and still omit a
ticker, which `answered` alone would report as a clean run.

**The record is now checked daily, not just written.** A durable shell job
`30 0 * * *` UTC (`job-fcd2b92d`, `tools/check-cct2-models.py`) exits non-zero
when the latest business day is missing either mode or a model went quiet, so
the silent half-outage this whole feature grew out of now surfaces as a cron
alert instead of a `grep` someone has to remember to run.

---

## cct: the eod read that raced the worker write (2026-08-27)

A `[cron] skill 'cct' degraded: failure=contract_degraded` alert carried
`[WARN: CCT eod carries no analysis] the worker has no eod content for
2026-08-26`. The WARN comes from `crates/cct/src/main.rs:119` and fires only
when `report.has_content == Some(false)`. That value is the worker's own
answer from the envelope's `metadata.has_content`, not a reader-side
heuristic — the skill did not misjudge.

The cct eod job `skill-a9cb5ac0` was scheduled at `10 23 * * 1-5` with
`tz_offset_s=0` (23:10 UTC). That run started `2026-08-26 23:10:14Z` and
finished in 4 s. The worker's row for business_date `2026-08-26` has
`_d1_created_at = 2026-08-26T23:20:26.502Z` — 10 m 12 s after the read.
Querying the worker now returns `metadata.has_content: true` for the same
day, so no data was lost.

Behaviour on this path is by design: `SkillStatus::Degraded` still delivers
(the stale-but-real report is footed `EOD analysis not yet available`),
`repair_policy=none` so there is no retry and no duplicate message, and
`cron_runs.output` keeps the body (cct has no `--deliver-to`, so stdout is
the record). Over the last 30 days cct had 12 degraded runs out of 66
spread across all four modes — not one cause — with three distinguishable
bodies in `cron_runs` (`EOD analysis not yet available`, `尚未產生或暫時
無法存取`, `No intraday data available`). The fix here addresses only the
first kind. The 2026-07-28 cluster (all three modes) was the day the
upstream pipeline was re-enabled after being auto-disabled for ~50 days.

**Fix: move the eod read from `10 23` to `45 23` UTC** via
`nullclaw cron update <id> --expression '45 23 * * 1-5'` — in-place, so the
job id and its `cron_runs` history survive. `23:45Z = 19:45 EDT (18:45 EST)`
is still the same UTC day and the same ET trading day, well clear of both
midnights, so `freshness.rs::comparison_today` is unaffected. The margin
rests on one observed worker completion time: the worker ignores `?date=` and
always serves the latest row, so no distribution of past completion times
could be obtained, and `2026-08-25` was `ok` at `23:10Z` — completion time
drifts and cct sits on the edge. A fixed time is a buffer, not a bound;
a durable fix would be the worker notifying or the skill retrying on
`has_content == false`, but that is a different kind of change.

---

## cct: the degradations nobody saw pile up, and the alert that was never configured (2026-08-28)

The eod post-mortem above closed with "a durable fix would be the worker
notifying or the skill retrying on `has_content == false`". Both halves of
that sentence happened, and the road between them surfaced a fault that had
been silent for as long as nullclaw has had an alert config.

**The durable fix arrived first.** `84aba5f` gave cct an in-run retry on
`has_content == Some(false)` — one 60 s wait, one refetch, `repair_policy=none`
so no scheduler retry can pair with it into a duplicate. Checking that against
the degraded history showed the retry was aimed at the rarer of two shapes: of
the 12 degraded runs on record, 3 were the not-written-yet shape but 5 were
`None` — transport/envelope failures landing on the "尚未產生或暫時無法存取"
placeholder, mostly a dropped connection or a 500 that recovers inside a
minute. `4cecb4b` extended the same retry to that case. A retry run typically
takes ~65 s against the 120 s job timeout (eod holds 300 s); only both fetches
burning the full 30 s read budget (~130 s) would be killed at 120 s, an
accepted edge. The 60 s sleep holds the sequential run queue — the price of
not using a scheduler retry, which would duplicate Telegram on degraded.

**The second half started with a wrong premise of mine.** The streak question
("cct keeps degrading — why does nobody see it pile up?") began with my claim
that skill degraded runs had no alert at all. Reading gateway.zig corrected
that: per-run degraded alerts exist, job-first. The corrected question — why
cct's repeated degradations never escalate to the operator — went to Codex,
and the root cause was not in any alerting logic: `config_parse.zig` never
parsed `scheduler.alert_channel` / `alert_to` / `alert_account`. The struct
fields existed, two read sites existed, tests set the fields by hand — but
nothing filled them from the file, so `state.alert_delivery` was permanently
null and every operator-fallback alert was silently dropped by
`deliverResult`. "The operator channel is configured" was true of the config
file and false of the binary. (`delivery.mode=always` jobs like cct still
alerted job-first, which is why cct's own chat kept receiving reports
throughout.)

**Fix: `2ae675fe` in nullclaw** — parse the three fields (non-empty gated,
the `claim_secret` precedent) plus a new `scheduler.alert_streak` (default 3,
0 disables); `detectRunStreak` counts consecutive non-ok scheduled runs over
`cron_runs`, edge-triggered (trigger exactly at `streak == N`, an ok run
re-arms); `maybeAlertSkillStreak` fires from all seven non-ok completion
paths, including the six pre-exec early exits that previously ended in
`complete(execErrorRunResult())` with no escalation. Operator chat: 8768462400
via account `nunu`; per-run alerts stay job-first. Reviews (Grok, then Codex
in four one-question delegations) earned their keep: the six early-exit
invokes, an id-anchored window replacing a wall-clock one, empty-string
gates, `.always` forced on the job-derived fallback — and, worst, that
`retry_once` writes two rows sharing a byte-identical trace id, so naive row
counting walks 2, 4, 6 and never hits 3; adjacent same-trace rows now collapse
into one logical run. My own first collapse implementation held a
`sqlite3_column_text` slice across steps — the row buffer is reused, so every
row compared equal to its neighbour and the streak was always 1. The tests
caught that one; the reviews did not.

**Acceptance found a second latent bug.** The procedure Codex drafted claimed
`NULLCLAW_HOME` isolates both config.json and cron.db. It isolates only
config.json: `cronDbPath()` composed `$HOME/.nullclaw/cron.db` while
`ensureCronDir()` created `defaultConfigDir()` — with `NULLCLAW_HOME` set
elsewhere the DB's parent was never created and every open failed with
`SqliteOpenFailed`, silently falling back to cron.json. The scratch daemon
read the real cron.db (43 jobs) for two minutes before the sha256 fingerprint
check proved it had written nothing. `f5641c9e` resolves both through the
same directory; production (`NULLCLAW_HOME` unset) is unaffected. The
acceptance itself — a HOME-isolated scratch daemon, a missing-skill job, and
per-run delivery pointed at a nonexistent account so only the operator-first
path could reach nunu — fired exactly one alert on the third consecutive
non-ok run, stayed quiet on the fourth, and left production cron.db
byte-identical.

Two habits this arc reinforced. `zig build test` alone silently skips every
sqlite test — `-Dengines=base,sqlite` is load-bearing, not optional. And a
delegated *procedure* is a draft until every command is verified against the
binary it will run: Codex's had one wrong premise and would have tripped its
own `test -f "$SCRATCH/cron.db"` step.

---

## cds-con: the spread renderer, retired (2026-08-13)

cds-con is the daily push for attribute 2 of the `~/b/finance-engineering`
research — "was corporate bond cost high or not". It had drifted into
measuring the wrong thing: not the Baa yield's own **level** (borrowing cost)
but the **direction** of the Baa−Aaa quality spread (how much more junk costs
than quality — credit stratification, a different question). A high-cost year
can be compressing and a low-cost year widening, and the direction measure
could not separate the anchors: five of six carried the same label, and 1966
(50th percentile) sat in the same class as 1999 (12th).

The owner's ruling of 2026-08-12 retired the charter and made `finance-cli`'s
`cost level` the single definition of attribute 2. The measure is the Baa
yield itself, cut at the median of an as-of expanding window (observations up
to and including the one being read, never the future).
`crates/cds-con/src/cost.rs` mirrors `cost_cmd::level_at` byte for byte,
including the integer truncation that decides the label on the boundary — when
the two disagree, finance-cli is right. The present-tense rule is in
[`CLAUDE.md`](CLAUDE.md).

Once the message became the level reading (`render_cost_parts`), the entire
spread renderer beneath it — `render_parts` and everything it called: the
`baa10y`/`baa` lead pair, the per-series 佐證 blocks, the
`cds_message_series` / `cds_message_lead` config plumbing, the
`require_single_kind` adjacency guard — became callerless. It was kept for a
day under a "retired, do not read anything below as delivered" module doc,
then cut: ~518 lines out of `render.rs` and 1878 lines of tests
(`tests/render.rs`) with it. The attribute-2 path (`render_cost_parts`,
`cost.rs`, and the `cost` / `cost_message` / `contract` test files) is
unchanged and green.

**The shape worth keeping.** The baa−aaa derivation lived in `analyze()`,
which the level path still calls — so it was *not* callerless. It ran on
every `analyze()`, computed a `SeriesKind::Spread` row, and was displayed by
nothing after the renderer went: dead-but-reachable, not
dead-and-unreferenced. A shared function can keep a retired feature's
computation alive invisibly, and "no caller" is the wrong test for a function
on a shared path — the right test is whether anything reads its output. The
`BAA_AAA_KEY` / `BAA_AAA_LABEL` / `DERIVED_ORDER` constants and the
`baa_aaa_spread` import went with it, because that derive block was their
only remaining user.

An earlier reverse rule in `CLAUDE.md` forbade any classification in cds-con,
written up from an implementation detail and then cited as policy. It was
never the owner's. The window-flipping objection behind it is answered by the
as-of basis, which fixes one window and prints its `n` — a reading on 129
observations cannot be read as if it were on 1291. The design authority for
the retired shape is `docs/specs/2026-08-04-cds-con-readability-v2-design.md`.

## The degraded alert with no reason, and the ET/UTC split behind it (2026-08-07)

A `cct` eod cron alerted `failure=contract_degraded repair=none` with a body of exactly one string:
`no stderr`. That is nullclaw's literal placeholder (`gateway.zig`, the degraded branch) for a skill
that wrote none. A fix the day before — 58dbcb2, "every rejected envelope has to say why" — was
supposed to have abolished reasonless alerts, and had not.

**It had instrumented one half of a fork.** `api::get` returning `None` warned on every path. The
other arm — payload arrives intact, and the per-mode predicate says it holds no analysis — wrote
nothing at all. Same symptom, other branch. Fixed in 8e92b91 with `content_gap`, which returns `Some`
exactly when the predicate refuses and carries the route's own words as the reason.

**Why the data was missing was not a bug here at all.** GitHub Actions never created cct's 20:05 UTC
end-of-day run on 2026-08-06 — no run exists — after the 16:00 UTC one failed with "The job was not
acquired by Runner of type hosted". The skill was right to degrade; it just would not say so.

**The review found more than the review was for.** An adversarial pass over the fix, corroborated by
hand, turned up three things the fix had not touched:

- The quoted upstream text was unbounded. A hostile `key_events` produced 12,079 bytes of stderr, and
  nullclaw truncates the alert preview at 200 **bytes** — landing mid-codepoint, which hands Telegram
  invalid UTF-8 and can destroy the very alert the commit existed to populate. Bounded in 0bb481b.
- The tests exercised `--mode eod` and nothing else, so suppressing the warning for pre-market alone
  left the whole suite green.
- The report routes derived "today" as `new Date().toISOString().split('T')[0]` — a UTC date — while
  the jobs write under an ET business date. That is the four-to-five-hour window after 00:00 UTC in
  which the reader asks D1 for a day the writer never used.

**That last one turned out to be the real subject.** Chasing it across the cct repo found the same
shape four more times: a `toLocaleString` → `new Date` → `toISOString` round trip that agreed with ET
only because Workers run TZ=UTC; a `normalizeToETDate` that shifts a date-only string back a day; an
`isTradingDay` reading the *host's* weekday, correct on Workers and one day out on the UTC+8
development machine, where it called Sunday a trading day; and `getWeekString`/`getWeekStartDate`
that were not inverses, so on Mondays and Tuesdays the weekly route read the previous week's rows and
labelled them as the current week. Each was individually plausible. None was written down anywhere.

The answer was to stop deriving the day at all. `metadata.business_date` and `metadata.has_content`
now travel on every report envelope: the day the content is *about*, from the row that supplied it,
and whether anything was found for it. "No data for this day" and "here is this day" no longer arrive
in the same shape — which is what let a dead upstream look healthy for 50 days (2026-06-08 to 07-27).

Design: `~/a/cct/docs/specs/2026-08-07-business-date-envelope-design.md`. Consumer plan:
[`docs/superpowers/plans/2026-08-07-cct-consumer-business-date.md`](docs/superpowers/plans/2026-08-07-cct-consumer-business-date.md).
The present-tense rule is in [`CLAUDE.md`](CLAUDE.md).

**Worth keeping from how it went.** Both plans were corrected *during* execution, four times between
them, and every correction was a step that would have produced a working-looking bug: an intraday
content predicate reading a field only the empty shape sets; a weekly clamp writing `2026-W52` into a
`YYYY-MM-DD` field; a clock test that can only fail during four hours of the day. Writing a date rule
without running the code that implements it is the failure this whole entry is about, and the plans
committed it twice before review caught them.

## `lib/`, `scripts/run.py` and autocli — the Python deletion (2026-08-02)

Moved out of `CLAUDE.md` on 2026-08-06. The section had outlived itself in a specific way worth
noting: its heading claimed `lib/` had external dependents while its own first sentence said there
were none left, and it described `~/.nullclaw/skills/lib` in the present tense after that symlink had
been deleted. The rules it still carried (keep `tools/differential/fixtures/`; the sanitizer corpus
is canonical; `run.py:NNN` citations are provenance) stayed in `CLAUDE.md`.

### Related: `lib/` has dependents outside this repo

`~/.nullclaw/skills/lib` symlinks to this repo's `lib/`, and two skills that do
**not** live here resolve their imports through it:

**There are no external consumers left, as of 2026-08-01.** `cct` moved into
this repo and runs Rust; `autocli` was retired.

autocli was removed rather than ported. It had no cron job, had not been
touched since 2026-04-13, and was the only skill not under version control —
a real directory inside `~/.nullclaw/skills` that the local repo there did not
track, with no remote. Its advertised surface did not hold up either: of four
sites tested, only `hackernews top` returned data. `bbc news` and
`reddit frontpage` both failed with "Chrome extension not connected", and
`arxiv paper` failed because the skill passes `--limit` to every subcommand and
that one does not accept it. A copy is at
`~/.nullclaw/skills-archive/autocli.retired.20260801-144629`.

`lib/` and every `scripts/run.py` were deleted on 2026-08-02, along with the
`~/.nullclaw/skills/lib` symlink. Nothing imported them any more: `cct` had
moved into this repo, `autocli` was retired, and `ainews` had been Rust for
weeks — its remaining mentions of `claw-skills/lib` are provenance comments and
an archived script, not imports.

Three things did depend on the Python at deletion time, and were dealt with
first rather than discovered afterwards:

- `crates/{chipcon,inflation-con,oilcon}/tests/differential.rs` each spawned a
  `drive_python.py`. Their verdicts are frozen now; see the oracle table above.
- `tools/differential/*.sh` could not survive the Python and are gone. The
  fixture directory stays, because `crates/weather/tests/sources.rs` reads
  `tools/differential/fixtures/cwa_past_only.json`.
- The sanitizer corpus moved to `claw-core/tests/sanitize_corpus/`, with the
  Python's answers recorded beside it.

Rust source comments still cite `run.py:NNN`. Those are provenance for a rule,
not links — git history is where the line lives now.
