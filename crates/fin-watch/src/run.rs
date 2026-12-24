//! Argument parsing, gathering, and the delivery/marker contract.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use inflation_con::analysis::Obs;
use market_fetch::yahoo::PriceQuote;

use crate::alert;
use crate::checks::{self, Check, Fetched};
use crate::config::{expand_home, Config};
use crate::{overview, render};

pub struct Env {
    pub job_id: Option<String>,
    pub home: PathBuf,
}

/// Everything that touches the outside world.
pub struct Io<'a> {
    pub yahoo: &'a (dyn Fn(&str) -> Fetched<PriceQuote> + Sync),
    pub fred: &'a (dyn Fn(&str) -> Fetched<Obs> + Sync),
    /// (program, account) -> stdout of `overview`.
    pub overview: &'a (dyn Fn(&Path, &str) -> Result<String, String> + Sync),
    /// (chat, account, body) -> sent.
    pub send: &'a dyn Fn(&str, &str, &str) -> bool,
}

#[derive(Debug, PartialEq)]
struct Args {
    mode: String,
    config: Option<String>,
    deliver_to: Option<String>,
    account: String,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args { mode: String::new(), config: None, deliver_to: None, account: "main".into() };
    let mut it = argv.iter().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))
                .cloned()
                .ok_or_else(|| format!("fin-watch: error: argument {flag}: expected one argument"))
        };
        match flag.as_str() {
            "--mode" => a.mode = value()?,
            "--config" => a.config = Some(value()?),
            "--deliver-to" => a.deliver_to = Some(value()?),
            "--account" => a.account = value()?,
            other => return Err(format!("fin-watch: error: unrecognized arguments: {other}")),
        }
    }
    if !["weekly", "alert"].contains(&a.mode.as_str()) {
        return Err("fin-watch: error: argument --mode: choose from 'weekly', 'alert'".into());
    }
    Ok(a)
}

pub const FRED_SERIES: [&str; 9] = [
    "PCEPILFE", "CPILFESL", "CPIAUCSL", "CPIENGSL", "CUSR0000SASLE", "T10YIE", "DGS10", "DFEDTARU",
    "FEDFUNDS",
];

struct Report {
    checks: Vec<Check>,
    context: Vec<String>,
    /// Checklist items that could not be measured.
    missing: Vec<String>,
    /// Background lines that could not be measured.
    missing_context: Vec<String>,
}

fn stance(path: &Path) -> Result<String, String> {
    // load_config defaults on a missing file and panics on a bad one; here
    // either must surface as a missing item instead.
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str::<serde_json::Value>(&text).map_err(|e| e.to_string())?;
    Ok(inflation_con::config::load_config(path).policy_stance)
}

fn gather(cfg: &Config, env: &Env, io: &Io, today: &str) -> Report {
    let cli = expand_home(&cfg.finance_cli, &env.home);
    let book = (io.overview)(&cli, &cfg.account).and_then(|t| overview::parse(&t, &cfg.account));

    let context = cfg.context();
    let mut symbols: Vec<String> = vec![cfg.drawdown_symbol.clone(), cfg.oil_symbol.clone()];
    symbols.extend(context.iter().map(|c| c.1.clone()));
    if let Ok(b) = &book {
        symbols.extend(b.positions.iter().map(|p| p.ticker.clone()));
    }
    symbols.sort();
    symbols.dedup();

    let (quotes, fred) = std::thread::scope(|s| {
        let q: Vec<_> = symbols.iter().map(|k| (k.clone(), s.spawn(|| (io.yahoo)(k)))).collect();
        let f: Vec<_> = FRED_SERIES.iter().map(|k| (*k, s.spawn(|| (io.fred)(k)))).collect();
        let died = |_| Err("抓取中斷".to_string());
        (
            q.into_iter().map(|(k, h)| (k, h.join().unwrap_or_else(died))).collect::<HashMap<_, _>>(),
            f.into_iter()
                .map(|(k, h)| (k, h.join().unwrap_or_else(|_| Err("抓取中斷".into()))))
                .collect::<HashMap<_, _>>(),
        )
    });
    let quote = |k: &str| quotes.get(k).cloned().unwrap_or_else(|| Err("沒有抓取".into()));
    let age = cfg.daily_max_age_days;

    let mut r = Report { checks: vec![], context: vec![], missing: vec![], missing_context: vec![] };
    match book.as_ref().map_err(Clone::clone).and_then(|b| checks::slots(b, &quote, today, age)) {
        Ok(c) => r.checks.extend(c),
        Err(e) => r.missing.push(format!("持股比重：{e}")),
    }
    let singles = [
        (
            format!("{} 回檔", cfg.drawdown_symbol),
            checks::drawdown_check(&quotes[&cfg.drawdown_symbol], cfg, today),
        ),
        ("10 年損益平衡通膨率".into(), checks::breakeven(&fred["T10YIE"], cfg, today)),
        ("10 年期殖利率".into(), checks::nominal(&fred["DGS10"], cfg, today)),
        (
            "inflation-con".into(),
            stance(&expand_home(&cfg.inflation_config, &env.home)).and_then(|st| {
                checks::inflation(&fred["PCEPILFE"], &fred["CPILFESL"], &fred["T10YIE"], &st)
            }),
        ),
        ("油價傳導到核心".into(), checks::oil_to_core(&fred["CPILFESL"], &fred["CPIENGSL"])),
    ];
    for (name, c) in singles {
        match c {
            Ok(c) => r.checks.push(c),
            Err(e) => r.missing.push(format!("{name}：{e}")),
        }
    }

    let mut ctx = |name: &str, v: Result<String, String>| match v {
        Ok(t) => r.context.push(t),
        Err(e) => r.missing_context.push(format!("{name}：{e}")),
    };
    if let Ok(b) = &book {
        ctx("持股", Ok(format!("比重用最新股價計算，股數與現金來自 {} 的持股紀錄", b.captured)));
    }
    ctx("核心 PCE 年化", checks::pace("核心 PCE", &fred["PCEPILFE"]));
    ctx("核心 CPI 年化", checks::pace("核心 CPI", &fred["CPILFESL"]));
    ctx("FEDFUNDS", checks::fed_funds(&fred["FEDFUNDS"]));
    for (label, sym) in &context {
        let rows = quote(sym);
        ctx(label, checks::last_quote(&rows, today, age).and_then(|q| {
            let (dd, _) = checks::drawdown(rows.as_deref().map_err(Clone::clone)?)?;
            Ok(format!("{label} 距一年高點 {dd:.1}%｜{}", q.date))
        }));
    }
    let oil = quote(&cfg.oil_symbol);
    ctx("油價", checks::last_quote(&oil, today, age).map(|q| {
        format!("{} {:.2} 美元｜{}", cfg.oil_symbol, q.close, q.date)
    }));
    for (label, id) in [("整體 CPI", "CPIAUCSL"), ("服務（不含能源）CPI", "CUSR0000SASLE")] {
        ctx(label, fred[id].as_ref().map_err(Clone::clone).and_then(|rows| {
            match checks::mom(rows).last() {
                Some((m, Some(v))) => Ok(format!("{label} 月增 {v:+.1}%｜{m}")),
                _ => Err("最新月份無法計算月增".into()),
            }
        }));
    }
    ctx("Fed 目標上限", fred["DFEDTARU"].as_ref().map_err(Clone::clone).and_then(|rows| {
        let o = rows.last().ok_or("沒有資料")?;
        Ok(format!("Fed 目標區間上限 {:.2}%｜{}", o.value, o.day))
    }));
    r
}

