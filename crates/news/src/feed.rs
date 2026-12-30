//! Fetching and parsing RSS.
//!
//! Two upstreams: Google News (the default feeds and per-topic searches) and
//! Bing (only ever consulted for a free replacement of a paywalled pick).

use crate::config::paywall_replace_bing_mkt;
use crate::text::{extract_source_name, is_cjk_headline, Item};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::time::Duration;

/// Sent on every feed request, Google and direct alike.
pub const USER_AGENT: &str = "nullclaw-news/1.0";

/// The built-in feeds, in the order the digest reads them.
pub const FEEDS: [(&str, &str); 6] = [
    // AI — broad US coverage: research, policy, industry.
    ("ai_us", "https://news.google.com/rss/search?q=artificial+intelligence+AI+breakthrough+OR+regulation+OR+research+when:1d&hl=en-US&gl=US&ceid=US:en"),
    // AI — the major labs and their products.
    ("ai_labs", "https://news.google.com/rss/search?q=OpenAI+OR+Anthropic+OR+Google+DeepMind+OR+Meta+AI+OR+xAI+when:1d&hl=en-US&gl=US&ceid=US:en"),
    // AI — China, in English coverage.
    ("ai_cn", "https://news.google.com/rss/search?q=China+AI+OR+Baidu+AI+OR+DeepSeek+OR+Alibaba+AI+OR+ByteDance+AI+when:1d&hl=en-US&gl=US&ceid=US:en"),
    // AI — Taiwan local.
    ("ai_tw", "https://news.google.com/rss/search?q=AI+when:1d&hl=zh-TW&gl=TW&ceid=TW:zh-Hant"),
    ("tech", "https://news.google.com/rss/search?q=%E7%A7%91%E6%8A%80+%E5%8D%8A%E5%B0%8E%E9%AB%94+%E6%99%B6%E7%89%87+when:1d&hl=zh-TW&gl=TW&ceid=TW:zh-Hant"),
    ("general", "https://news.google.com/rss?hl=zh-TW&gl=TW&ceid=TW:zh-Hant"),
];

pub fn feed_url(name: &str) -> Option<&'static str> {
    FEEDS.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// Percent-encode for a query value, matching Python's `urllib.parse.quote`.
