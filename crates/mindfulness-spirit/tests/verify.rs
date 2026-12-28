//! The gate between a draft and the reader. Every case here is a shape that
//! reached readers in the first four articles of the 2026-12 season, or a way
//! for the checker to be satisfied without having checked.

use mindfulness_spirit::agent::Output;
use mindfulness_spirit::config::ModelChoice;
use mindfulness_spirit::fulltext::{byline, clip_bytes, load, paragraphs, readable, save, Source};
use mindfulness_spirit::material::{parse_queries, parse_selection, Item};
use mindfulness_spirit::pipeline::{sign, verified, MIN_BODY_CHARS};
use mindfulness_spirit::prompt::splice;
use mindfulness_spirit::verify::{
    add_citations, apply_fixes, delete, problems, sentences, shape_problems, without_signature};
use std::cell::RefCell;

fn source(id: usize, title: &str, text: &str) -> Source {
    Source {
        item: Item {
            id,
            title: title.into(),
            url: format!("https://example.com/{id}"),
            source: "Example".into(),
        },
        text: text.into(),
    }
}

fn sources() -> Vec<Source> {
    vec![
        source(
            1,
            "Pope speaks on machines",
            "Pope Leo XIV said that machines do not have a real inner life.",
        ),
        source(
            2,
            "A prize week",
            "Thomas Nagel called the idea \u{201c}ridiculous\u{201d} in an interview.",
        ),
    ]
}

fn why(article: &str, reply: &str) -> Vec<String> {
    problems(&sentences(article), &sources(), reply)
        .into_iter()
        .map(|p| p.why)
        .collect()
}

#[test]
fn a_sentence_backed_by_words_from_its_own_source_passes() {
    assert!(why(
        "教宗良十四世說，機器沒有真正的內在。[來源 #1]",
        "S1 | fact | #1: machines do not have a real inner life",
    )
    .is_empty());
}

#[test]
fn evidence_that_is_not_in_the_source_does_not_count() {
    let w = why(
        "教宗方濟各說，機器沒有意識。[來源 #1]",
        "S1 | fact | #1: Pope Francis said that machines have no consciousness",
    );
    assert!(w[0].contains("不在來源 #1"), "{w:?}");
}

#[test]
fn evidence_from_another_report_does_not_support_the_cited_one() {
    let w = why(
        "內格爾說這個想法荒謬。[來源 #1]",
        "S1 | fact | #2: Thomas Nagel called the idea \"ridiculous\"",
    );
    assert!(w[0].contains("依據出自別的來源"), "{w:?}");
}

#[test]
fn quote_marks_and_spacing_do_not_decide_a_match_and_an_ellipsis_joins_two_parts() {
    assert!(why(
        "內格爾在訪談中說這個想法荒謬。[來源 #2]",
        "S1 | fact | #2: Thomas Nagel  called the idea 'ridiculous' … ridiculous in an interview",
    )
    .is_empty());
}

#[test]
fn a_few_words_are_too_little_evidence() {
    assert_eq!(why("良十四世說了話。[來源 #1]", "S1 | fact | #1: Pope Leo").len(), 1);
}

#[test]
fn a_short_chinese_clause_is_evidence_and_a_bare_phrase_is_not() {
    let zh = [source(1, "題", "靠著信仰的幫助，我們可以操練溫柔與節制，竭力活出教導。")];
    let left = |q: &str| {
        problems(&sentences("他談操練。[來源 #1]"), &zh, &format!("S1 | fact | #1: {q}")).len()
    };
    assert_eq!(left("我們可以操練溫柔與節制"), 0);
    assert_eq!(left("可以操練溫柔與節"), 0);
    assert_eq!(left("可以操練溫柔與"), 1);
    assert_eq!(left("我們應該操練溫柔與節制"), 1);
}

#[test]
fn a_report_title_counts_as_evidence() {
    assert!(why("〈A prize week〉。[來源 #2]", "S1 | fact | #2: Example A prize week").is_empty());
}

#[test]
fn a_sentence_the_checker_skipped_is_a_problem() {
    let w = why("你怎麼看？那我呢？", "S1 | opinion");
    assert_eq!(w, ["核對時漏掉這一句"]);
}

