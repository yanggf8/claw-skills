---
name: mindfulness-spirit
description: 身心靈 × AI 系列文章自動產出，透過 persona-core 產生、檢查並發布專欄。
version: 0.7.0
author: yanggf
always: false
requires_bins: ["persona-core", "nullclaw"]
requires_env: ["PERSONA_REGISTRY_DB_URL", "PERSONA_REGISTRY_DB_TOKEN"]
---

# mindfulness-spirit

「身心靈 × AI」系列文章 skill。這裡只保留素材選擇與 prompt 模板；persona、
history、editorial plan、LLM draft/checklist、citation restore、key-link
persistence、dev.to / Telegram delivery、failure dump、plan mark-published 全部由
`persona-core` CLI 負責。

## Script

```
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit
```

Rust (`crates/mindfulness-spirit`). The Python was removed on 2026-08-02;
recover it from git history if a rollback is ever needed. Publish the binary
with `tools/install-skill.sh mindfulness-spirit`, never by hand.

## Commands

```bash
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit write [--dry-run]
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit [--dry-run]
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit fix-signature DEVTO_ID [--dry-run]
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit write --draft-only
~/.nullclaw/skills/mindfulness-spirit/bin/mindfulness-spirit check ARTICLE.md SOURCES_DIR
```

`--draft-only` runs every model pass and the fact check, prints the path of the
checked article, and stores and sends nothing. `check` applies the same fact
check to any finished article; `SOURCES_DIR` is the `sources/` directory a run
leaves in its work directory (`sources.tsv` + `N.txt`).

`--account` / `--deliver-to` 已移除；發布目的地由 persona-core column
`delivery_target` 決定，避免兩套 routing source of truth。

## Configuration

`~/.nullclaw/config.json` must include:

```json
{
  "skills": {
    "mindfulness_spirit": {
      "persona_slug": "ping-w",
      "column_slug": "<running season>",
      "publish": true,
      "main_image_url": "https://example.com/cover.png",
      "checklist_provider": "anthropic",
      "checklist_model": "claude-opus-5-6",
      "writer_provider": "anthropic-custom:https://api.minimax.io/anthropic",
      "writer_model": "MiniMax-M3",
      "notify_chat_id": "<telegram chat id>",
      "notify_account": "main"
    }
  }
}
```

`persona_slug` is required. `column_slug` selects the running season and
defaults to the current one; starting the next season is a config edit, not a
code change. `publish` and `main_image_url` are still read for operator
visibility, but publish behavior is controlled by the persona-core column row.

dev.to tags belong to the column (`persona-core columns update <slug> --tags
"ai, ethics"`, migration 023). A run moves the article's title into frontmatter
beside those tags and stores that copy (`publish.md` in the work directory;
`body.md` stays as checked). `title_hint` is never changed: it is the topic a
retry needs. Requires a persona-core with migration 023; without column tags the
run warns and publishes without them.

`checklist_provider` and `checklist_model` are required and go together: they
name the model that picks the sources, edits the draft and checks the facts. It
must differ from the writer's model, because a writer does not check itself.
For the editing pass alone, the fallback behind it is the pinned writer's model. The fact check has no fallback: if that model is
down, nothing is published.

`notify_chat_id` and `notify_account` name the Telegram chat that is told when
a run publishes nothing, and the nullclaw account that sends it. Without them
the run warns on stderr and nobody is told.

`writer_provider` and `writer_model` are required and go together (null or
blank is unset; a non-string value is an error naming the key): an unnamed
writer could turn out to be the fact checker itself. The writer does not
follow nullclaw's default — the default moved under this
skill between 2026-12-04 and 2026-12-08 (MiniMax-M3 → M4 → M3.1-Flash), and
2026-12-11's run broke with it, while MiniMax-M3 kept succeeding. A live run
prints `Writer: <provider>/<model>` beside the
`Checklist reviewer and fact checker:` line. `anthropic` needs `models.providers.anthropic.api_key` in the
same config file.

Pinning by explicit `--provider`/`--model` also turns off nullclaw's own
fallback chain for that call (`applyFallbackPolicy` in
`~/nullclaw/src/agent/cli.zig`). If either model is down or rate-limited,
nothing is published that run, rather than falling back to a model nobody
chose, and the installment stays `planned`.

## Flow

0. Emit `[skill-status:ok]` / `[trace:]` on success. The Python emitted
   neither, so every run — including the ones that published — was recorded as
   `content_invalid` by the `skill_contract` cron.
