//! What the operator configures: who reviews the draft before it is published.
//!
//! Read from nullclaw's config (`$CLAW_CONFIG`, default
//! `~/.nullclaw/config.json`) under `skills.liko_finance_weekly`. The two keys
//! are named as mindfulness-spirit names its reviewer:
//!
//! ```json
//! { "skills": { "liko_finance_weekly": {
//!     "checklist_provider": "anthropic", "checklist_model": "claude-…",
//!     "writer_provider": "anthropic-custom:https://api.minimax.io/anthropic",
//!     "writer_model": "MiniMax-M3" } } }
//! ```
//!
//! Both unset means no reviewer: the skill behaves exactly as it did before
//! the review step existed. The writer pair is the same shape for the
//! drafting model; both unset means nullclaw's default model writes, as
//! before.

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

/// The `skills.liko_finance_weekly` section of a parsed config, if present.
fn section(config: &serde_json::Value) -> Result<Option<&serde_json::Value>, String> {
    let skills = object(config.get("skills"), "skills")?;
    object(
        skills.and_then(|s| s.get(SECTION)),
        &format!("skills.{SECTION}"),
    )
}

/// A `--provider` / `--model` pair out of the section, or `None` when neither
/// key is set. Shared by the reviewer and writer pairs so the strictness
/// cannot drift between them: absent, null or blank reads as unset; any
/// other non-string is a typo and says so by name, rather than passing for
/// unset; and half a pair is a typo, not a request for the default —
/// running a pass on a model nobody chose would pass silently.
fn model_pair(
    raw: Option<&serde_json::Value>,
    provider_key: &str,
    model_key: &str,
) -> Result<Option<ModelChoice>, String> {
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
    match (text(provider_key)?, text(model_key)?) {
        (Some(provider), Some(model)) => Ok(Some(ModelChoice { provider, model })),
        (None, None) => Ok(None),
        _ => Err(format!(
            "skills.{SECTION}.{provider_key} and {model_key} must be set together \
             in the nullclaw config"
        )),
    }
}

/// The configured reviewer, if any, from a parsed config.
pub fn reviewer_from(config: &serde_json::Value) -> Result<Option<ModelChoice>, String> {
    model_pair(section(config)?, "checklist_provider", "checklist_model")
}

/// The pinned writer, if any, from a parsed config: `writer_provider` +
/// `writer_model` together, under the same section and the same rules as the
/// reviewer pair.
pub fn writer_from(config: &serde_json::Value) -> Result<Option<ModelChoice>, String> {
    model_pair(section(config)?, "writer_provider", "writer_model")
}

/// Both model choices from a parsed config, read together so a bad value in
/// either pair fails the one read at start-up.
pub fn models_from(
    config: &serde_json::Value,
) -> Result<(Option<ModelChoice>, Option<ModelChoice>), String> {
    let raw = section(config)?;
    Ok((
        model_pair(raw, "checklist_provider", "checklist_model")?,
        model_pair(raw, "writer_provider", "writer_model")?,
    ))
}

/// The parsed config at `path`, or `None` when the file is missing.
///
/// A missing file is no model choice — this skill needed no config before
/// the review step. A file that exists but does not parse is an error:
/// treating it as empty would turn a typo into a silently unreviewed,
/// unpinned issue.
fn read_config(path: &Path) -> Result<Option<serde_json::Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let config: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    Ok(Some(config))
}

/// Read both the reviewer and the pinned writer from the config file at
/// `path`, in one parse: `(reviewer, writer)`.
pub fn load_models(path: &Path) -> Result<(Option<ModelChoice>, Option<ModelChoice>), String> {
    match read_config(path)? {
        None => Ok((None, None)),
        Some(config) => models_from(&config),
    }
}
