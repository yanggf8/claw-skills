//! Checking the model's picks against the real articles.
//!
//! Tier 1 runs before the model sees anything and touches no network. Tier 2
//! runs on what the model chose, while `#N` identity still exists, and is
//! bounded by a wall-clock deadline: an item still undecided when the deadline
//! passes is kept, because failing open costs a possible dud bullet while
//! failing closed costs a real story.

use crate::config::{
    paywall_replace_cross_lang, paywall_replace_deadline, paywall_replace_enabled,
    paywall_replace_max, paywall_replace_sources, paywall_summary_body_chars,
    paywall_summary_enabled, paywall_summary_min_words, precheck_decode_timeout, precheck_enabled,
    precheck_fetch_timeout, precheck_max_workers, precheck_total_deadline,
};
use crate::feed::{
    bing_news_feed_url, fetch_feed, normalize_replacement_candidate, search_editions,
    search_feed_url, search_markets, split_url,
};
use crate::quality::{self, Action, Verdict};
use crate::render::Replacement;
use crate::select::NumberedMap;
use crate::text::{dedup, is_cjk_headline, replacement_query, topic_words, Item};
use crate::trace::log_trace;
use crate::validate::{leading_marker, leading_marker_ids};
use claw_core::budget::monotonic_secs;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Memo shared by every precheck call in one run, keyed by link, so the AI
/// Level-3 re-subdivision — which re-covers items Level-2 already saw — does
/// not decode or fetch them twice.
pub type SharedCache = Arc<Mutex<HashMap<String, Verdict>>>;

pub fn new_cache() -> SharedCache {
    Arc::new(Mutex::new(HashMap::new()))
}

/// Look up, compute outside the lock, then record.
///
/// The network call deliberately happens with no lock held, so two workers can
/// race to resolve the same link. That wastes one fetch and is what the Python
/// does; holding the lock across the fetch would serialise the whole pool.
fn cached_precheck(
    cache: &SharedCache,
    source_name: &str,
    title: &str,
    link: &str,
    decoded_hint: Option<&str>,
    self_hint_reuses_memo: bool,
) -> Verdict {
    // A hinted lookup bypasses the memo: the hint may classify differently
    // from the memo's entry. The one exception is the direct AI precheck,
    // where every link arrives as its own hint (spec §5) — and only there:
    // Bing replacement candidates also carry link == decoded_url, and letting
    // them reuse the memo would change Google-mode replacement behaviour.
    let self_hinted = self_hint_reuses_memo && decoded_hint == Some(link);
    let hinted = decoded_hint.is_some_and(|s| !s.is_empty()) && !self_hinted;
    if !hinted {
        if let Some(hit) = cache.lock().ok().and_then(|c| c.get(link).cloned()) {
            return hit;
        }
    }
    let verdict = quality::precheck_action(
        source_name,
        title,
        link,
        decoded_hint,
        Duration::from_secs_f64(precheck_decode_timeout()),
        Duration::from_secs_f64(precheck_fetch_timeout()),
        None,
    );
    if !link.is_empty() {
        if let Ok(mut c) = cache.lock() {
            c.insert(link.to_string(), verdict.clone());
        }
    }
    verdict
}

/// Tier 1: drop deny-listed sources and author-denied headlines, nothing else.
///
/// Promo judgement is left to the prompt and to Tier 2's title-only check.
/// The one thing gated on the title itself is `deny_authors` — curated person
/// names, where the bare-substring over-match that keeps promo words out of
/// this stage does not apply. Promo is still never matched against body text.
pub fn tier1_filter_items(items: Vec<Item>) -> Vec<Item> {
    if !precheck_enabled() || items.is_empty() {
        return items;
    }
    let cfg = quality::active_config();
    let authors: Vec<&str> = cfg
        .deny_authors
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    let deny = &cfg.deny;
    let before = items.len();
    let kept: Vec<Item> = items
        .into_iter()
        .filter(|it| {
            !deny.contains(&it.source) && !authors.iter().any(|name| it.title.contains(name))
        })
        .collect();
    log_trace(
        "quality_tier1",
        json!({"before": before, "after": kept.len(), "dropped": before - kept.len()}),
    );
    kept
}

