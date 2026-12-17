//! Local publish-failure ledger: one JSON object per line in
//! `publish-failures.jsonl`, written next to the skill's `status.json`.
//!
//! Stage 0a of the ilogpipe wiring. This module only *records* — it never
//! calls ilogpipe, never retries, and a ledger write failure warns on stderr
//! and changes nothing else: not the exit code, not the `report` hints, not
//! the persona-core argv. The shared field names and enums follow the
//! contract in ainews's `publish_ledger.rs` (the authority), with the
//! deliberate divergences listed at the end of these docs.
//!
//! Two shapes of record:
//! - a non-zero `columns installments publish` exit (the persona-core
//!   exit code is passed through untouched), and
//! - an exit 0 whose stdout has a `telegram-degraded=` line: a partial
//!   success (dev.to shipped, Telegram did not).
//!
//! Fields that cannot be determined from what this caller can see are
//! `"unknown"` / `null`, never guessed. In particular `method` is unknown
//! on this path: mindfulness never passes `--resend` and never learns the
//! installment's existing dev.to id, so Post-vs-Put is persona-core's to
//! know; a `devto_method:` line is honoured if one ever appears in the
//! output. `stage` is only assigned from explicit markers in the reason
//! text (dev.to / Telegram / the already-published conflict / validation);
//! a bare DB or transport error gives no marker for *where* it failed, so
//! it stays `unknown` rather than naming a stage nobody observed.
//!
//! The ledger lives in the skill directory, not the per-run work
//! directory: the work directory is a fresh scratch dir per run, and
//! `attempt_no` is defined as the count of prior records for the same
//! `operation_id` in this ledger, which has to survive a rerun to mean
//! anything.
//!
//! Deliberate divergences from ainews's `publish_ledger.rs`:
//! - `operation_id` / `path`: inherent to the caller — `columns:<slug>:
//!   installment:<id>` here vs `<stream>-<issue_id>` there, since this
//!   caller publishes a planned installment, not a stream issue.
//! - `method`: `unknown` in both today. Here a `devto_method:` line is
//!   honoured (see above); ainews takes it from its call site.
//! - `stage`: broader substring evidence (`telegram` / `dev.to` /
//!   `validation` anywhere) than ainews's narrow delivery phrasings,
//!   with the already-shipped check first in both. The columns publish
//!   path's errors are the same persona-core strings, just without
//!   ainews's phrasing discipline; tightening it would need the
//!   columns-side phrasings enumerated first.
//! - Sanitizer slash tokens: a secret-bearing `/`-segment is redacted
//!   segment-wise here (the rest of a URL path stays readable) vs
//!   ainews's whole-token redaction for non-URL tokens. The secret
//!   segment itself never survives either way.
//! - Exit 127 is `unknown`: it is this caller's spawn failure (missing
//!   `persona-core` binary, see `personacore::call`), not a persona-core
//!   exit code — ainews's spawn failure (`-1`) is likewise `unknown`.
//! - A persona-core child killed by a signal reaches here as exit 1
//!   (`personacore::call` maps `None` to 1, and changing that would alter
//!   the caller's exit propagation), so `failure_class` reads `internal`
//!   instead of ainews's `unknown`. `local_committed` is `unknown` in both.
//!
//! The exit-0 shape needs a persona-core that prints `telegram-degraded=` on
//! stdout (stage 0a on that side). With an older binary a degraded publish
//! looks like a clean success and is not recorded.

use std::io::Write;
use std::path::Path;

/// The ledger file name, beside `status.json` in the skill directory.
pub const LEDGER_FILE: &str = "publish-failures.jsonl";

/// What one publish call left behind, as far as this caller can see it.
#[derive(Debug, Clone, PartialEq)]
pub struct PublishOutcome {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}

