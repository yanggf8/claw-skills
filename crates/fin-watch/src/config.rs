//! Config. Every key is required: a threshold nobody set must stop the run,
//! not fall back to a number the reader never agreed to.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub finance_cli: String,
    pub account: String,
    pub inflation_config: String,
    pub breakeven_above_pct: f64,
    pub nominal_10y_below_pct: f64,
    pub drawdown_symbol: String,
    pub drawdown_pct: f64,
    /// Display label -> Yahoo symbol, in display order.
    pub context_symbols: Map<String, Value>,
    pub oil_symbol: String,
    pub daily_max_age_days: i64,
    pub rearm_clear_observations: u32,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let cfg: Config = serde_json::from_str(text).map_err(|e| format!("config: {e}"))?;
        if cfg.drawdown_pct <= 0.0 || cfg.rearm_clear_observations == 0 {
            return Err("config: drawdown_pct and rearm_clear_observations must be > 0".into());
        }
        if let Some((k, _)) = cfg.context_symbols.iter().find(|(_, v)| !v.is_string()) {
            return Err(format!("config: context_symbols.{k} must be a string"));
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("config {}: {e}", path.display()))?;
        Config::parse(&text)
    }

    pub fn context(&self) -> Vec<(String, String)> {
        self.context_symbols
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect()
    }
}

pub fn expand_home(raw: &str, home: &Path) -> PathBuf {
    match raw.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(raw),
    }
}
