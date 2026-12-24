//! Tests for the reply gates.

use news::validate::*;
use std::collections::HashSet;

fn nums(v: &[u32]) -> HashSet<u32> { v.iter().copied().collect() }

// ── marker parsing ───────────────────────────────────────────────────────────

#[test]
fn a_leading_marker_is_read_with_or_without_a_bullet() {
    assert_eq!(leading_marker("#3 台積電法說"), Some(3));
    assert_eq!(leading_marker("- #3 台積電法說"), Some(3));
    assert_eq!(leading_marker("  -  #12 x"), Some(12));
}

#[test]
fn a_marker_followed_by_a_comma_is_prose_not_a_marker() {
    // A model writing "見 #3, #7 兩則" would otherwise have its prose counted
    // as a marked bullet.
    assert_eq!(leading_marker("#3, #7 兩則相關"), None);
}

#[test]
fn a_marker_running_into_a_word_is_not_a_marker() {
    assert_eq!(leading_marker("#3rd quarter results"), None);
}

#[test]
fn a_marker_elsewhere_in_the_line_does_not_count() {
    assert_eq!(leading_marker("台積電 #3 法說"), None);
}

#[test]
fn stripping_removes_the_marker_and_the_bullet() {
    assert_eq!(strip_marker_prefix("- #3  台積電法說"), "台積電法說");
    assert_eq!(strip_marker_prefix("台積電法說"), "台積電法說");
}

// ── bullet extraction ────────────────────────────────────────────────────────

#[test]
fn horizontal_rules_are_not_bullets() {
    assert!(news_bullet_lines("---\n--\n***").is_empty());
}

#[test]
fn the_no_news_placeholder_is_not_a_bullet() {
    // Nine call sites treat an empty result as "route to the placeholder".
    // Counting the placeholder itself would make that test never fire.
    assert!(news_bullet_lines("- 今日無相關新聞").is_empty());
}

#[test]
fn an_ellipsis_continuation_is_not_a_bullet() {
    assert!(news_bullet_lines("- ...續前").is_empty());
}

#[test]
fn reasoning_prose_is_invisible_to_the_bullet_list_but_visible_to_the_shape_gate() {
    // The two helpers mean different things and this is the case that shows it.
    // A reply that is only chain-of-thought must yield no bullets (so the
    // placeholder path runs) while still failing the shape gate (so it is never
    // delivered as a digest).
    let cot = "Let me think about which items matter.\nThe first is clearly the most important.";
    assert!(news_bullet_lines(cot).is_empty());
    assert_eq!(content_lines(cot).len(), 2);
    assert!(!shape_ok(cot, &nums(&[1, 2])));
}

#[test]
fn bracket_instrumentation_is_not_content() {
    // Stripped later during link attachment; failing the gate on it would
    // reject good replies.
    assert!(content_lines("[trace: x]").is_empty());
}

#[test]
fn a_bold_heading_is_framing_not_content() {
    assert!(content_lines("**產業動態**").is_empty());
}

// ── shape gate ───────────────────────────────────────────────────────────────

#[test]
fn every_content_line_must_carry_a_known_marker() {
    assert!(shape_ok("- #1 甲\n- #2 乙", &nums(&[1, 2])));
}

#[test]
fn a_marker_naming_an_item_we_never_offered_fails() {
    // The model invented an id, so its mapping back to a source is a guess.
    assert!(!shape_ok("- #1 甲\n- #9 乙", &nums(&[1, 2])));
}

#[test]
fn one_unmarked_line_fails_the_whole_reply() {
    assert!(!shape_ok("- #1 甲\n- 乙沒有標記", &nums(&[1, 2])));
}

#[test]
fn an_empty_reply_fails_rather_than_vacuously_passing() {
    // A model that returned nothing has not passed a shape check.
    assert!(!shape_ok("", &nums(&[1])));
    assert!(!shape_ok("\n\n---\n", &nums(&[1])));
}

// ── marker stats and order ───────────────────────────────────────────────────

#[test]
fn marker_stats_count_only_known_ids() {
    assert_eq!(marker_stats("- #1 甲\n- #9 乙", &nums(&[1, 2])), (1, 2));
}