/// The stable id of one logical publish operation.
///
/// Built from the column slug and the installment id `prepare` returned —
/// never from the run, the timestamp, or the process. `prepare` is
/// idempotent for the planned installment (a second prepare returns the
/// same installment with `is_new=false`, per persona-core's columns
/// implementation), and a failed publish leaves the installment
/// unpublished, so a rerun — including the cron's `retry_once` — prepares
/// the *same* installment and therefore lands on the same operation_id.
/// The slug alone would collide across weeks; the installment id alone
/// would not say which column it belongs to. Together they are stable
/// across reruns of the same logical publish and distinct between them.
pub fn operation_id(column_slug: &str, installment_id: &str) -> String {
    format!("columns:{column_slug}:installment:{installment_id}")
}

/// persona-core's own error line, `<kind>: <message>`, without any HTTP
/// response body. `None` when there is none (the child was killed, or never
/// ran). Side warnings such as `[publish-failure] failed to send telegram
/// alert: … HTTP 403` and the `hint:` / `next:` lines are not evidence about
/// the publish, so only this line feeds the evidence fields.
fn main_error(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .filter_map(|line| line.trim().strip_prefix("persona-core:"))
        .map(str::trim)
        .find(|rest| !rest.starts_with("hint:") && !rest.starts_with("next:"))
        .map(|line| drop_response_body(line).to_string())
}

/// Cut the dev.to response body that persona-core's delivery.rs appends to
/// its message: it is untrusted text that could carry a secret or imitate a
/// marker.
fn drop_response_body(line: &str) -> &str {
    let message_at = line.find(": ").map_or(0, |at| at + 2);
    let message = &line[message_at..];
    for head in [
        "dev.to authentication failed",
        "dev.to article was not found; it may have been deleted",
    ] {
        if message.starts_with(head) {
            return &line[..message_at + head.len()];
        }
    }
    const STATUS: &str = "dev.to API returned HTTP ";
    if let Some(rest) = message.strip_prefix(STATUS) {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        return &line[..message_at + STATUS.len() + digits];
    }
    line
}

/// The `telegram-degraded=` value, if present. persona-core prints
/// `telegram-degraded=<reason>` on its own stdout line; the same text
/// inside another line (a URL, say) is not the marker.
pub fn degraded_reason(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix("telegram-degraded="))
        .map(str::trim)
        .find(|value| !value.is_empty())
        .map(str::to_string)
}

/// A standalone HTTP status, bounded by non-digits, in the shapes
/// ainews's regexes recognize: `HTTP 503`, `HTTP/1.1 503`, and
/// `status code: 401` / `status: 401` (this crate has no regex
/// dependency, so the shapes are spelled out by hand). The historical
/// `http: 429` separator shape is kept as a superset. Bounded the same
/// way persona-core bounds its own transient-token scan: `2503419`
/// must not yield a status, and neither must an identifier like
/// `c504x`. `https` is not a status either. No match means `null`
/// upstream — several persona-core messages (e.g. dev.to auth) carry
/// no code. Callers parse the *raw* reason text, so a code sitting
/// past the sanitized 120-char cap is still found.
pub fn parse_http_status(reason: &str) -> Option<u64> {
    let lower = reason.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let word_boundary_before =
        |at: usize| at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
    // Exactly 3 digits at `from`, bounded by a non-word char after.
    let code_at = |from: usize| -> Option<u64> {
        if from >= bytes.len() || !bytes[from].is_ascii_digit() {
            return None;
        }
        let mut end = from;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end - from != 3
            || (end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_'))
        {
            return None;
        }
        lower[from..end]
            .parse::<u64>()
            .ok()
            .filter(|code| (100..600).contains(code))
    };

    // HTTP shapes first (ainews tries HTTP before `status …`).
    let mut from = 0;
    while let Some(rel) = lower[from..].find("http") {
        let start = from + rel;
        from = start + 1;
        if !word_boundary_before(start) {
            continue;
        }
        let mut i = start + 4;
        // `https://…` / `httpx…` — a letter right after `http` is a
        // scheme or identifier, not a status.
        if i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            continue;
        }
        if i < bytes.len() && bytes[i] == b'/' {
            // `HTTP/1.1 503`: version (`\d+(\.\d+)?`), then whitespace.
            let mut j = i + 1;
            let version_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j == version_start {
                continue;
            }
            if j < bytes.len() && bytes[j] == b'.' {
                let minor_start = j + 1;
                let mut k = minor_start;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k == minor_start {
                    continue;
                }
                j = k;
            }
            i = j;
            let sep_start = i;
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            if i == sep_start {
                continue;
            }
        } else {
            // `HTTP 503`, `http: 429`, `status=…`-style separators: at
            // least one separator char is required (`HTTP503` is not one).
            let sep_start = i;
            while i < bytes.len()
                && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b':' || bytes[i] == b'=')
            {
                i += 1;
            }
            if i == sep_start {
                continue;
            }
        }
        if let Some(code) = code_at(i) {
            return Some(code);
        }
    }

    // `status [code] [:|=] <code>` shapes.
    let mut from = 0;
    while let Some(rel) = lower[from..].find("status") {
        let start = from + rel;
        from = start + 1;
        if !word_boundary_before(start) {
            continue;
        }
        let mut i = start + 6;
        let mut j = i;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if lower[j..].starts_with("code") {
            i = j + 4;
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b':' || bytes[i] == b'=') {
            i += 1;
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if let Some(code) = code_at(i) {
            return Some(code);
        }
    }
    None
}

