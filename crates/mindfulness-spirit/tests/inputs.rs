//! Material gathering, template filling, and config resolution.

use mindfulness_spirit::agent::{args, Output};
use mindfulness_spirit::config::{settings_from, ModelChoice, DEFAULT_COLUMN_SLUG};
use mindfulness_spirit::material::{
    is_chinese, material_text, parse_feed, prompt_items, quote, search_url, Item, QUERIES,
};
use mindfulness_spirit::prompt::{checklist, render};
use serde_json::json;
use std::collections::BTreeMap;

// ── query locale ─────────────────────────────────────────────────────────────

#[test]
fn a_query_with_any_cjk_character_is_chinese() {
    assert!(is_chinese("冥想 AI"));
    assert!(is_chinese("身心靈 科技"));
    assert!(!is_chinese("mindfulness AI"));
    assert!(!is_chinese(""));
}

#[test]
fn the_locale_follows_the_query_language() {
    // Sending the Chinese half of the query list to the US locale would return
    // the same English wire copy twice over.
    assert!(search_url("冥想 AI").contains("hl=zh-TW&gl=TW&ceid=TW:zh-Hant"));
    assert!(search_url("mindfulness AI").contains("hl=en-US&gl=US&ceid=US:en"));
}

#[test]
fn the_query_list_reaches_both_language_markets() {
    // Five English, three Chinese. Pinned rather than balanced: the ratio is
    // what has accumulated, and the thing worth protecting is that neither
    // side is empty — a feed that lost its Chinese queries would quietly stop
    // surfacing the Taiwanese coverage this column is written for.
    let chinese = QUERIES.iter().filter(|q| is_chinese(q)).count();
    assert_eq!((chinese, QUERIES.len() - chinese), (3, 5));
}

#[test]
fn a_query_is_percent_encoded_the_way_urllib_does_it() {
    assert_eq!(quote("mindfulness AI"), "mindfulness%20AI");
    assert_eq!(quote("冥想 AI"), "%E5%86%A5%E6%83%B3%20AI");
    // `quote` leaves `/` alone by default; encoding it would send a different
    // search than the Python does.
    assert_eq!(quote("a/b"), "a/b");
}

// ── feed parsing ─────────────────────────────────────────────────────────────

const FEED: &str = r#"<?xml version="1.0"?><rss><channel>
<title>Channel title, not an item</title>
<item><title>Alpha &amp; Beta</title><link>https://a/1</link><source url="x">Example News</source></item>
<item><title><![CDATA[Gamma]]></title><link>https://a/2</link></item>
<item><title>No link here</title></item>
<item><link>https://a/4</link></item>
<item><title>Fifth</title><link>https://a/5</link><source>Fifth Source</source></item>
<extension><item><title>Nested, not ours</title><link>https://nested/1</link></item></extension>
</channel></rss>"#;

#[test]
fn entities_resolve_and_the_source_is_read() {
    let items = parse_feed(FEED, 5);
    assert_eq!(items[0].0, "Alpha & Beta");
    assert_eq!(items[0].1, "https://a/1");
    assert_eq!(items[0].2, "Example News");
}

#[test]
fn a_missing_source_falls_back_to_google_news() {
    let items = parse_feed(FEED, 5);
    assert_eq!(items[1].2, "Google News");
}

#[test]
fn an_item_missing_a_title_or_a_link_is_skipped_not_half_used() {
    let links: Vec<&str> = parse_feed(FEED, 5)
        .iter()
        .map(|i| i.1.clone())
        .map(|s| Box::leak(s.into_boxed_str()) as &str)
        .collect();
    assert!(!links.contains(&"https://a/4"));
    assert_eq!(links.len(), 3);
}

#[test]
fn the_channel_title_is_not_mistaken_for_an_item() {
    // `./channel/item` is a path, not a search. A title one level up belongs
    // to the feed, not to a story.
    let titles: Vec<String> = parse_feed(FEED, 5).iter().map(|i| i.0.clone()).collect();
    assert!(
        !titles.iter().any(|t| t.contains("Channel title")),
        "{titles:?}"
    );
}