#[test]
fn marker_ids_come_back_in_the_models_order_without_repeats() {
    assert_eq!(
        leading_marker_ids("- #3 丙\n- #1 甲\n- #3 丙又一次", &nums(&[1, 2, 3])),
        vec![3, 1]
    );
}

// ── language gate ────────────────────────────────────────────────────────────

#[test]
fn a_chinese_digest_passes() {
    assert!(language_ok("- #1 台積電法說會釋出樂觀展望\n- #2 輝達財報優於預期"));
}

#[test]
fn an_english_digest_fails() {
    assert!(!language_ok("- #1 TSMC guidance beats\n- #2 Nvidia earnings top forecasts"));
}

#[test]
fn a_bullet_turning_chinese_only_after_a_long_english_run_does_not_count_as_chinese() {
    // The first CJK character lies past the opening 18 and six Latin words
    // precede it — more than a proper name. A line that opens in English and
    // switches halfway is the failure this measures.
    let (chinese, total) = language_stats("- #1 The company said on Thursday that 台積電 will expand");
    assert_eq!(total, 1);
    assert_eq!(chinese, 0);
}

#[test]
fn one_english_adverb_rejects_an_otherwise_chinese_digest() {
    // Half-translated prose reads worse than either language alone.
    assert!(!language_ok(
        "- #1 台積電法說會釋出樂觀展望\n- #2 輝達財報 significantly 優於預期\n- #3 記憶體股走弱\n- #4 政策收緊\n- #5 產能滿載"
    ));
}

#[test]
fn an_adverb_in_ascii_brackets_is_still_caught() {
    assert!(!language_ok("- #1 台積電展望樂觀 (however)\n- #2 輝達財報亮眼"));
}

#[test]
fn an_adverb_glued_to_full_width_punctuation_escapes_the_gate() {
    // Recording the boundary, not endorsing it. The check splits on whitespace
    // and trims ASCII punctuation only, so 樂觀（however） is one token that
    // matches nothing. Both implementations behave this way; a fix would be a
    // behaviour change, not a port.
    assert!(language_ok("- #1 台積電展望樂觀（however）\n- #2 輝達財報亮眼"));
}

// ── bracket instrumentation edges ────────────────────────────────────────────

#[test]
fn a_bracket_may_contain_an_opening_bracket_and_still_be_noise() {
    assert!(content_lines("[a[b]").is_empty());
}

#[test]
fn a_bracket_followed_by_text_is_content_and_must_face_the_gate() {
    // Closing early means the rest is prose the model wrote, not instrumentation.
    assert_eq!(content_lines("[a]b]"), vec!["[a]b]"]);
}

#[test]
fn a_bare_ellipsis_continuation_is_invisible_to_the_shape_gate() {
    // With or without a bullet — a truncation artefact is not a claim to check.
    assert!(content_lines("- ...續前").is_empty());
    assert!(content_lines("...裸露的續行").is_empty());
}

#[test]
fn a_proper_noun_that_merely_looks_english_is_fine() {
    assert!(language_ok("- #1 台積電與 Nvidia 簽約\n- #2 蘋果發表新機"));
}

#[test]
fn an_empty_digest_fails_the_language_gate_too() {
    assert!(!language_ok(""));
}

// ── markdown neutralisation ──────────────────────────────────────────────────

#[test]
fn asterisks_and_underscores_become_full_width() {
    // Telegram's legacy parser rejects the message otherwise, and Taiwanese
    // stock notation uses * literally.
    assert_eq!(neutralize_markdown("長科*成關鍵受惠股"), "長科＊成關鍵受惠股");
    assert_eq!(neutralize_markdown("a_b"), "a＿b");
}

#[test]
fn a_marker_id_too_large_for_u32_is_still_a_marker() {
    // Found by differential, not by reading the code: rejecting the parse made
    // the marker invisible, which left its digits in the bullet body and made
    // the language gate reject a perfectly good Chinese digest. Python has
    // bignums and no such ceiling.
    assert_eq!(leading_marker("- #999999999999999999999 溢位"), Some(u32::MAX));
    assert_eq!(strip_marker_prefix("- #999999999999999999999 溢位"), "溢位");
    assert!(language_ok("- #999999999999999999999 溢位"));
    // It still names no real item.
    assert!(!shape_ok("- #999999999999999999999 溢位", &nums(&[1, 2])));
}