fn is_transport(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    lower.contains("request failed") || lower.contains("transport")
}

/// The exit-5 conflict persona-core raises before calling anything.
fn is_already_shipped(exit: i32, evidence: &str) -> bool {
    let lower = evidence.to_ascii_lowercase();
    exit == 5
        && (lower.contains("already published")
            || lower.contains("already delivered")
            || lower.contains("already-shipped")
            || lower.contains("already shipped"))
}

/// `devto` / `telegram` / `preflight` / `validate` from explicit markers
/// only; anything else is `unknown`. The already-shipped check comes
/// first (as in ainews): that message narrates both delivery channels
/// ("…update dev.to and re-send Telegram") but persona-core raises it
/// before either is called, so it is `preflight`, not either channel.
/// See the module docs for why `db_commit` is never assigned from here.
fn stage_for(evidence: &str, degraded: bool, already_shipped: bool) -> &'static str {
    if degraded {
        return "telegram";
    }
    if already_shipped {
        return "preflight";
    }
    let lower = evidence.to_ascii_lowercase();
    if lower.contains("telegram") {
        return "telegram";
    }
    if lower.contains("dev.to") || lower.contains("devto") {
        return "devto";
    }
    if lower.contains("validation") {
        return "validate";
    }
    if lower.contains("preflight") {
        return "preflight";
    }
    "unknown"
}

/// `Post` / `Put` when the output actually says so (`devto_method:` on a
/// dry-run plan), else `unknown`. This caller's publish never shows one.
fn method_for(combined: &str) -> &'static str {
    let lower = combined.to_ascii_lowercase();
    for line in lower.lines() {
        if let Some(at) = line.find("devto_method:") {
            let value = line[at + "devto_method:".len()..].trim();
            if value.starts_with("put") {
                return "Put";
            }
            if value.starts_with("post") {
                return "Post";
            }
        }
    }
    "unknown"
}

/// Map (exit, reason) onto the shared failure_class enum, aligned with
/// ainews's `failure_class_for` for the same persona-core exit table
/// (error.rs): exit 6 (schema gate) is `environment` — a
/// deploy/environment mismatch, provable from the exit code alone —
/// and exit 75 subdivides only on transport evidence: transport-shaped
/// is `transport`, anything else (explicit HTTP status or not, e.g. a
/// busy DB) is `transient_http`. A degraded exit 0 is
/// `telegram_degraded` regardless of the underlying Telegram error's
/// shape. 127 (this caller's spawn failure) stays `unknown`; see the
/// module docs.
fn failure_class(exit: i32, transport: bool, degraded: bool) -> &'static str {
    if degraded {
        return "telegram_degraded";
    }
    match exit {
        75 if transport => "transport",
        75 => "transient_http",
        6 | 8 => "environment",
        3 => "auth",
        2 => "validation",
        4 => "not_found",
        5 => "conflict",
        1 => "internal",
        _ => "unknown",
    }
}