///
/// `quote` keeps `/` unescaped by default alongside the unreserved set. That
/// matters: a topic containing a slash must encode the same way in both
/// implementations or the two hit different Google URLs.
pub fn quote(s: &str) -> String {
    const KEEP: &[u8] = b"_.-~/";
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || KEEP.contains(b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn topic_feed_url(topic: &str) -> String {
    format!(
        "https://news.google.com/rss/search?q={}+when:1d&hl=zh-TW&gl=TW&ceid=TW:zh-Hant",
        quote(topic)
    )
}

/// Google News editions, as the query-string tail each needs.
pub const GN_EDITION_TW: &str = "hl=zh-TW&gl=TW&ceid=TW:zh-Hant";
pub const GN_EDITION_US: &str = "hl=en-US&gl=US&ceid=US:en";

/// Bing's market parameter, the same way.
pub const BING_MKT_TW: &str = "zh-TW";
pub const BING_MKT_US: &str = "en-US";

/// The Google News editions worth asking for a headline.
///
/// An edition is a *language filter*, not a region preference, and the two are
/// nearly disjoint result sets: measured 2026-09-16, a Chinese query returned
/// items in the zh-TW edition and **0 in 8 of 8** cases in en-US, while an
/// English query returned 0 in the zh-TW edition for **22 of 25** real English
/// headlines from the day's feeds. So a query has to be sent to the edition
/// whose language it is written in, or it comes back empty — which is what
/// happened to the WSJ pick on 2026-09-16: `Exclusive | U.S. Pressures Mexico
/// to Box Out China's AI Hardware Exports` scored 0 items in zh-TW and 12 in
/// en-US.
///
/// An English query also gets the Taiwanese edition, because that is where a
/// Chinese-language rewrite of the same story is indexed — the cross-language
/// replacement that `judge_cross_language_candidate` exists to accept. Dropping
/// it would silently retire that path. A Chinese query does not get the English
/// edition: it returns nothing there, measured 8 of 8.
pub fn search_editions(query: &str) -> Vec<&'static str> {
    if is_cjk_headline(query) {
        vec![GN_EDITION_TW]
    } else {
        vec![GN_EDITION_US, GN_EDITION_TW]
    }
}

/// The Bing markets worth asking, by the same rule as [`search_editions`].
///
/// Measured 2026-09-16 on the story that exposed this: the stripped Chinese
/// query scored 0 items under `mkt=en-US` and 9 under `mkt=zh-TW`; the English
/// one scored 12 and 1.
pub fn search_markets(query: &str) -> Vec<String> {
    if is_cjk_headline(query) {
        vec![BING_MKT_TW.to_string()]
    } else {
        vec![BING_MKT_US.to_string(), BING_MKT_TW.to_string()]
    }
}

/// A one-day Google News search for a headline, in one named edition.
///
/// Separate from [`topic_feed_url`] on purpose: that one builds the *reader's*
/// topic feeds, which are Chinese by construction and must stay on the
/// Taiwanese edition.
pub fn search_feed_url(query: &str, edition: &str) -> String {
    format!(
        "https://news.google.com/rss/search?q={}+when:1d&{}",
        quote(query),
        edition
    )
}

pub fn bing_news_feed_url(query: &str, mkt: &str) -> String {
    format!(
        "https://www.bing.com/news/search?q={}&mkt={}&format=rss",
        quote(query),
        paywall_replace_bing_mkt().unwrap_or_else(|| mkt.to_string())
    )
}

/// Fetch a feed and parse its items. An upstream that is slow, down, or
/// answering rubbish yields no items — never an error the caller must handle,
/// because one dead feed must not stop a digest built from six.
pub fn fetch_feed(url: &str, max_items: usize, timeout: Duration) -> Vec<Item> {
    match fetch_body(url, timeout) {
        Ok(body) => parse_rss(&body, max_items),
        Err(class) => {
            // The URL is truncated the same way the Python truncates it. These
            // are search URLs with no credentials in them, but the habit is
            // worth keeping: a fetch diagnostic should not be a place secrets
            // can appear.
            let head: String = url.chars().take(60).collect();
            eprintln!("[WARN] fetch failed: {head}... {class}");
            Vec::new()
        }
    }
}

/// [`fetch_feed`] for a feed that always has items: none is a failure, and the
/// error says which kind — refused, unreachable, or an answer without items.
pub fn fetch_feed_or_reason(
    url: &str,
    max_items: usize,
    timeout: Duration,
) -> Result<Vec<Item>, String> {
    let body = fetch_body(url, timeout)?;
    let items = parse_rss(&body, max_items);
    if items.is_empty() {
        return Err(format!("no items in a {}-byte answer", body.len()));
    }
    Ok(items)
}

/// The error is reduced to a class immediately rather than carried, both to
/// keep the URL out of the diagnostic and because a `ureq::Error` owns a whole
/// response.
fn fetch_body(url: &str, timeout: Duration) -> Result<String, String> {
    claw_core::http::agent(timeout)
        .get(url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("{} ({})", claw_core::http::error_class(&e), e.kind()))
        .and_then(|r| r.into_string().map_err(|e| e.to_string()))
}

/// Pull `title` / `link` / `pubDate` out of each `<item>`.
///
/// Only the first occurrence of each child is taken and only its direct text,
/// which is what Python's `findtext` does. A malformed document yields
/// whatever was parsed before the break, matching `ET.ParseError` being
/// swallowed after the loop has already appended.
pub fn parse_rss(xml: &str, max_items: usize) -> Vec<Item> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut items: Vec<Item> = Vec::new();
    let mut in_item = false;
    let mut field: Option<&'static str> = None;
    let (mut title, mut link, mut pub_date) = (None, None, None);

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == b"item" {
                    in_item = true;
                    title = None;
                    link = None;
                    pub_date = None;
                } else if in_item {
                    field = match tag {
                        b"title" if title.is_none() => Some("title"),
                        b"link" if link.is_none() => Some("link"),
                        b"pubDate" if pub_date.is_none() => Some("pubDate"),
                        _ => None,
                    };
                    if let Some(f) = field {
                        match f {
                            "title" => title = Some(String::new()),
                            "link" => link = Some(String::new()),
                            _ => pub_date = Some(String::new()),
                        }
                    }
                }
            }
            Ok(Event::Text(t)) if field.is_some() => {
                // Entities are resolved here; `&amp;` in a headline must reach
                // the reader as `&`.
                let decoded = t.unescape().unwrap_or_default().into_owned();
                push_field(field, &mut title, &mut link, &mut pub_date, &decoded);
            }
            Ok(Event::CData(c)) if field.is_some() => {
                // CDATA is literal by definition — unescaping it would corrupt
                // a headline that legitimately contains `&amp;`.
                let raw = String::from_utf8_lossy(&c.into_inner()).into_owned();
                push_field(field, &mut title, &mut link, &mut pub_date, &raw);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == b"item" {
                    in_item = false;
                    field = None;
                    let t = title.take().unwrap_or_default().trim().to_string();
                    if !t.is_empty() {
                        items.push(Item {
                            source: extract_source_name(&t),
                            title: t,
                            link: link.take().unwrap_or_default().trim().to_string(),
                            pub_date: pub_date.take().unwrap_or_default().trim().to_string(),
                            decoded_url: None,
                        });
                        if items.len() >= max_items {
                            break;
                        }
                    }
                } else if field.is_some() {
                    field = None;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    items
}

fn push_field(
    field: Option<&'static str>,
    title: &mut Option<String>,
    link: &mut Option<String>,
    pub_date: &mut Option<String>,
    text: &str,
) {
    let slot = match field {
        Some("title") => title,
        Some("link") => link,
        _ => pub_date,
    };
    if let Some(buf) = slot.as_mut() {
        buf.push_str(text);
    }
}

/// Strip any namespace prefix, so `<dc:title>` and `<title>` compare alike —
/// `ElementTree` would keep them distinct via a `{uri}` prefix, but no RSS in
/// use here namespaces the three fields read above.
fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|b| *b == b':') {
        Some(i) => &raw[i + 1..],
        None => raw,
    }
}