#[test]
fn an_empty_or_chatty_reply_settles_nothing() {
    assert_eq!(why("你怎麼看？那我呢？", "全部正確，可以發布。").len(), 2);
}

#[test]
fn a_cited_sentence_cannot_be_waved_through_as_opinion() {
    assert_eq!(why("他這樣說。[來源 #1]", "S1 | opinion").len(), 1);
}

#[test]
fn a_bad_ruling_is_not_erased_by_a_second_line_for_the_same_sentence() {
    let w = why("他這樣說。", "S1 | bad | 人名錯誤\nS1 | opinion");
    assert_eq!(w, ["人名錯誤"]);
    // Nor is a quote that would have failed.
    let w = why("他這樣說。", "S1 | fact | #1: invented words here\nS1 | opinion");
    assert_eq!(w.len(), 1, "{w:?}");
}

#[test]
fn a_ruling_that_does_not_parse_whole_is_not_a_pass() {
    let real = "S1 | fact | #1: machines do not have a real inner life";
    assert_eq!(why("他說。", &format!("{real} || 2: invented")).len(), 1);
    assert_eq!(why("他說。", "S1 | opinion | 來源裡找不到這句").len(), 1);
    assert_eq!(why("他說。[來源 #99999999999999999999999]", real).len(), 1);
}

#[test]
fn an_article_needs_its_own_title_and_no_typed_links() {
    assert!(shape_problems("# 標題\n\n正文。[來源 #1]").is_empty());
    for bad in [
        "",
        "正文沒有標題。",
        "# \n正文",
        "# 標題\n真的。[點此](HTTPS://evil.example/x)",
        "# 標題\n見 https://evil.example/x",
    ] {
        assert_eq!(shape_problems(bad).len(), 1, "{bad}");
    }
}

#[test]
fn a_source_the_writer_was_never_given_is_refused() {
    let reply = "S1 | fact | #1: machines do not have a real inner life";
    assert!(why("他這樣說。[來源 #7]", reply)[0].contains("#7"));
}

#[test]
fn a_citation_stays_with_the_sentence_it_follows() {
    assert_eq!(
        sentences("# 標題\n\n甲說「好。」[來源 #1][來源 #2] 乙不同意！"),
        ["# 標題", "甲說「好。」[來源 #1][來源 #2]", "乙不同意！"]
    );
}

#[test]
fn only_a_closing_italic_block_is_left_out_of_the_check() {
    assert_eq!(without_signature("正文。\n\n---\n\n*—— Ping*\n\n*聲明*\n"), "正文。");
    let hidden = "正文。\n\n---\n\n*—— Ping*\n\n多出來的一段。";
    assert_eq!(without_signature(hidden), hidden);
}

// ── check, correct, check again ─────────────────────────────────────────

fn ok(stdout: String) -> Output {
    Output {
        code: 0,
        stdout,
        stderr: String::new(),
    }
}

/// One long opinion sentence, so the length floor is met.
fn long(tail: &str) -> String {
    format!("# {}。\n{tail}", "想".repeat(MIN_BODY_CHARS))
}

fn gate(body: &str, checks: Vec<Output>, rewrite: Output) -> (Result<String, String>, usize) {
    let checks = RefCell::new(checks);
    let rewrites = RefCell::new(0);
    let r = verified(
        body,
        &sources(),
        "{{SOURCES}}{{ARTICLE}}",
        "{{PROBLEMS}}{{SOURCES}}{{ARTICLE}}",
        &|_| checks.borrow_mut().remove(0),
        &|_| {
            *rewrites.borrow_mut() += 1;
            rewrite.clone()
        },
        &|_, _| Ok(()),
    );
    let n = *rewrites.borrow();
    (r, n)
}

#[test]
fn a_clean_first_check_is_published_without_a_rewrite() {
    let body = long("");
    let (r, n) = gate(&body, vec![ok("S1 | opinion".into())], ok(String::new()));
    assert_eq!((r, n), (Ok(body), 0));
}

#[test]
fn a_rewrite_is_checked_again_and_its_text_is_what_goes_out() {
    let fixed = long("改好了。");
    let (r, n) = gate(
        &long("錯的。"),
        vec![
            ok("S1 | opinion\nS2 | bad | 錯".into()),
            ok("S1 | opinion\nS2 | opinion".into()),
        ],
        ok("P1 | 改好了。".into()),
    );
    assert_eq!((r, n), (Ok(fixed), 1));
}