/// True when the delivery API itself refused the request: persona-core's own
/// dev.to / Telegram wording with a 4xx. Not at exit 75 (408, 429, 5xx),
/// which means "may have partially applied".
fn delivery_refused(exit: i32, evidence: &str, http: Option<u64>) -> bool {
    let message = evidence.split_once(": ").map_or(evidence, |(_, m)| m);
    let from_delivery = message.starts_with("dev.to API returned HTTP")
        || message.starts_with("Telegram API returned HTTP");
    exit != 75 && from_delivery && http.is_some_and(|code| (400..500).contains(&code))
}

/// Tri-state evidence fields. `true`/`false` are JSON booleans; "unknown"
/// is the string, so a reader never has to guess whether a missing value
/// meant no or nobody looked.
fn tri(value: Option<bool>) -> serde_json::Value {
    match value {
        Some(b) => serde_json::Value::Bool(b),
        None => serde_json::json!("unknown"),
    }
}

/// The redaction marker, spelled as in ainews's `clean_reason`.
const REDACTED: &str = "<redacted>";

/// Sanitize a reason for the ledger, following ainews's `clean_reason`:
/// the marker is `<redacted>`, bare standalone digit runs of 6+ (a chat
/// id with no label) are redacted, and the 120-char cap is a plain
/// truncation with no ellipsis. Strip chat ids, token-shaped segments,
/// emails and URL query/fragment tails, collapse whitespace, then cap
/// at 120 characters. Order matters — queries go before segment
/// redaction so a `?…` tail cannot smuggle a token past it.
pub fn sanitize_reason(raw: &str) -> String {
    let labels_gone = redact_labeled_secrets(&redact_echoed_target(raw));
    let tokens: Vec<String> = labels_gone
        .split_whitespace()
        .map(|token| {
            let token = strip_url_query(token);
            let token = redact_slash_colon_segments(&token);
            let token = redact_bot_token(&token);
            let token = redact_email(&token);
            redact_long_digits(&token)
        })
        .collect();
    // After the bot tokens, whose leading digits also look like a chat id.
    truncate_chars(&redact_labeled_chat_id(&tokens.join(" ")), 120)
}

fn truncate_chars(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}

/// Bare standalone digit runs of 6+ (an unlabelled chat id, say) go —
/// ainews's `LONG_DIGITS_RE`. A run glued to letters (`abc123456def`)
/// or shorter than 6 digits is kept, as is any run inside a longer
/// number's tail by construction (the whole run is measured).
fn redact_long_digits(token: &str) -> String {
    let bytes = token.as_bytes();
    let mut out = String::with_capacity(token.len());
    let mut i = 0;
    while i < bytes.len() {
        let negated = bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        let digit_start = if negated { i + 1 } else { i };
        if digit_start < bytes.len() && bytes[digit_start].is_ascii_digit() {
            let mut end = digit_start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let next_ok =
                end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
            if end - digit_start >= 6 && prev_ok && next_ok {
                out.push_str(REDACTED);
            } else {
                out.push_str(&token[i..end]);
            }
            i = end;
            continue;
        }
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&token[i..(i + ch_len).min(token.len())]);
        i += ch_len;
    }
    out
}

/// persona-core echoes a chat id, or a whole invalid delivery target, after
/// these words. It can have any shape, so nothing after them is kept —
/// ainews's `ECHOED_TARGET_RE`.
fn redact_echoed_target(raw: &str) -> String {
    // The earliest one: the echoed value can itself contain the other.
    let end = [
        "Telegram chat rejected or blocked:",
        "delivery_target unrecognised:",
    ]
    .iter()
    .filter_map(|prefix| raw.find(prefix).map(|at| at + prefix.len()))
    .min();
    match end {
        Some(end) => format!("{} {REDACTED}", &raw[..end]),
        None => raw.to_string(),
    }
}

