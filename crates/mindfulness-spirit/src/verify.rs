//! Does every sentence of the article hold up against the sources?
//!
//! A model asked "is this right?" says yes. So the program numbers the
//! sentences, the checker must rule on every number, and a sentence it calls
//! sourced must come with words copied from that source, which are looked up
//! here. What the checker skips, or cannot quote, is a problem.

use crate::fulltext::Source;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Shorter evidence would match almost any text by accident. Twelve letters
/// are two or three English words; eight Chinese characters are a clause.
const MIN_EVIDENCE: usize = 12;
const MIN_EVIDENCE_CHINESE: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub sentence: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Ruling {
    Opinion,
    Fact(Vec<(usize, String)>),
    Bad(String),
}

/// The article without a closing signature: a last `---` followed by nothing
/// but italic lines. Anything else after a rule is text a reader will read.
pub fn without_signature(article: &str) -> &str {
    match article.rfind("\n---\n") {
        Some(i)
            if article[i + 5..]
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .all(|l| l.starts_with('*') && l.ends_with('*')) =>
        {
            article[..i].trim_end()
        }
        _ => article.trim_end(),
    }
}

/// Every sentence, headings included.
pub fn sentences(article: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in article.lines() {
        let line = line.trim();
        let mut cur = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            cur.push(c);
            if !matches!(c, '。' | '！' | '？' | '!' | '?') {
                continue;
            }
            // Closing marks and the citation belong to the sentence they end.
            while let Some(&n) = chars.peek() {
                if matches!(n, '」' | '』' | '）' | ')' | '”' | '*' | '。' | '！' | '？') {
                    cur.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
            let mut rest = chars.clone().skip_while(|c| *c == ' ').peekable();
            if rest.peek() == Some(&'[') {
                while let Some(n) = chars.next() {
                    cur.push(n);
                    if n == ']' && chars.peek() != Some(&'[') {
                        break;
                    }
                }
            }
            out.push(std::mem::take(&mut cur));
        }
        out.push(cur);
    }
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .collect()
}

pub fn numbered(sentences: &[String]) -> String {
    sentences
        .iter()
        .enumerate()
        .map(|(i, s)| format!("S{}: {s}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn citations(sentence: &str) -> BTreeSet<usize> {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[來源 #(\d+)\]").expect("literal"))
        .captures_iter(sentence)
        // A number too large to read is still a citation of nothing.
        .map(|c| c[1].parse().unwrap_or(usize::MAX))
        .collect()
}

/// Letters and digits only, lower case: quote marks, spacing and dashes differ
/// between a page and any copy of it.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn long_enough(part: &str) -> bool {
    let chinese = |c: &char| ('\u{4e00}'..='\u{9fff}').contains(c);
    part.chars().count() >= MIN_EVIDENCE
        || part.chars().filter(chinese).count() >= MIN_EVIDENCE_CHINESE
}

fn found(evidence: &str, text: &str) -> bool {
    let text = squash(text);
    let parts: Vec<String> = evidence
        .replace("...", "…")
        .split('…')
        .map(squash)
        .filter(|p| !p.is_empty())
        .collect();
    !parts.is_empty()
        && parts
            .iter()
            .all(|p| long_enough(p) && text.contains(p.as_str()))
}

/// One `S<n> | ruling | …` line.
fn parse_line(line: &str) -> Option<(usize, Ruling)> {
    let line = line.trim().trim_start_matches(['-', '*', '`', ' ']);
    let mut cells = line.splitn(3, '|').map(str::trim);
    let n = cells.next()?.strip_prefix('S')?.trim().parse().ok()?;
    let kind = cells.next()?.to_lowercase();
    let rest = cells.next().unwrap_or("");
    let ruling = match kind.as_str() {
        "opinion" if rest.is_empty() => Ruling::Opinion,
        "opinion" => Ruling::Bad(format!("判定不明確：{rest}")),
        "bad" => Ruling::Bad(if rest.is_empty() {
            "核對未過，沒有說明".into()
        } else {
            rest.to_string()
        }),
        "fact" => rest
            .split("||")
            .map(|e| {
                let (id, quote) = e.trim().strip_prefix('#')?.split_once(':')?;
                Some((id.trim().parse().ok()?, quote.trim().to_string()))
            })
            .collect::<Option<Vec<_>>>()
            .map_or_else(
                || Ruling::Bad(format!("依據的格式讀不懂：{rest}")),
                Ruling::Fact,
            ),
        _ => return None,
    };
    Some((n, ruling))
}

