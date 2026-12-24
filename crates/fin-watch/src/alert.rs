//! One message per episode.
//!
//! An episode opens when a check's level rises above the recorded one. It
//! closes only after N distinct observation dates below that level, so a
//! reading hovering on its threshold does not message every day.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::checks::Check;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Episode {
    pub level: u8,
    pub clear_count: u32,
    pub last_clear_date: String,
}

pub type State = BTreeMap<String, Episode>;

/// Returns the checks to announce and the state to store once they are sent.
/// A check that could not be measured is absent from `checks` and keeps its
/// episode untouched: no data is not "cleared".
pub fn step(state: &State, checks: &[Check], rearm: u32) -> (Vec<Check>, State) {
    let mut next = state.clone();
    let mut fire = Vec::new();
    for c in checks {
        let e = next.entry(c.key.clone()).or_default();
        if c.level > e.level {
            fire.push(c.clone());
            *e = Episode { level: c.level, ..Default::default() };
        } else if c.level == e.level {
            e.clear_count = 0;
            e.last_clear_date.clear();
        } else if c.date != e.last_clear_date {
            e.clear_count += 1;
            e.last_clear_date = c.date.clone();
            if e.clear_count >= rearm {
                *e = Episode { level: c.level, ..Default::default() };
            }
        }
    }
    (fire, next)
}

/// Absent file = nothing announced yet. A corrupt one is an error: treating
/// it as empty would re-announce every open episode.
pub fn load(path: &Path) -> Result<State, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("state {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::new()),
        Err(e) => Err(format!("state {}: {e}", path.display())),
    }
}

pub fn save(path: &Path, state: &State) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("state {}: {e}", path.display()))
}