/// `api_key=…`, `"token": "…"`, `Authorization: Bearer …`, `bearer …` —
/// ainews's `SECRET_LABEL_RE` and `BEARER_RE`. The label stays, the value
/// goes. Only ASCII bytes are skipped, so every index is a char boundary.
fn redact_labeled_secrets(raw: &str) -> String {
    const LABELS: [&str; 9] = [
        "api_key",
        "api-key",
        "api key",
        "apikey",
        "token",
        "secret",
        "password",
        "authorization",
        "bearer",
    ];
    let lower = raw.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let skip = |mut i: usize, set: &[u8]| {
        while i < bytes.len() && set.contains(&bytes[i]) {
            i += 1;
        }
        i
    };
    const WS: &[u8] = b" \t\r\n";
    const QUOTES: &[u8] = b"\"'\\";
    let mut out = String::with_capacity(raw.len());
    let mut emitted = 0; // raw[..emitted] already in `out`
    let mut search = 0;
    while let Some((at, label)) = LABELS
        .iter()
        .filter_map(|label| {
            lower[search..]
                .find(label)
                .map(|rel| (search + rel, *label))
        })
        .min()
    {
        search = at + label.len();
        let mut value = if label == "bearer" {
            let value = skip(search, WS);
            if value == search {
                continue;
            }
            value
        } else {
            let separator = skip(skip(search, QUOTES), WS);
            if !matches!(bytes.get(separator), Some(b':' | b'=')) {
                continue;
            }
            skip(skip(separator + 1, WS), QUOTES)
        };
        for scheme in ["bearer ", "basic "] {
            if lower[value..].starts_with(scheme) {
                value = skip(value + scheme.len(), WS);
            }
        }
        let end = value
            + bytes[value..]
                .iter()
                .take_while(|b| !b.is_ascii_whitespace() && !b"\"'\\,;&}".contains(b))
                .count();
        if end == value {
            continue;
        }
        out.push_str(&raw[emitted..value]);
        out.push_str(REDACTED);
        emitted = end;
        search = end;
    }
    out.push_str(&raw[emitted..]);
    out
}

/// `chat_id=123`, `"chat_id": -45`, `chat_id: 123`, `CHAT_ID=123`,
/// `chat id: -123` — case-insensitive label with the `_`/space/nothing
/// separator variants ainews's `CHAT_ID_LABEL_RE` recognizes; the label
/// and separator are kept, the numeric value goes.
fn redact_labeled_chat_id(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let is_ws = |b: u8| b.is_ascii_whitespace();
    let mut out = String::with_capacity(raw.len());
    let mut emitted = 0; // raw[..emitted] already in `out`
    let mut search = 0;
    while let Some(rel) = lower[search..].find("chat") {
        let start = search + rel;
        let mut i = start + 4;
        if i < bytes.len() && (bytes[i] == b'_' || bytes[i] == b' ') {
            i += 1;
        }
        if !lower[i..].starts_with("id") {
            search = start + 4;
            continue;
        }
        i += 2;
        // Separator region: optional quotes, whitespace, optional
        // `:`/`=`, whitespace, optional quotes before the value.
        let is_quote = |b: u8| matches!(b, b'"' | b'\'' | b'\\');
        let mut j = i;
        while j < bytes.len() && is_quote(bytes[j]) {
            j += 1;
        }
        while j < bytes.len() && is_ws(bytes[j]) {
            j += 1;
        }
        if j < bytes.len() && (bytes[j] == b':' || bytes[j] == b'=') {
            j += 1;
        }
        while j < bytes.len() && is_ws(bytes[j]) {
            j += 1;
        }
        while j < bytes.len() && is_quote(bytes[j]) {
            j += 1;
        }
        // Value: optional `-`, then digits (ainews's `-?\d+`).
        let mut v = j;
        if v < bytes.len() && bytes[v] == b'-' {
            v += 1;
        }
        let digits_start = v;
        while v < bytes.len() && bytes[v].is_ascii_digit() {
            v += 1;
        }
        if v == digits_start {
            // Label with no numeric value says nothing secret.
            search = i;
            continue;
        }
        out.push_str(&raw[emitted..j]);
        out.push_str(REDACTED);
        emitted = v;
        search = v;
    }
    out.push_str(&raw[emitted..]);
    out
}