/// One `<item>` (RSS) or `<entry>` (Atom), as the document wrote it.
///
/// `date` is the first of RSS `pubDate`, Atom `published`, Atom `updated`
/// that [`parse_feed_date_at`] can read (with the feed's declared offset, if
/// any) — so an unreadable `published` falls back
/// to a readable `updated`. When none is readable it is the first non-empty
/// one as written, and deciding what that means is the caller's job.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FeedEntry {
    pub title: String,
    pub link: String,
    pub date: String,
    pub description: String,
}

/// Every item of an RSS or Atom document, for the direct publisher feeds.
///
/// Separate from [`parse_rss`] on purpose, which keeps Google's parsing
/// byte-identical. Three differences, all deliberate:
///
/// - **no early stop** — a publisher feed can be its whole archive, and the
///   fresh items need not come first, so the caller filters before it caps;
/// - **direct children only, unprefixed names only** — an Atom
///   `<source><title>` or an RSS `<media:title>` is not the headline;
/// - **all or nothing** — an XML error, a root that is not `rss`, `feed` or
///   `RDF` (an HTML block page answered with 200), or a document that ends
///   with elements still open (a truncated response — quick-xml reports a
///   clean end of input there) is an `Err` naming why, rather than whatever
///   was read before the break.
///
/// Atom `<link>` is read from its `href`, preferring the first with
/// `rel="alternate"` or no `rel`.
pub fn parse_feed_all(xml: &str) -> Result<Vec<FeedEntry>, String> {
    parse_feed_all_at(xml, None)
}