#[test]
fn leading_zeros_name_the_same_item() {
    assert_eq!(leading_marker("- #0001 甲"), Some(1));
}

// ── protected company names ──────────────────────────────────────────────────

/// The real 2026-08-04 failure, in the shape it shipped: a rendered bullet
/// with the article link attached, and the company name gone.
#[test]
fn a_company_name_translated_away_is_reported() {
    let sources = vec![(
        "Hugging Face CEO says China is winning the AI race".to_string(),
        "https://news.google.com/x1".to_string(),
    )];
    let lines = vec![
        "- 擁抱臉書執行長：中國在 AI 競賽中勝出 [🔗](https://news.google.com/x1)".to_string(),
    ];
    assert_eq!(
        dropped_protected_names(&sources, &lines),
        vec![("Hugging Face".to_string(), "https://news.google.com/x1".to_string())]
    );
}

#[test]
fn a_company_name_kept_in_english_is_not_reported() {
    let sources = vec![(
        "Hugging Face CEO says China is winning the AI race".to_string(),
        "https://news.google.com/x1".to_string(),
    )];
    let lines = vec![
        "- Hugging Face 執行長表示中國在 AI 競賽中勝出 [🔗](https://news.google.com/x1)".to_string(),
    ];
    assert!(dropped_protected_names(&sources, &lines).is_empty());
}

/// Most candidates are never selected. Their absence is the editor working,
/// not a lost name, and reporting it would bury the real signal — the AI
/// section picks a handful out of forty.
#[test]
fn a_headline_that_was_never_selected_is_not_a_loss() {
    let sources = vec![(
        "Snowflake adds native model hosting".to_string(),
        "https://news.google.com/unpicked".to_string(),
    )];
    let lines = vec!["- 別則新聞 [🔗](https://news.google.com/other)".to_string()];
    assert!(dropped_protected_names(&sources, &lines).is_empty());
}

/// A paywalled story renders as a pair — the free replacement leads and the
/// original follows indented — and both lines carry the item's link. Surviving
/// in either one is the name surviving.
#[test]
fn surviving_in_either_half_of_a_paywall_pair_counts() {
    let sources = vec![(
        "Databricks acquires a vector search company".to_string(),
        "https://news.google.com/pw".to_string(),
    )];
    let lines = vec![
        "- 某資料庫公司併購向量搜尋業者 [🔗](https://news.google.com/free)".to_string(),
        "　原文：Databricks 併購向量搜尋業者 [🔗](https://news.google.com/pw)".to_string(),
    ];
    assert!(dropped_protected_names(&sources, &lines).is_empty());
}

/// Apple and Microsoft are absent from the list on purpose: 蘋果 and 微軟 are
/// what a Taiwanese reader expects, so translating them is correct and
/// flagging it would be noise.
#[test]
fn a_company_with_a_settled_chinese_name_is_not_protected() {
    let sources = vec![(
        "Apple delays its on-device assistant again".to_string(),
        "https://news.google.com/ap".to_string(),
    )];
    let lines = vec!["- 蘋果再度延後裝置端助理 [🔗](https://news.google.com/ap)".to_string()];
    assert!(dropped_protected_names(&sources, &lines).is_empty());
}

/// One headline can carry two of them.
#[test]
fn every_lost_name_in_one_headline_is_reported() {
    let sources = vec![(
        "Stability AI and Character.AI face a funding crunch".to_string(),
        "https://news.google.com/two".to_string(),
    )];
    let lines = vec!["- 穩定性AI與角色AI面臨資金緊縮 [🔗](https://news.google.com/two)".to_string()];
    let lost = dropped_protected_names(&sources, &lines);
    let names: Vec<&str> = lost.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["Stability AI", "Character.AI"]);
}