fn strip_url_query(token: &str) -> String {
    // `:\/\/` is how a JSON body may spell `://`.
    let Some(url_start) = ["://", ":\\/\\/"]
        .iter()
        .find_map(|sep| token.find(sep).map(|at| at + sep.len()))
    else {
        return token.to_string();
    };
    // Only a `?`/`#` inside the URL proper (after the scheme) starts a
    // query/fragment tail; a `?` earlier in the token (markdown link
    // text like `[why?](https://…)`) is not part of the URL.
    let cut = [token[url_start..].find('?'), token[url_start..].find('#')]
        .into_iter()
        .flatten()
        .min()
        .map(|rel| url_start + rel);
    match cut {
        Some(at) => token[..at].to_string(),
        None => token.to_string(),
    }
}

/// A `/`-separated segment that contains a `:` and is long is a token
/// riding in a URL path (`/bot123456:AAE…/sendMessage`). Redact the
/// segment, keep the rest of the path readable.
fn redact_slash_colon_segments(token: &str) -> String {
    if !token.contains('/') {
        return token.to_string();
    }
    token
        .split('/')
        .map(|segment| {
            if segment.contains(':') && segment.chars().count() >= 16 {
                REDACTED.to_string()
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// A bot token as a *substring* — `<digits>(5+):<secret 15+>`, with or
/// without a `bot` prefix — as ainews's `BOT_TOKEN_RE`. Substring (not
/// whole-token) matching is load-bearing: adjacent punctuation, quotes or
/// letters must not let the secret through.
fn redact_bot_token(token: &str) -> String {
    let bytes = token.as_bytes();
    let secret_run = |from: usize| -> usize {
        let mut end = from;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'-')
        {
            end += 1;
        }
        end
    };
    // Digits run at `from` → (digit_end, colon_index) when ≥5 digits
    // are followed by `:`.
    let digits_colon = |from: usize| -> Option<usize> {
        let mut end = from;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end - from >= 5 && end < bytes.len() && bytes[end] == b':' {
            Some(end)
        } else {
            None
        }
    };
    let mut out = String::with_capacity(token.len());
    let mut i = 0;
    while i < bytes.len() {
        // `bot<digits>:<secret…>` — no boundary before `bot`, per ainews.
        if token[i..].starts_with("bot") {
            if let Some(colon) = digits_colon(i + 3) {
                let secret_start = colon + 1;
                if secret_run(secret_start) - secret_start >= 15 {
                    out.push_str(REDACTED);
                    i = secret_run(secret_start);
                    continue;
                }
            }
        }
        // `<digits>:<secret…>`, whatever comes before it.
        if bytes[i].is_ascii_digit() {
            if let Some(colon) = digits_colon(i) {
                let secret_end = secret_run(colon + 1);
                if secret_end - (colon + 1) >= 15 {
                    out.push_str(REDACTED);
                    i = secret_end;
                    continue;
                }
            }
        }
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&token[i..(i + ch_len).min(token.len())]);
        i += ch_len;
    }
    out
}

fn redact_email(token: &str) -> String {
    // Forward scan: at each position try to read `local@domain` from
    // there. (The old backward scan broke when a token held two `@`s:
    // after the first redaction `out` no longer aligned byte-for-byte
    // with the token, and the second truncation cut into `<redacted>`.)
    let bytes = token.as_bytes();
    let is_local = |b: u8| b.is_ascii_alphanumeric() || !b.is_ascii() || b"._%+-".contains(&b);
    let is_domain = |b: u8| b.is_ascii_alphanumeric() || !b.is_ascii() || b".-".contains(&b);
    let mut out = String::with_capacity(token.len());
    let mut i = 0;
    while i < bytes.len() {
        // A match may not *start* with `+`/`-`: in `a@b.com+c@d.com` the
        // `+` is the separator between the two addresses, not the start
        // of the second local part, so it survives as `+`.
        let starts_local = is_local(bytes[i]) && !matches!(bytes[i], b'+' | b'-');
        let mut end_local = i;
        if starts_local {
            while end_local < bytes.len() && is_local(bytes[end_local]) {
                end_local += 1;
            }
        }
        if end_local > i && end_local < bytes.len() && bytes[end_local] == b'@' {
            let mut end = end_local + 1;
            while end < bytes.len() && is_domain(bytes[end]) {
                end += 1;
            }
            // A trailing `.` or `-` is punctuation, not part of the domain.
            let domain = token[end_local + 1..end].trim_end_matches(['.', '-']);
            if domain.contains('.') && !domain.starts_with('.') {
                out.push_str(REDACTED);
                i = end_local + 1 + domain.len();
                continue;
            }
        }
        // Push one full UTF-8 char.
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&token[i..(i + ch_len).min(token.len())]);
        i += ch_len;
    }
    out
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >= 0xF0 {
        4
    } else if first >= 0xE0 {
        3
    } else {
        2
    }
}

/// Normalize one publish outcome into a ledger record, or `None` when
/// there is nothing to record (a clean exit 0 with no degraded marker).
///
/// `ts` is supplied by the caller so the mapping is pure and testable;
/// `attempt_no` is filled in by [`append_record`]'s caller-side counting
/// via [`record_publish`] — here it starts at 1 and is overwritten there
/// with the counted value before writing.
pub fn normalize(
    operation_id: &str,
    ts: &str,
    outcome: &PublishOutcome,
) -> Option<serde_json::Value> {
    let degraded_value = if outcome.exit == 0 {
        degraded_reason(&outcome.stdout)
    } else {
        None
    };
    if outcome.exit == 0 && degraded_value.is_none() {
        return None;
    }
    let degraded = degraded_value.is_some();
    // Evidence comes from persona-core's own line only, before the
    // sanitizer and the 120-char cap. Without that line the reason still
    // shows what was captured, but nothing is proven.
    let evidence = degraded_value
        .or_else(|| main_error(&outcome.stderr))
        .unwrap_or_default();
    let raw_reason = [
        evidence.as_str(),
        outcome.stderr.trim(),
        outcome.stdout.trim(),
    ]
    .into_iter()
    .find(|text| !text.is_empty())
    .unwrap_or("publish failed");
    let reason = sanitize_reason(raw_reason);
    let exit = outcome.exit;
    let http_status = parse_http_status(&evidence);
    let transport = is_transport(&evidence);
    let already_shipped = is_already_shipped(exit, &evidence);

    let external_confirmed = tri(match () {
        _ if exit == 0 || already_shipped => Some(true),
        _ if transport => None,
        _ if delivery_refused(exit, &evidence, http_status) => Some(false),
        _ => None,
    });
    let local_committed = tri(match exit {
        0 => Some(true),
        _ if already_shipped => Some(true),
        // persona-core's deterministic refusals, and 127: it never ran.
        2 | 3 | 4 | 5 | 6 | 8 | 127 => Some(false),
        // 75 "may have partially applied"; 1 is a database error (the
        // commit included) or a signal-killed child.
        _ => None,
    });

    Some(serde_json::json!({
        "ts": ts,
        "operation_id": operation_id,
        "attempt_no": 1,
        "path": "columns",
        "stage": stage_for(&evidence, degraded, already_shipped),
        "method": method_for(&format!("{}\n{}", outcome.stdout, outcome.stderr)),
        "exit": exit,
        "http_status": http_status,
        "transport": transport,
        "external_confirmed": external_confirmed,
        "local_committed": local_committed,
        "failure_class": failure_class(exit, transport, degraded),
        "reason": reason,
    }))
}

/// Count prior records for `operation_id` in ledger text. Malformed
/// lines are skipped, never fatal: a torn last line from a killed run
/// must not lose the count of the lines before it.
pub fn attempt_no_from_text(text: &str, operation_id: &str) -> u64 {
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            if value.get("operation_id").and_then(|v| v.as_str()) == Some(operation_id) {
                count += 1;
            }
        }
    }
    count + 1
}