/// Everything in `sentences` that the checker's `reply` does not settle.
pub fn problems(sentences: &[String], sources: &[Source], reply: &str) -> Vec<Problem> {
    let mut rulings: BTreeMap<usize, Ruling> = BTreeMap::new();
    for (n, r) in reply.lines().filter_map(parse_line) {
        // Told twice with different answers, the sentence is not settled.
        match rulings.get(&n) {
            None => {
                rulings.insert(n, r);
            }
            Some(Ruling::Bad(_)) => {}
            Some(first) if *first == r => {}
            Some(_) => {
                let why = match r {
                    Ruling::Bad(why) => why,
                    _ => "同一句有兩種不同的判定".into(),
                };
                rulings.insert(n, Ruling::Bad(why));
            }
        }
    }
    // Outlet and headline are shown to the checker above the text, so they are
    // quotable too.
    let text_of: BTreeMap<usize, String> = sources
        .iter()
        .map(|s| {
            let i = &s.item;
            (i.id, format!("{}\n{}\n{}", i.source, i.title, s.text))
        })
        .collect();

    let mut out = Vec::new();
    for (i, sentence) in sentences.iter().enumerate() {
        let cited = citations(sentence);
        let mut flag = |why: String| {
            out.push(Problem {
                sentence: sentence.clone(),
                why,
            })
        };
        if let Some(n) = cited.iter().find(|n| !text_of.contains_key(n)) {
            flag(format!("引用了不存在的來源 #{n}"));
            continue;
        }
        match rulings.get(&(i + 1)) {
            None => flag("核對時漏掉這一句".into()),
            Some(Ruling::Bad(why)) => flag(why.clone()),
            Some(Ruling::Opinion) if !cited.is_empty() => {
                flag("句子附了來源，卻沒有指出原文依據".into())
            }
            Some(Ruling::Opinion) => {}
            Some(Ruling::Fact(evidence)) => {
                if evidence.is_empty() {
                    flag("沒有附上原文依據".into());
                    continue;
                }
                if let Some((id, quote)) = evidence
                    .iter()
                    .find(|(id, q)| !text_of.get(id).is_some_and(|t| found(q, t)))
                {
                    flag(format!("所附的依據不在來源 #{id} 的原文裡，或太短：{quote}"));
                    continue;
                }
                let used: BTreeSet<usize> = evidence.iter().map(|(id, _)| *id).collect();
                if let Some(n) = cited.iter().find(|n| !used.contains(n)) {
                    flag(format!("附的是來源 #{n}，但依據出自別的來源"));
                }
            }
        }
    }
    out
}

/// What the program can refuse without asking anyone: no title of its own
/// (persona-core would publish the plan's working title instead, which nobody
/// checked), half a quotation, and links or addresses the writer typed itself.
pub fn shape_problems(article: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    let first = article.trim_start().lines().next().unwrap_or_default();
    if !first
        .strip_prefix("# ")
        .is_some_and(|t| t.chars().any(char::is_alphanumeric))
    {
        out.push(Problem {
            sentence: first.to_string(),
            why: "第一行必須是文章標題，格式是「# 標題」".into(),
        });
    }
    for line in article.lines() {
        // Taking one sentence out of a quotation leaves the rest of it as the
        // author's own words.
        let count = |c: char| line.matches(c).count();
        if count('「') != count('」') || count('『') != count('』') {
            out.push(Problem {
                sentence: line.trim().to_string(),
                why: "引號不成對，可能只剩半段引言".into(),
            });
        }
        let lower = line.to_lowercase();
        if ["://", "](", "www."].iter().any(|m| lower.contains(m)) {
            out.push(Problem {
                sentence: line.trim().to_string(),
                why: "直接寫了網址或連結；只能用 [來源 #N]".into(),
            });
        }
    }
    out
}

