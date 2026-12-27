//! This week's headlines, fetched by the program and handed to the writer.
//!
//! The writer used to find its news only through nullclaw's `web_search`. On
//! 2026-12-27 that search was blocked, answered "no results", and an issue
//! saying 「本週無顯著訊號」 went out in a week with real news. So the topics are
//! now searched here first, from Google News RSS, which needs no key.
//!
//! A headline is a lead, not an article: the block says so, and the DRAFT
//! prompt limits what may be written from a headline alone.

use std::time::Duration;

use news::feed::{fetch_feed, quote, GN_EDITION_TW};
use news::text::Item;

/// The beats of `sources.md`, as Google News searches.
pub const SEARCHES: &[(&str, &str)] = &[
    ("遺產稅與贈與稅", "遺產稅 OR 贈與稅"),
    ("信託與傳承", "信託 傳承 OR 家族辦公室 OR 高資產"),
    ("保單", "壽險 保單 宣告利率 OR 美元保單"),
    ("跨境申報", "海外所得 OR CRS OR 最低稅負 國稅局"),
    ("財富管理", "財富管理 OR 私人銀行 高資產"),
    ("匯率與利率", "新台幣 匯率 央行 利率"),
];

const PER_SEARCH: usize = 15;
const FETCH_TIMEOUT: Duration = Duration::from_secs(20);

/// Where the searches go. `LIKO_NEWS_BASE` lets the binary tests give a URL no
/// client can open, so they never reach the network.
fn base() -> String {
    std::env::var("LIKO_NEWS_BASE").unwrap_or_else(|_| "https://news.google.com".into())
}

pub fn search_url(query: &str) -> String {
    format!(
        "{}/rss/search?q={}+when:7d&{GN_EDITION_TW}",
        base(),
        quote(query)
    )
}

/// Every search, in order. A search that failed or found nothing is an empty
/// list; `fetch_feed` has already warned about a failure on stderr.
pub fn fetch() -> Vec<(&'static str, Vec<Item>)> {
    SEARCHES
        .iter()
        .map(|(beat, query)| (*beat, fetch_feed(&search_url(query), PER_SEARCH, FETCH_TIMEOUT)))
        .collect()
}

/// The CONTEXT block: one line per headline under its beat, a headline found
/// by two searches listed once. `None` when no search returned anything.
pub fn block(found: &[(&'static str, Vec<Item>)]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = String::new();
    for (beat, items) in found {
        let lines: Vec<String> = items
            .iter()
            .filter(|i| seen.insert(i.title.clone()))
            .map(|i| format!("- {} | {}", i.pub_date, i.title))
            .collect();
        if !lines.is_empty() {
            out.push_str(&format!("[{beat}]\n{}\n", lines.join("\n")));
        }
    }
    (!out.is_empty()).then(|| out.trim_end().to_string())
}

/// What the writer reads when [`block`] found nothing.
pub const UNAVAILABLE: &str =
    "(抓取失敗，本次沒有標題清單；若你自己的搜尋也失敗或沒有結果，內文必須寫出「本週無顯著訊號」)";

/// Whether an issue body reports a week without news, in the DRAFT prompt's
/// wording.
pub fn says_no_signal(body: &str) -> bool {
    body.contains("無顯著訊號")
}
