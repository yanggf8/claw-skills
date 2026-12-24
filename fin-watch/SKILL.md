---
name: fin-watch
description: Weekly finance-review digest plus one-shot alerts when a written threshold is crossed (slot bands, breakeven, 10Y yield, inflation-con level, oil-to-core, EWT drawdown); signal-only
always: true
---

# fin-watch

The mechanical half of `~/b/finance-engineering/weekly-review.md`. That
project owns the rules; when a trigger changes there, change it here. It
reports facts and never says buy, sell or rebalance.

## Script

`~/.nullclaw/skills/fin-watch/bin/fin-watch`

| Mode | Sends |
|---|---|
| `--mode weekly` | The whole checklist, every run |
| `--mode alert` | Only checks that newly crossed their threshold; otherwise a no-op line |

`--deliver-to CHAT_ID`, `--account NAME`, `--config PATH`. Without
`--deliver-to` it prints and records nothing, so it is safe to run by hand.

## Checks

| Check | Triggers when | Source |
|---|---|---|
| Slot weight | outside the goal band | share counts, cash and bands from `finance-cli overview`, re-priced with Yahoo |
| Drawdown | `drawdown_pct` or more below the one-year high | Yahoo **dividend-adjusted** close; the plain close counts a distribution as a loss |
| 10Y breakeven | above `breakeven_above_pct` | FRED `T10YIE` |
| 10Y yield | below `nominal_10y_below_pct` | FRED `DGS10` |
| inflation-con | YELLOW or RED | that crate's own `classify`, with its `policy_stance` |
| Oil to core | core CPI m/m rose two prints running (at 0.1) and energy CPI is above six months earlier | FRED `CPILFESL`, `CPIENGSL` |

The weekly digest also prints, as context without a verdict, core PCE and core
CPI annualized over three and six months and the six-month FEDFUNDS change
beside its +100bp reference line, all computed by the inflation-con crate.

The last check says the pattern is present, not that oil caused it.

## Alert state

`state.json` keeps one episode per check. An episode is announced once, again
only if it worsens (YELLOW to RED), and closes after
`rearm_clear_observations` distinct data dates back under the threshold. It is
saved only after a successful send. A check that could not be measured leaves
its episode alone.

## Config

Copy `config.example.json` to `config.json` (gitignored). Every key is
required; there are no built-in thresholds.

## Status

- `ok`: everything was measured.
- `degraded`: some of it was not. The weekly message lists what is missing.
- `failed`: nothing could be measured, config or state is unreadable, or the
  send failed. Nothing is delivered.

## Cron

```
nullclaw cron add-skill "0 9 * * 6" fin-watch --deliver-to <chat_id> --timeout 180 --tz +08:00 --verify skill_contract --repair none -- --mode weekly
nullclaw cron add-skill "20 7 * * 2-6" fin-watch --deliver-to <chat_id> --timeout 180 --tz +08:00 --verify skill_contract --repair none -- --mode alert
```