fn markers(status: &str, env: &Env, out: &mut dyn Write) {
    if let Some(id) = &env.job_id {
        let _ = writeln!(out, "[skill-status:{status}]\n[trace:{id}]");
        let _ = out.flush();
    }
}

/// `today` is the Taipei calendar date. Returns the exit code.
pub fn run(
    argv: &[String],
    env: &Env,
    io: &Io,
    today: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let args = match parse_args(argv) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return 2;
        }
    };
    match body(&args, env, io, today, out, err) {
        Ok(status) => {
            markers(status, env, out);
            0
        }
        Err(e) => {
            let _ = writeln!(err, "FIN-WATCH failed: {e}");
            markers("failed", env, out);
            1
        }
    }
}

fn body(
    args: &Args,
    env: &Env,
    io: &Io,
    today: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<&'static str, String> {
    let dir = env.home.join(".nullclaw/skills/fin-watch");
    let cfg = Config::load(&match &args.config {
        Some(p) => expand_home(p, &env.home),
        None => dir.join("config.json"),
    })?;
    let state_path = dir.join("state.json");
    // Read before any fetch: a corrupt file must fail even on a quiet day.
    let state = if args.mode == "alert" { alert::load(&state_path)? } else { Default::default() };

    let r = gather(&cfg, env, io, today);
    for m in r.missing.iter().chain(&r.missing_context) {
        let _ = writeln!(err, "missing: {m}");
    }
    // Decided before delivery: with nothing measured there is nothing to send.
    if r.checks.is_empty() {
        return Err("no checklist item could be measured".into());
    }

    if args.mode == "weekly" {
        let missing: Vec<String> = r.missing.iter().chain(&r.missing_context).cloned().collect();
        let text = render::weekly(today, &r.checks, &r.context, &missing);
        emit(args, io, &text, out)?;
        return Ok(if missing.is_empty() { "ok" } else { "degraded" });
    }

    let (fire, next) = alert::step(&state, &r.checks, cfg.rearm_clear_observations);
    if fire.is_empty() {
        let _ = writeln!(out, "fin-watch no-op: 沒有新的觸發（{today}）");
    } else {
        emit(args, io, &render::alert(today, &fire), out)?;
    }
    // A run without --deliver-to is a look, not an announcement.
    if args.deliver_to.is_some() {
        alert::save(&state_path, &next)?;
    }
    Ok(if r.missing.is_empty() { "ok" } else { "degraded" })
}

fn emit(args: &Args, io: &Io, text: &str, out: &mut dyn Write) -> Result<(), String> {
    if let Some(chat) = &args.deliver_to {
        if (io.send)(chat, &args.account, text) {
            return Ok(());
        }
        let _ = writeln!(out, "{text}"); // keep the data in the cron capture
        return Err("telegram send failed".into());
    }
    let _ = writeln!(out, "{text}");
    Ok(())
}