/// As `gate`, with one reply per rewrite.
fn gate_with(checks: Vec<Output>, rewrites: &[&str]) -> (Result<String, String>, usize) {
    let checks = RefCell::new(checks);
    let n = RefCell::new(0);
    let r = verified(
        &long("錯的。"),
        &sources(),
        "{{SOURCES}}{{ARTICLE}}",
        "{{PROBLEMS}}{{SOURCES}}{{ARTICLE}}",
        &|_| checks.borrow_mut().remove(0),
        &|_| {
            *n.borrow_mut() += 1;
            ok(rewrites[*n.borrow() - 1].into())
        },
        &|_, _| Ok(()),
    );
    let n = *n.borrow();
    (r, n)
}

fn bad() -> Output {
    ok("S1 | opinion\nS2 | bad | 人名錯誤".into())
}

#[test]
fn an_article_still_wrong_after_two_corrections_is_held_and_names_the_sentence() {
    let title = || ok("S1 | bad | 標題沒有依據\nS2 | opinion".into());
    let (r, n) = gate_with(
        vec![title(), title(), title()],
        &["P1 | # 還是錯。", "P1 | # 又錯。"],
    );
    let e = r.unwrap_err();
    assert!(e.contains("又錯。") && e.contains("標題沒有依據"), "{e}");
    assert_eq!(n, 2);
}

/// 2026-12-28: the replacement for a bad sentence was itself a new claim.
#[test]
fn a_sentence_still_wrong_after_one_rewrite_is_deleted_and_the_rest_checked_again() {
    let clean = ok("S1 | opinion".into());
    let (r, n) = gate_with(vec![bad(), bad(), clean], &["P1 | 還是錯。"]);
    assert_eq!((r, n), (Ok(long("")), 1));
    let (r, _) = gate_with(
        vec![bad(), bad(), ok("S1 | bad | 少了前一句就不對".into())],
        &["P1 | 還是錯。"],
    );
    assert!(r.unwrap_err().contains("少了前一句"));
}

/// 「我們不該說：…！…」 minus its first half would be advice in our own voice.
#[test]
fn half_a_quotation_left_by_a_deletion_is_held() {
    let quote = long("我們不該說：「它可以治病！靜坐就好。」");
    let checks = RefCell::new(vec![
        ok("S1 | opinion\nS2 | bad | 沒有依據\nS3 | opinion".into()),
        ok("S1 | opinion\nS2 | bad | 沒有依據\nS3 | opinion".into()),
        ok("S1 | opinion\nS2 | opinion".into()),
    ]);
    let r = verified(
        &quote,
        &sources(),
        "{{SOURCES}}{{ARTICLE}}",
        "{{PROBLEMS}}{{SOURCES}}{{ARTICLE}}",
        &|_| checks.borrow_mut().remove(0),
        &|_| ok("P1 | 我們不該這樣說：「它一定可以治病！".into()),
        &|_, _| Ok(()),
    );
    assert!(r.unwrap_err().contains("引號不成對"));
}

#[test]
fn a_flagged_heading_does_not_save_a_flagged_sentence_from_deletion() {
    let both = || ok("S1 | bad | 標題錯\nS2 | bad | 人名錯誤".into());
    let (r, n) = gate_with(
        vec![both(), both(), ok("S1 | opinion".into())],
        &["P1 | # 甲。\nP2 | 還是錯。", &format!("P1 | {}", long(""))],
    );
    assert_eq!((r, n), (Ok(long("")), 2));
}

#[test]
fn deleting_from_a_list_keeps_the_step_and_leaves_no_bare_marker() {
    let article = "# 題\n\n- 甲錯。乙對。\n- 丙錯。\n- 丁對。";
    let p = problems(
        &sentences(article),
        &[],
        "S1 | opinion\nS2 | bad | x\nS3 | opinion\nS4 | bad | y\nS5 | opinion",
    );
    let out = delete(article, &p);
    assert!(out.starts_with("# 題\n\n- 乙對。\n"), "{out}");
    assert!(out.ends_with("- 丁對。") && out.matches("- ").count() == 2, "{out}");
}