/// Whether the existing ledger ends mid-line (a torn last line from a
/// killed run). Appending without a leading newline would glue the new
/// record onto the broken tail and lose both lines to any reader.
fn tail_needs_newline(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    let len = match file.metadata() {
        Ok(meta) => meta.len(),
        Err(_) => return false,
    };
    if len == 0 || file.seek(SeekFrom::End(-1)).is_err() {
        return false;
    }
    let mut last = [0u8; 1];
    file.read_exact(&mut last).is_ok() && last[0] != b'\n'
}

/// Append one record as a JSON line. A failure warns and returns false;
/// it never propagates, because the ledger is evidence about the publish
/// outcome, not part of it.
pub fn append_record(path: &Path, record: &serde_json::Value, err: &mut impl Write) -> bool {
    let line = match serde_json::to_string(record) {
        Ok(line) => line,
        Err(e) => {
            let _ = writeln!(
                err,
                "Warning: could not serialize publish failure ledger record: {e}"
            );
            return false;
        }
    };
    // Aligned with ainews: a ledger in a not-yet-created directory is
    // still appendable. An empty parent (a bare filename) is skipped —
    // `create_dir_all("")` errors.
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                let _ = writeln!(
                    err,
                    "Warning: could not create publish failure ledger directory {}: {e}",
                    parent.display()
                );
                return false;
            }
        }
    }
    let newline = if tail_needs_newline(path) { "\n" } else { "" };
    let mut file = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        Ok(file) => file,
        Err(e) => {
            let _ = writeln!(
                err,
                "Warning: could not append publish failure ledger {}: {e}",
                path.display()
            );
            return false;
        }
    };
    if let Err(e) = file.write_all(format!("{newline}{line}\n").as_bytes()) {
        let _ = writeln!(
            err,
            "Warning: could not append publish failure ledger {}: {e}",
            path.display()
        );
        return false;
    }
    true
}

