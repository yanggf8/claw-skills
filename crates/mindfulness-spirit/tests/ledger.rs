//! The publish-failure ledger: normalization and append/attempt counting.

use mindfulness_spirit::ledger::{
    append_record, attempt_no_from_text, degraded_reason, normalize, operation_id,
    parse_http_status, record_publish, sanitize_reason, PublishOutcome, LEDGER_FILE,
};
use serde_json::json;

fn outcome(exit: i32, stdout: &str, stderr: &str) -> PublishOutcome {
    PublishOutcome {
        exit,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

fn normalized(exit: i32, stdout: &str, stderr: &str) -> serde_json::Value {
    normalize(
        "columns:machine-and-cushion:installment:42",
        "2026-12-15T07:11:35Z",
        &outcome(exit, stdout, stderr),
    )
    .expect("a record")
}

// ── operation id ─────────────────────────────────────────────────────────────

#[test]
fn the_operation_id_is_the_slug_and_the_installment_id() {
    // Stable across reruns because prepare re-returns the same planned
    // installment; the run's own identity (pid, timestamp, work dir) must
    // never enter it, or retry_once would mint a fresh operation each time.
    assert_eq!(
        operation_id("machine-and-cushion", "42"),
        "columns:machine-and-cushion:installment:42"
    );
}

// ── normalization: exit codes ────────────────────────────────────────────────

#[test]
fn a_clean_success_records_nothing() {
    assert!(normalize(
        "columns:x:installment:1",
        "2026-01-01T00:00:00Z",
        &outcome(0, "published: 1\ndevto_url: https://dev.to/a/b\n", ""),
    )
    .is_none());
}

#[test]
fn a_transient_http_devto_failure_is_classified_by_its_status() {
    let r = normalized(
        75,
        "",
        "persona-core: transient: dev.to API returned HTTP 503: Service Unavailable\n",
    );
    assert_eq!(r["failure_class"], "transient_http");
    assert_eq!(r["stage"], "devto");
    assert_eq!(r["http_status"], 503);
    assert_eq!(r["transport"], false);
    assert_eq!(r["exit"], 75);
    // A 5xx on exit 75 proves neither side.
    assert_eq!(r["external_confirmed"], "unknown");
    assert_eq!(r["local_committed"], "unknown");
    assert_eq!(r["method"], "unknown");
    assert_eq!(r["path"], "columns");
    assert_eq!(r["attempt_no"], 1);
    assert!(r["reason"].as_str().unwrap().contains("HTTP 503"), "{r}");
}

#[test]
fn a_transport_failure_is_unknown_on_both_evidence_fields() {
    // The request may or may not have landed; saying either way would be
    // a guess, and the local side may have partly applied — this is the
    // indeterminate case the tri-state exists for.
    let r = normalized(
        75,
        "",
        "persona-core: transient: Telegram API request failed: connection refused\n",
    );
    assert_eq!(r["failure_class"], "transport");
    assert_eq!(r["stage"], "telegram");
    assert_eq!(r["http_status"], serde_json::Value::Null);
    assert_eq!(r["transport"], true);
    assert_eq!(r["external_confirmed"], "unknown");
    assert_eq!(r["local_committed"], "unknown");
}

#[test]
fn a_bare_transient_75_is_transient_http_with_unknown_evidence() {
    // Aligned with ainews: every non-transport 75 is `transient_http`,
    // even with no HTTP status in evidence (a busy DB here). The
    // evidence fields still stay unknown — nothing proves the request
    // landed or that nothing committed.
    let r = normalized(75, "", "persona-core: transient: database is locked\n");
    assert_eq!(r["failure_class"], "transient_http", "{r}");
    assert_eq!(r["http_status"], serde_json::Value::Null);
    assert_eq!(r["transport"], false);
    assert_eq!(r["stage"], "unknown");
    assert_eq!(r["external_confirmed"], "unknown");
    assert_eq!(r["local_committed"], "unknown");
}

#[test]
fn reason_comes_from_the_main_error_line_not_hint_or_next() {
    // persona-core emits `persona-core: <kind>: <msg>` then labelled
    // `hint:`/`next:` guidance; the reason is the main error, never the
    // guidance (which the old last-line pick recorded instead).
    let stderr = "persona-core: environment: turso CLI is not authenticated\n\
                  persona-core: hint: most common cause: the turso CLI is not authenticated\n\
                  persona-core: next: turso auth login\n";
    let r = normalized(8, "", stderr);
    let reason = r["reason"].as_str().unwrap();
    assert!(reason.contains("turso CLI is not authenticated"), "{r}");
    assert!(!reason.contains("turso auth login"), "{r}");
    assert!(!reason.contains("hint:"), "{r}");
    assert!(!reason.contains("next:"), "{r}");
    assert_eq!(r["failure_class"], "environment");
}

#[test]
fn transport_word_and_status_code_shapes_classify() {
    // The word `transport` (any case) is transport evidence, per ainews.
    let r = normalized(
        75,
        "",
        "persona-core: transient: Transport error: connection reset\n",
    );
    assert_eq!(r["failure_class"], "transport", "{r}");
    assert_eq!(r["transport"], true);
    assert_eq!(r["local_committed"], "unknown");

    // `status code: NNN` carries its status, which still proves nothing
    // about the local side on exit 75.
    let r = normalized(
        75,
        "",
        "persona-core: transient: dev.to API failed with status code: 503\n",
    );
    assert_eq!(r["failure_class"], "transient_http", "{r}");
    assert_eq!(r["http_status"], 503);
    assert_eq!(r["local_committed"], "unknown");

    // The transport-unknown rule is exit-75-only: a deterministic
    // validation failure whose text merely contains "Transport" still
    // committed nothing, so local_committed is false, not unknown.
    let r = normalized(
        2,
        "",
        "persona-core: validation: Public Transport AI topic is not eligible\n",
    );
    assert_eq!(r["failure_class"], "validation", "{r}");
    assert_eq!(r["transport"], true, "{r}");
    assert_eq!(r["local_committed"], false, "{r}");
}

#[test]
fn transport_evidence_outranks_an_http_status_for_external_confirmed() {
    // Aligned with ainews: a transport failure that mentions a proxy
    // HTTP status still leaves delivery unprovable.
    let r = normalized(
        75,
        "",
        "persona-core: transient: Telegram API request failed: proxy returned HTTP 502\n",
    );
    assert_eq!(r["failure_class"], "transport", "{r}");
    assert_eq!(r["http_status"], 502, "{r}");
    assert_eq!(r["transport"], true, "{r}");
    assert_eq!(r["external_confirmed"], "unknown", "{r}");
    assert_eq!(r["local_committed"], "unknown", "{r}");
}

#[test]
fn an_empty_reason_records_as_publish_failed() {
    let r = normalized(1, "", "");
    assert_eq!(r["reason"], "publish failed", "{r}");
    assert_eq!(r["failure_class"], "internal", "{r}");
}

#[test]
fn http_status_past_the_sanitized_cap_is_still_found() {
    // Evidence parses the raw reason, so a code after char 120 survives
    // even though the recorded (sanitized) reason truncates before it.
    let filler = "word ".repeat(40);
    let stderr = format!("persona-core: transient: dev.to API {filler}returned HTTP 503\n");
    let r = normalized(75, "", &stderr);
    assert_eq!(r["http_status"], 503, "{r}");
    assert_eq!(r["local_committed"], "unknown", "{r}");
    assert_eq!(r["reason"].as_str().unwrap().chars().count(), 120);
}

#[test]
fn deterministic_exit_codes_map_to_their_classes() {
    for (exit, class) in [
        (8, "environment"),
        // Schema gate: aligned with ainews — a deploy/environment
        // mismatch, provable from the persona-core exit code alone.
        (6, "environment"),
        (3, "auth"),
        (2, "validation"),
        (4, "not_found"),
        (5, "conflict"),
        (1, "internal"),
    ] {
        let r = normalized(exit, "", "persona-core: x: something broke\n");
        assert_eq!(r["failure_class"], class, "exit {exit}: {r}");
        // Exit 1 covers database errors and a signal-killed child.
        let local = if exit == 1 {
            json!("unknown")
        } else {
            json!(false)
        };
        assert_eq!(r["local_committed"], local, "exit {exit}: {r}");
    }
    // 127 is this caller's spawn failure (missing binary), not a
    // persona-core exit code, so no enum class applies.
    let r = normalized(127, "", "persona-core: x: something broke\n");
    assert_eq!(r["failure_class"], "unknown", "exit 127: {r}");
}

#[test]
fn an_environment_http_rejection_still_carries_its_status() {
    // Persona-core maps a non-transient dev.to HTTP status to exit 8; the
    // ledger keeps both facts instead of flattening to one of them.
    let r = normalized(
        8,
        "",
        "persona-core: environment: dev.to API returned HTTP 422: Title is too long\n",
    );
    assert_eq!(r["failure_class"], "environment");
    assert_eq!(r["http_status"], 422);
    assert_eq!(r["external_confirmed"], false);
    assert_eq!(r["stage"], "devto");
}

#[test]
fn server_errors_and_timeouts_do_not_prove_non_delivery() {
    // Exit 75 means "may have partially applied": no status proves more.
    for code in [408, 429, 500, 502, 503, 504] {
        let r = normalized(
            75,
            "",
            &format!("persona-core: transient: dev.to API returned HTTP {code}\n"),
        );
        assert_eq!(r["http_status"], code, "{r}");
        assert_eq!(r["external_confirmed"], "unknown", "{r}");
        assert_eq!(r["local_committed"], "unknown", "{r}");
    }
}

#[test]
fn without_a_main_error_line_nothing_is_proven() {
    // Killed after dev.to shipped (seen here as exit 1): only the alert
    // warning was captured.
    let r = normalized(
        1,
        "",
        "[publish-failure] failed to send telegram alert: Telegram API returned HTTP 422\n",
    );
    assert_eq!(r["external_confirmed"], "unknown", "{r}");
    assert_eq!(r["local_committed"], "unknown", "{r}");
    assert_eq!(r["stage"], "unknown", "{r}");
    assert_eq!(r["http_status"], serde_json::Value::Null, "{r}");
    assert!(r["reason"].as_str().unwrap().contains("alert"), "{r}");
    // The missing binary never ran, so nothing was committed.
    let r = normalized(127, "", "persona-core could not be run: not found");
    assert_eq!(r["local_committed"], false, "{r}");
}

#[test]
fn a_response_body_is_neither_evidence_nor_recorded() {
    for (exit, head, external) in [
        (8, "environment: dev.to API returned HTTP 422", json!(false)),
        (3, "auth: dev.to authentication failed", json!("unknown")),
        (
            5,
            "conflict: dev.to article was not found; it may have been deleted",
            json!("unknown"),
        ),
    ] {
        let body = "{\"error\":\"already published or delivered; transport; HTTP 503\",\"k\":\"0123456789abcdef\"}";
        let r = normalized(
            exit,
            "",
            &format!("persona-core: {head}: {body}\nsecond body line\n"),
        );
        assert_eq!(r["reason"], head, "{r}");
        assert_eq!(r["external_confirmed"], external, "{r}");
        assert_eq!(r["local_committed"], false, "{r}");
        assert_eq!(r["stage"], "devto", "{r}");
        assert_eq!(r["transport"], false, "{r}");
    }
}

#[test]
fn sanitization_hides_unusual_secrets() {
    for (raw, secret) in [
        ("Telegram chat rejected or blocked: 12345", "12345"),
        ("Telegram chat rejected or blocked: -678", "678"),
        (
            "Telegram chat rejected or blocked: @private_channel",
            "private",
        ),
        ("x api_key=0123456789abcdef end", "0123456789abcdef"),
        ("x {\"devto_api_key\": \"s3cr3t\"} end", "s3cr3t"),
        ("x Authorization: Bearer s3cr3t end", "s3cr3t"),
        ("x bearer s3cr3t end", "s3cr3t"),
        ("x TOKEN=s3cr3t end", "s3cr3t"),
        ("x HTTPS://example.test/p?q=s3cr3t end", "s3cr3t"),
        ("x https:\\/\\/example.test\\/p?q=s3cr3t end", "s3cr3t"),
        ("failed110201543:AAExampleTokenValue123", "AAExample"),
("a@b.c110201543:AAExampleTokenValue123", "AAExample"),
        ("chat id: 110201543:AAExampleTokenValue123", "AAExample"),
        ("delivery_target unrecognised: telegram:12345:main:extra; expected one of devto, telegram:<id>", "12345"),
("delivery_target unrecognised: devto+telegram:@private_channel:a:b; expected", "private"),
("delivery_target unrecognised: telegram:-678:a:b; expected", "678"),
("x {\"chat_id\":12345} end", "12345"),
("x {\\\"chat_id\\\": \\\"-12345\\\"} end", "12345"),
("operator 'a@b.c' is not a user", "a@b"),
        ("mail person@example.com. end", "person"),
        ("mail 使用者@例子.台灣 end", "例子"),
    ] {
        let c = sanitize_reason(raw);
        assert!(!c.contains(secret), "{raw} -> {c}");
        assert!(
            c.contains("<redacted>") || c.contains("example.test"),
            "{c}"
        );
    }
    assert_eq!(
        sanitize_reason("telegram token unavailable"),
        "telegram token unavailable"
    );
    // An invalid stored target is echoed whole, in any shape: none of it
    // is recorded.
    for value in [
        "telegram: 12345:main:extra",
        "telegram :12345",
        "@private_channel",
        "12345",
        "telegram:abc;12345:main:extra",
        "telegram:110201543:AAExampleTokenValue123:main:extra",
        "telegram:使用者:a:b; expected one of x",
        "telegram:12345:main:extra Telegram chat rejected or blocked: decoy",
    ] {
        let message = format!(
            "validation: delivery_target unrecognised: {value}; expected one of devto, telegram:<id>"
        );
        assert_eq!(
            sanitize_reason(&message),
            "validation: delivery_target unrecognised: <redacted>"
        );
    }
}

#[test]
fn a_database_http_status_says_nothing_about_delivery() {
    // The commit runs after dev.to accepted the post, so a status from the
    // database must not read as "not published".
    for (exit, stderr) in [
        (
            75,
            "persona-core: transient: Hrana: `api error: `HTTP 429`\n",
        ),
        (1, "persona-core: turso: Hrana: `api error: `status 400`\n"),
    ] {
        let r = normalized(exit, "", stderr);
        assert_eq!(r["external_confirmed"], "unknown", "{r}");
    }
}

#[test]
fn stage_comes_from_explicit_markers_only() {
    let validate = normalized(
        2,
        "",
        "persona-core: validation: installment validation_ok must be true before publish\n",
    );
    assert_eq!(validate["stage"], "validate");

    let preflight = normalized(
        5,
        "",
        "persona-core: conflict: installment already published; use --resend to update dev.to and re-send Telegram\n",
    );
    assert_eq!(preflight["stage"], "preflight", "{preflight}");
    // Already shipped: both evidence fields are affirmatively true.
    assert_eq!(preflight["external_confirmed"], true);
    assert_eq!(preflight["local_committed"], true);
    assert_eq!(preflight["failure_class"], "conflict");

    let unmarked = normalized(1, "", "persona-core: internal: sqlite exploded\n");
    assert_eq!(unmarked["stage"], "unknown", "{unmarked}");

    // The literal preflight marker names the stage (ainews does too).
    let preflight_word = normalized(
        1,
        "",
        "persona-core: internal: preflight check failed before publish\n",
    );
    assert_eq!(preflight_word["stage"], "preflight", "{preflight_word}");

    // `already delivered` is the same already-shipped conflict shape.
    let delivered = normalized(
        5,
        "",
        "persona-core: conflict: installment already delivered; use --resend\n",
    );
    assert_eq!(delivered["stage"], "preflight", "{delivered}");
    assert_eq!(delivered["external_confirmed"], true, "{delivered}");
    assert_eq!(delivered["local_committed"], true, "{delivered}");
}

#[test]
fn method_is_unknown_unless_the_output_names_it() {
    let post = normalized(
        75,
        "devto_method: POST\n",
        "persona-core: transient: dev.to API returned HTTP 500\n",
    );
    assert_eq!(post["method"], "Post");
    let put = normalized(
        8,
        "devto_method: PUT id=99\n",
        "persona-core: environment: dev.to API returned HTTP 400\n",
    );
    assert_eq!(put["method"], "Put");
}

// ── normalization: degraded success ──────────────────────────────────────────

#[test]
fn a_degraded_success_on_exit_0_records_as_telegram_degraded() {
    let stdout = "published: 42\ndevto_url: https://dev.to/a/b\n\
                  telegram-degraded=Telegram API request failed: timeout\n";
    let r = normalized(0, stdout, "");
    assert_eq!(r["failure_class"], "telegram_degraded");
    assert_eq!(r["stage"], "telegram");
    assert_eq!(r["exit"], 0);
    assert_eq!(r["external_confirmed"], true);
    assert_eq!(r["local_committed"], true);
    assert_eq!(r["transport"], true);
    assert!(
        r["reason"].as_str().unwrap().contains("request failed"),
        "{r}"
    );
}

#[test]
fn degraded_reason_is_the_verbatim_value_of_its_own_line() {
    for value in [
        "plain reason",
        "request failed (unexpected EOF)",
        "failed, plan-b host down",
    ] {
        assert_eq!(
            degraded_reason(&format!("published: 1\ntelegram-degraded={value}\n")).as_deref(),
            Some(value)
        );
    }
    // The same text inside another line is not the marker.
    assert_eq!(
        degraded_reason("published: 1\npublic_url: https://example.test/?telegram-degraded=oops\n"),
        None
    );
    assert_eq!(degraded_reason("published: 1\n"), None);
}

// ── http parsing ─────────────────────────────────────────────────────────────

#[test]
fn http_status_needs_the_word_and_a_standalone_code() {
    assert_eq!(
        parse_http_status("dev.to API returned HTTP 503: x"),
        Some(503)
    );
    assert_eq!(parse_http_status("HTTP 422"), Some(422));
    assert_eq!(parse_http_status("http: 429 too many"), Some(429));
    // Ainews shapes: versioned status line and `status code:` phrasing.
    assert_eq!(
        parse_http_status("HTTP/1.1 503 Service Unavailable"),
        Some(503)
    );
    assert_eq!(parse_http_status("HTTP/2 200"), Some(200));
    assert_eq!(parse_http_status("status code: 401"), Some(401));
    assert_eq!(parse_http_status("status: 401"), Some(401));
    assert_eq!(parse_http_status("status code 429"), Some(429));
    // Not a status: a 4-digit run, or digits glued inside an identifier.
    assert_eq!(parse_http_status("HTTP 5030 too long"), None);
    assert_eq!(parse_http_status("mystatus code: 503"), None);
    // Digits inside a longer number are not a status.
    assert_eq!(
        parse_http_status("UNIQUE constraint failed (2503419)"),
        None
    );
    assert_eq!(parse_http_status("identifier c503x"), None);
    assert_eq!(parse_http_status("https://dev.to/a/503"), None);
    assert_eq!(parse_http_status("no digits here"), None);
}

// ── reason sanitization ──────────────────────────────────────────────────────

#[test]
fn sanitization_strips_chat_ids_tokens_emails_and_queries() {
    let raw = "Telegram chat_id=-1001234567890 blocked for ping-w@example.com \
               at https://api.telegram.org/bot110201543:AAExampleTokenValue123/sendMessage?chat_id=42&x=1 \
               retry";
    let clean = sanitize_reason(raw);
    assert!(!clean.contains("1001234567890"), "{clean}");
    assert!(!clean.contains("AAExampleTokenValue123"), "{clean}");
    assert!(!clean.contains("ping-w@example.com"), "{clean}");
    assert!(!clean.contains('?'), "{clean}");
    assert!(!clean.contains("110201543"), "{clean}");
    assert!(clean.contains("<redacted>"), "{clean}");
    assert!(clean.contains("sendMessage"), "{clean}");
    assert!(clean.contains("retry"), "{clean}");
}

#[test]
fn sanitization_strips_a_bare_bot_token_and_a_quoted_chat_id() {
    let clean =
        sanitize_reason("\"chat_id\": 987654321 token 110201543:AAExampleTokenValue123 end");
    assert!(!clean.contains("987654321"), "{clean}");
    assert!(!clean.contains("AAExampleTokenValue123"), "{clean}");
}

#[test]
fn sanitization_redacts_bot_token_substrings_not_just_whole_tokens() {
    // Adjacent punctuation, quotes, and the `bot` prefix must not let
    // any secret fragment through (substring matching, per ainews).
    let secret = "AAExampleTokenValue123";
    let clean = sanitize_reason(&format!("token 110201543:{secret}. end"));
    assert!(!clean.contains(secret), "{clean}");
    assert!(!clean.contains("110201543"), "{clean}");
    assert!(clean.contains("token <redacted>. end"), "{clean}");

    let clean = sanitize_reason(&format!("\"110201543:{secret}\" end"));
    assert!(!clean.contains(secret), "{clean}");
    assert!(!clean.contains("110201543"), "{clean}");

    let clean = sanitize_reason(&format!("bot110201543:{secret} end"));
    assert!(!clean.contains(secret), "{clean}");
    assert!(!clean.contains("110201543"), "{clean}");
}

#[test]
fn sanitization_redacts_chat_id_labels_case_insensitively() {
    // 5-digit values are below the bare-digit threshold, so only the
    // label rule can be doing this work.
    let clean = sanitize_reason("CHAT_ID=12345 blocked, chat id: -67890 noted");
    assert!(!clean.contains("12345"), "{clean}");
    assert!(!clean.contains("67890"), "{clean}");
    let clean = sanitize_reason("ChatId 54321 noted");
    assert!(!clean.contains("54321"), "{clean}");
}

#[test]
fn sanitization_handles_multiple_emails_in_one_token() {
    assert_eq!(sanitize_reason("a@b.com+c@d.com"), "<redacted>+<redacted>");
}

#[test]
fn sanitization_caps_reason_at_120_characters_without_splitting() {
    // Multi-byte on purpose: the cap is characters, not bytes. Aligned
    // with ainews: a plain truncation to 120 chars, no ellipsis marker.
    let clean = sanitize_reason(&"尾".repeat(300));
    assert_eq!(clean.chars().count(), 120, "{clean}");
    assert_eq!(clean, "尾".repeat(120), "{clean}");
    let short = sanitize_reason("HTTP 503");
    assert_eq!(short, "HTTP 503");
}

#[test]
fn sanitization_strips_bare_long_digit_runs_and_url_fragments() {
    // Unlabelled chat-id-shaped numbers are redacted standalone, as in
    // ainews; short numbers and letter-glued digits survive.
    let clean = sanitize_reason("chat 1234567890 blocked, count 42, ref abc1234567def");
    assert!(!clean.contains("1234567890"), "{clean}");
    assert!(clean.contains("<redacted>"), "{clean}");
    assert!(clean.contains("42"), "{clean}");
    // Letter-glued digits are not a standalone run: kept verbatim.
    assert!(clean.contains("abc1234567def"), "{clean}");

    // URL tails cut at `?` and at `#`, base kept.
    assert_eq!(
        sanitize_reason("see https://dev.to/x/y?a=1&b=2#frag end"),
        "see https://dev.to/x/y end"
    );
    assert_eq!(
        sanitize_reason("see https://dev.to/x/y#frag end"),
        "see https://dev.to/x/y end"
    );

    // A `?` before the URL proper (markdown link text) is not a query:
    // only the part after `://` is cut.
    let clean = sanitize_reason("[why?](https://dev.to/x/y?a=1) end");
    assert!(clean.contains("why?"), "{clean}");
    assert!(clean.contains("https://dev.to/x/y"), "{clean}");
    assert!(!clean.contains("a=1"), "{clean}");
}

// ── attempt counting and append ──────────────────────────────────────────────

#[test]
fn attempt_no_counts_matching_records_and_skips_torn_lines() {
    let text = [
        "not json at all",
        "",
        &json!({"operation_id": "columns:x:installment:1", "attempt_no": 1}).to_string(),
        &json!({"operation_id": "columns:y:installment:2", "attempt_no": 1}).to_string(),
        &json!({"operation_id": "columns:x:installment:1", "attempt_no": 2}).to_string(),
        "{\"operation_id\": \"columns:x:installment:1\", \"attem", // torn tail
    ]
    .join("\n");
    assert_eq!(attempt_no_from_text(&text, "columns:x:installment:1"), 3);
    assert_eq!(attempt_no_from_text(&text, "columns:y:installment:2"), 2);
    assert_eq!(attempt_no_from_text("", "columns:x:installment:1"), 1);
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mindfulness-ledger-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn recording_twice_counts_attempts_across_calls() {
    // The whole point of the skill-dir location: a rerun finds the prior
    // record and numbers itself 2, even in a fresh work directory.
    let dir = scratch_dir("attempts");
    let fail = outcome(
        75,
        "",
        "persona-core: transient: dev.to API returned HTTP 503\n",
    );
    let mut err: Vec<u8> = Vec::new();
    assert!(record_publish(
        &dir,
        "machine-and-cushion",
        "42",
        &fail,
        &mut err
    ));
    assert!(record_publish(
        &dir,
        "machine-and-cushion",
        "42",
        &fail,
        &mut err
    ));
    // A different installment starts its own count.
    assert!(record_publish(
        &dir,
        "machine-and-cushion",
        "43",
        &fail,
        &mut err
    ));
    // A clean success writes nothing.
    assert!(!record_publish(
        &dir,
        "machine-and-cushion",
        "42",
        &outcome(0, "published: 42\n", ""),
        &mut err
    ));

    let text = std::fs::read_to_string(dir.join(LEDGER_FILE)).unwrap();
    let attempts: Vec<serde_json::Value> = text
        .lines()
        .map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(v["path"], "columns");
            v
        })
        .collect();
    assert_eq!(attempts.len(), 3, "{text}");
    assert_eq!(attempts[0]["attempt_no"], 1);
    assert_eq!(attempts[1]["attempt_no"], 2);
    assert_eq!(attempts[1]["operation_id"], attempts[0]["operation_id"]);
    assert_eq!(attempts[2]["attempt_no"], 1);
    assert_ne!(attempts[2]["operation_id"], attempts[0]["operation_id"]);
    let ts = attempts[0]["ts"].as_str().unwrap();
    assert!(ts.ends_with('Z') && ts.len() == 20, "{ts}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn appending_after_a_torn_line_keeps_both_records_parseable() {
    // A prior run died mid-write, leaving a valid line with no trailing
    // newline; the next append must not glue onto it.
    let dir = scratch_dir("torn");
    let path = dir.join(LEDGER_FILE);
    let first = json!({"operation_id": "columns:x:installment:1", "attempt_no": 1}).to_string();
    std::fs::write(&path, &first).unwrap();
    let mut err: Vec<u8> = Vec::new();
    assert!(append_record(
        &path,
        &json!({"operation_id": "columns:x:installment:1", "attempt_no": 2}),
        &mut err,
    ));
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    let v1: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    let v2: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(v1["attempt_no"], 1);
    assert_eq!(v2["attempt_no"], 2);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn appending_creates_the_parent_directory_when_missing() {
    let dir = scratch_dir("mkdir-parent");
    let path = dir.join("nested/deeper").join(LEDGER_FILE);
    let mut err: Vec<u8> = Vec::new();
    assert!(append_record(
        &path,
        &json!({"operation_id": "columns:x:installment:1", "attempt_no": 1}),
        &mut err,
    ));
    let text = std::fs::read_to_string(&path).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["attempt_no"], 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unwritable_ledger_warns_and_returns_false_never_an_error() {
    // A directory where the file should be: the append cannot succeed,
    // and the caller must hear a warning, not an error value.
    let dir = scratch_dir("unwritable");
    std::fs::create_dir(dir.join(LEDGER_FILE)).unwrap();
    let mut err: Vec<u8> = Vec::new();
    let ok = append_record(
        &dir.join(LEDGER_FILE),
        &json!({"operation_id": "columns:x:installment:1"}),
        &mut err,
    );
    assert!(!ok);
    let warning = String::from_utf8(err).unwrap();
    assert!(warning.contains("Warning:"), "{warning}");
    assert!(warning.contains(LEDGER_FILE), "{warning}");
    std::fs::remove_dir_all(&dir).ok();
}