1. Read stable prompt blocks from persona-core:
   `personas show`, `history list`, and `plans next` with `--as-prompt-block`.
2. Choose material. The checker model turns the week's topic into up to four
   searches (`prompts/queries.md.tmpl`); these and the eight standing queries
   go to Google News RSS; the model then ranks the headlines that fit the topic
   (`prompts/select.md.tmpl`).
3. Read full text. Each pick's Google News link is decoded to the publisher's
   own address and the page is read, in ranked order, until five are readable.
   A page that is paywalled, blocked or too short is skipped and never becomes
   a source. Fewer than two readable reports holds the article.
4. Write, then edit: `prompts/writer.md.tmpl` and `prompts/checklist.md.tmpl`,
   both with the full source texts in the prompt. The plan's topic and angle
   are direction, not fact.
5. Check (`prompts/factcheck.md.tmpl`, `src/verify.rs`). The program numbers
   every sentence and the checker must rule on each one: opinion, bad, or fact
   with words copied from a source. The program looks those words up in the
   source text. A sentence skipped, ruled bad, quoted from nowhere, quoted from
   another report than the one it cites, or citing a source that does not exist
   is a problem.
6. Any problem: correct, at most twice (`prompts/rewrite.md.tmpl`, writer's model) and
   check again. The model answers per flagged sentence, delete or replace, and
   the program applies it, so text that passed is not rewritten. The second time
   the program deletes what is still wrong, headings excepted, instead of asking. A rewrite that
   changes nothing ends the run. Still a problem: **nothing is stored or published**, the
   installment stays `planned`, the supervisor gets a Telegram message naming
   the sentences, and the run exits 1. An article without its own `# ` title,
   with an unpaired 「」 mark, or with a link the writer typed, is a problem too. Every other failed run
   also sends a message.
7. On a line that states a fact without a citation, the program adds the sources
   the checker quoted; list steps resting on the same source as the last
   marked line before them
   stay unmarked. The program, not a model, also appends the persona signature and the note that
   the article was drafted by AI and published without a human reading it.
8. `columns installments prepare`, `update-body` (restores `[來源 #N]` to
   publisher links), `publish` (delivery, failure dump/alert, history, plan
   mark-published).

Every pass runs with `nullclaw agent --isolated --no-tools`. Prompts, replies,
sources and problem lists stay in the per-run work directory
(`mindfulness-spirit-*` under the temp dir): `sources/`, `draft.md`,
`review-N.md`, `factcheck-N.txt`, `problems-N.txt`, `rewrite-N.md`, `fixed-N.md`, `body.md`.
On a timeout only the first 10,000 characters of a stream are kept. A failure
ends stderr with one line short enough for the operator preview.

The check is not a guarantee. It cannot catch an error the source itself makes,
or a wrong reading that both the checker and its quoted evidence share.

`--dry-run` stops after RSS fetch, prompt-block reads, and temp-file rendering.
It calls no model, so it reads the standing searches in feed order, and it does
not prepare, draft, or publish.

## Operator Notes

`update-body` persists with `validation_ok=true`, and it is only ever reached
after the checklist and the fact check passed. **A failure of either aborts** — nothing is
prepared, stored or published, the installment stays `planned`, and next
week's run picks up the same one. An earlier version published the unreviewed
writer output under a `degraded` summary; that made the label the only
difference between reviewed and not, and the skill's own tests were written to
forbid it. This section described that behaviour for months after it was
removed.

An exhausted season is exit 4 from `columns installments prepare` —
persona-core's not-found. The binary prints a hint naming both fixes. That
state produced six consecutive weeks of Friday failures once, diagnosed as a
broken skill.

Prompt text lives in `prompts/*.md.tmpl`, resolved relative to the binary at `<skill>/bin/<name>`. A slot the renderer
cannot fill is an error, not a blank: a silently-empty `{topic_block}` yields
an article that reads fine and is no longer part of a series.

## Schedule

Weekly Friday 07:00 Asia/Taipei cron entry. The season it writes for is
`skills.mindfulness_spirit.column_slug`:

- expression `0 7 * * 5`, timezone `+08:00`
- job id `skill-a1c95bb5-d369-4c86-a6d0-8a03a2e92b19`
- timeout 3600s, `verify=skill_contract`, `repair=retry_once`

The matching seed row is in `~/.nullclaw/cron-seed.json`; do not add a second
concurrent cadence without retiring this one.
