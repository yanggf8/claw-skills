//! What the operator configures: who reviews the draft before it is published.
//!
//! Read from nullclaw's config (`$CLAW_CONFIG`, default
//! `~/.nullclaw/config.json`) under `skills.liko_finance_weekly`. The two keys
//! are named as mindfulness-spirit names its reviewer:
//!
//! ```json
//! { "skills": { "liko_finance_weekly": {
//!     "checklist_provider": "anthropic", "checklist_model": "claude-…" } } }
//! ```
//!
//! Both unset means no reviewer: the skill behaves exactly as it did before
//! the review step existed.

use std::path::Path;

/// A `--provider` / `--model` pair handed to `nullclaw agent`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
}

const SECTION: &str = "liko_finance_weekly";

/// `v` as an object. Absent or null reads as unset; present but not an object
/// is a typo (`"skills": []`, a section written as a string), and reading
/// through it as "no reviewer" would publish unreviewed in silence.
fn object<'a>(
    v: Option<&'a serde_json::Value>,
    path: &str,
) -> Result<Option<&'a serde_json::Value>, String> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(o @ serde_json::Value::Object(_)) => Ok(Some(o)),
        Some(other) => Err(format!(
            "{path} must be an object in the nullclaw config, not {other}"
        )),
    }
}

/// The configured reviewer, if any, from a parsed config.
pub fn reviewer_from(config: &serde_json::Value) -> Result<Option<ModelChoice>, String> {
    let skills = object(config.get("skills"), "skills")?;
    let raw = object(
        skills.and_then(|s| s.get(SECTION)),
        &format!("skills.{SECTION}"),
    )?;

    // Absent, null or blank reads as unset; any other non-string is a typo
    // and says so by name, rather than passing for unset.
    let text = |key: &str| -> Result<Option<String>, String> {
        match raw.and_then(|r| r.get(key)) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(s)) => {
                let s = s.trim();
                Ok((!s.is_empty()).then(|| s.to_string()))
            }
            Some(other) => Err(format!(
                "skills.{SECTION}.{key} must be a string in the nullclaw config, not {other}"
            )),
        }
    };
    // Half a pair is a typo, not a request for the default: reviewing on a
    // model nobody chose would pass silently.
    match (text("checklist_provider")?, text("checklist_model")?) {
        (Some(provider), Some(model)) => Ok(Some(ModelChoice { provider, model })),
        (None, None) => Ok(None),
        _ => Err(format!(
            "skills.{SECTION}.checklist_provider and checklist_model must be set together \
             in the nullclaw config"
        )),
    }
}

/// Read the reviewer from the config file at `path`.
///
/// A missing file is no reviewer — this skill needed no config before the
/// review step. A file that exists but does not parse is an error: treating
/// it as empty would turn a typo into a silently unreviewed issue.
pub fn load_reviewer(path: &Path) -> Result<Option<ModelChoice>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let config: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    reviewer_from(&config)
}