#[test]
fn an_item_nested_in_some_other_element_is_not_material() {
    // Extensions embed their own <item>. Matching on the tag name anywhere in
    // the tree, instead of on the path, quietly turns a feed's internals into
    // things the writer is asked to cite.
    let links: Vec<String> = parse_feed(FEED, 9).iter().map(|i| i.1.clone()).collect();
    assert!(!links.iter().any(|l| l.contains("nested")), "{links:?}");
}

#[test]
fn the_per_query_limit_is_honoured() {
    assert_eq!(parse_feed(FEED, 2).len(), 2);
}

#[test]
fn rubbish_yields_no_material_rather_than_an_error() {
    assert!(parse_feed("not xml", 5).is_empty());
    assert!(parse_feed("", 5).is_empty());
}

// ── numbering and rendering ──────────────────────────────────────────────────

fn items() -> Vec<Item> {
    vec![
        Item {
            id: 1,
            title: "測試標題".into(),
            url: "https://example.com/1".into(),
            source: "Example".into(),
        },
        Item {
            id: 2,
            title: "另一則".into(),
            url: "https://example.com/2".into(),
            source: "Google News".into(),
        },
    ]
}

#[test]
fn the_prompt_list_carries_the_number_the_writer_must_cite() {
    assert_eq!(
        prompt_items(&items()),
        "#1 [Example] 測試標題\n#2 [Google News] 另一則"
    );
}

#[test]
fn the_material_tsv_maps_each_number_back_to_its_url() {
    // persona-core reads this to turn `[來源 #N]` into a real link, so the
    // number, the source and the URL must line up column for column.
    assert_eq!(
        material_text(&items()),
        "1\tExample\thttps://example.com/1\n2\tGoogle News\thttps://example.com/2\n"
    );
}

#[test]
fn the_tsv_ends_with_a_newline_even_for_one_item() {
    assert!(material_text(&items()[..1]).ends_with('\n'));
}

// ── templates ────────────────────────────────────────────────────────────────

fn slots(pairs: &[(&'static str, &str)]) -> BTreeMap<&'static str, String> {
    pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
}

#[test]
fn every_named_slot_is_filled() {
    let out = render(
        "voice={voice}\nplan={plan}",
        &slots(&[("voice", "V"), ("plan", "P")]),
    )
    .unwrap();
    assert_eq!(out, "voice=V\nplan=P");
}

#[test]
fn a_slot_the_caller_did_not_supply_is_an_error_not_a_blank() {
    // A silently-empty topic block produces an article that reads fine and is
    // no longer part of a series — which is exactly the failure that went
    // unnoticed for six weeks.
    let e = render("{topic_block}", &slots(&[])).unwrap_err();
    assert!(e.contains("topic_block"), "{e}");
}

#[test]
fn an_unbalanced_brace_is_an_error() {
    assert!(render("{unclosed", &slots(&[])).is_err());
}

#[test]
fn the_checklist_splices_the_draft_without_interpreting_it() {
    // Model output routinely contains braces; a format-style pass over it
    // would try to read them as slots.
    let out = checklist(
        "review this:\n{{WRITER_OUTPUT}}\nend",
        "draft with {braces} and {{more}}",
    );
    assert_eq!(out, "review this:\ndraft with {braces} and {{more}}\nend");
}

// ── settings ─────────────────────────────────────────────────────────────────

#[test]
fn a_persona_is_required() {
    let e = settings_from(&json!({"skills": {"mindfulness_spirit": {}}})).unwrap_err();
    assert!(e.contains("persona_slug"), "{e}");
    assert!(settings_from(&json!({})).is_err());
}

#[test]
fn the_column_comes_from_config_when_it_is_set() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w", "column_slug": "season-3"}}
    }))
    .unwrap();
    assert_eq!(s.column_slug, "season-3");
}

#[test]
fn an_unset_column_falls_back_to_the_current_season() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w"}}
    }))
    .unwrap();
    assert_eq!(s.column_slug, DEFAULT_COLUMN_SLUG);
}