/// Cite the checker's own evidence on every line that states a fact and names
/// no source, so a reader can follow it. For a reply that left no problem.
/// The steps of a list repeat nothing: one that rests on the same sources as
/// the line above it stays unmarked.
pub fn add_citations(article: &str, reply: &str) -> String {
    let facts: BTreeMap<usize, Vec<(usize, String)>> = reply
        .lines()
        .filter_map(parse_line)
        .filter_map(|(n, r)| match r {
            Ruling::Fact(evidence) => Some((n, evidence)),
            _ => None,
        })
        .collect();
    let mut n = 0;
    let mut above: BTreeSet<usize> = BTreeSet::new();
    article
        .split('\n')
        .map(|line| {
            let first = n + 1;
            n += sentences(line).len();
            if line.trim().is_empty() {
                return line.to_string();
            }
            let cited = citations(line);
            if line.trim_start().starts_with('#') || !cited.is_empty() {
                above = cited;
                return line.to_string();
            }
            let used: BTreeSet<usize> = (first..=n)
                .filter_map(|i| facts.get(&i))
                .flatten()
                .map(|(id, _)| *id)
                .collect();
            if used.is_empty() || (list_item(line) && used == above) {
                // An uncited line between them ends the run, unless it is
                // itself a step.
                if !list_item(line) {
                    above.clear();
                }
                return line.to_string();
            }
            let marks: String = used.iter().map(|id| format!("[來源 #{id}]")).collect();
            above = used;
            format!("{}{marks}", line.trim_end())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn list_item(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("- ")
        || line.starts_with("* ")
        || line
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(". ")
            .is_some_and(|_| line.starts_with(|c: char| c.is_ascii_digit()))
}

/// `P<n> | 刪除` or `P<n> | <new sentence>` applied to the article.
///
/// The program makes the replacements, so a correction cannot disturb text
/// that has already passed. A problem the reply skips stays as it was, for the
/// second check to refuse.
pub fn apply_fixes(article: &str, problems: &[Problem], reply: &str) -> String {
    static GAPS: OnceLock<Regex> = OnceLock::new();
    static MARKER: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();
    let marker = MARKER.get_or_init(|| Regex::new(r"^(?:[-*]|\d+\.) ").expect("literal"));
    let mut out = article.to_string();
    for line in reply.lines() {
        let Some((n, text)) = line.trim().split_once('|') else {
            continue;
        };
        let Some(problem) = n
            .trim()
            .strip_prefix('P')
            .and_then(|n| n.trim().parse::<usize>().ok())
            .and_then(|n| problems.get(n.checked_sub(1)?))
        else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() || problem.sentence.is_empty() {
            continue;
        }
        // What follows a deleted first sentence is still that list step.
        let new = if text == "刪除" {
            marker.find(&problem.sentence).map_or("", |m| m.as_str())
        } else {
            text
        };
        out = out.replacen(&problem.sentence, new, 1);
    }
    let out = BARE
        .get_or_init(|| Regex::new(r"(?m)^[ \t]*(?:[-*]|\d+\.)[ \t]*$").expect("literal"))
        .replace_all(&out, "");
    GAPS.get_or_init(|| Regex::new(r"\n[ \t]*\n(?:[ \t]*\n)+").expect("literal"))
        .replace_all(&out, "\n\n")
        .into_owned()
}

/// The article without the flagged sentences.
pub fn delete(article: &str, problems: &[Problem]) -> String {
    let all: String = (1..=problems.len())
        .map(|n| format!("P{n} | 刪除\n"))
        .collect();
    apply_fixes(article, problems, &all)
}

pub fn list(problems: &[Problem]) -> String {
    problems
        .iter()
        .enumerate()
        .map(|(i, p)| format!("P{}. 句子：{}\n   問題：{}", i + 1, p.sentence, p.why))
        .collect::<Vec<_>>()
        .join("\n")
}
