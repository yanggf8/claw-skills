//! Pure evaluation: fetched data in, checks and context lines out.

use inflation_con::analysis::{annualized, classify, Obs, Series, Status};
use inflation_con::braking::{rule_math, RULE_BP};
use inflation_con::render::fmt_pct;
use market_fetch::yahoo::PriceQuote;

use crate::config::Config;
use crate::overview::Book;

/// One checklist item that was successfully measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub key: String,
    /// 0 = clear. Higher = more severe; a rise in level alerts again.
    pub level: u8,
    /// Date of the newest observation behind the reading.
    pub date: String,
    pub text: String,
}

/// What a source returned: rows, or why there are none.
pub type Fetched<T> = Result<Vec<T>, String>;

pub fn days_between(a: &str, b: &str) -> Result<i64, String> {
    let p = |s: &str| s.parse::<jiff::civil::Date>().map_err(|e| format!("date {s}: {e}"));
    Ok(i64::from((p(b)? - p(a)?).get_days()))
}

fn fresh(date: &str, today: &str, max_age: i64) -> Result<(), String> {
    let age = days_between(date, today)?;
    if age > max_age {
        return Err(format!("最新資料停在 {date}"));
    }
    Ok(())
}

pub fn last_quote<'a>(
    q: &'a Fetched<PriceQuote>,
    today: &str,
    max_age: i64,
) -> Result<&'a PriceQuote, String> {
    let last = q.as_ref().map_err(Clone::clone)?.last().ok_or("沒有價格")?;
    fresh(&last.date, today, max_age)?;
    Ok(last)
}

fn last_obs<'a>(rows: &'a Fetched<Obs>, today: &str, max_age: i64) -> Result<&'a Obs, String> {
    let last = rows.as_ref().map_err(Clone::clone)?.last().ok_or("沒有資料")?;
    fresh(&last.day, today, max_age)?;
    Ok(last)
}