/// [`parse_feed_all`] for a feed that declares a `naive_date_offset`: picking
/// the first readable date must read zoneless dates the way the caller will.
pub fn parse_feed_all_at(
    xml: &str,
    naive_offset: Option<jiff::tz::Offset>,
) -> Result<Vec<FeedEntry>, String> {
    #[derive(Clone, Copy, PartialEq)]
    enum Field {
        Title,
        Link,
        PubDate,
        Published,
        Updated,
        Description,
    }

    #[derive(Default)]
    struct Open {
        title: Option<String>,
        link: Option<String>,
        pub_date: Option<String>,
        published: Option<String>,
        updated: Option<String>,
        description: Option<String>,
    }

    impl Open {
        fn slot(&mut self, f: Field) -> &mut Option<String> {
            match f {
                Field::Title => &mut self.title,
                Field::Link => &mut self.link,
                Field::PubDate => &mut self.pub_date,
                Field::Published => &mut self.published,
                Field::Updated => &mut self.updated,
                Field::Description => &mut self.description,
            }
        }
        fn finish(self, naive_offset: Option<jiff::tz::Offset>) -> FeedEntry {
            let t = |s: Option<String>| s.unwrap_or_default().trim().to_string();
            let candidates: Vec<String> = [self.pub_date, self.published, self.updated]
                .into_iter()
                .map(t)
                .filter(|d| !d.is_empty())
                .collect();
            let date = candidates
                .iter()
                .find(|d| parse_feed_date_at(d, naive_offset).is_some())
                .or(candidates.first())
                .cloned()
                .unwrap_or_default();
            FeedEntry {
                title: t(self.title),
                link: t(self.link),
                date,
                description: t(self.description),
            }
        }
    }

    /// An Atom link worth taking: `href` present, `rel` absent or alternate.
    fn atom_href(e: &quick_xml::events::BytesStart) -> Option<Option<String>> {
        let mut href = None;
        let mut rel_ok = true;
        for a in e.attributes().flatten() {
            let value = a
                .unescape_value()
                .map(|v| v.into_owned())
                .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
            match a.key.as_ref() {
                b"href" => href = Some(value),
                b"rel" => rel_ok = value.trim() == "alternate",
                _ => {}
            }
        }
        // Some(None): an Atom link to skip. None: not an Atom link at all.
        href.map(|h| rel_ok.then_some(h))
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut entries = Vec::new();
    let mut depth = 0usize;
    let mut saw_root = false;
    // Depth of the open item/entry element, and the entry being built.
    let mut entry_depth: Option<usize> = None;
    let mut open = Open::default();
    // The field being captured, and the depth its element opened at.
    let mut field: Option<(Field, usize)> = None;

    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("xml error at byte {}: {e}", reader.error_position()))?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_empty = matches!(event, Event::Empty(_));
                let raw = e.name();
                let name = raw.as_ref();
                if !saw_root {
                    saw_root = true;
                    if !matches!(local_name(name), b"rss" | b"feed" | b"RDF") {
                        return Err(format!(
                            "root element <{}> is not rss, feed or RDF",
                            String::from_utf8_lossy(name)
                        ));
                    }
                }
                // The element's own nesting level, whether or not it encloses
                // anything; only an open element moves `depth`.
                let level = depth + 1;
                if !is_empty {
                    depth = level;
                }
                match entry_depth {
                    None if !is_empty && matches!(name, b"item" | b"entry") => {
                        entry_depth = Some(level);
                        open = Open::default();
                    }
                    Some(d) if field.is_none() && level == d + 1 => {
                        let f = match name {
                            b"title" => Some(Field::Title),
                            b"link" => Some(Field::Link),
                            b"pubDate" => Some(Field::PubDate),
                            b"published" => Some(Field::Published),
                            b"updated" => Some(Field::Updated),
                            b"description" => Some(Field::Description),
                            _ => None,
                        };
                        let Some(f) = f else { continue };
                        if f == Field::Link {
                            match atom_href(e) {
                                Some(Some(href)) => {
                                    if open.link.is_none() {
                                        open.link = Some(href);
                                    }
                                    continue;
                                }
                                Some(None) => continue,
                                None => {}
                            }
                        }
                        if !is_empty && open.slot(f).is_none() {
                            *open.slot(f) = Some(String::new());
                            field = Some((f, level));
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if let Some((f, _)) = field {
                    let text = t
                        .unescape()
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(&t).into_owned());
                    if let Some(buf) = open.slot(f).as_mut() {
                        buf.push_str(&text);
                    }
                }
            }
            Event::CData(c) => {
                if let Some((f, _)) = field {
                    let raw = String::from_utf8_lossy(&c.into_inner()).into_owned();
                    if let Some(buf) = open.slot(f).as_mut() {
                        buf.push_str(&raw);
                    }
                }
            }
            Event::End(_) => {
                if field.is_some_and(|(_, d)| d == depth) {
                    field = None;
                }
                if entry_depth == Some(depth) {
                    entry_depth = None;
                    entries.push(std::mem::take(&mut open).finish(naive_offset));
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_root {
        return Err("no root element".to_string());
    }
    if depth != 0 {
        return Err(format!("truncated: {depth} element(s) still open at end of input"));
    }
    Ok(entries)
}

/// RSS `pubDate` is RFC 2822 and Atom dates are RFC 3339, but feeds mix them
/// up often enough that either is accepted in either place. RFC 2822's named
/// zones are read as RFC 2822 defines them — `CST` is US Central (−06:00),
/// not China Standard Time.
pub fn parse_feed_date(raw: &str) -> Option<jiff::Timestamp> {
    parse_feed_date_at(raw, None)
}

static NAIVE_DATETIME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})[ T]([0-9]{2}):([0-9]{2})(?::([0-9]{2}))?$")
        .expect("naive datetime pattern")
});

