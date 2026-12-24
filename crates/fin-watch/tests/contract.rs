//! Delivery, state and marker contract, with every source stubbed.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use fin_watch::checks::Fetched;
use fin_watch::run::{run, Env, Io};
use inflation_con::analysis::Obs;
use market_fetch::yahoo::PriceQuote;

const TODAY: &str = "2026-12-24";
const BOOK: &str = "overview\taccount ACCOUNT_ID\tcapture 1\t2026-12-20T00:00:00Z\tregime risk-on\n\
position\tshares\tvalue\tweight%\tgoal\tband\n\
EWT\t20.0000\t2000.00\t20.0\t18-22 all\tIN (2026-12-18)\n\
cash\t-\t8000.00\t80.0\t-\t-\n\
TOTAL\t-\t10000.00\t100\t-\t-\n";

struct Home(PathBuf);
impl Home {
    fn new(tag: &str) -> Home {
        let h = std::env::temp_dir().join(format!("fin-watch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        for d in ["fin-watch", "inflation-con"] {
            std::fs::create_dir_all(h.join(".nullclaw/skills").join(d)).unwrap();
        }
        let cfg = include_str!("../../../fin-watch/config.example.json");
        std::fs::write(h.join(".nullclaw/skills/fin-watch/config.json"), cfg).unwrap();
        let stance = r#"{"policy_stance":"restrictive"}"#;
        std::fs::write(h.join(".nullclaw/skills/inflation-con/config.json"), stance).unwrap();
        Home(h)
    }
    fn state(&self) -> PathBuf {
        self.0.join(".nullclaw/skills/fin-watch/state.json")
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// EWT is 30% off its high; everything else is clear.
fn yahoo(_: &str) -> Fetched<PriceQuote> {
    let q = |d: &str, adj| PriceQuote { close: 100.0, adj_close: Some(adj), date: d.into() };
    Ok(vec![q("2026-10-05", 100.0), q("2026-12-22", 70.0)])
}
fn fred(id: &str) -> Fetched<Obs> {
    let day = |d: &str, value| Obs { day: d.into(), value };
    Ok(match id {
        "T10YIE" => vec![day("2026-12-22", 2.1)],
        "DGS10" => vec![day("2026-12-22", 5.0)],
        "DFEDTARU" => vec![day("2026-12-22", 4.25)],
        _ => (1..=11).map(|m| day(&format!("2026-{m:02}-01"), 100.0 + f64::from(m) * 0.1)).collect(),
    })
}

struct Out {
    code: i32,
    out: String,
    err: String,
    sent: Vec<String>,
}

fn go(home: &Home, args: &[&str], sends: bool, fred: &(dyn Fn(&str) -> Fetched<Obs> + Sync), book: Result<&str, &str>, yahoo: &(dyn Fn(&str) -> Fetched<PriceQuote> + Sync)) -> Out {
    let argv: Vec<String> = std::iter::once("fin-watch").chain(args.iter().copied()).map(String::from).collect();
    let env = Env { job_id: Some("job-1".into()), home: home.0.clone() };
    let sent = RefCell::new(vec![]);
    let overview = |_: &Path, _: &str| book.map(String::from).map_err(String::from);
    let send = |_: &str, _: &str, b: &str| {
        sent.borrow_mut().push(b.to_string());
        sends
    };
    let io = Io { yahoo, fred, overview: &overview, send: &send };
    let (mut o, mut e) = (vec![], vec![]);
    let code = run(&argv, &env, &io, TODAY, &mut o, &mut e);
    Out { code, out: String::from_utf8(o).unwrap(), err: String::from_utf8(e).unwrap(), sent: sent.into_inner() }
}
const ALERT: [&str; 4] = ["--mode", "alert", "--deliver-to", "1"];
const WEEKLY: [&str; 4] = ["--mode", "weekly", "--deliver-to", "1"];

#[test]
fn an_alert_is_sent_once_across_runs() {
    let h = Home::new("once");
    let a = go(&h, &ALERT, true, &fred, Ok(BOOK), &yahoo);
    assert_eq!((a.code, a.sent.len()), (0, 1), "{}", a.err);
    assert!(a.sent[0].contains("EWT 含息回檔 -30.0%"));
    assert!(!a.sent[0].contains("10 年期殖利率"), "only what fired");
    let b = go(&h, &ALERT, true, &fred, Ok(BOOK), &yahoo);
    assert!(b.sent.is_empty());
    assert!(b.out.contains("no-op") && b.out.contains("[skill-status:ok]\n[trace:job-1]"), "{}", b.out);
}

#[test]
fn the_weekly_digest_carries_the_inflation_and_fed_figures() {
    let h = Home::new("pace");
    let funds = |id: &str| match id {
        "FEDFUNDS" => Ok((5..=11).map(|m| Obs {
            day: format!("2026-{m:02}-01"),
            value: if m == 5 { 3.63 } else { 4.89 },
        }).collect()),
        // Flat, then +1% in the last month: x4 a year over three, x2 over six.
        "PCEPILFE" => Ok((1..=11).map(|m| Obs {
            day: format!("2026-{m:02}-01"),
            value: if m == 11 { 101.0 } else { 100.0 },
        }).collect()),
        _ => fred(id),
    };
    let w = go(&h, &WEEKLY, true, &funds, Ok(BOOK), &yahoo);
    let text = &w.sent[0];
    assert!(text.contains("核心 PCE 年化 3 個月 +4.06%、6 個月 +2.01%｜2026-11"), "{text}");
    assert!(text.contains("核心 CPI 年化 3 個月 +1.20%、6 個月 +1.20%｜2026-11"), "{text}");
    assert!(text.contains("FEDFUNDS 六個月變化 +126bp（參考線 +100bp；2026-05 3.63% → 2026-11 4.89%）"), "{text}");
    // Figures only, and only in the digest.
    assert!(text.contains("【參考】") && text.split("【參考】").nth(1).unwrap().contains("FEDFUNDS"), "{text}");
    let a = go(&h, &ALERT, true, &funds, Ok(BOOK), &yahoo);
    assert!(!a.sent[0].contains("FEDFUNDS") && !a.sent[0].contains("年化"), "{}", a.sent[0]);

    let down = |id: &str| if id == "FEDFUNDS" { Err("down".into()) } else { fred(id) };
    let w = go(&h, &WEEKLY, true, &down, Ok(BOOK), &yahoo);
    assert!(w.sent[0].contains("FEDFUNDS：down") && w.out.contains("[skill-status:degraded]"), "{}", w.sent[0]);
}

#[test]
fn a_failed_send_is_announced_again_next_time() {
    let h = Home::new("resend");
    let a = go(&h, &ALERT, false, &fred, Ok(BOOK), &yahoo);
    assert_eq!(a.code, 1);
    assert!(a.out.contains("-30.0%") && a.out.contains("[skill-status:failed]"));
    assert!(!h.state().exists());
    assert_eq!(go(&h, &ALERT, true, &fred, Ok(BOOK), &yahoo).sent.len(), 1);
}

#[test]
fn a_look_without_deliver_to_records_nothing() {
    let h = Home::new("look");
    let a = go(&h, &["--mode", "alert"], true, &fred, Ok(BOOK), &yahoo);
    assert!(a.out.contains("-30.0%") && a.sent.is_empty());
    assert!(!h.state().exists());
}

#[test]
fn weekly_lists_what_is_missing_and_reports_degraded() {
    let h = Home::new("weekly");
    let a = go(&h, &WEEKLY, true, &fred, Ok(BOOK), &yahoo);
    assert!(a.out.contains("[skill-status:ok]"), "{} {}", a.out, a.err);
    assert!(a.sent[0].contains("觸發中 1 項") && !a.sent[0].contains("資料缺漏"));
    assert!(!a.sent[0].contains("8000") && !a.sent[0].contains("ACCOUNT_ID"), "no amounts, no account");
    let part = |id: &str| if id == "DGS10" { Err("down".into()) } else { fred(id) };
    let b = go(&h, &WEEKLY, true, &part, Err("no cli"), &yahoo);
    assert!(b.out.contains("[skill-status:degraded]"));
    assert!(b.sent[0].contains("10 年期殖利率：down") && b.sent[0].contains("持股比重：no cli"));
}

#[test]
fn no_trigger_is_not_claimed_over_missing_data() {
    let h = Home::new("claim");
    let flat = |_: &str| -> Fetched<PriceQuote> {
        Ok(vec![PriceQuote { close: 100.0, adj_close: Some(100.0), date: "2026-12-22".into() }])
    };
    assert!(go(&h, &WEEKLY, true, &fred, Ok(BOOK), &flat).sent[0].contains("本週無觸發"));
    let b = go(&h, &WEEKLY, true, &fred, Err("no cli"), &flat);
    assert!(!b.sent[0].contains("本週無觸發"), "{}", b.sent[0]);
}

#[test]
fn nothing_measured_sends_nothing() {
    let h = Home::new("dark");
    let a = go(&h, &WEEKLY, true, &|_| Err("x".into()), Err("x"), &|_| Err("x".into()));
    assert_eq!(a.code, 1);
    assert!(a.sent.is_empty() && a.out.contains("[skill-status:failed]"));
}

#[test]
fn a_corrupt_state_or_absent_config_stops_the_run() {
    let h = Home::new("corrupt");
    std::fs::write(h.state(), "{").unwrap();
    let a = go(&h, &ALERT, true, &fred, Ok(BOOK), &yahoo);
    assert!(a.code == 1 && a.sent.is_empty());
    std::fs::remove_file(h.0.join(".nullclaw/skills/fin-watch/config.json")).unwrap();
    assert_eq!(go(&h, &WEEKLY, true, &fred, Ok(BOOK), &yahoo).code, 1);
}

#[test]
fn bad_arguments_exit_two() {
    let h = Home::new("args");
    for args in [&["--nosuchflag"][..], &[], &["--mode", "daily"], &["--mode", "alert", "--deliver-to"]] {
        assert_eq!(go(&h, args, true, &fred, Ok(BOOK), &yahoo).code, 2, "{args:?}");
    }
}
