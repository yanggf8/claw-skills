//! The readable text behind each headline.
//!
//! The writer used to see headlines only, and filled in the rest: four
//! articles in a row named the wrong pope, merged two reports into one, or
//! linked a paper that had nothing to do with the sentence. A source whose
//! text could not be read is therefore not material at all.

use crate::material::Item;
use claw_core::http::{agent, error_class};
use news::quality::{decode_google_news_url, declares_not_free, text_has_paywall_marker};
use regex::Regex;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(20);
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// Below this a page is a teaser, a consent wall or a bot check.
pub const MIN_CHARS: usize = 900;
/// Bytes, because the whole prompt travels as one argv entry and Linux caps
/// one entry at 128 KiB.
pub const MAX_BYTES_PER_SOURCE: usize = 16_000;
pub const MAX_SOURCES: usize = 5;

/// One readable report. `item.url` is the publisher's own address.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub item: Item,
    pub text: String,
}

fn rx(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("literal"))
}

fn unescape(s: &str) -> String {
    static ENTITY: OnceLock<Regex> = OnceLock::new();
    rx(&ENTITY, r"&(#x?[0-9A-Fa-f]+|[A-Za-z]+);")
        .replace_all(s, |c: &regex::Captures| {
            let name = &c[1];
            let code = name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .map(|h| u32::from_str_radix(h, 16))
                .or_else(|| name.strip_prefix('#').map(|d| d.parse::<u32>()));
            if let Some(Ok(n)) = code {
                return char::from_u32(n)
                    .filter(|c| !c.is_control())
                    .map(String::from)
                    .unwrap_or_default();
            }
            match name {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => " ",
                "ldquo" | "rdquo" => "\"",
                "lsquo" | "rsquo" => "'",
                "mdash" => "—",
                "ndash" => "–",
                "hellip" => "…",
                _ => return c[0].to_string(),
            }
            .to_string()
        })
        .into_owned()
}

/// The page's paragraphs, one per line. Menus and link lists are not `<p>`,
/// so they stay out without a per-site rule.
pub fn paragraphs(html: &str) -> String {
    static NOISE: OnceLock<Regex> = OnceLock::new();
    static P: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    // One alternation per element: the regex crate has no backreference.
    let html = rx(
        &NOISE,
        r"(?is)<script\b.*?</script>|<style\b.*?</style>|<noscript\b.*?</noscript>|<!--.*?-->|<nav\b.*?</nav>|<footer\b.*?</footer>|<aside\b.*?</aside>",
    )
    .replace_all(html, " ");
    let mut seen = std::collections::HashSet::new();
    rx(
        &P,
        r"(?is)<(?:p|h2|h3|blockquote|li)\b[^>]*>(.*?)</(?:p|h2|h3|blockquote|li)>",
    )
    .captures_iter(&html)
    .map(|c| {
        let text = rx(&TAG, r"(?s)<[^>]+>").replace_all(&c[1], " ");
        rx(&WS, r"\s+")
            .replace_all(&unescape(&text), " ")
            .trim()
            .to_string()
    })
    .filter(|t| t.chars().count() >= 25 && seen.insert(t.clone()))
    .collect::<Vec<_>>()
    .join("\n")
}