/// The prompt must quote from the same list the check enforces, or the
/// instruction and the detector drift apart and neither is trustworthy.
#[test]
fn the_prompt_quotes_the_list_the_check_enforces() {
    let rules = &*news::config::TRANSLATION_RULES_STRICT;
    for name in news::config::PROTECTED_NAMES.iter().take(3) {
        assert!(rules.contains(name), "prompt does not mention {name}");
    }
}

// ── the no-news sentinel ─────────────────────────────────────────────────────

#[test]
fn the_placeholder_is_recognised_as_a_deliberate_answer() {
    for reply in [
        NO_NEWS,
        "今日無相關新聞",
        "「今日無相關新聞」",
        "  - 今日無相關新聞  ",
        "\n\n- 今日無相關新聞\n\n",
        "- 今日無相關新聞。",
    ] {
        assert!(is_no_news_answer(reply), "not recognised: {reply:?}");
    }
}

#[test]
fn anything_more_than_the_placeholder_is_not_that_answer() {
    for reply in [
        "",
        "   ",
        "- #1 台積電法說會",
        // The model answered and then explained; that is not the sentinel, and
        // accepting it would skip the raw-listing fallback the caller needs.
        "- 今日無相關新聞\n- #1 台積電法說會",
        "這批新聞我看過了\n- 今日無相關新聞",
        "今日無相關新聞，但有一則值得一提",
    ] {
        assert!(!is_no_news_answer(reply), "wrongly accepted: {reply:?}");
    }
}

/// The gate and the filters must agree on one string, or a model that answers
/// correctly gets counted as having produced zero bullets by one and a valid
/// answer by the other.
#[test]
fn the_sentinel_the_gate_accepts_is_the_one_the_filters_drop() {
    assert!(news_bullet_lines(NO_NEWS).is_empty());
    assert!(content_lines(NO_NEWS).is_empty());
    assert!(NO_NEWS.contains(NO_NEWS_BODY));
}

// ── enrichment validator ─────────────────────────────────────────────────────

#[test]
fn uncovered_latin_token_fails_the_coverage_check() {
    let title = "Meta 發布開放權重模型";
    let excerpt = "Meta launched Muse Glimmer, a 30-billion-parameter model";
    // The rewrite may only use names the title or the excerpt carries.
    assert!(line_tokens_covered(
        "- #3 Meta 發布 Muse Glimmer 開放權重模型",
        title,
        excerpt
    ));
    // A fluent hallucination — the model everyone else launched, not the one
    // in this story — is exactly what this gate exists to catch.
    assert!(!line_tokens_covered(
        "- #3 Meta 發布 Llama 5 開放權重模型",
        title,
        excerpt
    ));
}

#[test]
fn a_rewrite_needing_no_new_names_passes_without_an_excerpt() {
    assert!(line_tokens_covered(
        "- #3 Meta 發布新模型",
        "Meta 發布開放權重模型",
        ""
    ));
}

#[test]
fn cjk_head_check_mirrors_the_language_gate() {
    assert!(has_cjk_2_in_head("- #3 Meta 發布開放權重模型"));
    assert!(!has_cjk_2_in_head("- #3 Meta launches new AI model"));
    // Starts English, turns Chinese halfway: the language gate rejects it and
    // so must this, or a rewrite could sneak past with a different shape.
    assert!(!has_cjk_2_in_head(
        "- #3 The Verge reported this story with plenty of details 報導"
    ));
}

// ── English proper name opening a translated headline ───────────────────────

#[test]
fn a_translated_headline_opening_with_a_short_english_name_counts_as_chinese() {
    // Real false positives from 30 days of traces: correctly translated
    // headlines whose first CJK character sits past the opening 18 only
    // because a company or product name comes first.
    for line in [
        "- #1 RBC Wealth Management 於「國際私人銀行家全球財富大獎」榮獲三個類別的「傑出私人銀行」獎項",
        "- #1 SK hynix Inc.（000660.KS）股價、新聞、報價與記錄",
        "- #1 CrowdStrike Holdings Inc（CRWD）股票11月17日盤中下跌3.21%：真相來了",
        "- #1 MariaDB Enterprise Platform 2027 正式推出！效能提升 56%",
        "- #1 【Expand Energy 2026 財年第三季法說會】新任執行長上任",
        "- #1 HUAWEI Pura 90 Plus 傳本月發表！搭 Kirin 9020",
    ] {
        assert!(has_cjk_2_in_head(line), "{line}");
    }
}