#[test]
fn a_blank_column_is_treated_as_unset_rather_than_as_a_slug() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w", "column_slug": "   "}}
    }))
    .unwrap();
    assert_eq!(s.column_slug, DEFAULT_COLUMN_SLUG);
}

#[test]
fn publish_defaults_on_and_the_cover_url_is_optional() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w"}}
    }))
    .unwrap();
    assert!(s.publish);
    assert_eq!(s.main_image_url, None);
}

// ── checklist reviewer ───────────────────────────────────────────────────────

#[test]
fn no_reviewer_is_configured_unless_asked_for() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w"}}
    }))
    .unwrap();
    assert_eq!(s.reviewer, None);
}

#[test]
fn the_reviewer_comes_from_a_provider_and_model_pair() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {
            "persona_slug": "ping-w",
            "checklist_provider": "anthropic",
            "checklist_model": "claude-opus-5-5"
        }}
    }))
    .unwrap();
    assert_eq!(
        s.reviewer,
        Some(ModelChoice {
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into()
        })
    );
}

#[test]
fn half_a_reviewer_pair_is_an_error_not_the_default() {
    for half in [
        json!({"persona_slug": "ping-w", "checklist_provider": "anthropic"}),
        json!({"persona_slug": "ping-w", "checklist_model": "claude-opus-5-5"}),
    ] {
        let e = settings_from(&json!({"skills": {"mindfulness_spirit": half}})).unwrap_err();
        assert!(e.contains("checklist_provider"), "{e}");
    }
}

#[test]
fn a_reviewer_key_that_is_not_a_string_is_named_in_the_error() {
    for (bad, key) in [
        (
            json!({"persona_slug": "ping-w", "checklist_provider": "anthropic", "checklist_model": 5}),
            "checklist_model",
        ),
        (
            json!({"persona_slug": "ping-w", "checklist_provider": true, "checklist_model": "m"}),
            "checklist_provider",
        ),
        (
            json!({"persona_slug": "ping-w", "checklist_provider": ["a"], "checklist_model": {"m": 1}}),
            "checklist_provider",
        ),
    ] {
        let e = settings_from(&json!({"skills": {"mindfulness_spirit": bad}})).unwrap_err();
        assert!(e.contains(&format!("{key} must be a string")), "{e}");
    }
}

#[test]
fn a_null_reviewer_pair_reads_as_unset() {
    let s = settings_from(&json!({"skills": {"mindfulness_spirit":
        {"persona_slug": "ping-w", "checklist_provider": null, "checklist_model": null}}}))
    .unwrap();
    assert!(s.reviewer.is_none());
}

#[test]
fn the_agent_argv_names_the_model_only_when_one_is_chosen() {
    // Changed rule: `--no-tools` follows `--isolated` in every call, chosen
    // model or not — the material is already in the prompt, and a writer
    // left browsing timed out instead of writing.
    assert_eq!(
        args("P", None),
        ["agent", "--isolated", "--no-tools", "-m", "P"]
    );
    let c = ModelChoice {
        provider: "anthropic".into(),
        model: "claude-opus-5-5".into(),
    };
    assert_eq!(
        args("P", Some(&c)),
        [
            "agent",
            "--isolated",
            "--no-tools",
            "--provider",
            "anthropic",
            "--model",
            "claude-opus-5-5",
            "-m",
            "P"
        ]
    );
}

// ── pinned writer ────────────────────────────────────────────────────────────

#[test]
fn no_writer_is_configured_unless_asked_for() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {"persona_slug": "ping-w"}}
    }))
    .unwrap();
    assert_eq!(s.writer, None);
    assert_eq!(s.reviewer, None);
}

#[test]
fn the_writer_comes_from_a_provider_and_model_pair() {
    let s = settings_from(&json!({
        "skills": {"mindfulness_spirit": {
            "persona_slug": "ping-w",
            "writer_provider": " minimax ",
            "writer_model": "MiniMax-M3"
        }}
    }))
    .unwrap();
    assert_eq!(
        s.writer,
        Some(ModelChoice {
            provider: "minimax".into(),
            model: "MiniMax-M3".into()
        })
    );
}