/// Otherwise the same words would go before the checker until it said yes.
#[test]
fn a_rewrite_that_changes_nothing_gets_no_second_opinion() {
    let clean = ok("S1 | opinion\nS2 | opinion".into());
    let (r, n) = gate_with(vec![bad(), clean], &["全部改好了"]);
    assert!(r.unwrap_err().contains("人名錯誤"));
    assert_eq!(n, 1);
}

#[test]
fn a_checker_that_did_not_run_is_never_a_pass() {
    let down = Output {
        code: 1,
        stdout: "S1 | opinion".into(),
        stderr: "error: ResponseTruncated".into(),
    };
    let (r, _) = gate(&long(""), vec![down], ok(String::new()));
    assert!(r.unwrap_err().contains("ResponseTruncated"));
}

#[test]
fn an_article_with_little_left_is_held() {
    let (r, _) = gate("# 短。", vec![ok("S1 | opinion".into())], ok(String::new()));
    assert!(r.is_err());
}

#[test]
fn the_signature_and_the_ai_note_are_added_by_the_program() {
    let c = ModelChoice {
        provider: "anthropic".into(),
        model: "claude-x".into(),
    };
    let signed = sign("談 Anthropic。", "*—— Ping*\n", &c);
    assert!(signed.starts_with("談 Anthropic。\n\n---\n\n*—— Ping*\n\n*本文由 AI 起草"));
    assert!(signed.contains("是 Anthropic 開發的模型"));
    assert!(!sign("談茶。", "*—— Ping*", &c).contains("Anthropic"));
    assert!(sign("甲。[來源 #1][來源 #2]", "*—— Ping*", &c).starts_with("甲。[來源 #1] [來源 #2]"));
    // Nobody reads it first, so it must not claim that anyone did.
    assert!(!signed.contains("審閱"));
}

#[test]
fn a_correction_touches_the_named_sentences_and_nothing_else() {
    let article = "# 題\n\n甲錯。乙對。\n\n丙錯。\n\n丁對。";
    let sents = sentences(article);
    let p = problems(&sents, &[], "S1 | opinion\nS2 | bad | x\nS3 | opinion\nS4 | bad | y\nS5 | opinion");
    let reply = "好的：\nP1 | 甲改了。\nP2 | 刪除\nP9 | 亂寫\nP3 | 乙也想改。";
    assert_eq!(apply_fixes(article, &p, reply), "# 題\n\n甲改了。乙對。\n\n丁對。");
    assert_eq!(apply_fixes(article, &p, "全部改好了"), article);
}

#[test]
fn a_line_with_facts_and_no_source_gets_the_ones_it_was_checked_against() {
    let article = "# 題\n\n甲說。乙說。\n\n丙說。[來源 #1]\n\n你呢？";
    let reply = "S1 | fact | #1: x\nS2 | fact | #2: x\nS3 | fact | #1: y || #2: z\nS4 | fact | #2: x\nS5 | opinion";
    assert_eq!(
        add_citations(article, reply),
        "# 題\n\n甲說。乙說。[來源 #1][來源 #2]\n\n丙說。[來源 #1]\n\n你呢？"
    );
}

#[test]
fn list_steps_from_one_source_are_marked_once() {
    let article = "# 題\n\n步驟如下：甲說。[來源 #1]\n\n- 一。\n- 二。\n- 三。\n\n1. 四。\n2. 五。\n\n丙說。";
    let reply = "S1 | opinion\nS2 | fact | #1: x\nS3 | fact | #1: x\nS4 | fact | #1: x\nS5 | fact | #2: x\n\
                 S6 | fact | #2: x\nS7 | fact | #2: x\nS8 | fact | #2: x";
    let out = add_citations(article, reply);
    assert!(out.contains("- 一。\n- 二。\n- 三。[來源 #2]\n"), "{out}");
    assert!(out.ends_with("1. 四。\n2. 五。\n\n丙說。[來源 #2]"), "{out}");
}

// ── reading pages ────────────────────────────────────────────────────────────

