//! `news audit [DATE] [--story N]`: everything needed to check one guide file.
//!
//! Prints each story beside the page text it was written from, the drafts the
//! reviewer sent back, whether the link still opens, past stories that look
//! like the same one, and what the run could not use. It judges nothing: the
//! reader decides whether a sentence says what its source says.
//!
//! Reads only. No model is asked, nothing is delivered, no file is written.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};

use serde_json::Value;

use crate::config::trace_file;
use crate::guide::{guide_path, key_terms, link_status, opens, parallel, RECENT_DAYS};
use crate::hant::to_traditional_markdown;
use crate::render::markdown_visible_text;
use crate::validate::neutralize_markdown;

/// Names and figures two stories share before they are shown as a likely repeat.
const SHARED_TERMS: usize = 3;

/// One numbered story of a guide file: its number, section, heading and text.
struct Printed {
    label: String,
    text: String,
}

/// The stories of a guide file, in order. A heading line starts with a number;
/// the lines under it, up to the next one or a section title, are its text.
fn printed_stories(md: &str) -> Vec<Printed> {
    let mut section = "";
    let mut out: Vec<Printed> = Vec::new();
    let mut open = false;
    for line in md.lines() {
        if line.starts_with("*一、") {
            (section, open) = ("主看", false);
        } else if line.starts_with("*二、") || line.starts_with("*我們的新聞") {
            (section, open) = ("補充", false);
        } else if let Some((n, _)) = line.split_once(". ").filter(|(n, _)| n.parse::<usize>().is_ok()) {
            out.push(Printed { label: format!("{section} {n}"), text: line.into() });
            open = true;
        } else if line.trim().is_empty() {
            open = false;
        } else if open {
            let last = out.last_mut().expect("a story is open");
            last.text.push('\n');
            last.text.push_str(line);
        }
    }
    out
}

/// As the guide file prints it.
fn as_printed(text: &str) -> String {
    to_traditional_markdown(&neutralize_markdown(text))
}

/// The trace events of the run that wrote this file: those of the same job
/// between the run before it and its closing `ai_guide_shadow`.
fn run_events(path: &str) -> Vec<Value> {
    let Ok(file) = std::fs::File::open(trace_file()) else { return Vec::new() };
    let mut pending: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut found = Vec::new();
    for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        if !line.contains("guide_") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        let job = event["job_id"].as_str().unwrap_or_default().to_string();
        let last = event["event"] == "ai_guide_shadow";
        let ours = last && event["path"] == path;
        pending.entry(job.clone()).or_default().push(event);
        if last {
            let events = pending.remove(&job).unwrap_or_default();
            if ours {
                found = events;
            }
        }
    }
    found
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// Exit 0 when the report was printed, 1 when there is nothing to report on.
pub fn run_audit(date: &str, story: Option<usize>, out: &mut impl Write) -> i32 {
    match report(date, story) {
        Ok(text) => {
            // A closed pipe (`| head`) is not a failure of the audit.
            let _ = out.write_all(text.as_bytes());
            0
        }
        Err(e) => {
            eprintln!("[news audit] {e}");
            1
        }
    }
}

fn report(date: &str, story: Option<usize>) -> Result<String, String> {
    let path = guide_path(date);
    let read = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let md = read(&path)?;
    let audit_path = path.with_extension("audit.json");
    let rows: Vec<Value> = serde_json::from_str(&read(&audit_path)?)
        .map_err(|e| format!("{}: {e}", audit_path.display()))?;
    if let Some(n) = story.filter(|n| !(1..=rows.len()).contains(n)) {
        return Err(format!("--story {n}: {date} has stories 1 to {}", rows.len()));
    }

    let printed = printed_stories(&md);
    let earlier = earlier_stories(date);
    let shown: Vec<usize> = (0..rows.len()).filter(|i| story.is_none_or(|n| n == i + 1)).collect();
    let links = parallel(shown.len(), |k| rows[shown[k]]["url"].as_str().map(link_status));

    let mut o = format!("# {date} AI 新聞核對\n{}\n", path.display());
    for (&i, link) in shown.iter().zip(links) {
        o.push_str(&one_story(i + 1, &rows[i], link, &printed, &earlier));
    }
    if story.is_none() {
        o.push_str(&file_checks(&md, &rows));
        o.push_str(&run_summary(&run_events(&path.display().to_string())));
    }
    Ok(o)
}

/// `(date, story)` for every story printed in the days before `date`.
fn earlier_stories(date: &str) -> Vec<(String, Printed)> {
    let Ok(day) = date.parse::<jiff::civil::Date>() else { return Vec::new() };
    (1..=RECENT_DAYS)
        .filter_map(|d| day.checked_sub(jiff::Span::new().days(d)).ok())
        .filter_map(|d| Some((d.to_string(), std::fs::read_to_string(guide_path(&d.to_string())).ok()?)))
        .flat_map(|(d, md)| printed_stories(&md).into_iter().map(move |p| (d.clone(), p)))
        .collect()
}

