//! fin-watch binary: live sources around `fin_watch::run::run`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use claw_core::delivery::{deliver, DeliverOptions, DeliveryOutcome};
use fin_watch::checks::Fetched;
use fin_watch::run::{run, Env, Io};
use inflation_con::analysis::Obs;
use market_fetch::yahoo::{chart_url, parse_yahoo_chart, PriceQuote};

const YAHOO_CHART_BASE: &str = "https://query1.finance.yahoo.com/v8/finance/chart";
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const OVERVIEW_TIMEOUT: Duration = Duration::from_secs(45);

/// One retry: every source fails transiently now and then. finance-cli did on
/// 2026-12-24, between runs that all succeeded.
fn twice<T>(f: impl Fn() -> Result<T, String>) -> Result<T, String> {
    f().or_else(|_| {
        std::thread::sleep(Duration::from_secs(3));
        f()
    })
}

fn yahoo(symbol: &str) -> Fetched<PriceQuote> {
    twice(|| {
        let body = claw_core::http::agent(HTTP_TIMEOUT)
            .get(&chart_url(YAHOO_CHART_BASE, symbol, "1y"))
            .set("User-Agent", "nullclaw/1.0")
            .set("Accept", "application/json")
            .call()
            .map_err(|e| e.to_string())?
            .into_string()
            .map_err(|e| e.to_string())?;
        parse_yahoo_chart(&body).map_err(|e| e.to_string())
    })
}

fn fred(series: &str) -> Fetched<Obs> {
    twice(|| inflation_con::fetch::live_fetch(series).map_err(|e| e.to_string()))
}

fn overview(program: &Path, account: &str) -> Result<String, String> {
    twice(|| overview_once(program, account))
}

fn overview_once(program: &Path, account: &str) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(["overview", "--account", account])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit()) // the reason lands in the cron capture
        .spawn()
        .map_err(|e| format!("finance-cli: {e}"))?;
    let mut pipe = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        pipe.read_to_string(&mut s).map(|_| s)
    });
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break st;
        }
        if start.elapsed() > OVERVIEW_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("finance-cli 逾時".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if !status.success() {
        return Err(format!("finance-cli 失敗（{status}）"));
    }
    reader
        .join()
        .map_err(|_| "finance-cli 輸出讀取中斷".to_string())?
        .map_err(|e| e.to_string())
}

fn send(chat: &str, account: &str, body: &str) -> bool {
    let opts = DeliverOptions { account: account.into(), parse_mode: None, ..Default::default() };
    // The body copy deliver() prints on failure is dropped; run() prints it.
    deliver(Some(chat), body, &opts, &mut std::io::sink(), &mut std::io::stderr())
        == DeliveryOutcome::Sent
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let env = Env {
        job_id: std::env::var("NULLCLAW_JOB_ID").ok().filter(|v| !v.is_empty()),
        home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")),
    };
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::fixed(jiff::tz::offset(8)))
        .date()
        .to_string();
    let io = Io { yahoo: &yahoo, fred: &fred, overview: &overview, send: &send };
    let mut out = std::io::stdout();
    let code = run(&argv, &env, &io, &today, &mut out, &mut std::io::stderr());
    let _ = out.flush();
    std::process::exit(code);
}
