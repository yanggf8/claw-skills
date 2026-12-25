//! The pipeline from candidate headlines to a delivered digest.
//!
//! One LLM call per section, each followed by the same sequence: marker and
//! shape gates, hard dedup of the selection, body precheck, paywall
//! replacement, language gate, link attachment. The order matters — dedup and
//! precheck both key on `#N`, which stops existing once links are attached.

use crate::agent::{run_agent, try_reformat_retry, AgentResult};
use crate::alert::{alert_failure, AlertContext};
use crate::cache;
use crate::config::{
    self, llm_dedup_hints_enabled, section, AI_SUBSTAGE_TIMEOUT_SECS, DEDUP_RULES,
    LLM_CUSTOM_TOPIC_LIMIT, LLM_DEDUP_HINT_OVERLAP, LLM_SECTION_TIMEOUT_SECS,
    LLM_TRANSLATION_TIMEOUT_SECS, TRANSLATION_RULES_STRICT,
};
use crate::precheck::{
    drop_denied_author_bullets, precheck_apply, precheck_apply_for, render_replacements, Precheck,
    resolve_paywall_replacements, resolve_paywall_summaries, PaywallMap, SharedCache,
};
use crate::quality;
use crate::render::{
    attach_numbered_links, markdown_visible_text, own_headline, strip_links_keep_spacing, LinkMap, Numbered,
    PAYWALL_NOTE,
};
use crate::select::{
    default_pair_hints, dedup_pair_hints, format_dedup_hint_block, number_items_for_prompt,
    drop_repeated_markers, parse_pick_min, post_dedup_selected_summary, NumberedMap,
};
use crate::sources::AiSources;
use crate::text::{title_without_source, Item};
use crate::trace::{clip_subprocess_text, log_trace, sample_nonempty_lines};
use crate::validate::{
    count_cjk, has_cjk_2_in_head, is_no_news_answer, language_ok, language_stats, leading_marker,
    leading_marker_ids, leading_marker_span, line_tokens_covered, marker_stats, neutralize_markdown,
    news_bullet_lines, shape_ok, without_notes,
};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

/// Re-exported so the existing `summarize::NO_NEWS` call sites keep working;
/// the definition lives beside the gates that filter it.
pub use crate::validate::NO_NEWS;

/// The AI section could not be produced even after subdividing.
///
/// Propagated so `main` exits non-zero without delivering a partial digest.
/// The alert is raised where the failure is detected, not here.
#[derive(Debug)]
pub struct AiSubstageExhausted(pub String);

fn counts_of(items: &[(String, Vec<Item>)]) -> Vec<(String, usize)> {
    items.iter().map(|(k, v)| (k.clone(), v.len())).collect()
}

/// `numbered` with each decoded pick's link replaced by its publisher URL,
/// and the Google link → publisher URL pairs that were swapped.
///
/// Applied right after the precheck, so every renderer downstream — the
/// direct render and the translation fallback alike — links the publisher.
/// Nothing before the render reads `link` except the precheck itself, which
/// has already keyed its cache on the Google link by then. The pairs go into
/// the section cache's sidecar; see `cache::write_links_sidecar`.
fn with_publisher_links(
    numbered: &NumberedMap,
    links: &BTreeMap<u32, String>,
) -> (NumberedMap, BTreeMap<String, String>) {
    let mut out = numbered.clone();
    let mut swapped = BTreeMap::new();
    for (num, url) in links {
        if let Some(item) = out.get_mut(num) {
            swapped.insert(std::mem::replace(&mut item.link, url.clone()), url.clone());
        }
    }
    (out, swapped)
}

fn known_ids(numbered: &NumberedMap) -> HashSet<u32> {
    numbered.keys().copied().collect()
}

/// The soft pair hints, plus the trace that records whether they were used.
fn hint_block_for(section_key: &str, numbered: &NumberedMap) -> String {
    if !llm_dedup_hints_enabled() {
        log_trace(
            "llm_dedup_hints",
            json!({"section": section_key, "enabled": false, "pairs": [],
                   "min_overlap": LLM_DEDUP_HINT_OVERLAP}),
        );
        return String::new();
    }
    let pairs = default_pair_hints(numbered);
    log_trace(
        "llm_dedup_hints",
        json!({"section": section_key, "enabled": true,
               "pairs": pairs.iter()
                   .map(|(a, b, ov)| json!({"a": a, "b": b, "overlap": ov}))
                   .collect::<Vec<_>>(),
               "min_overlap": LLM_DEDUP_HINT_OVERLAP}),
    );
    format_dedup_hint_block(&pairs)
}

/// Everything the diagnosis of a rejected reply needs, in one place.
struct Rejected<'a> {
    variant: &'a str,
    result: &'a AgentResult,
    summary: &'a str,
    marked: usize,
    total: usize,
    numbered: &'a NumberedMap,
    reason: &'a str,
    extra: Option<serde_json::Value>,
}

fn log_validation_failed(r: Rejected) {
    let Rejected {
        variant,
        result,
        summary,
        marked,
        total,
        numbered,
        reason,
        extra,
    } = r;
    let mut fields = json!({
        "variant": variant,
        "reason": reason,
        "returncode": result.returncode,
        "stdout_len": result.stdout.chars().count(),
        "stderr_len": result.stderr.chars().count(),
        "items_numbered": numbered.len(),
        "marked_bullets": marked,
        "total_bullets": total,
        "stdout_sample": clip_subprocess_text(summary, 1200),
        "line_sample": sample_nonempty_lines(summary, 8),
        "bullet_sample": news_bullet_lines(summary).iter().take(8)
            .map(|l| l.trim().chars().take(240).collect::<String>())
            .collect::<Vec<_>>(),
    });
    if let (Some(obj), Some(serde_json::Value::Object(e))) = (fields.as_object_mut(), extra) {
        for (k, v) in e {
            obj.insert(k, v);
        }
    }
    log_trace("llm_validation_failed", fields);
}

// ── the reformat retry ───────────────────────────────────────────────────────