#[test]
fn a_page_yields_its_paragraphs_and_not_its_menus_or_scripts() {
    let html = "<nav><p>Home News Opinion Sports Weather Video</p></nav><script>var p='<p>not text at all, really not</p>'</script>\
<p>The first paragraph&#8217;s text is <b>long</b> enough to keep.</p><p>Share</p>";
    assert_eq!(
        paragraphs(html),
        "The first paragraph\u{2019}s text is long enough to keep."
    );
}

#[test]
fn a_teaser_and_a_declared_paywall_are_not_sources() {
    let long = format!("<p>{}</p>", "word ".repeat(400));
    assert!(readable(&long).is_ok());
    assert!(readable("<p>Subscribe to read the rest of this report.</p>").is_err());
    let walled = format!(
        r#"<script type="application/ld+json">{{"@type":"NewsArticle","isAccessibleForFree":false}}</script>{long}"#
    );
    assert_eq!(readable(&walled), Err("paywalled"));
}

#[test]
fn the_byline_and_date_come_from_the_page_metadata() {
    let ld = r#"<script type="application/ld+json">{"@graph":[{"@type":"WebPage"},{"@type":"NewsArticle","datePublished":"2026-09-29T09:00:00Z","author":[{"name":"Elizabeth Dias"}]}]}</script>"#;
    assert_eq!(
        byline(ld).unwrap(),
        "作者：Elizabeth Dias 發表日期：2026-09-29"
    );
    let meta = r#"<meta content="A. Writer" name="author"><meta property="article:published_time" content="2026-10-05T01:02:03Z">"#;
    assert_eq!(byline(meta).unwrap(), "作者：A. Writer 發表日期：2026-10-05");
    assert_eq!(
        byline(r#"<meta name="author" content="Ann O'Connor">"#).unwrap(),
        "作者：Ann O'Connor"
    );
    assert_eq!(byline("<p>x</p>"), None);
}

#[test]
fn clipping_never_splits_a_character() {
    assert_eq!(clip_bytes("有情", 4), "有");
    assert_eq!(clip_bytes("ab", 4), "ab");
}

#[test]
fn saved_sources_read_back_the_same() {
    let dir = std::env::temp_dir().join(format!("mindfulness-sources-{}", std::process::id()));
    save(&dir, &sources()).unwrap();
    assert_eq!(load(&dir).unwrap(), sources());
    std::fs::remove_dir_all(&dir).unwrap();
}

// ── choosing material ────────────────────────────────────────────────────────

#[test]
fn queries_and_picks_are_read_from_the_reply_and_invented_numbers_dropped() {
    assert_eq!(
        parse_queries("好的\nQ: polite chatbots\nQ: \"對 AI 說謝謝\"\nQ:\n"),
        ["polite chatbots", "對 AI 說謝謝"]
    );
    let items: Vec<Item> = sources().into_iter().map(|s| s.item).collect();
    let picked = parse_selection("2, 9, 1, 2", &items);
    assert_eq!(picked.iter().map(|i| i.id).collect::<Vec<_>>(), [2, 1]);
}

#[test]
fn a_marker_inside_a_web_page_is_not_expanded() {
    assert_eq!(
        splice("{{A}}-{{B}}", &[("A", "{{B}}"), ("B", "b")]).unwrap(),
        "{{B}}-b"
    );
    assert!(splice("{{C}}", &[]).is_err());
}

#[test]
fn frontmatter_holds_the_title_once_and_tags_only_when_the_column_has_them() {
    use mindfulness_spirit::pipeline::{column_tags, with_frontmatter};
    let text = with_frontmatter("# 說\"謝謝\" [來源 #2]\u{2028}\n\n第一段。\n", Some("ai, ethics")).unwrap();
    assert_eq!(
        text,
        "---\ntitle: \"說\\\"謝謝\\\"\"\npublished: true\ntags: ai, ethics\n---\n\n第一段。\n"
    );
    let text = with_frontmatter("# 題\n內文", None).unwrap();
    assert_eq!(text, "---\ntitle: \"題\"\npublished: true\n---\n\n內文");
    assert!(with_frontmatter("沒有標題", None).is_err());

    assert_eq!(column_tags("id: 3\ntags: ai, ethics\ninstallments:\n"), Some("ai, ethics"));
    assert_eq!(column_tags("id: 3\ninstallments:\ntags: x\n  title_hint: tags: y\n"), None);
}