/// How much of a body excerpt the author check reads: the byline region.
/// Outlets print 記者X／台北報導-style bylines at the top; a name further
/// down is a mention, not an authorship.
const AUTHOR_BYLINE_HEAD_CHARS: usize = 400;

/// Drop picks whose precheck excerpt carries a denied author's name in its
/// head, and take the excerpt out with the bullet.
///
/// This is the body half of `deny_authors`; the title half runs in Tier 1.
/// Excerpts exist only where `usable_excerpt` passed — the same pool the
/// headline-enrichment pass reads — so a byline that never made it into an
/// excerpt never surfaced in a digest headline either, and nothing visible is
/// left unchecked. Fail-open by construction: no excerpt, no drop.
pub fn drop_denied_author_bullets(
    summary: &str,
    bodies: &mut BTreeMap<u32, String>,
    deny_authors: &HashSet<String>,
) -> (String, usize) {
    let active: Vec<&str> = deny_authors
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    if active.is_empty() || summary.is_empty() {
        return (summary.to_string(), 0);
    }
    let denied: HashSet<u32> = bodies
        .iter()
        .filter(|(_, excerpt)| {
            let head: String = excerpt.chars().take(AUTHOR_BYLINE_HEAD_CHARS).collect();
            active.iter().any(|name| head.contains(name))
        })
        .map(|(num, _)| *num)
        .collect();
    if denied.is_empty() {
        return (summary.to_string(), 0);
    }
    let mut dropped = 0usize;
    let out: Vec<&str> = summary
        .lines()
        .filter(|line| match leading_marker(line) {
            Some(num) if denied.contains(&num) => {
                dropped += 1;
                false
            }
            _ => true,
        })
        .collect();
    for num in &denied {
        bodies.remove(num);
    }
    (out.join("\n"), dropped)
}

/// What Tier 2 recorded about one paywalled pick.
#[derive(Debug, Clone, Default)]
pub struct PaywallEntry {
    pub decoded_url: Option<String>,
    pub reason: Option<String>,
    pub title: String,
    pub source_name: String,
    /// Filled in later by [`resolve_paywall_replacements`], if a free article
    /// covering the same story turns up.
    pub replacement: Option<Replacement>,
    /// A summary of the paywalled article itself, written only when no
    /// replacement was found — see [`resolve_paywall_summaries`].
    pub summary: Option<String>,
}

pub type PaywallMap = BTreeMap<u32, PaywallEntry>;

/// `num -> excerpt` for the picks whose body survived the excerpt gate.
///
/// Keyed by the post-dedup marker id, scoped to this one call — never by
/// link: a replacement candidate can share a link with a main-precheck item
/// while carrying different title and source metadata.
fn collect_bodies(verdicts: &BTreeMap<u32, Verdict>) -> BTreeMap<u32, String> {
    verdicts
        .iter()
        .filter(|(_, v)| v.action == Action::Keep)
        .filter_map(|(num, v)| v.body_excerpt.clone().map(|ex| (*num, ex)))
        .collect()
}

/// What Tier 2 hands back to the section that called it.
#[derive(Debug, Default)]
pub struct Precheck {
    /// The model's summary with dropped picks removed.
    pub summary: String,
    pub paywall: PaywallMap,
    /// `num -> excerpt` for the headline-enrichment pass.
    pub bodies: BTreeMap<u32, String>,
    /// `num -> publisher URL` for every surviving pick whose Google News
    /// redirect was decoded, to render in place of the redirect. Google
    /// answers a redirect followed from a phone on a mobile network with its
    /// "automated queries" page, so the redirect is only the fallback.
    pub links: BTreeMap<u32, String>,
}

impl Precheck {
    fn unchanged(summary: &str) -> Self {
        Self {
            summary: summary.to_string(),
            ..Default::default()
        }
    }
}