fn one_story(n: usize, row: &Value, link: Option<String>, printed: &[Printed], earlier: &[(String, Printed)]) -> String {
    let heading = str_of(row, "heading");
    let sentence = str_of(row, "sentence");
    let place = printed.iter().find(|p| p.text.lines().next().is_some_and(|l| l.contains(&as_printed(heading))));
    let mut o = format!("\n=== {n}. {heading}（{}）===\n", place.map_or("檔裡沒有這個標題", |p| &p.label));

    if row["by_reviewer"] == true {
        o.push_str("重點由審稿的 Claude 補寫\n");
    }
    o.push_str(&format!("重點：{}\n", if sentence.is_empty() { "（沒有，只留連結或題目）" } else { sentence }));
    if place.is_some_and(|p| !p.text.contains(&as_printed(sentence))) {
        o.push_str("⚠️ 檔裡印的重點和審稿檔不同\n");
    }
    match (row["url"].as_str(), link) {
        (Some(url), Some(status)) => o.push_str(&format!("連結：{status} {url}\n")),
        _ => o.push_str("連結：沒有\n"),
    }

    let terms = key_terms(&format!("{heading}\n{sentence}"));
    for (day, p) in earlier {
        let same_link = row["url"].as_str().is_some_and(|u| p.text.contains(&format!("]({u})")));
        let visible = markdown_visible_text(&p.text);
        let theirs = key_terms(&visible);
        let mut shared: Vec<&str> = terms.intersection(&theirs).map(String::as_str).collect();
        shared.sort_unstable();
        if same_link || shared.len() >= SHARED_TERMS {
            o.push_str(&format!("⚠️ 疑似重複：{day} {}「{}」（{}）\n", p.label,
                visible.lines().next().unwrap_or_default(),
                if same_link { "同一個連結".into() } else { format!("都有 {}", shared.join("、")) }));
        }
    }

    for r in row["review"].as_array().into_iter().flatten().filter(|r| r["verdict"] != "OK") {
        let notes: Vec<&str> = r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        o.push_str(&format!("退稿（{}）：{}｜{}\n  原因：{}\n",
            r["verdict"].as_str().unwrap_or("沒回答"), str_of(r, "heading"), str_of(r, "sentence"),
            if notes.is_empty() { "（沒寫）".into() } else { notes.join("；") }));
    }
    if let Some(source) = row["source"].as_str() {
        o.push_str(&format!("--- 原文 ---\n{}\n", source.trim()));
    }
    o
}

/// The episode's own link, and whether the two files still agree.
fn file_checks(md: &str, rows: &[Value]) -> String {
    let mut o = String::from("\n=== 整份 ===\n");
    let urls = |line: &str| -> Vec<String> {
        line.split("](").skip(1).filter_map(|r| r.split(')').next()).map(str::to_string).collect()
    };
    for line in md.lines() {
        for url in urls(line) {
            if line.starts_with("📺") {
                o.push_str(&format!("主看影片：{} {url}\n", opens(&url)));
            } else if !rows.iter().any(|r| r["url"] == url.as_str()) {
                o.push_str(&format!("⚠️ 檔裡有、審稿檔沒有的連結：{url}\n"));
            }
        }
    }
    o
}

fn run_summary(events: &[Value]) -> String {
    let of = |name: &'static str| events.iter().filter(move |e| e["event"] == name);
    let mut o = String::from("\n=== 產生過程 ===\n");
    let Some(end) = of("ai_guide_shadow").next_back() else {
        o.push_str("執行紀錄裡找不到產生這份檔的那一次\n");
        return o;
    };
    o.push_str(&format!("{} 完成，{} 題有 {} 題找到來源，補充 {} 則，{} 秒\n",
        str_of(end, "ts"), end["topics"], end["sourced"], end["supplement"],
        end["elapsed_ms"].as_u64().unwrap_or_default() / 1000));
    for p in end["problems"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        o.push_str(&format!("⚠️ {p}\n"));
    }
    for t in of("guide_topic").filter(|t| t["link"].is_null()) {
        let matched: Vec<&str> = t["matched"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        o.push_str(&format!("沒找到來源：{}\n  查詢：{}\n  配對到：{}\n", str_of(t, "topic"), str_of(t, "query"),
            if matched.is_empty() { "（無）".into() } else { matched.join("；") }));
    }
    for r in of("guide_page_rejected") {
        o.push_str(&format!("講的不是這題：{}\n  {} {}\n", str_of(r, "topic"), str_of(r, "url"), str_of(r, "about")));
    }

    // `fetch: HTTP 403: https://…` counts as `fetch: HTTP 403`.
    let mut unusable: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for u in of("guide_page_unusable") {
        let reason = str_of(u, "reason");
        let reason = reason.split_once(": http").map_or(reason, |(r, _)| r);
        unusable.entry(reason).or_default().push(str_of(u, "title"));
    }
    o.push_str(&format!("不能用的網頁：{} 個\n", unusable.values().map(Vec::len).sum::<usize>()));
    for (reason, titles) in unusable {
        o.push_str(&format!("  {reason}：{} 個\n", titles.len()));
        titles.iter().for_each(|t| o.push_str(&format!("    {t}\n")));
    }
    let again: Vec<&str> = of("guide_asked_again").map(|e| str_of(e, "variant")).collect();
    o.push_str(&format!("重問模型：{} 次{}\n", again.len(),
        if again.is_empty() { String::new() } else { format!("（{}）", again.join("、")) }));
    o
}