/// The one decimal the message prints. Thresholds are judged on it, so a line
/// can never read "-20.0%, threshold -20%" and claim it is clear.
fn shown(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Weights at current prices. One missing price voids them all: the total is
/// the denominator of every slot, so a partial total is wrong everywhere.
pub fn slots(
    book: &Book,
    quotes: &dyn Fn(&str) -> Fetched<PriceQuote>,
    today: &str,
    max_age: i64,
) -> Result<Vec<Check>, String> {
    let mut valued = Vec::new();
    let mut total = book.cash;
    for p in &book.positions {
        let rows = quotes(&p.ticker);
        let q = last_quote(&rows, today, max_age).map_err(|e| format!("{} {e}", p.ticker))?;
        total += p.shares * q.close;
        valued.push((p, p.shares * q.close, q.date.clone()));
    }
    if total <= 0.0 {
        return Err("帳戶總值不是正數".into());
    }
    Ok(valued
        .into_iter()
        .filter_map(|(p, value, date)| {
            let (lo, hi) = p.band?;
            let w = shown(value / total * 100.0);
            Some(Check {
                key: format!("slot:{}", p.ticker),
                level: u8::from(w < lo || w > hi),
                text: format!("{} 比重 {w:.1}%（範圍 {lo:.0}～{hi:.0}%）", p.ticker),
                date,
            })
        })
        .collect())
}

/// Percent below the highest dividend-adjusted close in the fetched window.
/// Plain closes would count a distribution as a loss.
pub fn drawdown(rows: &[PriceQuote]) -> Result<(f64, String), String> {
    let last = rows.last().ok_or("沒有價格")?;
    let now = last.adj_close.ok_or("最新一日沒有含息價格")?;
    let (peak, day) = rows
        .iter()
        .filter_map(|r| r.adj_close.map(|a| (a, &r.date)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .ok_or("沒有含息價格")?;
    Ok(((now / peak - 1.0) * 100.0, day.clone()))
}

pub fn drawdown_check(
    rows: &Fetched<PriceQuote>,
    cfg: &Config,
    today: &str,
) -> Result<Check, String> {
    let last = last_quote(rows, today, cfg.daily_max_age_days)?;
    let (dd, peak_day) = drawdown(rows.as_ref().map_err(Clone::clone)?)?;
    Ok(Check {
        key: format!("drawdown:{}", cfg.drawdown_symbol),
        level: u8::from(shown(-dd) >= cfg.drawdown_pct),
        date: last.date.clone(),
        text: format!(
            "{} 含息回檔 {dd:.1}%（門檻 -{}%，一年高點 {peak_day}）",
            cfg.drawdown_symbol, cfg.drawdown_pct
        ),
    })
}

pub fn breakeven(rows: &Fetched<Obs>, cfg: &Config, today: &str) -> Result<Check, String> {
    let o = last_obs(rows, today, cfg.daily_max_age_days)?;
    Ok(Check {
        key: "breakeven_10y".into(),
        level: u8::from(o.value > cfg.breakeven_above_pct),
        date: o.day.clone(),
        text: format!(
            "10 年損益平衡通膨率 {:.2}%（門檻 高於 {}%）",
            o.value, cfg.breakeven_above_pct
        ),
    })
}

pub fn nominal(rows: &Fetched<Obs>, cfg: &Config, today: &str) -> Result<Check, String> {
    let o = last_obs(rows, today, cfg.daily_max_age_days)?;
    Ok(Check {
        key: "nominal_10y".into(),
        level: u8::from(o.value < cfg.nominal_10y_below_pct),
        date: o.day.clone(),
        text: format!(
            "10 年期殖利率 {:.2}%（門檻 低於 {}%）",
            o.value, cfg.nominal_10y_below_pct
        ),
    })
}

/// inflation-con's own classifier, so the two can never disagree on a rule.
pub fn inflation(
    pce: &Fetched<Obs>,
    cpi: &Fetched<Obs>,
    be: &Fetched<Obs>,
    stance: &str,
) -> Result<Check, String> {
    let series = Series {
        core_pce: pce.clone()?,
        core_cpi: cpi.clone()?,
        breakeven_10y: be.clone()?,
    };
    let (status, d) = classify(&series, stance);
    let (level, name) = match status {
        Status::Ok => (0, "OK"),
        Status::Watch => (0, "WATCH"),
        Status::Yellow => (1, "YELLOW"),
        Status::Red => (2, "RED"),
        Status::InsufficientData => return Err("資料不足，無法分級".into()),
    };
    Ok(Check {
        key: "inflation_con".into(),
        level,
        text: format!("inflation-con {name}（門檻 YELLOW／RED）"),
        date: d.core_pce_day,
    })
}

/// The figures behind the inflation-con level, by that crate's own arithmetic.
/// Rounded only here; `classify` judges the unrounded values.
pub fn pace(name: &str, rows: &Fetched<Obs>) -> Result<String, String> {
    let rows = rows.as_ref().map_err(Clone::clone)?;
    let (Some(m3), Some(m6), Some(last)) = (annualized(rows, 3), annualized(rows, 6), rows.last()) else {
        return Err("月數不足".into());
    };
    Ok(format!(
        "{name} 年化 3 個月 {}、6 個月 {}｜{}",
        fmt_pct(Some(m3)), fmt_pct(Some(m6)), last.day.get(..7).unwrap_or(&last.day)
    ))
}

/// FEDFUNDS now against six months earlier, beside the reference line. The
/// reader compares the two; no verdict is printed.
pub fn fed_funds(rows: &Fetched<Obs>) -> Result<String, String> {
    let r = rule_math(rows.as_ref().map_err(Clone::clone)?).ok_or("月數不足")?;
    Ok(format!(
        "FEDFUNDS 六個月變化 {:+}bp（參考線 +{RULE_BP}bp；{} {:.2}% → {} {:.2}%）｜{}",
        r.rise_bp, r.earlier_month, r.earlier, r.latest_month, r.latest, r.latest_month
    ))
}

/// Month-over-month %, only between adjacent months. 2025-10 was never
/// collected, and a two-month change must not be read as one month's.
pub fn mom(rows: &[Obs]) -> Vec<(String, Option<f64>)> {
    let idx = |d: &str| -> Option<i32> {
        Some(d.get(0..4)?.parse::<i32>().ok()? * 12 + d.get(5..7)?.parse::<i32>().ok()?)
    };
    rows.windows(2)
        .map(|w| {
            let adjacent = matches!((idx(&w[0].day), idx(&w[1].day)), (Some(a), Some(b)) if b == a + 1);
            let v = adjacent.then(|| (w[1].value / w[0].value - 1.0) * 100.0);
            (w[1].day.chars().take(7).collect(), v)
        })
        .collect()
}

fn tenth(v: f64) -> i64 {
    (v * 10.0).round() as i64
}

/// Oil passing through to core: core m/m rose two prints running, at the one
/// decimal BLS publishes, while energy CPI is higher than six months earlier.
/// This says the pattern is present, not that oil caused it.
pub fn oil_to_core(core: &Fetched<Obs>, energy: &Fetched<Obs>) -> Result<Check, String> {
    let core = mom(core.as_ref().map_err(Clone::clone)?);
    let [a, b, c] = core.last_chunk::<3>().ok_or("核心 CPI 月數不足")?;
    let (Some(x), Some(y), Some(z)) = (a.1, b.1, c.1) else {
        return Err("核心 CPI 月份不連續".into());
    };
    let energy = energy.as_ref().map_err(Clone::clone)?;
    let [e0, .., e1] = energy.last_chunk::<7>().ok_or("能源 CPI 月數不足")?;
    if e1.day.get(0..7) != Some(c.0.as_str()) {
        return Err("能源與核心 CPI 月份不一致".into());
    }
    let e = (e1.value / e0.value - 1.0) * 100.0;
    let rising = tenth(x) < tenth(y) && tenth(y) < tenth(z);
    Ok(Check {
        key: "oil_to_core".into(),
        level: u8::from(rising && e > 0.0),
        text: format!(
            "核心 CPI 月增 {x:+.1}% → {y:+.1}% → {z:+.1}%，能源 CPI 較 {} {e:+.1}%（門檻 核心連兩月升高且能源上漲）",
            &e0.day[..7]
        ),
        date: e1.day.clone(),
    })
}