/// A decoded URL that is safe to render inside `[🔗](…)`, trimmed.
///
/// Only `http`/`https` with a host. Parentheses, backslashes and whitespace
/// are refused rather than escaped: the Markdown link ends at the first `)`,
/// a backslash escapes the `)` that closes it, and a percent-encoded variant
/// is not guaranteed to reach the same page — the Google link still does, so
/// it is the safer fallback.
pub fn publisher_link(decoded: Option<&str>) -> Option<&str> {
    let url = decoded?.trim();
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    let breaks_link = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '(' | ')' | '\\');
    if url.chars().any(breaks_link) {
        return None;
    }
    let has_host = split_url(url).is_some_and(|(host, _, _)| !host.is_empty());
    has_host.then_some(url)
}

/// Tier 2: body-precheck the selected items before links are attached.
///
/// `drop` removes the bullet. `title_only` keeps the model's bullet **exactly
/// as written** and records the item so the render stage can add a free
/// replacement and a 付費牆 note — the digest is Traditional Chinese and a
/// language gate enforces that, so rewriting a bullet back to the raw RSS
/// headline would inject English or Japanese past the gate. `keep` does
/// nothing. Gated body excerpts ride out in [`Precheck::bodies`] for the
/// headline-enrichment pass, and decoded publisher URLs in
/// [`Precheck::links`]. With the precheck off nothing is decoded, so every
/// pick keeps its Google link.
pub fn precheck_apply(
    summary: &str,
    numbered: &NumberedMap,
    section: &str,
    cache: &SharedCache,
) -> Precheck {
    precheck_apply_for(summary, numbered, section, cache, false)
}