/// [`parse_feed_date`], plus zoneless `YYYY-MM-DD HH:MM[:SS]` (space or `T`)
/// read at `naive_offset` — the operator's declaration of a feed's clock, as
/// iThome's `<pubDate>2026-11-17 16:29</pubDate>` needs. A date that carries
/// its own zone always keeps it; without a declared offset a zoneless date is
/// unreadable, so it counts as `undated` instead of being guessed.
pub fn parse_feed_date_at(
    raw: &str,
    naive_offset: Option<jiff::tz::Offset>,
) -> Option<jiff::Timestamp> {
    static RFC2822: jiff::fmt::rfc2822::DateTimeParser = jiff::fmt::rfc2822::DateTimeParser::new();
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(zoned) = RFC2822
        .parse_timestamp(s)
        .ok()
        .or_else(|| s.parse::<jiff::Timestamp>().ok())
    {
        return Some(zoned);
    }
    let offset = naive_offset?;
    let cap = NAIVE_DATETIME.captures(s)?;
    let num = |i: usize| -> Option<i16> {
        cap.get(i).map_or(Some(0), |m| m.as_str().parse().ok())
    };
    let dt = jiff::civil::DateTime::new(
        num(1)?,
        num(2)? as i8,
        num(3)? as i8,
        num(4)? as i8,
        num(5)? as i8,
        num(6)? as i8,
        0,
    )
    .ok()?;
    offset.to_timestamp(dt).ok()
}

/// Bing wraps result links in a click tracker; unwrap it to the real article.
///
/// Left alone, every replacement link would point at bing.com, and the
/// same-registered-domain check that stops a paywalled source replacing itself
/// would compare the wrong host.
pub fn normalize_replacement_candidate(mut item: Item) -> Item {
    let Some((host, path, query)) = split_url(&item.link) else {
        return item;
    };
    if !host.to_lowercase().ends_with("bing.com") || !path.ends_with("/news/apiclick.aspx") {
        return item;
    }
    if let Some(direct) = query_param(query, "url").filter(|d| !d.is_empty()) {
        item.decoded_url = Some(direct.clone());
        item.link = direct;
    }
    item
}

/// `(netloc, path, query)`. Deliberately minimal — enough for the two checks
/// that need it, with no dependency on a URL crate.
///
/// The first element is the *whole* authority, userinfo and port included,
/// because that is what `urlparse().netloc` gives Python and what the
/// paywall/deny host matching has always compared against. Stripping them
/// would look like a tidy-up and quietly change classification: `ft.com:8443`
/// does not currently match a `ft.com` paywall entry, and it must keep not
/// matching until someone decides otherwise on purpose.
pub fn split_url(url: &str) -> Option<(String, String, &str)> {
    let rest = url.split_once("://")?.1;
    let (netloc, tail) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (path, query) = match tail.find('?') {
        Some(i) => (&tail[..i], &tail[i + 1..]),
        None => (tail, ""),
    };
    let path = path.split('#').next().unwrap_or(path);
    let query = query.split('#').next().unwrap_or(query);
    Some((netloc.to_string(), path.to_string(), query))
}

/// First value for `name`, percent-decoded, matching `parse_qs`'s `[0]`.
pub fn query_param(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| percent_decode(v))
}

/// `parse_qs` treats `+` as a space, which matters for a wrapped URL's query.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