#[test]
fn an_english_sentence_ending_in_chinese_still_does_not_count() {
    assert!(!has_cjk_2_in_head(
        "- #1 Nvidia executives urged the board to bring back Jensen Huang 輝達高層呼籲"
    ));
}

#[test]
fn the_latin_word_allowance_before_the_first_cjk_is_exactly_four() {
    // Both prefixes put the first CJK character past the opening 18, so only
    // the word count decides.
    assert!(has_cjk_2_in_head("- #1 Advanced Micro Devices Chief 宣布新晶片"));
    assert!(!has_cjk_2_in_head("- #1 Advanced Micro Devices Chief Executive 宣布新晶片"));
}

#[test]
fn an_untranslated_headline_with_no_cjk_does_not_count() {
    assert!(!has_cjk_2_in_head(
        "- #1 Rubio Warned Officials About Nvidia Chief’s Entanglement With Chinese Spy - The New York Times"
    ));
}

#[test]
fn a_pure_number_is_not_a_latin_word() {
    // Samsung Galaxy Z Fold = 4 words; the trailing 7 must not make it 5.
    assert!(has_cjk_2_in_head("- #1 Samsung Galaxy Z Fold 7 正式開賣"));
}

#[test]
fn punctuation_and_digits_inside_a_name_do_not_split_it() {
    // Each of these is one word; splitting any of them pushes the prefix
    // past four.
    assert!(has_cjk_2_in_head("- #1 O'Neill Belt-and-Road U.S. AT&T 會談登場"));
    assert!(has_cjk_2_in_head("- #1 Xi’s Belt-and-Road U.S. AT&T 會談登場"));
    assert!(has_cjk_2_in_head("- #1 OpenAI GPT4o Mini Turbo 正式上線"));
}

#[test]
fn the_2026_11_18_executive_topic_fallback_now_passes_the_language_gate() {
    // ping's 高階經理人 topic fell back on 2026-11-18: #8 was rejected for its
    // English company name, leaving 2/3 Chinese — under the 4/5 bar.
    let summary = "- #4 輝達主管籲黃仁勳回任，警告恐流失無可取代人才\n\
                   - #7 王鴻嬪是誰？王鴻薇堂妹來頭不小，「基金女王」拒投蔣萬安震撼金融圈\n\
                   - #8 CrowdStrike Holdings Inc（CRWD）股票11月17日盤中下跌3.21%：真相來了";
    assert_eq!(language_stats(summary), (3, 3));
    assert!(language_ok(summary));
}

#[test]
fn a_cjk_character_within_the_opening_18_still_passes_on_its_own() {
    // Five Latin words, but the first CJK character is at index 17: the
    // word allowance is an alternative to the 18-char rule, not a replacement.
    assert!(has_cjk_2_in_head("- #1 AI is a big deal 台積電說"));
}

#[test]
fn only_latin_words_before_the_first_cjk_count_toward_the_allowance() {
    // Four words precede the first CJK character; the English names in the
    // Chinese part after it are not part of the opening and must not count.
    assert!(has_cjk_2_in_head(
        "- #1 CrowdStrike Holdings Inc（CRWD）宣布與 Google Cloud 及 AWS 擴大合作"
    ));
}

// ── notes appended to the picks ──────────────────────────────────────────────

#[test]
fn only_a_note_heading_after_the_first_pick_ends_the_reply() {
    assert_eq!(without_notes("- #1 甲\n- #2 乙\n\n**未選理由**\n- #3 重複\n"), "- #1 甲\n- #2 乙");
    for kept in [
        "**選取說明**\n- #1 甲\n- #2 乙",
        "- #1 甲\n\n**半導體**\n- #2 乙",
        "- #1 央行說明利率決策\n- #2 乙",
    ] {
        assert_eq!(without_notes(kept), kept);
    }
}