/// Record a publish outcome in `skill_dir`'s ledger, when there is one.
/// Reads the existing ledger to count `attempt_no` (a missing ledger is
/// attempt 1; an unreadable one warns and also counts from 1, and the
/// append will surface its own warning if the file is truly unwritable).
/// Returns whether a record was written.
pub fn record_publish(
    skill_dir: &Path,
    column_slug: &str,
    installment_id: &str,
    outcome: &PublishOutcome,
    err: &mut impl Write,
) -> bool {
    let op = operation_id(column_slug, installment_id);
    let Some(mut record) = normalize(&op, &now_iso8601(), outcome) else {
        return false;
    };
    let path = skill_dir.join(LEDGER_FILE);
    let attempt = match std::fs::read_to_string(&path) {
        Ok(text) => attempt_no_from_text(&text, &op),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 1,
        Err(e) => {
            let _ = writeln!(
                err,
                "Warning: could not read publish failure ledger {}: {e}",
                path.display()
            );
            1
        }
    };
    record["attempt_no"] = serde_json::json!(attempt);
    append_record(&path, &record, err)
}

/// Current UTC time as ISO 8601 (`YYYY-MM-DDTHH:MM:SSZ`), second
/// precision. No date crate is a direct dependency of this crate, so the
/// civil-from-days conversion is spelled out (Howard Hinnant's algorithm)
/// rather than adding one for a single timestamp.
pub fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_iso8601(secs)
}

fn format_iso8601(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let tod = epoch_secs % 86_400;
    let (hour, minute, second) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    // civil_from_days, epoch shifted to 0000-03-01.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_epoch_and_known_instants() {
        assert_eq!(format_iso8601(0), "1970-01-01T00:00:00Z");
        // 2026-12-15T07:11:35Z, as epoch seconds.
        assert_eq!(format_iso8601(1_797_318_695), "2026-12-15T07:11:35Z");
        // Leap day.
        assert_eq!(format_iso8601(951_782_400), "2000-02-29T00:00:00Z");
    }
}