pub fn clip_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `作者：… 發表日期：…` from the page's own metadata.
///
/// Bylines and dates sit outside the paragraphs, so without this line a
/// correct "reported by X in September" has nothing to be checked against.
pub fn byline(html: &str) -> Option<String> {
    static LD: OnceLock<Regex> = OnceLock::new();
    static META: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    fn names(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Array(a) => a.iter().for_each(|x| names(x, out)),
            serde_json::Value::Object(o) => o.get("name").into_iter().for_each(|x| names(x, out)),
            serde_json::Value::String(s) if !s.starts_with("http") && !out.contains(s) => {
                out.push(s.clone())
            }
            _ => {}
        }
    }
    fn article(v: &serde_json::Value) -> Option<&serde_json::Value> {
        match v {
            serde_json::Value::Array(a) => a.iter().find_map(article),
            serde_json::Value::Object(o) if o.contains_key("datePublished") => Some(v),
            serde_json::Value::Object(o) => o.get("@graph").and_then(article),
            _ => None,
        }
    }
    let mut authors = Vec::new();
    let mut date = None;
    for c in rx(
        &LD,
        r"(?is)<script[^>]*application/ld\+json[^>]*>(.*?)</script>",
    )
    .captures_iter(html)
    {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(c[1].trim()) else {
            continue;
        };
        if let Some(a) = article(&v) {
            names(&a["author"], &mut authors);
            date = a["datePublished"].as_str().map(str::to_string);
            break;
        }
    }
    for m in rx(&META, r"(?is)<meta\b[^>]*>").find_iter(html) {
        let attrs: std::collections::HashMap<String, String> =
            rx(&ATTR, r#"(?s)([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
                .captures_iter(m.as_str())
                .map(|c| {
                    let value = c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str());
                    (c[1].to_lowercase(), unescape(value))
                })
                .collect();
        let key = attrs.get("name").or_else(|| attrs.get("property"));
        let (Some(key), Some(content)) = (key, attrs.get("content")) else {
            continue;
        };
        match key.as_str() {
            "author" if authors.is_empty() && !content.starts_with("http") => {
                authors.push(content.clone())
            }
            "article:published_time" if date.is_none() => date = Some(content.clone()),
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if !authors.is_empty() {
        parts.push(format!("作者：{}", authors.join("、")));
    }
    if let Some(d) = date {
        parts.push(format!("發表日期：{}", d.chars().take(10).collect::<String>()));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The text of a fetched page, or why it cannot be used.
pub fn readable(html: &str) -> Result<String, &'static str> {
    if declares_not_free(html) {
        return Err("paywalled");
    }
    let text = paragraphs(html);
    let chars = text.chars().count();
    // A marker in a long page is a teaser box, not a wall.
    if chars < MIN_CHARS {
        return Err(if text_has_paywall_marker(&text) {
            "paywalled"
        } else {
            "too short to be the article"
        });
    }
    let text = match byline(html) {
        Some(b) => format!("{b}\n{text}"),
        None => text,
    };
    Ok(clip_bytes(&text, MAX_BYTES_PER_SOURCE).to_string())
}

fn fetch(url: &str) -> Result<(String, String), String> {
    let resp = agent(TIMEOUT)
        .get(url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| error_class(&e))?;
    let landed = resp.get_url().to_string();
    let mut raw = Vec::new();
    resp.into_reader()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    // Another encoding would reach the writer as garbage that looks like text.
    let html = String::from_utf8(raw).map_err(|_| "not UTF-8")?;
    // A NUL cannot be passed to the agent.
    Ok((html.replace('\0', ""), landed))
}

/// Read `items` in order until [`MAX_SOURCES`] of them are readable.
///
/// Numbers are assigned again from one: the writer must not be able to cite a
/// number whose text it was never shown.
pub fn read_all(items: &[Item], err: &mut impl Write) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    for item in items {
        if out.len() >= MAX_SOURCES {
            break;
        }
        let url = if item.url.contains("news.google.com/") {
            // Google answers 429 to a burst of decodes.
            std::thread::sleep(Duration::from_secs(2));
            match decode_google_news_url(&item.url, TIMEOUT) {
                Some(u) => u,
                None => {
                    let _ = writeln!(err, "[source] skip (no publisher link): {}", item.title);
                    continue;
                }
            }
        } else {
            item.url.clone()
        };
        if out.iter().any(|s| s.item.url == url) {
            continue;
        }
        match fetch(&url).and_then(|(html, landed)| {
            readable(&html)
                .map(|t| (t, landed))
                .map_err(str::to_string)
        }) {
            // Two links can land on one page.
            Ok((_, landed)) if out.iter().any(|s| s.item.url == landed) => {}
            Ok((text, landed)) => out.push(Source {
                item: Item {
                    id: out.len() + 1,
                    title: item.title.clone(),
                    url: landed,
                    source: item.source.clone(),
                },
                text,
            }),
            Err(why) => {
                let _ = writeln!(err, "[source] skip ({why}): {url}");
            }
        }
    }
    out
}

/// The sources as every prompt shows them.
pub fn prompt_block(sources: &[Source]) -> String {
    sources
        .iter()
        .map(|s| {
            format!(
                "=== 來源 #{} | {} | {} ===\n{}\n=== 來源 #{} 結束 ===",
                s.item.id, s.item.source, s.item.title, s.text, s.item.id
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `sources.tsv` (id, outlet, url, title) and one `N.txt` each: what a run was
/// checked against, in the shape the `check` command reads back.
pub fn save(dir: &Path, sources: &[Source]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut index = String::new();
    for s in sources {
        let flat = |t: &str| t.replace(['\t', '\n'], " ");
        index.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            s.item.id,
            flat(&s.item.source),
            s.item.url,
            flat(&s.item.title)
        ));
        std::fs::write(dir.join(format!("{}.txt", s.item.id)), &s.text)?;
    }
    std::fs::write(dir.join("sources.tsv"), index)
}

pub fn load(dir: &Path) -> Result<Vec<Source>, String> {
    let index = std::fs::read_to_string(dir.join("sources.tsv"))
        .map_err(|e| format!("cannot read {}/sources.tsv: {e}", dir.display()))?;
    index
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let cols: Vec<&str> = line.split('\t').collect();
            let [id, source, url, title] = cols[..] else {
                return Err(format!("sources.tsv: need 4 columns: {line}"));
            };
            let id: usize = id
                .parse()
                .map_err(|_| format!("sources.tsv: bad id: {line}"))?;
            let text = std::fs::read_to_string(dir.join(format!("{id}.txt")))
                .map_err(|e| format!("cannot read source {id}: {e}"))?;
            Ok(Source {
                item: Item {
                    id,
                    title: title.into(),
                    url: url.into(),
                    source: source.into(),
                },
                text,
            })
        })
        .collect()
}
