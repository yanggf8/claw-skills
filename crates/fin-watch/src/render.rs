//! Plain-text messages. No amounts of money, and no action wording.

use crate::checks::Check;

const FOOTER: &str = "只列事實，不是買賣建議。";

fn line(c: &Check) -> String {
    let mark = if c.level > 0 { "⚠️" } else { "・" };
    format!("{mark} {}｜{}", c.text, c.date)
}

pub fn weekly(today: &str, checks: &[Check], context: &[String], missing: &[String]) -> String {
    let (hit, clear): (Vec<&Check>, Vec<&Check>) = checks.iter().partition(|c| c.level > 0);
    let mut s = format!("📋 財務週報 {today}\n");
    s.push_str(&match (hit.len(), missing.is_empty()) {
        (0, true) => "本週無觸發".to_string(),
        (0, false) => "已取得的項目無觸發，但有資料缺漏".to_string(),
        (n, _) => format!("觸發中 {n} 項"),
    });
    let mut section = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            s.push_str(&format!("\n\n{title}\n{}", lines.join("\n")));
        }
    };
    section("【觸發中】", hit.into_iter().map(line).collect());
    section("【未觸發】", clear.into_iter().map(line).collect());
    section("【參考】", context.iter().map(|c| format!("・ {c}")).collect());
    section("【資料缺漏】", missing.iter().map(|m| format!("・ {m}")).collect());
    s.push_str(&format!("\n\n{FOOTER}"));
    s
}

pub fn alert(today: &str, fire: &[Check]) -> String {
    let lines: Vec<String> = fire.iter().map(line).collect();
    format!("🔔 財務門檻觸發 {today}\n{}\n\n{FOOTER}", lines.join("\n"))
}
