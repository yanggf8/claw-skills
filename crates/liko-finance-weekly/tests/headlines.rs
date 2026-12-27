//! The headline block and the wording it is judged by. No network.

use liko_finance_weekly::headlines::{block, says_no_signal, search_url, SEARCHES, UNAVAILABLE};
use news::text::Item;

fn item(title: &str) -> Item {
    Item {
        title: title.into(),
        link: "https://news.google.com/rss/articles/T".into(),
        pub_date: "Tue, 22 Dec 2026 08:00:00 GMT".into(),
        decoded_url: None,
        source: String::new(),
    }
}

#[test]
fn a_headline_found_twice_is_listed_once_with_its_date() {
    let b = block(&[("甲", vec![item("A - 經濟日報")]), ("乙", vec![item("A - 經濟日報"), item("B - 中央社")])])
        .unwrap();
    assert_eq!(
        b,
        "[甲]\n- Tue, 22 Dec 2026 08:00:00 GMT | A - 經濟日報\n\
         [乙]\n- Tue, 22 Dec 2026 08:00:00 GMT | B - 中央社"
    );
}

#[test]
fn nothing_found_by_any_search_is_no_block() {
    assert_eq!(block(&[("甲", vec![]), ("乙", vec![])]), None);
}

#[test]
fn every_search_asks_for_the_last_seven_days_in_taiwan() {
    for (_, q) in SEARCHES {
        let u = search_url(q);
        assert!(u.contains("+when:7d&") && u.contains("gl=TW"), "{u}");
        assert!(u.is_ascii(), "{u}");
    }
}

#[test]
fn the_wording_the_prompts_ask_for_is_the_wording_recognised() {
    assert!(says_no_signal(liko_finance_weekly::prompts::DRAFT));
    assert!(says_no_signal(UNAVAILABLE));
    assert!(!says_no_signal("本週訊號\n央行升息半碼。"));
}

/// The writer and the reviewer hold the issue to the same two rules, and both
/// measure "this week" from the date the context carries.
#[test]
fn writer_and_reviewer_share_the_date_and_plain_chinese_rules() {
    use liko_finance_weekly::prompts::{DRAFT, REVIEW};
    for (name, prompt) in [("DRAFT", DRAFT), ("REVIEW", REVIEW)] {
        for rule in ["比 TARGET_DATE 早超過七天", "不是本週新聞", "事件日期", "夾英文"] {
            assert!(prompt.contains(rule), "{name} lacks {rule}");
        }
    }
}