#[test]
fn half_a_writer_pair_is_an_error_naming_both_keys() {
    for half in [
        json!({"persona_slug": "ping-w", "writer_provider": "minimax"}),
        json!({"persona_slug": "ping-w", "writer_model": "MiniMax-M3"}),
    ] {
        let e = settings_from(&json!({"skills": {"mindfulness_spirit": half}})).unwrap_err();
        assert!(e.contains("writer_provider"), "{e}");
        assert!(e.contains("writer_model"), "{e}");
    }
}

#[test]
fn a_writer_key_that_is_not_a_string_is_named_in_the_error() {
    for (bad, key) in [
        (
            json!({"persona_slug": "ping-w", "writer_provider": "minimax", "writer_model": 5}),
            "writer_model",
        ),
        (
            json!({"persona_slug": "ping-w", "writer_provider": true, "writer_model": "m"}),
            "writer_provider",
        ),
    ] {
        let e = settings_from(&json!({"skills": {"mindfulness_spirit": bad}})).unwrap_err();
        assert!(e.contains(&format!("{key} must be a string")), "{e}");
    }
}

#[test]
fn a_null_or_blank_writer_pair_reads_as_unset() {
    for pair in [
        json!({"persona_slug": "ping-w", "writer_provider": null, "writer_model": null}),
        json!({"persona_slug": "ping-w", "writer_provider": "  ", "writer_model": ""}),
    ] {
        let s = settings_from(&json!({"skills": {"mindfulness_spirit": pair}})).unwrap();
        assert!(s.writer.is_none());
    }
}

// ── failure reasons ──────────────────────────────────────────────────────────

fn output(code: i32, stderr: &str) -> Output {
    Output {
        code,
        stdout: String::new(),
        stderr: stderr.to_string(),
    }
}

#[test]
fn failure_reason_drops_info_lines_and_keeps_the_trailing_error() {
    // nullclaw prints its `info(...)` timing lines first and the real error
    // LAST; taking the first 500 chars kept the timings and lost the cause.
    let r = output(
        1,
        "info(agent done in 12s)\ninfo(tokens: 9)\nerror: NoResponseContent\n",
    )
    .failure_reason();
    assert!(r.contains("error: NoResponseContent"), "{r}");
    assert!(!r.contains("info("), "{r}");
    assert!(!r.contains('\n'), "{r}");
}

#[test]
fn failure_reason_joins_to_one_line_and_keeps_the_last_500_chars() {
    // Multi-byte on purpose: cutting by bytes would split a character, and
    // taking the FIRST 500 chars would keep this head and lose the tail.
    let stderr = format!("info(x)\n{}\n{}", "頭".repeat(100), "尾".repeat(600));
    let r = output(2, &stderr).failure_reason();
    assert!(!r.contains('\n'), "{r}");
    assert!(
        r.chars().count() <= "exit code 2: ".chars().count() + 500,
        "{r}"
    );
    assert!(r.ends_with(&"尾".repeat(500)), "{r}");
    assert!(!r.contains("頭"), "{r}");

    // What is left is joined with a space so it stays one line.
    let r = output(1, "error: first part\nsecond part\n").failure_reason();
    assert!(r.contains("first part second part"), "{r}");
}

#[test]
fn failure_reason_with_only_info_lines_is_just_the_exit_code() {
    assert_eq!(
        output(3, "info(a)\ninfo(b)\n").failure_reason(),
        "exit code 3"
    );
    assert_eq!(output(4, "").failure_reason(), "exit code 4");
    assert_eq!(output(5, "   \n\n").failure_reason(), "exit code 5");
}

/// 2026-12-17: the plan named a reporter by surname only and the writer
/// model invented a wrong given name. Both shipped prompts must forbid it.
#[test]
fn the_shipped_prompts_forbid_inventing_names() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../mindfulness-spirit/prompts"
    );
    let read = |name: &str| std::fs::read_to_string(format!("{dir}/{name}")).unwrap();
    assert!(read("writer.md.tmpl").contains("只給姓氏就只寫姓氏"));
    assert!(read("checklist.md.tmpl").contains("不可新增原稿沒有的人名"));
}