/// Ask once more, with a rewritten prompt, after a reply whose every bullet
/// was marked but whose shape was wrong (see [`try_reformat_retry`]).
///
/// `Some((result, reply, marked, total))` only when the second reply passes
/// both gates by itself; the caller must then use it, and only it, downstream.
/// `None` — a bad second reply, or no budget for one — leaves the caller with
/// its original reply. Logged as `<event>_ok` / `<event>_failed`, carrying
/// `who` (which section or topic).
fn reformat_retry(
    event: &str,
    who: serde_json::Value,
    first_reply: &str,
    prompt: &str,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> Option<(AgentResult, String, usize, usize)> {
    let result = try_reformat_retry(
        prompt,
        AI_SUBSTAGE_TIMEOUT_SECS,
        &format!("{variant}_reformat"),
        counts,
        numbered,
    )?;
    let known = known_ids(numbered);
    let reply = without_notes(&result.stdout);
    let (marked, total) = marker_stats(&reply, &known);
    let accepted =
        result.returncode == 0 && total != 0 && marked == total && shape_ok(&reply, &known);

    let mut fields = who;
    fields["attempt"] = json!(2);
    if accepted {
        fields["first_sample"] = json!(clip_subprocess_text(first_reply, 1200));
        log_trace(&format!("{event}_ok"), fields);
        return Some((result, reply, marked, total));
    }
    fields["error"] = json!(if result.timed_out() { "timeout" } else { "second validation failed" });
    fields["retry_sample"] = json!(clip_subprocess_text(&reply, 1200));
    log_trace(&format!("{event}_failed"), fields);
    None
}

/// The rewritten prompt for a default section or an AI batch. Unlike the
/// custom topic's it never asks for verbatim titles: candidates here may be
/// English and must be translated. `extra_rule` is a whole `- …\n` line or
/// empty.
fn section_reformat_prompt(
    spec: &config::SectionSpec,
    raw: &str,
    pick: &str,
    extra_rule: &str,
) -> String {
    format!(
        "你是新聞編輯。你上一次針對「{header}」的輸出不合格：你交回的是分析與評論，而不是選取結果。\n\
請從下面的候選新聞重新挑出 {pick} 則{focus}，用繁體中文輸出，格式嚴格如下，逐行：\n\
- #N 新聞標題\n\
- #N ...\n\n\
規則：\n\
- 只輸出上述格式的行；不要輸出任何分析、評論、開場白、標題、結語或說明\n\
- #N 必須是下面候選新聞的原始編號\n\
- {translation_rules}\n\
{extra_rule}\
- 排除瑣碎的、純行銷推廣的、政治宣傳性質的、投資建議類新聞\n\
- 同一事件若有多則候選，優先挑選標題明確點出關鍵實體（公司、產品或型號名稱）的候選；若所有候選同樣籠統，仍照常挑選，不要因此跳過\n\
{DEDUP_RULES}\n\n\
候選新聞（編號不變）：\n\
{raw}",
        header = spec.header,
        focus = spec.focus,
        translation_rules = &*TRANSLATION_RULES_STRICT,
    )
}

// ── translation ──────────────────────────────────────────────────────────────

/// Each marked line whose source headline is already Chinese, put back to that
/// headline ([`own_headline`]); returns the ids put back.
fn with_own_headlines(summary: &str, numbered: &NumberedMap) -> (String, HashSet<u32>) {
    let mut kept = HashSet::new();
    let lines: Vec<String> = summary.lines().map(|line| {
        let own = leading_marker(line)
            .and_then(|n| Some((n, own_headline(&numbered.get(&n)?.title)?)));
        match own {
            Some((n, title)) => {
                kept.insert(n);
                format!("- #{n} {title}")
            }
            None => line.to_string(),
        }
    }).collect();
    (lines.join("\n"), kept)
}

/// Re-ask the model for Chinese headlines for an already-chosen set.
///
/// `None` means the retry did not produce something deliverable, and the
/// caller must treat the section as failed rather than ship half-English text.
pub fn translate_selected_section(
    key: &str,
    selected_ids: &[u32],
    numbered: &NumberedMap,
    date_str: &str,
    paywall: &PaywallMap,
) -> Option<Vec<String>> {
    if selected_ids.is_empty() {
        return None;
    }
    let selected: NumberedMap = selected_ids
        .iter()
        .filter_map(|i| numbered.get(i).map(|n| (*i, n.clone())))
        .collect();
    let raw = selected
        .iter()
        .map(|(idx, item)| format!("#{idx} {}", item.title))
        .collect::<Vec<_>>()
        .join("\n");

    let prompt = format!(
        "你是新聞標題翻譯編輯。以下是今天({date_str})已選出的新聞標題，每則有編號 #N。\n\n\
{raw}\n\n\
{translation_rules}\n\
輸出格式必須只有 dash bullets：\n\
- #N 繁體中文標題\n\
- #N ...\n\n\
每行必須以繁體中文新聞句子開始；不要先輸出英文原標題，也不要用「英文（中文）」格式。\n\
不要輸出開場白、區塊標題、解釋或英文原標題。",
        translation_rules = &*TRANSLATION_RULES_STRICT,
    );

    let counts = vec![(key.to_string(), selected.len())];
    let result = run_agent(
        &prompt,
        LLM_TRANSLATION_TIMEOUT_SECS,
        &format!("default_{key}_translate"),
        &counts,
        &selected,
    );
    let known = known_ids(&selected);
    // Before the gates: repeats in Chinese must not outvote a bullet that
    // stayed English.
    let summary = drop_repeated_markers(result.stdout.trim(), &known, key);
    let summary = if matches!(key, "tech" | "general") {
        with_own_headlines(&summary, &selected).0
    } else {
        summary
    };
    let (marked, total) = marker_stats(&summary, &known);
    let (chinese, lang_total) = language_stats(&summary);

    if total > 0 && marked == total && language_ok(&summary) {
        let (with_links, attached) =
            attach_numbered_links(&summary, &selected.iter().map(|(k, v)| (*k, v.clone())).collect(), &render_replacements(paywall));
        if attached > 0 {
            return Some(with_links.lines().map(str::to_string).collect());
        }
    }

    log_validation_failed(Rejected {
        variant: &format!("default_{key}_translate"),
        result: &result,
        summary: &summary,
        marked,
        total,
        numbered: &selected,
        reason: "translation_retry_validation",
        extra: Some(json!({"chinese_bullets": chinese, "language_total": lang_total})),
    });
    None
}

/// Translate exactly one headline, by reusing the section translator.
///
/// A non-empty placeholder link is required: the section translator only
/// reports success once at least one link attaches, so a blank link would make
/// every single-title translation look like a failure. The placeholder is
/// stripped back out below.
pub fn translate_single_title(title: &str, date_str: &str) -> Option<String> {
    let mut temp = NumberedMap::new();
    temp.insert(
        1,
        Numbered {
            title: title.to_string(),
            link: "https://paywall-rep.invalid/x".to_string(),
            source_name: String::new(),
        },
    );
    let lines = translate_selected_section("paywall_rep", &[1], &temp, date_str, &PaywallMap::new())?;
    let first = lines.first()?;
    let body = strip_links_keep_spacing(first);
    let body = body.trim_start();
    let body = body.strip_prefix('-').unwrap_or(body).trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// Decide a cross-language replacement candidate, and render its headline.
///
/// One call answers both questions because they are the same question to a
/// reader: if this free Chinese article covers the paywalled English story,
/// what should the bullet say? Splitting it into a judgement call and a
/// translation call would double the model latency inside a 20-second pass for
/// no extra information.
///
/// `None` means "do not use this candidate" — for a genuinely different event,
/// for an unusable answer, and for an agent that failed. All three are the same
/// decision here, and the caller simply tries the next candidate.
pub fn judge_cross_language_candidate(
    orig_title: &str,
    cand_title: &str,
    date_str: &str,
) -> Option<String> {
    let orig = title_without_source(orig_title);
    let cand = title_without_source(cand_title);
    let prompt = format!(
        "你是新聞編輯。今天是 {date_str}。判斷以下兩則標題是否報導**同一則新聞事件**。\n\n\
原文標題（付費牆）：{orig}\n\
候選標題（免費）：{cand}\n\n\
判準：同一份研究／同一份報告／同一場發布會／同一起事件的不同語言、不同媒體改寫，\
算同一事件（標題角度不同不影響）。只是同一產業、同一家公司或同一個主題，但講的是不同事件，不算。\n\n\
只輸出一行，不要解釋、不要引號、不要編號：\n\
- 若是同一事件：輸出候選標題的繁體中文新聞標題（候選本身已是繁體中文就直接沿用）\n\
- 若不是同一事件：輸出 NO",
    );

    let result = run_agent(
        &prompt,
        LLM_TRANSLATION_TIMEOUT_SECS,
        "paywall_rep_cross_lang",
        &[("paywall_rep_cross_lang".to_string(), 1)],
        &NumberedMap::new(),
    );
    let verdict = cross_language_verdict(&result.stdout);
    log_trace(
        "paywall_cross_lang_judge",
        json!({"rc": result.returncode, "same_event": verdict.is_some()}),
    );
    verdict
}

/// Summarise a paywalled article the reader cannot open.
///
/// Only ever called for an item with no free replacement, so this is the
/// difference between a bare headline and knowing what the story said. The
/// summary is drawn strictly from the fetched body — the prompt forbids
/// outside knowledge, because a model filling gaps from memory would attribute
/// invented claims to a named publisher.
pub fn summarise_paywalled(title: &str, body: &str, date_str: &str) -> Option<String> {
    let clean = title_without_source(title);
    let prompt = format!(
        "你是新聞編輯。今天是 {date_str}。以下是一篇讀者無法開啟（付費牆）的文章全文。\n\n\
標題：{clean}\n\n\
內文：\n{body}\n\n\
請用繁體中文寫出這篇報導的重點摘要，2 到 3 句，每句一行，每行以 `- ` 開頭。\n\
規則：\n\
- 只根據上面的內文，不要加入內文沒有的資訊或你自己的背景知識\n\
- 寫這篇報導說了什麼，不要寫「這篇文章討論了…」這種轉述句\n\
- 不要輸出標題、開場白、結語或任何解釋\n\
- 若內文不足以判斷報導內容，只輸出 NO",
    );

    let result = run_agent(
        &prompt,
        LLM_TRANSLATION_TIMEOUT_SECS,
        "paywall_summary",
        &[("paywall_summary".to_string(), 1)],
        &NumberedMap::new(),
    );
    let out = paywall_summary_lines(&result.stdout);
    log_trace(
        "paywall_summary_agent",
        json!({"rc": result.returncode, "written": out.is_some()}),
    );
    out
}

/// Parse the summary: two or three Chinese lines, or `None`.
///
/// Kept separate from the agent call so the parse is testable without one. The
/// Chinese floor is applied per line rather than to the whole block: a model
/// that half-complies by echoing an English sentence between two Chinese ones
/// would pass a whole-block check and put English into a Chinese digest, past
/// the section language gate that has already run.
pub fn paywall_summary_lines(stdout: &str) -> Option<String> {
    let mut kept: Vec<String> = Vec::new();
    for line in stdout.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        let l = l.strip_prefix('-').unwrap_or(l).trim();
        let l = markdown_visible_text(l);
        let l = l.trim();
        if l.is_empty() || l.eq_ignore_ascii_case("no") {
            continue;
        }
        if count_cjk(l) < 2 {
            continue;
        }
        kept.push(l.to_string());
        if kept.len() == 3 {
            break;
        }
    }
    (!kept.is_empty()).then(|| kept.join("\n"))
}

/// Parse the judge's answer: a headline, or `None` for a refusal.
///
/// Kept separate from the agent call so the parse is testable without one. The
/// Chinese-character floor is the load-bearing check: a model that ignores the
/// instruction usually does so by echoing the English original back, and
/// rendering that as the free replacement would put an English headline into a
/// Chinese digest — the exact failure the section language gate exists to
/// prevent, arriving after that gate has already run.
pub fn cross_language_verdict(stdout: &str) -> Option<String> {
    let line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.strip_prefix('-').unwrap_or(line).trim();
    let line = markdown_visible_text(line);
    let line = line.trim();
    if line.is_empty() || line.eq_ignore_ascii_case("no") {
        return None;
    }
    (count_cjk(line) >= 2).then(|| line.to_string())
}

// ── the non-LLM fallback ─────────────────────────────────────────────────────

/// Raw headlines with links, used when the model path fails.
///
/// An untranslated English AI headline is replaced by a placeholder: the AI
/// section is read as Chinese, and a raw English title there reads as a bug
/// rather than as news.
pub fn fallback_section_lines(
    key: &str,
    items: &[Item],
    limit: usize,
    link_map: &LinkMap,
) -> Vec<String> {
    if items.is_empty() {
        return vec![NO_NEWS.to_string()];
    }
    items
        .iter()
        .take(limit)
        .enumerate()
        .map(|(i, item)| {
            let idx = i + 1;
            let mut title = item.title.clone();
            let link = link_map
                .get(&item.title)
                .map(str::to_string)
                .unwrap_or_else(|| item.link.clone());
            if key == "ai" && count_cjk(&title) < 2 {
                title = format!("AI 新聞來源 {idx}（摘要翻譯暫時失敗）");
            }
            let title = neutralize_markdown(&title);
            if link.is_empty() {
                format!("- {title}")
            } else {
                format!("- {title} [🔗]({link})")
            }
        })
        .collect()
}

pub fn fallback_summary(
    all_items: &[(String, Vec<Item>)],
    date_str: &str,
    link_map: &LinkMap,
) -> String {
    let mut lines = vec![format!("📰 早安新聞摘要 — {date_str}\n")];
    for (key, header, limit) in [
        ("ai", "**🤖 AI 人工智慧**", 10usize),
        ("tech", "**💻 科技 & 半導體**", 8),
        ("general", "**🌏 重大新聞**", 3),
    ] {
        let items: &[Item] = all_items
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[]);
        lines.push(header.to_string());
        if items.is_empty() {
            lines.push(NO_NEWS.to_string());
        } else {
            for item in items.iter().take(limit) {
                let title = neutralize_markdown(&item.title);
                let link = link_map
                    .get(&item.title)
                    .map(str::to_string)
                    .unwrap_or_else(|| item.link.clone());
                if link.is_empty() {
                    lines.push(format!("- {title}"));
                } else {
                    lines.push(format!("- {title} [🔗]({link})"));
                }
            }
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

// ── one default section ──────────────────────────────────────────────────────

/// What the model wrote for each marked line, beside the title it was given.
///
/// Logged as `section_picks` so a bad headline in a delivered digest can be
/// compared against its source after the fact; a later Google News fetch
/// returns a different feed. On 2026-11-13 (`- 川普喊` in 重大新聞) the trace
/// held neither side, so the cause could not be proved. `source` is the feed
/// title as offered to the model, outlet suffix included.
fn section_pick_records(summary: &str, numbered: &NumberedMap) -> Vec<serde_json::Value> {
    let clip = |s: &str| s.chars().take(120).collect::<String>();
    summary
        .lines()
        .filter_map(|line| {
            let (n, end) = leading_marker_span(line)?;
            Some(json!({
                "n": n,
                "source": numbered.get(&n).map(|i| clip(&i.title)),
                "written": clip(line[end..].trim()),
            }))
        })
        .collect()
}

/// `(lines, used_fallback)`.
///
/// `used_fallback` is true only when the LLM path failed and the raw listing
/// stood in for it. An empty input returns the placeholder with `false`,
/// because no model call was attempted and there is nothing to alert about.
pub fn summarize_default_section(
    key: &str,
    items: &[Item],
    date_str: &str,
    link_map: &LinkMap,
    cache_handle: &SharedCache,
) -> (Vec<String>, bool) {
    let spec = section(key).expect("known section");
    if items.is_empty() {
        return (vec![NO_NEWS.to_string()], false);
    }

    let section_items = vec![(key.to_string(), items.to_vec())];
    let (numbered, raw) = number_items_for_prompt(
        &section_items,
        Some(&[key.to_string()]),
        &|_| Some(spec.limit),
    );
    let hint_block = hint_block_for(key, &numbered);

    let prompt = format!(
        "你是新聞編輯。以下是今天({date_str})的「{header}」候選新聞標題（每則有編號 #N）。\n\n\
{raw}\n\n{hint_block}請挑出 {pick} 則{focus}。\n\
用繁體中文輸出，格式嚴格如下（不要輸出標題、開場白或結語）：\n\
- #N 新聞標題\n\
- #N ...\n\n\
規則：\n\
- 每則新聞前面必須保留原始編號 #N\n\
- {translation_rules}\n\
- 每行必須以繁體中文新聞句子開始，不要輸出英文原標題或「英文（中文）」格式\n\
- 排除瑣碎的、純行銷推廣的、政治宣傳性質的、投資建議類新聞\n\
- 同一事件若有多則候選，優先挑選標題明確點出關鍵實體（公司、產品或型號名稱）的候選；若所有候選同樣籠統，仍照常挑選，不要因此跳過\n\
{DEDUP_RULES}",
        header = spec.header,
        pick = spec.pick,
        translation_rules = &*TRANSLATION_RULES_STRICT,
        focus = spec.focus,
    );

    let counts = counts_of(&section_items);
    let result = run_agent(
        &prompt,
        LLM_SECTION_TIMEOUT_SECS,
        &format!("default_{key}"),
        &counts,
        &numbered,
    );
    let summary = without_notes(&result.stdout);
    let known = known_ids(&numbered);

    if summary.is_empty() {
        log_validation_failed(Rejected {
            variant: &format!("default_{key}"),
            result: &result,
            summary: &summary,
            marked: 0,
            total: 0,
            numbered: &numbered,
            reason: "empty_stdout",
            extra: None,
        });
        eprintln!("[WARN] LLM section validation failed: section={key} empty stdout");
        return (
            fallback_section_lines(key, items, spec.fallback_limit, link_map),
            true,
        );
    }

    let (marked, total) = marker_stats(&summary, &known);
    // Unlike the AI batch, this path has not yet turned away a failed call.
    let wrong_shape = result.returncode == 0
        && total != 0
        && marked == total
        && !shape_ok(&summary, &known);
    let retried = if wrong_shape {
        reformat_retry(
            "section_reformat_retry",
            json!({"section": key}),
            &summary,
            &section_reformat_prompt(
                spec,
                &raw,
                spec.pick,
                "- 每行必須以繁體中文新聞句子開始，不要輸出英文原標題或「英文（中文）」格式\n",
            ),
            &format!("default_{key}"),
            &counts,
            &numbered,
        )
    } else {
        None
    };
    let (result, summary, marked, total) = retried.unwrap_or((result, summary, marked, total));
    if total == 0 || marked != total || !shape_ok(&summary, &known) {
        let reason = if total == 0 || marked != total {
            "marker_validation"
        } else {
            "shape_validation"
        };
        log_validation_failed(Rejected {
            variant: &format!("default_{key}"),
            result: &result,
            summary: &summary,
            marked,
            total,
            numbered: &numbered,
            reason,
            extra: None,
        });
        eprintln!("[WARN] LLM section validation failed: section={key} marked={marked}/{total}");
        return (
            fallback_section_lines(key, items, spec.fallback_limit, link_map),
            true,
        );
    }

    log_trace(
        "section_picks",
        json!({"section": key, "picks": section_pick_records(&summary, &numbered)}),
    );

    // Collapse same-event rewrites while `#N` identity still exists, before
    // precheck builds its paywall map from those same ids.
    let summary = post_dedup_selected_summary(
        &summary,
        &numbered,
        key,
        config::LLM_POST_DEDUP_OVERLAP,
        parse_pick_min(Some(spec.pick)),
    );
    if news_bullet_lines(&summary).is_empty() {
        log_trace(
            "quality_all_dropped",
            json!({"section": key, "reason": "post_dedup_empty"}),
        );
        return (vec![NO_NEWS.to_string()], false);
    }
    let (summary, own) = with_own_headlines(&summary, &numbered);

    let language_passed = language_ok(&summary);
    if !language_passed {
        let (chinese, lang_total) = language_stats(&summary);
        log_validation_failed(Rejected {
            variant: &format!("default_{key}"),
            result: &result,
            summary: &summary,
            marked,
            total,
            numbered: &numbered,
            reason: "language_validation",
            extra: Some(json!({"chinese_bullets": chinese, "language_total": lang_total})),
        });
    }

    let Precheck { summary, mut paywall, mut bodies, links } =
        precheck_apply(&summary, &numbered, key, cache_handle);
    // Not cached, so the swapped pairs have nowhere to go.
    let (numbered, _) = with_publisher_links(&numbered, &links);
    let (summary, author_dropped) =
        drop_denied_author_bullets(&summary, &mut bodies, &quality::active_config().deny_authors);
    if author_dropped > 0 {
        log_trace("author_deny", json!({"section": key, "dropped": author_dropped}));
    }
    if news_bullet_lines(&summary).is_empty() {
        // Every pick was denied or promotional. That is the filter working, not
        // the model failing, so `used_fallback` stays false and no alert fires.
        log_trace("quality_all_dropped", json!({"section": key}));
        return (vec![NO_NEWS.to_string()], false);
    }
    resolve_paywall_replacements(
        &mut paywall,
        date_str,
        &translate_single_title,
        &judge_cross_language_candidate,
    );
    resolve_paywall_summaries(&mut paywall, date_str, &summarise_paywalled);

    if !language_passed {
        let selected = leading_marker_ids(&summary, &known);
        if let Some(translated) =
            translate_selected_section(key, &selected, &numbered, date_str, &paywall)
        {
            return (translated, false);
        }
    } else {
        // Enrichment rewrites too, so it gets only the translated headlines.
        bodies.retain(|n, _| !own.contains(n));
        let summary = match enrich_selected_section(key, &summary, &numbered, &bodies) {
            Some(enriched) => enriched.join("\n"),
            None => summary,
        };
        let (with_links, attached) = attach_numbered_links(
            &summary,
            &numbered.iter().map(|(k, v)| (*k, v.clone())).collect(),
            &render_replacements(&paywall),
        );
        if attached > 0 {
            return (with_links.lines().map(str::to_string).collect(), false);
        }
        log_trace(
            "llm_link_validation_failed",
            json!({"variant": format!("default_{key}"), "section": key,
                   "returncode": result.returncode,
                   "stdout_len": result.stdout.chars().count(),
                   "items_numbered": numbered.len(),
                   "marked_bullets": marked, "total_bullets": total,
                   "stdout_sample": clip_subprocess_text(&summary, 1200),
                   "line_sample": sample_nonempty_lines(&summary, 8)}),
        );
    }

    eprintln!("[WARN] LLM section validation failed: section={key} marked={marked}/{total}");
    (
        fallback_section_lines(key, items, spec.fallback_limit, link_map),
        true,
    )
}

// ── the AI section, in batches ───────────────────────────────────────────────

/// `Ok(lines)` — validated bullets for `items[start..end]`, possibly empty when
/// every pick was filtered out. `Err(reason)` — a hard failure worth escalating.
///
/// A success is cached per (date, variant, range) and returned from cache on the
/// next attempt of the same range. An *empty* success is deliberately not
/// cached: a transient mis-drop must not stick for the rest of the day.
pub fn run_ai_substage(
    items: &[Item],
    start: usize,
    end: usize,
    date_str: &str,
    cache_handle: &SharedCache,
) -> Result<Vec<String>, String> {
    run_ai_substage_for(AiSources::Google, items, start, end, date_str, cache_handle)
}

/// [`run_ai_substage`] for the given AI sources. The cache variant is the
/// mode's own at the read and both writes, and a direct pick is prechecked on
/// its own URL with no Google decode (spec §5, §6 [R1]).
pub fn run_ai_substage_for(
    sources: AiSources,
    items: &[Item],
    start: usize,
    end: usize,
    date_str: &str,
    cache_handle: &SharedCache,
) -> Result<Vec<String>, String> {
    let variant = sources.cache_variant();
    if let Some(cached) = cache::get(date_str, variant, start, end) {
        return Ok(cached.lines().map(str::to_string).collect());
    }

    let sub_items = &items[start.min(items.len())..end.min(items.len())];
    if sub_items.is_empty() {
        return Ok(Vec::new());
    }

    let section_items = vec![("ai".to_string(), sub_items.to_vec())];
    let n_sub = sub_items.len();
    let (numbered, raw) =
        number_items_for_prompt(&section_items, Some(&["ai".to_string()]), &|_| Some(n_sub));
    let spec = section("ai").expect("ai section");
    // Proportional to the batch, since the halves are concatenated and neither
    // should over-select on its own.
    let pick_count = (n_sub / 3).max(2);
    let hint_block = hint_block_for("ai", &numbered);

    let prompt = format!(
        "你是新聞編輯。以下是今天({date_str})的「{header}」候選新聞標題（每則有編號 #N），這是分批處理的批次。\n\n\
{raw}\n\n{hint_block}請從這個批次挑出 {pick_count} 則{focus}。\n\
用繁體中文輸出，格式嚴格如下（不要輸出標題、開場白或結語）：\n\
- #N 新聞標題\n\
- #N ...\n\n\
規則：\n\
- 每則新聞前面必須保留原始編號 #N\n\
- {translation_rules}\n\
- 排除瑣碎的、純行銷推廣的、政治宣傳性質的、投資建議類新聞\n\
- 同一事件若有多則候選，優先挑選標題明確點出關鍵實體（公司、產品或型號名稱）的候選；若所有候選同樣籠統，仍照常挑選，不要因此跳過\n\
{DEDUP_RULES}",
        header = spec.header,
        translation_rules = &*TRANSLATION_RULES_STRICT,
        focus = spec.focus,
    );

    let counts = counts_of(&section_items);
    let call_variant = format!("{variant}_{start}_{end}");
    let result = run_agent(
        &prompt,
        AI_SUBSTAGE_TIMEOUT_SECS,
        &call_variant,
        &counts,
        &numbered,
    );
    let summary = without_notes(&result.stdout);

    if result.timed_out() {
        return Err(format!("timeout after {AI_SUBSTAGE_TIMEOUT_SECS}s"));
    }
    if result.returncode != 0 {
        return Err(format!("exit_code={}", result.returncode));
    }
    // The driver keeps only the error string, so a rejected reply is recorded
    // here or nowhere.
    let reject = |result: &AgentResult, summary: &str, marked: usize, total: usize, reason: &str| {
        log_validation_failed(Rejected {
            variant: &call_variant,
            result,
            summary,
            marked,
            total,
            numbered: &numbered,
            reason,
            extra: Some(json!({"section": "ai", "range": [start, end]})),
        });
    };
    if summary.is_empty() {
        reject(&result, &summary, 0, 0, "empty_stdout");
        return Err("empty_stdout".to_string());
    }

    let known = known_ids(&numbered);
    let (marked, total) = marker_stats(&summary, &known);
    if total == 0 || marked != total {
        reject(&result, &summary, marked, total, "marker_validation");
        return Err(format!("marker_validation marked={marked}/{total}"));
    }
    let retried = if shape_ok(&summary, &known) {
        None
    } else {
        reformat_retry(
            "section_reformat_retry",
            json!({"section": "ai", "range": [start, end]}),
            &summary,
            &section_reformat_prompt(spec, &raw, &pick_count.to_string(), ""),
            &call_variant,
            &counts,
            &numbered,
        )
    };
    let (result, summary, marked, total) = retried.unwrap_or((result, summary, marked, total));
    if !shape_ok(&summary, &known) {
        reject(&result, &summary, marked, total, "shape_validation");
        return Err("shape_validation".to_string());
    }

    let summary = post_dedup_selected_summary(
        &summary,
        &numbered,
        "ai",
        config::LLM_POST_DEDUP_OVERLAP,
        Some(pick_count as u32),
    );
    if news_bullet_lines(&summary).is_empty() {
        log_trace(
            "ai_substage_all_dropped",
            json!({"range": [start, end], "reason": "post_dedup_empty"}),
        );
        return Ok(Vec::new());
    }

    let Precheck { summary, mut paywall, mut bodies, links } =
        precheck_apply_for(
            &summary,
            &numbered,
            "ai",
            cache_handle,
            sources == AiSources::Direct,
        );
    let (numbered, swapped_links) = with_publisher_links(&numbered, &links);
    let (summary, author_dropped) =
        drop_denied_author_bullets(&summary, &mut bodies, &quality::active_config().deny_authors);
    if author_dropped > 0 {
        log_trace("author_deny", json!({"section": "ai", "dropped": author_dropped}));
    }
    if news_bullet_lines(&summary).is_empty() {
        // A filter success, not a model failure — the driver must not escalate.
        log_trace("ai_substage_all_dropped", json!({"range": [start, end]}));
        return Ok(Vec::new());
    }
    resolve_paywall_replacements(
        &mut paywall,
        date_str,
        &translate_single_title,
        &judge_cross_language_candidate,
    );
    resolve_paywall_summaries(&mut paywall, date_str, &summarise_paywalled);

    if !language_ok(&summary) {
        let selected = leading_marker_ids(&summary, &known);
        let Some(translated) =
            translate_selected_section("ai", &selected, &numbered, date_str, &paywall)
        else {
            reject(&result, &summary, marked, total, "language_validation");
            return Err("language_validation".to_string());
        };
        cache::put(date_str, variant, start, end, &translated.join("\n"), &swapped_links);
        return Ok(translated);
    }

    let summary = match enrich_selected_section("ai", &summary, &numbered, &bodies) {
        Some(enriched) => enriched.join("\n"),
        None => summary,
    };
    let (with_links, attached) = attach_numbered_links(
        &summary,
        &numbered.iter().map(|(k, v)| (*k, v.clone())).collect(),
        &render_replacements(&paywall),
    );
    if attached == 0 {
        reject(&result, &summary, marked, total, "no_links_attached");
        return Err("no_links_attached".to_string());
    }
    cache::put(date_str, variant, start, end, &with_links, &swapped_links);
    Ok(with_links.lines().map(str::to_string).collect())
}

/// Two halves, then one more cut on any half that failed.
///
/// A quarter that still fails is terminal: the alert goes out here and the
/// error propagates so no partial digest is delivered.
pub fn summarize_default_ai_substaged(
    items: &[Item],
    date_str: &str,
    ctx: &AlertContext,
    cache_handle: &SharedCache,
) -> Result<Vec<String>, AiSubstageExhausted> {
    summarize_default_ai_substaged_for(AiSources::Google, items, date_str, ctx, cache_handle)
}

/// [`summarize_default_ai_substaged`] for the given AI sources: every
/// substage, and the Level-3 diagnostic's cache lookup, use the mode's own
/// cache variant.
pub fn summarize_default_ai_substaged_for(
    sources: AiSources,
    items: &[Item],
    date_str: &str,
    ctx: &AlertContext,
    cache_handle: &SharedCache,
) -> Result<Vec<String>, AiSubstageExhausted> {
    if items.is_empty() {
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let before_cluster = items.len();
    let clusters = crate::text::cluster(items);
    let items = crate::text::pick_representatives(&clusters, 1);
    log_trace(
        "cluster_dedup",
        json!({"before": before_cluster, "after": items.len(),
               "clusters_total": clusters.len(), "clusters_kept": items.len()}),
    );
    if items.is_empty() {
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let n = items.len();
    let mid = n / 2;
    log_trace(
        "ai_substage_start",
        json!({"total_items": n, "level2_a": [0, mid], "level2_b": [mid, n]}),
    );

    let halves = [(0usize, mid), (mid, n)];
    let mut half_results: [Option<Vec<String>>; 2] = [None, None];
    let mut half_errors: [String; 2] = [String::new(), String::new()];

    for (i, (s, e)) in halves.iter().enumerate() {
        match run_ai_substage_for(sources, &items, *s, *e, date_str, cache_handle) {
            Ok(lines) => half_results[i] = Some(lines),
            Err(err) => {
                log_trace(
                    "ai_substage_level2_failed",
                    json!({"half": i, "range": [s, e], "error": err}),
                );
                half_errors[i] = err;
            }
        }
    }

    for (i, (s, e)) in halves.iter().enumerate() {
        if half_results[i].is_some() {
            continue;
        }
        let sub_n = e - s;
        if sub_n <= 1 {
            let detail = format!(
                "default_ai Level 2 half items[{s}..{e}] failed with size {sub_n}, \
cannot subdivide further. Level 2 error: {}",
                half_errors[i]
            );
            alert_failure(ctx, "ai_substage_level3_failed", &detail);
            return Err(AiSubstageExhausted(detail));
        }

        let sub_mid = s + sub_n / 2;
        let quarters = [(*s, sub_mid), (sub_mid, *e)];
        log_trace(
            "ai_substage_level3_start",
            json!({"failed_half": i, "quarters": quarters}),
        );

        let mut merged: Vec<String> = Vec::new();
        for (qs, qe) in quarters {
            match run_ai_substage_for(sources, &items, qs, qe, date_str, cache_handle) {
                Ok(lines) => merged.extend(lines),
                Err(err) => {
                    let cached_ok: Vec<[usize; 2]> = quarters
                        .iter()
                        .filter(|(a, b)| {
                            cache::get(date_str, sources.cache_variant(), *a, *b).is_some()
                        })
                        .map(|(a, b)| [*a, *b])
                        .collect();
                    let detail = format!(
                        "default_ai Level 3 quarter items[{qs}..{qe}] failed: {err}; \
Level 2 half [{s}..{e}] error: {}; quarters cached so far: {cached_ok:?}",
                        half_errors[i]
                    );
                    alert_failure(ctx, "ai_substage_level3_failed", &detail);
                    return Err(AiSubstageExhausted(detail));
                }
            }
        }
        half_results[i] = Some(merged);
    }

    let mut final_lines: Vec<String> = Vec::new();
    for lines in half_results.into_iter().flatten() {
        final_lines.extend(lines);
    }
    if final_lines.is_empty() {
        log_trace("ai_substage_empty_after_merge", json!({"total_items": n}));
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let counts = vec![("ai".to_string(), items.len())];
    let final_lines = crate::crossdedup::cross_dedup_ai(final_lines, date_str, &counts);

    log_trace(
        "ai_substage_complete",
        json!({"total_items": n, "total_bullets": final_lines.len()}),
    );
    Ok(final_lines)
}

// ── assembly ─────────────────────────────────────────────────────────────────

/// Title, then each section's header and content, then the paywall footer.
///
/// Shared by the normal path and the theming length-guard revert, so the two
/// cannot drift apart.
pub fn assemble_digest(
    date_str: &str,
    section_keys: &[&str],
    section_results: &[(String, Vec<String>)],
) -> (String, usize) {
    let mut lines = vec![format!("📰 早安新聞摘要 — {date_str}\n")];
    for key in section_keys {
        let spec = section(key).expect("known section");
        lines.push(spec.header.to_string());
        if let Some((_, content)) = section_results.iter().find(|(k, _)| k == key) {
            lines.extend(content.clone());
        }
        lines.push(String::new());
    }
    let digest = lines.join("\n");
    let paywall_count = digest.matches(PAYWALL_NOTE).count();
    if paywall_count > 0 {
        return (
            format!("{digest}\nℹ️ 本次含 {paywall_count} 則付費牆新聞（原文需訂閱）"),
            paywall_count,
        );
    }
    (digest, paywall_count)
}

// ── custom topics ────────────────────────────────────────────────────────────

fn custom_cache_path(date_str: &str, variant: &str, topic: &str) -> std::path::PathBuf {
    let safe_date = date_str
        .split_whitespace()
        .next()
        .unwrap_or("")
        .replace('/', "-");
    let safe_topic: String = topic
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    config::cache_dir()
        .join(safe_date)
        .join(format!("custom-{variant}-{safe_topic}.txt"))
}

/// One LLM call for one topic.
///
/// Per-topic granularity is the resumability unit: each call covers at most
/// `LLM_CUSTOM_TOPIC_LIMIT` items and finishes well inside a typical kill
/// window, and a success is cached so the next attempt of the same
/// (date, topic) costs nothing. The variant is part of the filename so a
/// precheck-logic bump actually invalidates same-day caches.
pub fn run_custom_topic(
    topic: &str,
    items: &[Item],
    date_str: &str,
    cache_handle: &SharedCache,
) -> Result<Vec<String>, String> {
    let variant = "custom_topic_v5_author_deny";
    let path = custom_cache_path(date_str, variant, topic);
    match std::fs::read_to_string(&path) {
        Ok(cached) => {
            log_trace(
                "news_cache_hit",
                json!({"variant": variant, "topic": topic}),
            );
            return Ok(cached.lines().map(str::to_string).collect());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log_trace(
            "news_cache_read_error",
            json!({"variant": variant, "topic": topic, "error": e.to_string()}),
        ),
    }

    if items.is_empty() {
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let capped: Vec<Item> = items.iter().take(LLM_CUSTOM_TOPIC_LIMIT).cloned().collect();
    let section_items = vec![(topic.to_string(), capped)];
    let (numbered, raw) = number_items_for_prompt(
        &section_items,
        Some(&[topic.to_string()]),
        &|_| Some(LLM_CUSTOM_TOPIC_LIMIT),
    );
    let section_key = format!("custom:{topic}");
    let hint_block = hint_block_for(&section_key, &numbered);

    let prompt = format!(
        "你是新聞編輯。以下是今天({date_str})關於「{topic}」的候選新聞標題（每則有編號 #N）。\n\n\
{raw}\n\n{hint_block}請從中挑出 2-4 則真正有影響力、有意義的新聞，排除瑣碎、純行銷推廣、政治宣傳性質的新聞。同一事件若有多則候選，優先挑選標題明確點出關鍵實體（公司、產品或型號名稱）的候選；若所有候選同樣籠統，仍照常挑選，不要因此跳過。\n\
用繁體中文輸出，格式嚴格如下（不要輸出標題、開場白或結語）：\n\
- #N 新聞標題\n\
- #N ...\n\n\
規則：\n\
- 每則新聞前面必須保留原始編號 #N\n\
- {translation_rules}\n\
{DEDUP_RULES}\n\
- 如果今日無相關新聞，輸出「{NO_NEWS}」",
        translation_rules = &*TRANSLATION_RULES_STRICT,
    );

    let safe_topic: String = topic
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    let counts = counts_of(&section_items);
    let result = run_agent(
        &prompt,
        AI_SUBSTAGE_TIMEOUT_SECS,
        &format!("{variant}_{safe_topic}"),
        &counts,
        &numbered,
    );
    let summary = without_notes(&result.stdout);

    if result.timed_out() {
        return Err(format!("timeout after {AI_SUBSTAGE_TIMEOUT_SECS}s"));
    }
    if result.returncode != 0 {
        return Err(format!("exit_code={}", result.returncode));
    }
    if summary.is_empty() {
        return Err("empty_stdout".to_string());
    }

    // This prompt — alone among the four — offers an explicit "nothing relevant
    // today" answer, so honour it before the marker gate sees it. The sentinel
    // carries no `#N`, so the gate reads `total == 0` and the caller falls back
    // to the raw listing and alerts the operator, publishing every candidate the
    // model just rejected. The trace holds 18 such `marked=0/0` events since
    // 2026-05-11 (頂端客戶群 ×9, 財富傳承管理 ×3, 新品牌發表 ×2 …); the six
    // since 2026-08-07 were all single-candidate (`items_numbered=1`), which is
    // where the sentinel is the only sensible reply.
    if is_no_news_answer(&summary) {
        log_trace(
            "custom_topic_no_news",
            json!({"topic": topic, "items_offered": numbered.len()}),
        );
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let known = known_ids(&numbered);
    let (marked, total) = marker_stats(&summary, &known);
    let reject = |reason: &str| -> String {
        // Without this the reply never reaches the trace at all: the fallback
        // event carries only the topic and the error string, so diagnosing the
        // sentinel events above meant inferring the reply from the offered item
        // count instead of reading it.
        log_validation_failed(Rejected {
            variant: &format!("{variant}_{safe_topic}"),
            result: &result,
            summary: &summary,
            marked,
            total,
            numbered: &numbered,
            reason,
            extra: Some(json!({"topic": topic})),
        });
        reason.to_string()
    };
    if total == 0 || marked != total {
        return Err(reject(&format!("marker_validation marked={marked}/{total}")));
    }
    // A shape rejection with every bullet marked is the model answering the
    // wrong shape, not failing to answer: 2026-09-01's 富人 reply was
    // "讓我分析這些候選新聞：" plus thirteen "- #N 分析" lines, each carrying a
    // legal marker, so only the shape gate caught it. Re-asking the same
    // prompt returns the same essay, so one bounded retry rewrites the
    // question instead: state what was wrong and demand bare "- #N 標題"
    // lines. The budget guard is `run_agent`'s own. A retried reply must pass
    // both gates by itself; a bad second answer falls through to the same
    // shape_validation error and raw-listing fallback, with the original
    // logged.
    let mut chosen = summary.clone();
    if total != 0 && marked == total && !shape_ok(&summary, &known) {
        let retry_prompt = format!(
            "你是新聞編輯。你上一次針對「{topic}」的輸出不合格：你交回的是分析與評論，而不是選取結果。\n\
請重新輸出，嚴格遵守以下格式，逐行：\n\
- #N 新聞標題\n\
- #N ...\n\n\
規則：\n\
- #N 必須是下面候選新聞的原始編號，標題必須原樣照抄候選標題\n\
- 只輸出選取結果；不要輸出任何分析、評論、開場白、標題、結語或說明\n\
- {translation_rules}\n\
{DEDUP_RULES}\n\n\
候選新聞（編號不變）：\n\
{raw}",
            translation_rules = &*TRANSLATION_RULES_STRICT,
        );
        if let Some((_, reply, _, _)) = reformat_retry(
            "custom_topic_reformat_retry",
            json!({"topic": topic}),
            &summary,
            &retry_prompt,
            &format!("{variant}_{safe_topic}"),
            &counts,
            &numbered,
        ) {
            chosen = reply;
        }
    }

    // The shape gate below checks what will actually be published (`chosen` —
    // the retried reply when it passed validation, the original otherwise).
    if total == 0 || marked != total {
        return Err(reject(&format!("marker_validation marked={marked}/{total}")));
    }
    if !shape_ok(&chosen, &known) {
        return Err(reject("shape_validation"));
    }

    let summary = post_dedup_selected_summary(
        &chosen,
        &numbered,
        &section_key,
        config::LLM_POST_DEDUP_OVERLAP,
        Some(2), // the prompt asks for 2-4
    );
    if news_bullet_lines(&summary).is_empty() {
        log_trace(
            "quality_all_dropped",
            json!({"section": section_key, "reason": "post_dedup_empty"}),
        );
        return Ok(vec![NO_NEWS.to_string()]);
    }

    let Precheck { summary, mut paywall, mut bodies, links } =
        precheck_apply(&summary, &numbered, &section_key, cache_handle);
    let (numbered, swapped_links) = with_publisher_links(&numbered, &links);
    let (summary, author_dropped) =
        drop_denied_author_bullets(&summary, &mut bodies, &quality::active_config().deny_authors);
    if author_dropped > 0 {
        log_trace("author_deny", json!({"section": section_key, "dropped": author_dropped}));
    }
    if news_bullet_lines(&summary).is_empty() {
        // Returns before the cache write below, so an empty result is never
        // persisted and cannot suppress the topic for the rest of the day.
        log_trace("quality_all_dropped", json!({"section": section_key}));
        return Ok(vec![NO_NEWS.to_string()]);
    }
    resolve_paywall_replacements(
        &mut paywall,
        date_str,
        &translate_single_title,
        &judge_cross_language_candidate,
    );
    resolve_paywall_summaries(&mut paywall, date_str, &summarise_paywalled);

    let write_cache = |body: &str| {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if !cache::write_links_sidecar(&path, &swapped_links) {
            log_trace(
                "news_cache_write_skipped",
                json!({"variant": variant, "topic": topic, "reason": "links_sidecar"}),
            );
            return;
        }
        match std::fs::write(&path, body) {
            Ok(()) => log_trace(
                "news_cache_write",
                json!({"variant": variant, "topic": topic, "bytes": body.len()}),
            ),
            Err(e) => log_trace(
                "news_cache_write_error",
                json!({"variant": variant, "topic": topic, "error": e.to_string()}),
            ),
        }
    };

    // Same ordering as the AI substage, so a refilled raw English title still
    // gets translated rather than shipped as-is.
    if !language_ok(&summary) {
        let selected = leading_marker_ids(&summary, &known);
        let Some(translated) =
            translate_selected_section(&section_key, &selected, &numbered, date_str, &paywall)
        else {
            return Err("language_validation".to_string());
        };
        write_cache(&translated.join("\n"));
        return Ok(translated);
    }

    let (with_links, attached) = attach_numbered_links(
        &summary,
        &numbered.iter().map(|(k, v)| (*k, v.clone())).collect(),
        &render_replacements(&paywall),
    );
    if attached == 0 {
        // Readable bullets with no link is still useful, so this counts as a
        // success — but it is not cached, so a re-run can do better.
        return Ok(summary.lines().map(str::to_string).collect());
    }
    write_cache(&with_links);
    Ok(with_links.lines().map(str::to_string).collect())
}

/// The non-LLM listing for one topic.
pub fn custom_topic_raw_listing(items: &[Item], link_map: &LinkMap) -> Vec<String> {
    if items.is_empty() {
        return vec![NO_NEWS.to_string()];
    }
    items
        .iter()
        .take(5)
        .map(|item| {
            let title = neutralize_markdown(&item.title);
            let link = link_map
                .get(&item.title)
                .map(str::to_string)
                .unwrap_or_else(|| item.link.clone());
            if link.is_empty() {
                format!("- {title}")
            } else {
                format!("- {title} [🔗]({link})")
            }
        })
        .collect()
}

/// Unused directly, but kept as the single place the hint threshold for a
/// non-default section is chosen.
pub fn custom_pair_hints(numbered: &NumberedMap) -> Vec<(u32, u32, usize)> {
    dedup_pair_hints(numbered, LLM_DEDUP_HINT_OVERLAP)
}

// ── headline enrichment ──────────────────────────────────────────────────────

const ENRICH_PREAMBLE: &str = "以下是已選定新聞的編號清單，部分項目附有該則的文章內文摘錄。規則：\n\
1) 逐條輸出完整編號清單，格式與輸入完全一致（`- #N 標題`），一條都不能少。\n\
2) 僅當摘錄明確寫出該條標題缺少的關鍵實體（如模型型號、產品名、機構名）時，才把該實體補進該條標題；沒有摘錄、或摘錄沒有點出標題缺少的實體的項目，必須逐字保留，一個字都不改。\n\
3) 只能使用原標題與摘錄中明確出現的事實與名稱，嚴禁推測、換名或補充兩者都沒有的內容。\n\
4) 維持繁體中文，風格與原標題一致。";

/// Words that capitalise mid-sentence in any article yet never name an
/// entity worth adding to a headline.
const ENRICH_NON_ENTITY: &[&str] = &[
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "january",
    "february", "march", "april", "june", "july", "august", "september", "october", "november",
    "december",
];

/// The deterministic trigger: markers whose excerpt names — mid-sentence
/// capitalised Latin word of four or more characters, i.e. a proper noun —
/// something the delivered line does not already carry. Weekdays and months
/// capitalise everywhere and name nothing; lowercase words are prose. An
/// empty result means no model call is made at all — the common section must
/// not pay for the feature.
fn enrich_trigger_set(lines: &[&str], bodies: &BTreeMap<u32, String>) -> Vec<u32> {
    bodies
        .iter()
        .filter_map(|(num, excerpt)| {
            let line = lines.iter().find(|l| leading_marker(l) == Some(*num))?;
            let have = crate::text::latin_tokens(line);
            crate::text::latin_tokens(excerpt)
                .into_iter()
                .filter(|t| t.len() >= 4 && !ENRICH_NON_ENTITY.contains(&t.as_str()))
                .any(|t| !have.contains(&t) && capitalised_mid_sentence(excerpt, &t))
                .then_some(*num)
        })
        .collect()
}

/// Does `tok` occur in `text` capitalised somewhere that is not the start of
/// a sentence? Mid-sentence capitalisation is the cheapest proper-noun
/// signal a stripped HTML body carries.
fn capitalised_mid_sentence(text: &str, tok: &str) -> bool {
    use regex::Regex;
    use std::sync::OnceLock;
    static WORD: OnceLock<Regex> = OnceLock::new();
    let word = WORD.get_or_init(|| Regex::new(r"[A-Za-z0-9]+").expect("literal"));
    word.find_iter(text).any(|m| {
        m.as_str().eq_ignore_ascii_case(tok)
            && m.as_str().chars().next().is_some_and(char::is_uppercase)
            && !at_sentence_start(text, m.start())
    })
}

/// True when the byte offset opens a sentence: the nearest non-space,
/// non-quote character before it is a sentence terminator (or there is none).
fn at_sentence_start(text: &str, pos: usize) -> bool {
    let mut boundary = true;
    for c in text[..pos].chars().rev() {
        if c.is_whitespace() || matches!(c, '"' | '”' | '\'' | '(' | ')') {
            continue;
        }
        boundary = matches!(c, '.' | '!' | '?' | '…' | '。');
        break;
    }
    boundary
}

fn build_enrich_prompt(pairs: &[(u32, &str)], bodies: &BTreeMap<u32, String>) -> String {
    let mut p = String::from(ENRICH_PREAMBLE);
    for (num, line) in pairs {
        p.push('\n');
        p.push_str(line);
        if let Some(ex) = bodies.get(num) {
            p.push_str("\n【內文摘錄】");
            p.push_str(ex);
        }
    }
    p
}

/// Replace triggered lines with the model's rewrite only where the rewrite
/// survives the deterministic validator; everything else — including any
/// line the reply dropped — stays exactly as it was. Returns
/// `(lines, reverted, reasons)`; a reply identical to the input reverts
/// nothing and counts as no change.
fn sanitize_enriched(
    orig_lines: &[&str],
    fresh: &str,
    triggered: &[u32],
    numbered: &NumberedMap,
    bodies: &BTreeMap<u32, String>,
) -> (Vec<String>, usize, Vec<String>) {
    let mut fresh_by_num: BTreeMap<u32, &str> = BTreeMap::new();
    for line in fresh.lines() {
        if let Some(n) = leading_marker(line) {
            fresh_by_num.entry(n).or_insert(line);
        }
    }
    let mut out = Vec::with_capacity(orig_lines.len());
    let mut reverted = 0usize;
    let mut reasons = Vec::new();
    for orig in orig_lines {
        let num = match leading_marker(orig) {
            Some(n) if triggered.contains(&n) => n,
            _ => {
                out.push((*orig).to_string());
                continue;
            }
        };
        let Some(cand) = fresh_by_num.get(&num).copied() else {
            reverted += 1;
            reasons.push(format!("#{num} missing_from_reply"));
            out.push((*orig).to_string());
            continue;
        };
        if cand.trim_end() == orig.trim_end() {
            out.push((*orig).to_string());
            continue;
        }
        let title = numbered.get(&num).map(|n| n.title.as_str()).unwrap_or("");
        let excerpt = bodies.get(&num).map(String::as_str).unwrap_or("");
        let reason = if leading_marker(cand) != Some(num) || !cand.trim_start().starts_with('-') {
            "shape"
        } else if !line_tokens_covered(cand, title, excerpt) {
            "uncovered_token"
        } else if !has_cjk_2_in_head(cand) {
            "language"
        } else {
            ""
        };
        if reason.is_empty() {
            out.push(cand.trim_end().to_string());
        } else {
            reverted += 1;
            reasons.push(format!("#{num} {reason}"));
            out.push((*orig).to_string());
        }
    }
    (out, reverted, reasons)
}

/// One revision call over the triggered picks, validated line-by-line.
///
/// `None` means the input must be used unchanged: nothing triggered, the
/// runner produced nothing usable, or the reply improved nothing. The caller
/// swaps in the returned lines only when at least one line actually changed —
/// a zero-change swap would still flow into the section cache and look like
/// a real result.
fn enrich_selected_section(
    section_key: &str,
    summary: &str,
    numbered: &NumberedMap,
    bodies: &BTreeMap<u32, String>,
) -> Option<Vec<String>> {
    let orig: Vec<&str> = summary.lines().collect();
    let triggered = enrich_trigger_set(&orig, bodies);
    if triggered.is_empty() {
        log_trace("enrich_noop", json!({"section": section_key}));
        return None;
    }
    let pairs: Vec<(u32, &str)> = triggered
        .iter()
        .filter_map(|n| orig.iter().find(|l| leading_marker(l) == Some(*n)).map(|l| (*n, *l)))
        .collect();
    log_trace("enrich_trigger", json!({"section": section_key, "n": pairs.len()}));
    let prompt = build_enrich_prompt(&pairs, bodies);
    let sub: NumberedMap = pairs
        .iter()
        .filter_map(|(n, _)| numbered.get(n).map(|v| (*n, v.clone())))
        .collect();
    let counts = vec![(section_key.to_string(), sub.len())];
    let result = run_agent(
        &prompt,
        LLM_TRANSLATION_TIMEOUT_SECS,
        &format!("{section_key}_enrich"),
        &counts,
        &sub,
    );
    let (lines, reverted, reasons) =
        sanitize_enriched(&orig, &result.stdout, &triggered, numbered, bodies);
    let changed = lines
        .iter()
        .zip(orig.iter())
        .filter(|(a, b)| a.trim_end() != b.trim_end())
        .count();
    if changed == 0 {
        log_trace(
            "enrich_failed",
            json!({"section": section_key, "reason": "no_valid_rewrite",
                   "reverted": reverted, "reasons": reasons}),
        );
        return None;
    }
    log_trace(
        "enrich_applied",
        json!({"section": section_key, "changed": changed, "reverted": reverted,
               "reasons": reasons}),
    );
    Some(lines)
}

#[cfg(test)]
mod enrich_tests {
    use super::*;
    use crate::render::Numbered;

    fn numbered(pairs: &[(u32, &str)]) -> NumberedMap {
        pairs
            .iter()
            .map(|(n, t)| (*n, Numbered { title: t.to_string(), ..Default::default() }))
            .collect()
    }

    fn bodies(pairs: &[(u32, &str)]) -> BTreeMap<u32, String> {
        pairs.iter().map(|(n, e)| (*n, e.to_string())).collect()
    }

    #[test]
    fn trigger_fires_for_a_line_missing_the_entity_the_body_names() {
        let lines = ["- #3 Meta 發布開放權重模型", "- #4 輝達財報優於預期"];
        let b = bodies(&[(3, "Meta launched Muse Glimmer, a 30-billion-parameter model")]);
        assert_eq!(enrich_trigger_set(&lines, &b), vec![3]);
    }

    #[test]
    fn trigger_stays_silent_when_the_line_already_carries_every_proper_name() {
        let lines = ["- #3 Meta 發布 Muse Glimmer 開放權重模型"];
        let b = bodies(&[(3, "Meta launched Muse Glimmer, a 30-billion-parameter model")]);
        assert!(enrich_trigger_set(&lines, &b).is_empty());
    }

    #[test]
    fn lowercase_and_sentence_initial_words_never_trigger() {
        let lines = ["- #3 輝達財報優於預期"];
        let b = bodies(&[(3,
            "On Monday the chipmaker reported stronger sales, and shares rallied \
             on Tuesday as analysts raised their targets for the coming year.")]);
        assert!(enrich_trigger_set(&lines, &b).is_empty());
        let b2 = bodies(&[(3, "Sales rose. Reuters contributed reporting from tokyo.")]);
        assert!(enrich_trigger_set(&lines, &b2).is_empty());
    }

    #[test]
    fn a_mid_sentence_capitalised_name_triggers() {
        let lines = ["- #3 輝達財報優於預期"];
        let b = bodies(&[(3, "Analysts noted that Musk personally attended the briefing.")]);
        assert_eq!(enrich_trigger_set(&lines, &b), vec![3]);
    }

    #[test]
    fn prompt_carries_the_rules_and_only_body_items_get_excerpts() {
        let pairs = [(3u32, "- #3 Meta 發布開放權重模型"), (4, "- #4 輝達財報優於預期")];
        let b = bodies(&[(3, "Meta launched Muse Glimmer")]);
        let p = build_enrich_prompt(&pairs, &b);
        assert!(p.contains("嚴禁推測"), "{p}");
        assert!(p.contains("逐字保留"), "{p}");
        assert_eq!(p.matches("【內文摘錄】").count(), 1, "{p}");
        assert!(p.contains("【內文摘錄】Meta launched Muse Glimmer"), "{p}");
    }

    #[test]
    fn sanitizer_keeps_a_faithful_rewrite() {
        let orig = ["- #3 Meta 發布開放權重模型", "- #4 輝達財報優於預期"];
        let nm = numbered(&[(3, "Meta unveils Muse Glimmer open-weight model")]);
        let b = bodies(&[(3, "Meta launched Muse Glimmer")]);
        let (out, reverted, reasons) =
            sanitize_enriched(&orig, "- #3 Meta 發布 Muse Glimmer 開放權重模型", &[3], &nm, &b);
        assert_eq!(out[0], "- #3 Meta 發布 Muse Glimmer 開放權重模型");
        assert_eq!(out[1], "- #4 輝達財報優於預期");
        assert_eq!(reverted, 0, "{reasons:?}");
    }

    #[test]
    fn sanitizer_reverts_a_hallucinated_token_to_the_original_line() {
        let orig = ["- #3 Meta 發布開放權重模型"];
        let nm = numbered(&[(3, "Meta unveils Muse Glimmer open-weight model")]);
        let b = bodies(&[(3, "Meta launched Muse Glimmer")]);
        let (out, reverted, reasons) =
            sanitize_enriched(&orig, "- #3 Meta 發布 Llama 5 模型", &[3], &nm, &b);
        assert_eq!(out[0], "- #3 Meta 發布開放權重模型");
        assert_eq!(reverted, 1);
        assert!(reasons[0].contains("uncovered_token"), "{reasons:?}");
    }

    #[test]
    fn sanitizer_reverts_a_marker_the_reply_dropped() {
        let orig = ["- #3 Meta 發布開放權重模型", "- #5 台積電法說會釋利多"];
        let nm = numbered(&[(3, "Meta unveils Muse Glimmer"), (5, "台積電第四季法說")]);
        let b = bodies(&[(3, "Meta launched Muse Glimmer")]);
        let (out, reverted, reasons) =
            sanitize_enriched(&orig, "- #5 台積電法說會釋利多", &[3], &nm, &b);
        assert_eq!(out, vec!["- #3 Meta 發布開放權重模型", "- #5 台積電法說會釋利多"]);
        assert_eq!(reverted, 1);
        assert!(reasons[0].contains("missing_from_reply"), "{reasons:?}");
    }

    #[test]
    fn an_identical_reply_counts_as_no_change() {
        let orig = ["- #3 Meta 發布開放權重模型"];
        let nm = numbered(&[(3, "Meta unveils Muse Glimmer")]);
        let b = bodies(&[(3, "Meta launched Muse Glimmer")]);
        let (out, reverted, _) =
            sanitize_enriched(&orig, "- #3 Meta 發布開放權重模型", &[3], &nm, &b);
        assert_eq!(out[0], "- #3 Meta 發布開放權重模型");
        assert_eq!(reverted, 0);
    }
}

#[cfg(test)]
mod picks_tests {
    use super::*;
    use crate::render::Numbered;

    fn numbered() -> NumberedMap {
        [
            (2, "Fed holds rates steady as inflation cools - Reuters"),
            (5, "川普喊話伊朗限期談判否則開戰 - 中央社"),
        ]
        .into_iter()
        .map(|(n, t)| (n, Numbered { title: t.to_string(), ..Default::default() }))
        .collect()
    }

    #[test]
    fn each_marked_line_is_paired_with_its_source_title() {
        let summary = "- #5 川普喊\n- #2 聯準會按兵不動\n**雜訊**\n- #9 不在候選內";
        assert_eq!(
            section_pick_records(summary, &numbered()),
            vec![
                json!({"n": 5, "source": "川普喊話伊朗限期談判否則開戰 - 中央社", "written": "川普喊"}),
                json!({"n": 2, "source": "Fed holds rates steady as inflation cools - Reuters",
                       "written": "聯準會按兵不動"}),
                json!({"n": 9, "source": null, "written": "不在候選內"}),
            ]
        );
    }

    #[test]
    fn both_strings_are_clipped_to_120_characters() {
        let long_title = "長".repeat(130);
        let numbered: NumberedMap =
            [(1, Numbered { title: long_title, ..Default::default() })].into_iter().collect();
        let summary = format!("- #1 {}", "寫".repeat(130));
        let recs = section_pick_records(&summary, &numbered);
        assert_eq!(recs[0]["source"], json!("長".repeat(120)));
        assert_eq!(recs[0]["written"], json!("寫".repeat(120)));
    }
}