/// [`precheck_apply`], told whether every link is already a publisher URL.
///
/// `links_are_publisher` is set for the direct AI section (spec §5 [R4]): a
/// direct item's link came from the publisher's own feed, so it is passed as
/// its own `decoded_url_hint` and `decode_google_news_url` — two Google
/// requests per pick — never runs. Paywall, deny, media and body checks then
/// run on that URL exactly as they do on a decoded one.
///
/// Scoped by caller rather than by the link's host: a test fixture or a
/// Google section may carry a non-Google link that is still meant to be
/// decoded (`tests/pipeline.rs` seeds the decode cache for one), and Google
/// mode must not change at all.
pub fn precheck_apply_for(
    summary: &str,
    numbered: &NumberedMap,
    section: &str,
    cache: &SharedCache,
    links_are_publisher: bool,
) -> Precheck {
    if !precheck_enabled() || summary.trim().is_empty() {
        return Precheck::unchanged(summary);
    }
    let known: HashSet<u32> = numbered.keys().copied().collect();
    let selected = leading_marker_ids(summary, &known);
    if selected.is_empty() {
        return Precheck::unchanged(summary);
    }

    let (tx, rx) = mpsc::channel::<(u32, Verdict)>();
    let queue: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(selected.iter().rev().copied().collect()));
    let workers = precheck_max_workers().min(selected.len()).max(1);

    for _ in 0..workers {
        let queue = Arc::clone(&queue);
        let cache = Arc::clone(cache);
        let tx = tx.clone();
        let items: Vec<(u32, crate::render::Numbered)> = selected
            .iter()
            .filter_map(|n| numbered.get(n).map(|v| (*n, v.clone())))
            .collect();
        std::thread::spawn(move || loop {
            let Some(num) = queue.lock().ok().and_then(|mut q| q.pop()) else {
                return;
            };
            let item = items.iter().find(|(n, _)| *n == num).map(|(_, v)| v.clone());
            let item = item.unwrap_or_default();
            let hint = links_are_publisher.then_some(item.link.as_str());
            let verdict = cached_precheck(
                &cache,
                &item.source_name,
                &item.title,
                &item.link,
                hint,
                links_are_publisher,
            );
            // A closed receiver means the deadline passed; stop rather than
            // keep fetching for results nobody will read.
            if tx.send((num, verdict)).is_err() {
                return;
            }
        });
    }
    drop(tx);

    let mut actions: BTreeMap<u32, Action> = BTreeMap::new();
    let mut verdicts: BTreeMap<u32, Verdict> = BTreeMap::new();
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(precheck_total_deadline());
    while actions.len() < selected.len() {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            eprintln!("[WARN: tier2 precheck deadline hit: section={section}]");
            break;
        }
        match rx.recv_timeout(left) {
            Ok((num, verdict)) => {
                actions.insert(num, verdict.action);
                verdicts.insert(num, verdict);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                eprintln!("[WARN: tier2 precheck deadline hit: section={section}]");
                break;
            }
            // Every worker finished; whatever is missing had no numbered entry.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // Stragglers are abandoned rather than joined: the deadline has to bound
    // wall clock, and a worker already inside a socket read cannot be
    // interrupted anyway.
    drop(rx);

    let n_drop = actions.values().filter(|a| **a == Action::Drop).count();
    let n_title = actions.values().filter(|a| **a == Action::TitleOnly).count();
    // Why each drop happened, so a `media` or `deny` drop is visible in the
    // trace rather than folded into a bare count.
    let mut drop_reasons: BTreeMap<&str, usize> = BTreeMap::new();
    for v in verdicts.values().filter(|v| v.action == Action::Drop) {
        *drop_reasons.entry(v.reason.unwrap_or("unknown")).or_default() += 1;
    }
    log_trace(
        "quality_tier2",
        json!({"section": section, "checked": selected.len(),
               "dropped": n_drop, "drop_reasons": drop_reasons,
               "paywalled_kept": n_title}),
    );

    let mut paywall = PaywallMap::new();
    for (num, action) in &actions {
        if *action != Action::TitleOnly {
            continue;
        }
        let item = numbered.get(num).cloned().unwrap_or_default();
        let v = verdicts.get(num);
        paywall.insert(
            *num,
            PaywallEntry {
                decoded_url: v.and_then(|v| v.decoded_url.clone()),
                reason: v.and_then(|v| v.reason.map(str::to_string)),
                title: item.title,
                source_name: item.source_name,
                replacement: None,
                summary: None,
            },
        );
    }

    // A pick still undecided at the deadline has no verdict, so it is a
    // survivor that keeps its Google link.
    let links: BTreeMap<u32, String> = verdicts
        .iter()
        .filter(|(_, v)| v.action != Action::Drop)
        .filter_map(|(num, v)| publisher_link(v.decoded_url.as_deref()).map(|u| (*num, u.to_string())))
        .collect();
    log_trace(
        "links_decoded",
        json!({"section": section, "decoded": links.len(),
               "total": selected.len() - n_drop}),
    );

    let bodies = collect_bodies(&verdicts);
    let summary = if n_drop == 0 {
        summary.to_string()
    } else {
        summary
            .lines()
            .filter(|line| match leading_marker(line) {
                Some(n) => actions.get(&n) != Some(&Action::Drop),
                None => true,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Precheck {
        summary,
        paywall,
        bodies,
        links,
    }
}

/// Two hosts sharing a registrable domain, taken as the last two labels.
///
/// A deliberately simple heuristic — enough to reject a same-publisher "free"
/// candidate without pulling in a public-suffix list. It over-merges under
/// suffixes like `co.uk`, which costs a missed replacement rather than a wrong
/// one.
pub fn same_registered_domain(host_a: &str, host_b: &str) -> bool {
    fn reg(host: &str) -> String {
        let h = host.to_lowercase();
        let h = h.trim();
        let h = h.rsplit('@').next().unwrap_or(h);
        let h = h.split(':').next().unwrap_or(h);
        let h = h.trim_matches('.');
        let parts: Vec<&str> = h.split('.').collect();
        if parts.len() >= 2 {
            parts[parts.len() - 2..].join(".")
        } else {
            parts.join(".")
        }
    }
    let (a, b) = (reg(host_a), reg(host_b));
    !a.is_empty() && a == b
}

fn netloc_lower(url: &str) -> String {
    split_url(url)
        .map(|(h, _, _)| h.to_lowercase())
        .unwrap_or_default()
}

/// The three answers the deterministic same-story check can give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryGate {
    /// Enough shared tokens to treat the two headlines as one event.
    Same,
    /// Same script, too few shared tokens.
    Different,
    /// Different scripts. Token overlap cannot answer this — see
    /// [`same_story_gate`].
    Undecidable,
}

/// Does this candidate cover the same story, as far as tokens can tell?
///
/// Two shared significant tokens mean "same event". That test is sound only
/// while both headlines are in one script: `topic_words` emits Latin runs for
/// English and CJK *bigrams* for Chinese, and no Latin run can ever equal a
/// bigram. So an English original and a Chinese candidate intersect in exactly
/// zero tokens no matter how plainly they report the same thing — the count is
/// a property of the alphabets, not of the stories.
///
/// Observed 2026-08-12: Wired's "A New Trick Reveals AI Models' Inner Thoughts"
/// against TechNews' "AI「內心戲」全曝光？新技術破解大模型推理軌跡…" — the
/// TechNews piece cites the Wired one as its source, and the intersection was
/// still 0. Even `AI` cannot bridge it, being two characters where
/// `topic_words` keeps Latin runs of three or more.
///
/// So a cross-script pair is reported as [`StoryGate::Undecidable`] rather than
/// rejected, and the caller decides it by other means.
pub fn same_story_gate(orig_title: &str, cand_title: &str) -> StoryGate {
    if is_cjk_headline(orig_title) != is_cjk_headline(cand_title) {
        return StoryGate::Undecidable;
    }
    if topic_words(orig_title)
        .intersection(&topic_words(cand_title))
        .count()
        >= 2
    {
        StoryGate::Same
    } else {
        StoryGate::Different
    }
}

/// The Traditional Chinese headline to show for an accepted candidate, or
/// `None` to reject it.
///
/// The two model paths are alternatives, never both: a same-script candidate is
/// translated, and a cross-script one is settled by `judge`, which answers the
/// equivalence question and returns the headline in one call. That keeps the
/// cost of a cross-language replacement at exactly one model call — the same as
/// the translation it replaces — so the pass's wall-clock budget is unchanged.
pub fn headline_for(
    gate: StoryGate,
    orig_title: &str,
    cand_title: &str,
    date_str: &str,
    translate: &dyn Fn(&str, &str) -> Option<String>,
    judge: &dyn Fn(&str, &str, &str) -> Option<String>,
) -> Option<String> {
    let title = match gate {
        StoryGate::Different => return None,
        StoryGate::Same => translate(cand_title, date_str)?,
        StoryGate::Undecidable => judge(orig_title, cand_title, date_str)?,
    };
    (!title.trim().is_empty()).then_some(title)
}

/// For each paywalled pick, look for a free article on a *different* publisher
/// covering the same story, and translate its headline.
///
/// Bounded twice over: by a wall-clock deadline checked before every network
/// or model step, and by a cap on how many entries are attempted at all.
/// Without a replacement the render stage degrades to one bullet plus the
/// 付費牆 note, which is a worse digest but never a late one.
///
/// `judge` settles the cross-language case that `translate` cannot: see
/// [`same_story_gate`] for why token overlap is blind to it.
pub fn resolve_paywall_replacements(
    paywall: &mut PaywallMap,
    date_str: &str,
    translate: &dyn Fn(&str, &str) -> Option<String>,
    judge: &dyn Fn(&str, &str, &str) -> Option<String>,
) {
    resolve_paywall_replacements_with(paywall, date_str, translate, judge, &fetch_feed);
}

/// [`resolve_paywall_replacements`] with the search-feed fetch injected —
/// `(url, max_items, timeout)`, the signature of [`fetch_feed`] — so the pass
/// can be driven offline. Every other step is the real one.
pub fn resolve_paywall_replacements_with(
    paywall: &mut PaywallMap,
    date_str: &str,
    translate: &dyn Fn(&str, &str) -> Option<String>,
    judge: &dyn Fn(&str, &str, &str) -> Option<String>,
    fetch: &dyn Fn(&str, usize, Duration) -> Vec<Item>,
) {
    if paywall.is_empty() || !paywall_replace_enabled() || !precheck_enabled() {
        return;
    }
    // Private to this pass. The main precheck memo is keyed by link alone, but
    // a candidate can share a link with a main-precheck item while carrying
    // different title and source metadata, and would inherit its verdict.
    let rep_cache = new_cache();
    let sources = paywall_replace_sources();
    let deadline = monotonic_secs() + paywall_replace_deadline();
    let expired = || monotonic_secs() >= deadline;
    let fetch_timeout = || -> Option<Duration> {
        if expired() {
            return None;
        }
        let left = (deadline - monotonic_secs()).clamp(0.5, 15.0);
        Some(Duration::from_secs_f64(left))
    };

    let mut processed = 0usize;
    let ids: Vec<u32> = paywall.keys().copied().collect();
    for num in ids {
        if processed >= paywall_replace_max() {
            break;
        }
        if expired() {
            log_trace("paywall_replace_deadline", json!({"resolved": processed}));
            break;
        }
        processed += 1;

        let (orig_title, orig_host) = {
            let entry = &paywall[&num];
            (
                entry.title.clone(),
                entry
                    .decoded_url
                    .as_deref()
                    .map(netloc_lower)
                    .unwrap_or_default(),
            )
        };
        if orig_title.trim().is_empty() {
            continue;
        }
        // The searchable part only: a standing lead-in (`獨家：`, `Exclusive |`)
        // is a required `AND` term to Google News, so leaving it in returns
        // nothing for exactly the exclusives that need a stand-in.
        let query = replacement_query(&orig_title);
        if query.is_empty() {
            continue;
        }
        if expired() {
            break;
        }

        let mut candidates: Vec<Item> = Vec::new();
        // The URLs, not the editions: with `NEWS_PAYWALL_REPLACE_BING_MKT`
        // pinned, both markets collapse to one URL and fetching it twice would
        // spend two slots of a bounded budget on the same request.
        let mut fetched: HashSet<String> = HashSet::new();

        if sources.iter().any(|s| s == "google") {
            for edition in search_editions(&query) {
                if !fetched.insert(search_feed_url(&query, edition)) {
                    continue;
                }
                if let Some(t) = fetch_timeout() {
                    candidates.extend(fetch(&search_feed_url(&query, edition), 8, t));
                }
                if expired() {
                    break;
                }
            }
        }
        if sources.iter().any(|s| s == "bing") {
            for mkt in search_markets(&query) {
                let url = bing_news_feed_url(&query, &mkt);
                if !fetched.insert(url.clone()) {
                    continue;
                }
                if let Some(t) = fetch_timeout() {
                    candidates.extend(
                        fetch(&url, 8, t)
                            .into_iter()
                            .map(normalize_replacement_candidate),
                    );
                }
                if expired() {
                    break;
                }
            }
        }
        let candidates = dedup(&candidates);
        let cross_lang = paywall_replace_cross_lang();

        for cand in candidates {
            // Checked before each step, not just between entries, so one slow
            // entry cannot spend the whole budget.
            if expired() {
                log_trace("paywall_replace_deadline", json!({"resolved": processed}));
                break;
            }
            if cand.title.is_empty() || cand.link.is_empty() {
                continue;
            }
            // Cheap reject first, so an unrelated candidate never costs a
            // network precheck. An undecidable pair survives to be settled by
            // the model, but only after the cheap checks below have passed.
            let gate = match same_story_gate(&orig_title, &cand.title) {
                StoryGate::Different => continue,
                StoryGate::Undecidable if !cross_lang => continue,
                g => g,
            };
            let verdict = cached_precheck(
                &rep_cache,
                &cand.source,
                &cand.title,
                &cand.link,
                cand.decoded_url.as_deref(),
                false,
            );
            if matches!(verdict.action, Action::TitleOnly | Action::Drop) {
                continue; // the candidate is itself paywalled, or junk
            }
            // Its page answered with an error, so nobody has seen that it is
            // readable. The main precheck keeps such an item because dropping
            // it would lose the story; here the original already carries it.
            if verdict.reason == Some("fetch_error") {
                continue;
            }
            // A resolved and *different* publisher is required. An unresolved
            // host cannot be confirmed distinct from the paywalled source, so
            // it is skipped rather than risk offering the same publisher's
            // article as the free alternative.
            let cand_host = verdict
                .decoded_url
                .as_deref()
                .map(netloc_lower)
                .unwrap_or_default();
            if cand_host.is_empty() {
                continue;
            }
            if !orig_host.is_empty() && same_registered_domain(&cand_host, &orig_host) {
                continue;
            }
            // The replacement leads its line, so its link has to be as safe to
            // render as any other.
            let Some(link) = publisher_link(verdict.decoded_url.as_deref())
                .or_else(|| publisher_link(Some(&cand.link)))
            else {
                continue;
            };
            if expired() {
                log_trace("paywall_replace_deadline", json!({"resolved": processed}));
                break;
            }
            let Some(title_zh) =
                headline_for(gate, &orig_title, &cand.title, date_str, translate, judge)
            else {
                continue;
            };
            if let Some(entry) = paywall.get_mut(&num) {
                entry.replacement = Some(Replacement {
                    title_zh,
                    link: link.to_string(),
                    summary: String::new(),
                });
            }
            log_trace(
                "paywall_replacement_found",
                json!({"marker": num, "source": cand.source,
                       "cross_lang": gate == StoryGate::Undecidable}),
            );
            break;
        }
    }
}

/// Is this fetched text an article, or the chrome around a wall?
///
/// A metered paywall serves a crawler the whole piece — the wall is applied to
/// a browser, by a counter the fetcher never trips — so there is real text to
/// summarise. A hard paywall serves a stub, and the word count is what tells
/// the two apart.
pub fn body_is_summarisable(word_count: usize) -> bool {
    word_count >= paywall_summary_min_words()
}

/// Summarise the paywalled articles that no free replacement covered.
///
/// Runs after [`resolve_paywall_replacements`] and deliberately only on what it
/// left behind: a story with a free version is better served by a link to that
/// version than by this repo restating the paid one.
///
/// This re-fetches rather than reusing the precheck's body, because for a
/// listed paywall host there is no such body — `quality::precheck_action`
/// returns `TitleOnly` on the host check alone and never calls the fetcher. It
/// is the same reason the fetch is worth doing here: what the host list knows
/// is that a *reader* will be stopped, which says nothing about whether a
/// crawler was.
pub fn resolve_paywall_summaries(
    paywall: &mut PaywallMap,
    date_str: &str,
    summarise: &dyn Fn(&str, &str, &str) -> Option<String>,
) {
    if paywall.is_empty() || !paywall_summary_enabled() || !precheck_enabled() {
        return;
    }
    let deadline = monotonic_secs() + paywall_replace_deadline();
    let body_chars = paywall_summary_body_chars();

    for (num, entry) in paywall.iter_mut() {
        if entry.replacement.is_some() {
            continue;
        }
        if monotonic_secs() >= deadline {
            log_trace("paywall_summary_deadline", json!({"marker": num}));
            break;
        }
        let Some(url) = entry.decoded_url.clone().filter(|u| !u.is_empty()) else {
            continue;
        };
        let left = (deadline - monotonic_secs()).clamp(0.5, 15.0);
        let article = quality::fetch_article_text(&url, Duration::from_secs_f64(left));
        if article.error.is_some() || !body_is_summarisable(article.word_count) {
            log_trace(
                "paywall_summary_skipped",
                json!({"marker": num, "words": article.word_count,
                       "error": article.error.is_some()}),
            );
            continue;
        }
        let body: String = article.text.chars().take(body_chars).collect();
        entry.summary = summarise(&entry.title, &body, date_str).filter(|s| !s.trim().is_empty());
        log_trace(
            "paywall_summary",
            json!({"marker": num, "words": article.word_count,
                   "written": entry.summary.is_some()}),
        );
    }
}

/// The shape the renderer wants: only entries that actually found something.
pub fn render_replacements(paywall: &PaywallMap) -> HashMap<u32, Replacement> {
    paywall
        .iter()
        .map(|(k, v)| {
            let mut r = v.replacement.clone().unwrap_or_default();
            // Only when nothing free stood in: the renderer picks the
            // replacement branch first, and a summary alongside it would be
            // dead weight carried through the width and chunk guards.
            if r.title_zh.trim().is_empty() || r.link.trim().is_empty() {
                r.summary = v.summary.clone().unwrap_or_default();
            }
            (*k, r)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quality::{Action, Verdict};

    fn verdict(action: Action, excerpt: Option<&str>) -> Verdict {
        Verdict {
            action,
            reason: None,
            decoded_url: None,
            body_excerpt: excerpt.map(str::to_string),
        }
    }

    #[test]
    fn collect_bodies_keeps_only_keep_verdicts_with_excerpts() {
        let mut verdicts = BTreeMap::new();
        verdicts.insert(
            1u32,
            verdict(Action::Keep, Some("Meta launched Muse Glimmer")),
        );
        verdicts.insert(2, verdict(Action::Keep, None));
        verdicts.insert(3, verdict(Action::TitleOnly, Some("paywalled stub")));
        verdicts.insert(4, verdict(Action::Drop, Some("denied body")));
        let bodies = collect_bodies(&verdicts);
        assert_eq!(
            bodies.get(&1).map(String::as_str),
            Some("Meta launched Muse Glimmer")
        );
        assert!(!bodies.contains_key(&2));
        assert!(!bodies.contains_key(&3));
        assert!(!bodies.contains_key(&4));
    }

    #[test]
    fn author_name_in_excerpt_head_drops_the_bullet_and_the_excerpt() {
        let mut bodies = BTreeMap::new();
        bodies.insert(
            1u32,
            "記者蔣季容／台北報導　北市長辯論會協商過程曝光，羅智強爆料……".to_string(),
        );
        bodies.insert(2, "台積電今日舉行法說會，展望樂觀。".to_string());
        let mut deny = HashSet::new();
        deny.insert("蔣季容".to_string());
        let (out, dropped) = drop_denied_author_bullets(
            "- #1 北市長辯論會協商過程曝光\n- #2 台積電法說會展望",
            &mut bodies,
            &deny,
        );
        assert_eq!(dropped, 1);
        assert_eq!(out, "- #2 台積電法說會展望");
        assert!(!bodies.contains_key(&1));
        assert!(bodies.contains_key(&2));
    }

    #[test]
    fn author_name_past_the_byline_head_is_a_mention_and_keeps_the_bullet() {
        let mut bodies = BTreeMap::new();
        // The name starts exactly past the byline-head window: a mention, not
        // an authorship.
        bodies.insert(1u32, format!("{}蔣季容", "字".repeat(400)));
        let mut deny = HashSet::new();
        deny.insert("蔣季容".to_string());
        let (out, dropped) = drop_denied_author_bullets("- #1 某篇報導", &mut bodies, &deny);
        assert_eq!(dropped, 0);
        assert_eq!(out, "- #1 某篇報導");
        assert!(bodies.contains_key(&1));
    }

    #[test]
    fn no_excerpt_keeps_the_bullet() {
        let mut bodies = BTreeMap::new();
        let mut deny = HashSet::new();
        deny.insert("蔣季容".to_string());
        let (out, dropped) = drop_denied_author_bullets("- #1 某篇報導", &mut bodies, &deny);
        assert_eq!(dropped, 0);
        assert_eq!(out, "- #1 某篇報導");
    }

    #[test]
    fn blank_deny_entries_match_nothing() {
        let mut bodies = BTreeMap::new();
        bodies.insert(1u32, "蔣季容撰文".to_string());
        let mut deny = HashSet::new();
        deny.insert(String::new());
        deny.insert("   ".to_string());
        let (out, dropped) = drop_denied_author_bullets("- #1 某篇報導", &mut bodies, &deny);
        assert_eq!(dropped, 0);
        assert_eq!(out, "- #1 某篇報導");
    }

    #[test]
    fn deny_names_are_matched_trimmed() {
        // A config entry with stray whitespace must not silently never match.
        let mut bodies = BTreeMap::new();
        bodies.insert(1u32, "記者蔣季容／台北報導　全文……".to_string());
        let mut deny = HashSet::new();
        deny.insert(" 蔣季容 ".to_string());
        let (out, dropped) = drop_denied_author_bullets("- #1 某篇報導", &mut bodies, &deny);
        assert_eq!(dropped, 1);
        assert_eq!(out, "");
    }
}
