//! Parse `finance-cli overview --account X` (tab-separated).
//!
//! Only share counts, cash and the goal bands are taken from it. Its own
//! weights use whatever price was last cached, so the caller re-prices.

#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub ticker: String,
    pub shares: f64,
    /// `None` when the book holds it without a documented goal band.
    pub band: Option<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub captured: String,
    pub positions: Vec<Position>,
    pub cash: f64,
}

fn parse_band(raw: &str) -> Option<(f64, f64)> {
    let (lo, hi) = raw.split_whitespace().next()?.split_once('-')?;
    Some((lo.parse().ok()?, hi.parse().ok()?))
}

pub fn parse(text: &str, account: &str) -> Result<Book, String> {
    let mut captured: Option<String> = None;
    let mut positions = Vec::new();
    let mut cash = None;
    let mut in_rows = false;
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f[0] == "overview" {
            if captured.is_some() {
                break; // a second account's book
            }
            if f.get(1) != Some(&format!("account {account}").as_str()) {
                return Err(format!("overview is not for account '{account}'"));
            }
            let ts = f.get(3).ok_or("overview header has no capture time")?;
            captured = Some(ts.chars().take(10).collect());
        } else if f[0] == "position" {
            in_rows = true;
        } else if f[0] == "TOTAL" {
            break;
        } else if in_rows && f[0] == "cash" {
            let raw = f.get(2).ok_or("cash row has no value")?;
            cash = Some(raw.parse::<f64>().map_err(|e| format!("cash: {e}"))?);
        } else if in_rows {
            if f.len() < 5 {
                return Err("overview position row is too short".into());
            }
            positions.push(Position {
                ticker: f[0].to_string(),
                shares: f[1].parse().map_err(|e| format!("{} shares: {e}", f[0]))?,
                band: parse_band(f[4]),
            });
        }
    }
    let captured = captured.ok_or("overview printed no book")?;
    if !positions.iter().any(|p| p.band.is_some()) {
        return Err("overview has no position with a goal band".into());
    }
    Ok(Book {
        captured,
        positions,
        cash: cash.ok_or("overview has no cash row")?,
    })
}
