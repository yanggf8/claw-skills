---
name: mindfulness-spirit
description: 身心靈 × AI 系列文章自動產出，透過 persona-core 產生、檢查並發布專欄。
version: 0.4.0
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
```

`--account` / `--deliver-to` 已移除；發布目的地由 persona-core column
`delivery_target` 決定，避免兩套 routing source of truth。

## Configuration

`~/.nullclaw/config.json` must include:

```json
{
  "skills": {
    "mindfulness_spirit": {
      "persona_slug": "ping-w",
      "column_slug": "machine-and-cushion",
      "publish": true,
      "main_image_url": "https://example.com/cover.png",
      "checklist_provider": "anthropic",
      "checklist_model": "claude-opus-5-5",
      "writer_provider": "anthropic-custom:https://api.minimax.io/anthropic",
      "writer_model": "MiniMax-M3"
    }
  }
}
```

`persona_slug` is required. `column_slug` selects the running season and
defaults to the current one; starting the next season is a config edit, not a
code change. `publish` and `main_image_url` are still read for operator
visibility, but publish behavior is controlled by the persona-core column row.

`checklist_provider` and `checklist_model` are optional and go together (one
without the other is a config error). When set, the checklist pass runs on
that model (`nullclaw agent --provider ... --model ...`) and the fallback
reviewer behind it is the pinned writer's model when `writer_provider` /
`writer_model` are set, else nullclaw's default model: a reviewer that fails
(out of API credit, down, timed out) costs one retry, not the week's article.
With no checklist model configured, the pinned writer (or the default) is the
sole reviewer.

`writer_provider` and `writer_model` are optional and go together, under
exactly the same rules (both or neither; null or blank is unset; a non-string
value is an error naming the key). When set, the writer pass runs on that
model instead of following nullclaw's default — the default moved under this
skill between 2026-12-04 and 2026-12-08 (MiniMax-M3 → M4 → M3.1-Flash), and
2026-12-11's run broke with it, while MiniMax-M3 kept succeeding. A live run
prints `Writer: <provider>/<model>` (or `Writer: default model`) beside the
`Checklist reviewer:` line, whose `(fallback: …)` now names the real
fallback. `anthropic` needs `models.providers.anthropic.api_key` in the
same config file.

Pinning by explicit `--provider`/`--model` also turns off nullclaw's own
fallback chain for that call (`applyFallbackPolicy` in
`~/nullclaw/src/agent/cli.zig` clears `fallback_providers` and
`model_fallbacks` whenever an explicit model is given) — for the writer and
for a `checklist_*` reviewer alike. If the pinned writer is down or
rate-limited, the writer pass fails and nothing is published that week,
rather than falling back to another model. And when both pairs are set, the
last-resort reviewer behind a failed checklist is that same pinned writer
model, also called without a chain behind it: the pinned model being down
fails the writer, the reviewer and its fallback alike, and the installment
stays `planned`.

## Flow

0. Emit `[skill-status:ok]` / `[trace:]` on success. The Python emitted
   neither, so every run — including the ones that published — was recorded as
   `content_invalid` by the `skill_contract` cron.
1. Fetch Google News RSS with the eight skill-local mindfulness / AI queries
   (five English, three Chinese; the locale follows the query).
2. Read stable prompt blocks from persona-core:
   `personas show`, `history list`, and `plans next` with `--as-prompt-block`.
3. Render `prompts/writer.md.tmpl`; pass `prompts/checklist.md.tmpl` through.
4. Write prompt + material TSV files to a temp directory.
5. Run writer → checklist with `nullclaw agent --isolated --no-tools` inside
   the skill (the material is already in the prompt; a model free to browse
   spent its budget browsing). The writer runs on the pinned writer model
   when configured, else the default. As each pass finishes, its raw stdout
   and stderr are saved in the per-run work directory — `draft.md` /
   `writer.stderr` for the writer, `review-N.md` / `review-N.stderr` for the
   Nth reviewer attempt — on success and on failure alike, with one
   exception: on a timeout only the first 10,000 characters of stdout and of
   stderr are kept (`clip` in `agent.rs`), so the saved evidence in that case
   is truncated, not the full raw output. A failure ends
   stderr with one line carrying the work directory path first and the
   reason's tail (the trailing `error: …`, not nullclaw's leading `info(…)`
   timing lines), cut so the line fits the first 200 bytes the operator
   preview keeps of the last stderr line; each reviewer's full reason rides
   on its own earlier line.
6. `columns installments prepare <column_slug> --print-id`.
7. `columns installments update-body <id>` stores the body, restores
   `[來源 #N]`, and records validation status.
8. `columns installments publish <id>` handles title/signature/secrets,
   delivery, failure dump/alert, history, and plan mark-published.

`--dry-run` stops after RSS fetch, prompt-block reads, and temp-file rendering.
It prints the writer prompt path and does not prepare, draft, or publish.

## Operator Notes

`update-body` persists with `validation_ok=true`, and it is only ever reached
after the checklist passed. **A failed checklist aborts** — nothing is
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

Prompt text lives in `prompts/writer.md.tmpl` and `prompts/checklist.md.tmpl`,
resolved relative to the binary at `<skill>/bin/<name>`. A slot the renderer
cannot fill is an error, not a blank: a silently-empty `{topic_block}` yields
an article that reads fine and is no longer part of a series.

## Schedule

Weekly Friday 07:00 Asia/Taipei cron entry. The season it writes for is
`skills.mindfulness_spirit.column_slug`, currently `machine-and-cushion`:

- expression `0 7 * * 5`, timezone `+08:00`
- job id `skill-a1c95bb5-d369-4c86-a6d0-8a03a2e92b19`
- timeout 1800s, `verify=skill_contract`, `repair=retry_once`

The matching seed row is in `~/.nullclaw/cron-seed.json`; do not add a second
concurrent cadence without retiring this one.
