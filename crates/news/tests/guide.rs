//! `news shadow-guide`: an outside daily episode leads the AI section.

mod support;

use news::direct::{ConfigError, DirectReport};
use news::guide::{
    ask_reviewer, cited, original_of, outward, own_links, review, stories, Page, Reviewer,
    figures_supported, find_episode, load_config, numbered_fields, page_text,
    proven_fault, reading_length, run_shadow_guide_with,
};
use news::run::{FeedSource, LiveFeeds};
use news::text::Item;
use support::*;

struct Ours;
impl FeedSource for Ours {
    fn builtin(&self, _: &str) -> Result<Vec<Item>, String> {
        panic!("the guide reads only the direct feeds")
    }
    fn topic(&self, _: &str) -> Vec<Item> {
        panic!("the guide reads only the direct feeds")
    }
    fn direct_ai(&self) -> Result<(Vec<Item>, DirectReport), ConfigError> {
        LiveFeeds.direct_ai()
    }
}

/// Published 07:00 Taipei on DATE, which is still the day before in UTC.
fn channel(title: &str, published: &str, description: &str) -> String {
    format!(
        "<feed><title>chan</title>\
<entry><yt:videoId>SHORT</yt:videoId><title>AI 日報 11/17 #Shorts</title>\
<published>2026-11-17T01:00:00+00:00</published>\
<media:group><media:description>no chapters</media:description></media:group></entry>\
<entry><yt:videoId>DAILY</yt:videoId><title>{title}</title><published>{published}</published>\
<media:group><media:description>{description}</media:description></media:group></entry></feed>"
    )
}

const PUBLISHED: &str = "2026-11-16T23:00:07+00:00";
const CHAPTERS: &str = "SECRET PROSE 999\n\n00:00 開場\n00:12 Acme 發表 Rocket &amp; Co\n01:11 Ghostware 上線\n09:01 結尾\n\nMORE PROSE";

fn write_config(env: &Env, base: &str) {
    let cfg = serde_json::json!({
        "name": "主播", "feed_url": format!("{base}/channel"), "title_prefix": "AI 日報",
        "channel_url": format!("{base}/videos"),
        "skip_chapters": ["開場", "結尾"],
        "search": [
            {"kind": "hn", "url": format!("{base}/hn/{{q}}")},
            {"kind": "papers", "url": format!("{base}/papers/{{q}}")}
        ],
        "supplement_max": 1, "supplement_focus": "台灣",
        "reviewer": {"command": "/nonexistent", "model": "m", "timeout_secs": 5}
    });
    std::fs::write(env.home.join(".nullclaw/news-ai-guide.json"), cfg.to_string()).unwrap();
}

fn article(p: &str) -> String {
    format!("<html><body><nav>menu</nav><p>{}</p></body></html>", format!("{p} ").repeat(30))
}

fn site(episode: String) -> Stub {
    Stub::start(move |base| {
        vec![
            ("/channel", ok(&episode)),
            ("/hn/Acme%20Rocket", ok(&format!(
                r#"{{"hits":[{{"title":"Dead link","url":"{base}/gone"}},{{"title":"Acme Rocket","url":"{base}/rocket"}}]}}"#
            ))),
            ("/hn/Ghostware", ok(r#"{"hits":[]}"#)),
            ("/rocket", ok(&article("Acme shipped Rocket with 3,000 engines"))),
            ("/feed", ok(&fresh_rss(&[
                ("工研院公布評測結果", &format!("{base}/itri"), 1),
                ("立法院通過資安新法", &format!("{base}/law"), 2),
            ]))),
            ("/itri", ok(&article("工研院公布評測，共 12 個模型參加，結果已經公開"))),
            ("/law", ok(&article("立法院三讀通過資安新法"))),
        ]
    })
}

#[test]
fn an_official_page_about_something_else_loses_to_the_page_naming_the_story() {
    let env = Env::new();
    let topic = "00:12 Acme 公開 222 篇 Rocket 筆記";
    let episode = channel("AI 日報 11/17", PUBLISHED, topic);
    let now = jiff::Timestamp::now();
    let old = now - jiff::SignedDuration::from_hours(24 * 30);
    let stub = Stub::start(|base| vec![
        ("/channel", ok(&episode)),
        ("/hn/Acme%20Rocket", ok(&format!(
            r#"{{"hits":[
{{"title":"Acme policy","url":"{base}/policy","created_at":"{now}"}},
{{"title":"Acme Rocket old","url":"{base}/old","created_at":"{old}"}}]}}"#))),
        ("/policy", ok(&article("Acme usage policy for everyone"))),
        ("/old", ok(&article("Acme will publish 222 Rocket notes later"))),
        ("/feed", ok(&fresh_rss(&[("Acme Rocket 筆記", &format!("{}/notes", base.replace("127.0.0.1", "localhost")), 1)]))),
        ("/notes", ok(&article("Acme published 222 Rocket notes"))),
    ]);
    let (_, _, text) = run(&env, &stub, &|v, _| Some(match v {
        "guide_queries" => "1 | Acme Rocket",
        // The feed's own item is listed first, then the search's.
        "guide_match" => "1 | 2,3,1",
        "guide_write" => "1 | 筆記公開 | 共 222 篇",
        "guide_check" => "1 | OK",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_review" => APPROVED,
        // Its only candidate was taken by the topic, so nobody asks for more.
        v => panic!("unexpected variant {v}"),
    }.into()));
    assert!(text.contains("/notes)"), "{text}");
    assert!(!text.contains("/policy") && !text.contains("/old"), "{text}");
    assert_eq!(text.matches("/notes)").count(), 1, "{text}");
}

#[test]
fn a_supplement_page_retelling_a_topic_is_left_out() {
    let env = Env::new();
    let episode = channel("AI 日報 11/17", PUBLISHED, "00:12 Acme Verified Rocket");
    let stub = Stub::start(|base| vec![
        ("/channel", ok(&episode)),
        ("/hn/Acme%20Verified", ok(&format!(
            r#"{{"hits":[{{"title":"Acme Verified Rocket","url":"{base}/main"}}]}}"#))),
        ("/main", ok(&article("Acme Verified Rocket is out"))),
        ("/feed", ok(&fresh_rss(&[
            ("新火箭獲得驗證", &format!("{base}/retold"), 1),
            ("立法院通過資安新法", &format!("{base}/law"), 2),
        ]))),
        ("/retold", ok(&article("Acme 推出 Verified Rocket 驗證火箭"))),
        ("/law", ok(&article("立法院三讀通過資安新法"))),
    ]);
    let (_, _, text) = run(&env, &stub, &|v, p| Some(match v {
        "guide_queries" => "1 | Acme Verified Rocket",
        "guide_match" => "1 | 1",
        "guide_supplement" => "1 | 1,2",
        "guide_write" if p.contains("立法院三讀") => "1 | 資安新法三讀 | 立法院已經通過",
        "guide_write" => "1 | 火箭上市 | 火箭已經推出",
        "guide_check" => "1 | OK",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_review" => APPROVED,
        v => panic!("unexpected variant {v}"),
    }.into()));
    assert!(text.contains("/main)") && text.contains("/law)"), "{text}");
    assert!(!text.contains("/retold"), "{text}");
}

#[test]
fn a_dead_feed_falls_back_to_the_channel_pages() {
    let env = Env::new();
    let watch = |title: &str, description: &str| ok(&format!(
        r#"<script>{{"title":"chrome","videoDetails":{{"videoId":"x","title":{},"shortDescription":{}}},"publishDate":"2026-11-16T15:00:07-08:00"}}</script>"#,
        serde_json::json!(title), serde_json::json!(description)));
    let stub = Stub::start(|base| vec![
        ("/channel", ok("<html>503</html>")),
        ("/videos", ok(r#"{"videoId":"SHORT"},{"videoId":"SHORT"},{"videoId":"DAILY"}"#)),
        ("/watch?v=SHORT", watch("AI 日報 11/17 #Shorts", "no chapters")),
        ("/watch?v=DAILY", watch("AI 日報 11/17", CHAPTERS)),
        ("/hn/Acme%20Rocket", ok(&format!(r#"{{"hits":[{{"title":"Acme Rocket","url":"{base}/rocket"}}]}}"#))),
        ("/hn/Ghostware", ok(r#"{"hits":[]}"#)),
        ("/rocket", ok(&article("Acme shipped Rocket with 3,000 engines"))),
        ("/feed", ok(&fresh_rss(&[("立法院通過資安新法", &format!("{base}/law"), 2)]))),
        ("/law", ok(&article("立法院三讀通過資安新法"))),
    ]);
    let (_, out, text) = run(&env, &stub, &answers);
    assert_eq!(out, markers("ok"), "{text}");
    assert!(text.contains("📺 主看：[AI 日報 11/17](https://www.youtube.com/watch?v=DAILY)"), "{text}");
    assert!(text.contains("/rocket)"), "{text}");
}

#[test]
fn an_article_printed_in_the_last_seven_days_is_not_a_supplement_again() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let earlier = |day: &str| path(&env).with_file_name(format!("{day}-guide.md"));
    std::fs::create_dir_all(path(&env).parent().unwrap()).unwrap();
    let printed = format!("1. *Another heading*\nText. [host]({}/law)\n", stub.base);
    // Eight days ago is no longer recent.
    std::fs::write(earlier("2026-11-09"), &printed).unwrap();
    let (_, _, text) = run(&env, &stub, &answers);
    assert!(text.contains("/law)"), "{text}");
    std::fs::write(earlier("2026-11-10"), &printed).unwrap();
    // Checked out here: a panic inside the closure only reads as a failed pick.
    let asked = std::sync::Mutex::new(String::new());
    let (_, out, text) = run(&env, &stub, &|v, p| match v {
        "guide_supplement" => {
            *asked.lock().unwrap() = p.into();
            Some("1 | 1".into())
        }
        _ => answers(v, p),
    });
    let asked = asked.into_inner().unwrap();
    assert_eq!(out, markers("ok"), "{text}");
    assert!(asked.contains("工研院") && !asked.contains("立法院"), "{asked}");
    // The same story from another site is the model's to spot.
    assert!(asked.contains("過去 7 天我們已經報過：\n1. *Another heading*"), "{asked}");
    assert!(!text.contains("/law)"), "{text}");
}

#[test]
fn a_reply_without_an_answer_is_asked_for_once_more() {
    const TOOL_CALL: &str = "<TOOL_CALL>\n{\"name\": \"file_read\", \"arguments\": {\"path\": \"SOUL.md\"}}\n</TOOL_CALL>";
    for variant in ["guide_queries", "guide_match", "guide_supplement"] {
        let env = Env::new();
        let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let (_, out, text) = run(&env, &stub, &|v, p| {
            if v == variant && calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                return Some(TOOL_CALL.into());
            }
            answers(v, p)
        });
        assert!(calls.into_inner() >= 2, "{variant}");
        assert_eq!(out, markers("ok"), "{variant}: {text}");
        assert!(text.contains("/rocket)") && text.contains("/law)"), "{variant}: {text}");
    }
}

const APPROVED: &str = "1 | OK\n2 | OK\n3 | OK";

/// Story 1 is the Acme topic, story 2 the supplement, story 3 its stand-in.
#[test]
fn only_what_the_reviewer_approves_is_printed() {
    let run_with = |verdicts: Option<&'static str>, readings: usize| {
        let env = Env::new();
        let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let (_, out, text) = run(&env, &stub, &|v, p| match v {
            "guide_review" => {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                assert!(p.contains("重點：搭載 3000 具引擎") && p.contains("3,000 engines"), "{p}");
                verdicts.map(str::to_string)
            }
            _ => answers(v, p),
        });
        assert_eq!(calls.into_inner(), readings);
        let audit = std::fs::read_to_string(path(&env).with_extension("audit.json")).unwrap();
        (out, text, serde_json::from_str::<serde_json::Value>(&audit).unwrap())
    };

    let (out, text, audit) = run_with(Some("1 | NO | 3000 | 不對\n2 | OK\n3 | OK"), 2);
    assert_eq!(out, markers("ok"));
    assert!(text.contains("*Acme 發表 Rocket & Co*\n[") && !text.contains("3000"), "{text}");
    assert!(text.contains("立法院已經通過"), "{text}");
    assert_eq!(audit[0]["review"][1]["sentence"], "搭載 3000 具引擎");
    assert_eq!(audit[0]["review"][0]["notes"][1], "不對");

    let (_, text, _) = run_with(Some("1 | PAGE | 另一件事\n2 | PAGE | 另一件事\n3 | PAGE | 另一件事"), 1);
    assert!(text.contains("Acme 發表 Rocket & Co：❌ 沒找到可靠來源"), "{text}");
    assert!(text.contains("（今天沒有可用的補充）") && !text.contains("/rocket"), "{text}");

    // No answer, or a story it skipped: nothing unreviewed is printed.
    let (out, text, _) = run_with(None, 1);
    assert_eq!(out, markers("degraded"));
    assert!(text.contains("/rocket)") && !text.contains("3000") && !text.contains("立法院已經通過"), "{text}");
    let (out, text, _) = run_with(Some("1 | OK"), 1);
    assert_eq!(out, markers("degraded"));
    assert!(text.contains("3000") && !text.contains("立法院已經通過"), "{text}");
}

#[test]
fn a_paper_is_searched_by_its_name_and_beats_the_second_hand_site() {
    let env = Env::new();
    let episode = channel("AI 日報 11/17", PUBLISHED, "00:12 論文 SIMON：教機器人");
    let now = jiff::Timestamp::now();
    let stub = Stub::start(|base| vec![
        ("/channel", ok(&episode)),
        // Only the bare name finds it; "SIMON robots" does not.
        ("/hn/SIMON%20robots", ok(r#"{"hits":[]}"#)),
        ("/hn/SIMON", ok(&format!(
            r#"{{"hits":[{{"title":"SIMON robots","url":"{base}/simon","created_at":"{now}"}}]}}"#))),
        ("/simon", ok(&article("SIMON writes robot motion programs"))),
        ("/feed", ok(&fresh_rss(&[]))),
    ]);
    let (_, _, text) = run(&env, &stub, &|v, _| Some(match v {
        "guide_queries" => "1 | SIMON paper robots",
        "guide_match" => "1 | 1",
        "guide_write" => "1 | 機器人論文 | 程式會寫動作",
        "guide_check" => "1 | OK",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_review" => APPROVED,
        v => panic!("unexpected variant {v}"),
    }.into()));
    assert!(text.contains("/simon)"), "{text}");
}

#[test]
fn a_page_telling_another_story_gives_way_to_the_next_one_that_tells_it() {
    let env = Env::new();
    let episode = channel("AI 日報 11/17", PUBLISHED, "00:12 Acme 在 Rocket 寫 no");
    let stub = Stub::start(|base| vec![
        ("/channel", ok(&episode)),
        ("/hn/Acme%20Rocket", ok(&format!(
            r#"{{"hits":[{{"title":"Acme Rocket ranking","url":"{base}/ranking"}},
{{"title":"Acme Rocket said no","url":"{}/story"}}]}}"#, base.replace("127.0.0.1", "localhost")))),
        ("/ranking", ok(&article("Acme Rocket tops the ranking"))),
        ("/story", ok(&article("Acme Rocket wrote a section saying no"))),
        ("/feed", ok(&fresh_rss(&[]))),
    ]);
    let judged = |both_wrong: bool| run(&env, &stub, &|v, p| Some(match v {
        "guide_queries" => "1 | Acme Rocket",
        "guide_match" => "1 | 1,2",
        "guide_same" if both_wrong || p.contains("tops the ranking") => "1 | OTHER | 排行榜",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_write" => "1 | 火箭拒絕 | 火箭寫了一段拒絕",
        "guide_check" => "1 | OK",
        "guide_review" => APPROVED,
        v => panic!("unexpected variant {v}"),
    }.into())).2;
    let text = judged(false);
    assert!(text.contains("/story)") && !text.contains("/ranking"), "{text}");
    // None tells it: better no source than the wrong one.
    let text = judged(true);
    assert!(text.contains("寫 no：❌ 沒找到可靠來源"), "{text}");
}

#[test]
fn a_report_with_a_chart_placeholder_is_read_and_a_bot_check_is_recorded() {
    let env = Env::new();
    let episode = channel("AI 日報 11/17", PUBLISHED, "00:12 Acme 發表 Rocket");
    let check = format!("<p>Just a moment... Enable JavaScript and cookies to continue. {}</p>", "Please wait. ".repeat(20));
    let report = format!("{}<p>Enable JavaScript to see an interactive visualization.</p>",
        article("Acme shipped Rocket with 3,000 engines"));
    let stub = Stub::start(|base| vec![
        ("/channel", ok(&episode)),
        ("/hn/Acme%20Rocket", ok(&format!(
            r#"{{"hits":[{{"title":"Acme Rocket check","url":"{base}/check"}},
{{"title":"Acme Rocket gone","url":"{base}/gone"}},
{{"title":"Acme Rocket report","url":"{base}/report"}},
{{"title":"Acme Rocket retold","url":"{}/retold"}}]}}"#, base.replace("127.0.0.1", "localhost")))),
        ("/check", ok(&check)),
        ("/report", ok(&report)),
        ("/retold", ok(&article("Acme shipped Rocket with 3,000 engines"))),
        ("/feed", ok(&fresh_rss(&[]))),
    ]);
    let (_, _, text) = run(&env, &stub, &|v, _| Some(match v {
        "guide_queries" => "1 | Acme Rocket",
        "guide_match" => "1 | 1,2,3,4",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_write" => "1 | Acme 火箭上市 | 搭載 3000 具引擎",
        "guide_check" => "1 | OK",
        "guide_review" => APPROVED,
        v => panic!("unexpected variant {v}"),
    }.into()));
    assert!(text.contains("/report)") && !text.contains("/retold"), "{text}");
    let log = std::fs::read_to_string(env.home.join(".nullclaw/skill-traces.jsonl")).unwrap();
    let dropped: Vec<&str> = log.lines().filter(|l| l.contains("guide_page_unusable")).collect();
    assert_eq!(dropped.len(), 2, "{dropped:?}");
    assert!(dropped[0].contains("/check") && dropped[0].contains("bot check"), "{dropped:?}");
    assert!(dropped[1].contains("/gone") && dropped[1].contains("fetch: "), "{dropped:?}");
}

#[test]
fn a_paper_whose_report_cannot_be_read_is_found_by_the_name_in_its_headline() {
    let env = Env::new();
    let episode = channel("AI 日報 11/17", PUBLISHED, "00:12 論文：寫遊戲的 AI 弄壞舊功能");
    let now = jiff::Timestamp::now();
    let stub = Stub::start(|base| {
        // Nine older papers rank above the new one.
        let older = r#"{"paper":{"id":"2501.00078","title":"Old","publishedAt":"2025-01-01T00:00:00.000Z"}},"#.repeat(9);
        vec![
            ("/channel", ok(&episode)),
            ("/hn/game%20regression", ok(&format!(
                r#"{{"hits":[{{"title":"GameBench: half of games break - MLQ","url":"{base}/blocked"}}]}}"#))),
            ("/papers/game%20regression", ok("[]")),
            ("/papers/GameBench", ok(&format!(
                r#"[{older}{{"paper":{{"id":"2612.41291","title":"GameBench:\n Evaluating","publishedAt":"{now}"}}}}]"#))),
            ("/feed", ok(&fresh_rss(&[]))),
        ]
    });
    let matching = std::sync::Mutex::new(Vec::new());
    run(&env, &stub, &|v, p| Some(match v {
        "guide_queries" => "1 | game regression",
        "guide_match" => {
            matching.lock().unwrap().push(p.to_string());
            if p.contains("(1) GameBench: half") { "1 | 1" } else { "1 | NONE" }
        }
        v => panic!("unexpected variant {v}"),
    }.into()));
    let asked = matching.into_inner().unwrap();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[1].contains("(1) GameBench: Evaluating - arXiv"), "{}", asked[1]);
    assert!(!asked[1].contains("Old - arXiv"), "{}", asked[1]);
}

#[test]
fn a_second_hand_page_leads_to_the_original_it_links() {
    let cites = cited(r#"<a href="https://arxiv.org/abs/2310.12931v2">Eureka</a> <a href="https://arxiv.org/pdf/2612.35514">p</a>
<a href="https://github.com/acme/rocket.">r</a> <a href="https://github.com/login">l</a> <a href="https://arxiv.org/abs/2612.35514">again</a>"#);
    assert_eq!(cites, ["https://arxiv.org/abs/2310.12931", "https://arxiv.org/abs/2612.35514", "https://github.com/acme/rocket"]);

    let open = |url: &str| {
        let full = if url.ends_with("35514") { "SIMON solves 98.4% of scenes" } else { "Eureka writes rewards" };
        Some(Page { url: url.into(), label: String::new(), text: full.into(), full: full.into(), cites: vec![], links: vec![], report: None })
    };
    let found = |topic| original_of(&cites, topic, open).map(|p| p.url);
    assert_eq!(found("論文 SIMON：教機器人").as_deref(), Some("https://arxiv.org/abs/2612.35514"));
    // It names SIMON but not the figure, so it is not this story's original.
    assert_eq!(found("SIMON 拿下 77 分"), None);
    assert_eq!(found("教機器人"), None);
}

#[test]
fn a_blog_leads_to_the_notes_on_the_site_the_topic_names() {
    let html = r#"<a href="https://blog.example/tag/ssh">t</a> <a class="x" href='https://www.openssh.org/'>home</a>
<a href="https://www.openssh.org/donations.html">d</a> <a href="https://www.openssh.org/txt/release-10.7#new">notes</a>
<a href="https://news.google.com/publications/openssh">g</a> <a href="https://other.example/openssh-10.7">o</a>"#;
    let links = outward(html, "blog.example");
    assert_eq!(links.len(), 4, "{links:?}");
    assert_eq!(own_links(links.iter(), "OpenSSH 10.7：改成更常發版"),
        ["https://www.openssh.org/txt/release-10.7", "https://www.openssh.org/donations.html"]);
    assert!(own_links(links.iter(), "OpenSSH 出事了").is_empty(), "one name is on every page of its site");
    assert!(own_links(links.iter(), "Violet 10.7 上市").is_empty());
}

#[test]
fn a_supplement_told_above_is_replaced_by_the_next_one() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    // Prepared: 資安新法, then 評測. The first tells what the main part told.
    let (code, out, text) = run(&env, &stub, &|v, p| match v {
        "guide_twice" => {
            assert!(p.contains("主1. Acme 火箭上市｜搭載 3000 具引擎") && p.contains("補1. 資安新法三讀｜") && p.contains("補2. 評測出爐｜"), "{p}");
            Some("DUP | 1".into())
        }
        _ => answers(v, p),
    });
    assert_eq!((code, out), (0, markers("ok")), "{text}");
    let extra = text.split("我們的補充").nth(1).unwrap();
    assert!(extra.contains("1. *評測出爐*") && !extra.contains("資安新法"), "{text}");
    let audit = std::fs::read_to_string(path(&env).with_extension("audit.json")).unwrap();
    assert!(!audit.contains("資安新法"), "the audit lists what was printed: {audit}");
}

#[test]
fn a_comparison_without_an_answer_is_degraded_and_keeps_the_stories() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, out, text) = run(&env, &stub, &|v, p| if v == "guide_twice" { None } else { answers(v, p) });
    assert_eq!(out, markers("degraded"), "{text}");
    assert_eq!(text.split("我們的補充").nth(1).unwrap().matches("](http").count(), 1, "{text}");
}

#[test]
fn an_original_that_does_not_tell_the_story_gives_way_to_the_report() {
    let page = |url: &str, text: &str, report| Page {
        url: url.into(), label: url.into(), text: text.into(), full: text.into(), cites: vec![], links: vec![], report };
    // `repo` is what the writer makes of the original; returns the link kept.
    let link = |repo: &'static str, report: &'static str| {
        let news = page("news", "The Violet phone costs 99 dollars", None);
        let pages = vec![Some(page("repo", "VioletOS build steps", Some(Box::new(news))))];
        let ask = move |v: &str, p: &str| Some(match v {
            "guide_write" if p.contains("VioletOS") => repo,
            "guide_write" => {
                assert!(!p.contains("上一版"), "nothing was wrong with this page yet: {p}");
                report
            }
            "guide_check" => "1 | OK",
            "guide_review" if p.contains("VioletOS") => "1 | PAGE | 只有編譯步驟",
            "guide_review" => "1 | OK",
            v => panic!("unexpected variant {v}"),
        }.to_string());
        let mut found = stories("2026-12-24", &["Violet 手機".into()], pages, &[], &ask);
        assert_eq!(review("2026-12-24", found.iter_mut().collect(), &ask), 0);
        let s = found.remove(0);
        (s.page.map(|p| p.url), s.sentence)
    };
    let told = "1 | Violet 手機 | 這支手機賣 99 美元";
    let kept = (Some("news".to_string()), Some("這支手機賣 99 美元".to_string()));
    assert_eq!(link("1 | NO", told), kept, "refused by the writer");
    assert_eq!(link("1 | 編譯步驟 | 說明如何編譯", told), kept, "refused by the reviewer");
    assert_eq!(link("1 | NO", "1 | NO"), (None, None), "neither tells it");
}

#[test]
fn a_summary_that_runs_long_is_sent_back() {
    assert_eq!(reading_length("記憶體降到 23.19 GiB，快 1.55 倍"), 10);
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, _, text) = run(&env, &stub, &|v, p| match v {
        "guide_write" if p.contains("重點有 131 字") => answers(v, p),
        "guide_write" if p.contains("Acme") => Some(format!("1 | Acme 火箭上市 | {}", "長".repeat(131))),
        _ => answers(v, p),
    });
    assert!(text.contains("搭載 3000 具引擎") && !text.contains("長長"), "{text}");
}

#[test]
fn what_the_reviewer_sends_back_is_rewritten_and_read_again() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, out, text) = run(&env, &stub, &|v, p| Some(match v {
        "guide_review" if p.contains("重點：搭載 3000 具引擎") => "1 | NO | 搭載 | 主詞不明\n2 | OK\n3 | OK",
        "guide_review" => {
            assert!(p.contains("有 1 則") && p.contains("重點：火箭有 3000 具引擎"), "{p}");
            "1 | OK"
        }
        "guide_write" if p.contains("重新確認後再寫：\n搭載：主詞不明") => "1 | Acme 出貨 | 火箭有 3000 具引擎",
        _ => return answers(v, p),
    }.into()));
    assert_eq!(out, markers("ok"));
    assert!(text.contains("*Acme 出貨*\n火箭有 3000 具引擎 ["), "{text}");
    assert!(text.contains("立法院已經通過"), "{text}");
}

/// Story 1 is refused twice; the reviewer then writes it. `draft` is what it
/// writes and `last` its verdict on that, if it gets that far.
fn rescued(draft: &str, last: Option<&str>) -> (String, String, serde_json::Value) {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, out, text) = run(&env, &stub, &|v, p| match v {
        "guide_review" if p.contains("重點：搭載 3000 具引擎") => Some("1 | NO | 搭載 | 主詞不明\n2 | OK\n3 | OK".into()),
        "guide_review" => {
            assert!(p.contains("有 1 則") && !p.contains("主詞不明"), "a fresh reading: {p}");
            Some(last.expect("this draft must not reach a reading").into())
        }
        "guide_rewrite" => {
            assert!(p.contains("有 1 則") && p.contains("- 搭載：主詞不明") && p.contains("3,000 engines"), "{p}");
            Some(draft.into())
        }
        _ => answers(v, p),
    });
    let audit = std::fs::read_to_string(path(&env).with_extension("audit.json")).unwrap();
    (out, text, serde_json::from_str(&audit).unwrap())
}

#[test]
fn the_reviewer_writes_what_it_refused_twice() {
    let (out, text, audit) = rescued("1 | Acme 推出火箭 | 這款火箭有 3000 具引擎", Some("1 | OK"));
    assert_eq!(out, markers("ok"));
    assert!(text.contains("*Acme 推出火箭*\n這款火箭有 3000 具引擎 ["), "{text}");
    assert_eq!((&audit[0]["by_reviewer"], &audit[1]["by_reviewer"]), (&true.into(), &false.into()));
    assert_eq!(audit[0]["review"].as_array().unwrap().len(), 3);
}

#[test]
fn the_reviewers_own_draft_is_still_checked() {
    let long = format!("1 | Acme 推出火箭 | {}", "長".repeat(131));
    for (draft, last) in [
        ("1 | Acme 推出火箭 | 這款火箭有 4000 具引擎", None),
        (long.as_str(), None),
        ("1 | NO", None),
        ("1 | Acme 推出火箭 | 這款火箭有 3000 具引擎", Some("1 | NO | 火箭 | 不對")),
    ] {
        let (out, text, audit) = rescued(draft, last);
        assert_eq!(out, markers("ok"));
        assert!(text.contains("*Acme 發表 Rocket & Co*\n["), "{draft}: {text}");
        assert_eq!(audit[0]["by_reviewer"], false);
    }
    // No verdict on its own draft: not printed, and reported.
    let (out, text, _) = rescued("1 | Acme 推出火箭 | 這款火箭有 3000 具引擎", Some("沒有判定"));
    assert_eq!(out, markers("degraded"));
    assert!(!text.contains("這款火箭"), "{text}");
}

#[test]
fn the_reviewer_reads_stdin_and_an_error_reply_is_no_answer() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let script = env.home.join("claude-stub");
    let ask = |body: &str, prompt: &str| {
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let r = Reviewer { command: script.display().to_string(), model: "m".into(), timeout_secs: 20 };
        ask_reviewer(&r, "guide_review", prompt)
    };
    // Longer than one argument may be.
    let long = "x".repeat(200_000);
    let answer = ask(r#"n=$(wc -c); printf '{"is_error":false,"result":"%d %s"}' "$n" "$ANTHROPIC_API_KEY""#, &long);
    assert_eq!(answer.as_deref(), Some("200000 "));
    assert_eq!(ask(r#"cat >/dev/null; echo '{"is_error":true,"result":"limit reached"}'"#, "p"), None);
    assert_eq!(ask("cat >/dev/null; echo nonsense", "p"), None);
}

fn path(env: &Env) -> std::path::PathBuf {
    env.shadow_dir().join(format!("{FILE_DATE}-guide.md"))
}

fn run(env: &Env, stub: &Stub, ask: &(dyn Fn(&str, &str) -> Option<String> + Sync)) -> (i32, String, String) {
    write_config(env, &stub.base);
    env.write_feed_config(&[("在地媒體", stub.url("/feed"))]);
    std::env::set_var("NULLCLAW_JOB_ID", JOB);
    let mut out = Vec::new();
    let code = run_shadow_guide_with(&Ours, DATE, ask, &mut out);
    std::env::remove_var("NULLCLAW_JOB_ID");
    let text = std::fs::read_to_string(path(env)).unwrap_or_default();
    (code, String::from_utf8(out).unwrap(), text)
}

fn answers(variant: &str, prompt: &str) -> Option<String> {
    assert!(!prompt.contains("PROSE"), "description prose reached a prompt: {prompt}");
    Some(match variant {
        "guide_queries" => "1 | Acme Rocket\n2 | Ghostware\nSTAR | 1",
        "guide_match" => "題目 1 | 1,2\n題目 2 | NONE",
        "guide_supplement" => "2,1",
        "guide_check" => "1 | OK",
        "guide_same" => "1 | SAME",
        "guide_twice" => "DUP | NONE",
        "guide_review" => APPROVED,
        "guide_rewrite" => "1 | NO",
        "guide_write" if prompt.contains("Acme") => "1 | Acme 火箭上市 | 搭載 3000 具引擎",
        "guide_write" if prompt.contains("工研院") => "1 | 評測出爐 | 共 12 個模型參加",
        "guide_write" => "1 | 資安新法三讀 | 立法院已經通過",
        v => panic!("unexpected variant {v}"),
    }.to_string())
}

#[test]
fn topics_carry_opened_sources_and_the_unfound_one_says_so() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17｜[大]新聞", PUBLISHED, CHAPTERS));
    let (code, out, text) = run(&env, &stub, &answers);

    assert_eq!((code, out), (0, markers("ok")), "{text}");
    let host = stub.base.trim_start_matches("http://");
    // The dead first candidate is skipped; the readable one is linked.
    assert!(text.contains(&format!("1. ⭐ *Acme 火箭上市*\n搭載 3000 具引擎 [{host}]({}/rocket)\n", stub.base)), "{text}");
    assert!(text.contains("2. Ghostware 上線：❌ 沒找到可靠來源"), "{text}");
    assert!(text.contains("📺 主看：[AI 日報 11/17｜大新聞](https://www.youtube.com/watch?v=DAILY)"), "{text}");
    // supplement_max is 1: one story, from our own feed.
    assert_eq!(text.split("我們的補充").nth(1).unwrap().matches("](http").count(), 1, "{text}");
    assert!(!text.contains("PROSE"));
    let audit = std::fs::read_to_string(path(&env).with_extension("audit.json")).unwrap();
    let audit: serde_json::Value = serde_json::from_str(&audit).unwrap();
    assert_eq!(audit[0]["sentence"], "搭載 3000 具引擎");
    assert!(audit[0]["source"].as_str().unwrap().contains("3,000 engines"), "{audit}");
}

#[test]
fn a_figure_the_page_does_not_have_drops_the_sentence_and_keeps_the_link() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, _, text) = run(&env, &stub, &|v, p| match v {
        "guide_write" if p.contains("Acme") => Some("1 | Acme 火箭上市 | 搭載 4000 具引擎".into()),
        _ => answers(v, p),
    });
    assert!(text.contains("*Acme 發表 Rocket & Co*\n["), "{text}");
    assert!(!text.contains("4000"), "{text}");
}

#[test]
fn a_sentence_the_second_reading_does_not_confirm_is_dropped() {
    for verdict in [Some("1 | NO | 3000 | 三百 | Acme shipped Rocket".to_string()), None] {
        let env = Env::new();
        let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
        let (_, _, text) = run(&env, &stub, &|v, p| match v {
            "guide_check" => verdict.clone(),
            _ => answers(v, p),
        });
        assert!(text.contains("*Acme 發表 Rocket & Co*\n["), "{text}");
        assert!(!text.contains("3000"), "{text}");
    }
}

#[test]
fn a_faulted_summary_is_rewritten_with_the_fault_and_never_edited() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, _, text) = run(&env, &stub, &|v, p| Some(match v {
        "guide_check" if p.contains("標題與重點：Acme 火箭上市。每季搭載") => "1 | NO | 每季 | 已經 | Acme shipped Rocket",
        "guide_check" => "1 | OK",
        "guide_write" if p.contains("重新確認後再寫：\n「每季」") => "1 | Acme 火箭上市 | 搭載 3000 具引擎",
        "guide_write" if p.contains("Acme") => "1 | Acme 火箭上市 | 每季搭載 3000 具引擎",
        _ => return answers(v, p),
    }.into()));
    assert!(text.contains("*Acme 火箭上市*\n搭載 3000 具引擎 ["), "{text}");
}

#[test]
fn the_heading_is_checked_with_the_summary() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, _, text) = run(&env, &stub, &|v, p| match v {
        "guide_check" if p.contains("Acme") => Some("1 | NO | 火箭上市 | 火箭延期 | Acme shipped Rocket".into()),
        _ => answers(v, p),
    });
    assert!(!text.contains("火箭上市"), "{text}");
    assert!(text.contains("/rocket)"), "{text}");
}

#[test]
fn one_dissenting_reading_does_not_sink_a_summary() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let first = std::sync::atomic::AtomicBool::new(true);
    let (_, _, text) = run(&env, &stub, &|v, p| match v {
        "guide_check" if p.contains("Acme") && first.swap(false, std::sync::atomic::Ordering::SeqCst) =>
            Some("1 | NO | 搭載 | 出貨 | Acme shipped Rocket".into()),
        _ => answers(v, p),
    });
    assert!(text.contains("搭載 3000 具引擎"), "{text}");
}

#[test]
fn a_fault_needs_words_from_the_summary_and_proof_from_the_page() {
    let page = "The auditor reviews  verified providers quarterly; 88 are probed.";
    let check = |a: &str| {
        let f: Vec<String> = a.split('|').map(str::to_string).collect();
        proven_fault("每季稽核 88 家。", Some(&f), page)
    };
    assert_eq!(check("OK"), Some(None));
    assert!(check("NO|88 家|通過驗證的供應商|reviews verified providers quarterly").unwrap().is_some());
    assert!(check("NO|每季|不明|無").unwrap().is_some());
    // Words not in the summary, or proof not on the page: nothing proven.
    assert_eq!(check("NO|99 家|88 家|88 are probed"), Some(None));
    assert_eq!(check("NO|88 家|90 家|ninety are probed"), Some(None));
    // The quoted proof says the same thing.
    let same: Vec<String> = ["NO", "檢測 88 家", "檢查", "也定期檢測88家供應商"].map(String::from).to_vec();
    assert_eq!(proven_fault("檢測 88 家。", Some(&same), "該公司也定期檢測88家供應商"), Some(None));
    // The correction says the same thing.
    assert_eq!(check("NO|每季稽核 88 家|每季都稽核 88 家|reviews verified providers quarterly"), Some(None));
    // Not an answer at all.
    assert_eq!(check("NO"), None);
    assert_eq!(proven_fault("x", None, page), None);
}

#[test]
fn a_page_judged_off_topic_is_not_offered_as_the_source() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, _, text) = run(&env, &stub, &|v, p| match v {
        "guide_write" if p.contains("Acme") => Some("1 | NO".into()),
        _ => answers(v, p),
    });
    assert!(text.contains("1. ⭐ Acme 發表 Rocket & Co：❌ 沒找到可靠來源"), "{text}");
    assert!(!text.contains("/rocket"), "{text}");
}

#[test]
fn a_day_without_an_episode_says_so_and_still_carries_our_news() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/16", "2026-11-15T23:00:00+00:00", CHAPTERS));
    let (code, out, text) = run(&env, &stub, &answers);
    assert_eq!((code, out), (0, markers("ok")), "{text}");
    assert!(text.contains("📺 主播今日未更新"), "{text}");
    assert!(text.contains("*我們的新聞*\n1. "), "{text}");
}

#[test]
fn a_failed_supplement_pick_is_degraded_not_silently_empty() {
    let env = Env::new();
    let stub = site(channel("AI 日報 11/17", PUBLISHED, CHAPTERS));
    let (_, out, text) = run(&env, &stub, &|v, p| match v {
        "guide_supplement" => None,
        _ => answers(v, p),
    });
    assert_eq!(out, markers("degraded"), "{text}");
    assert!(text.contains("/rocket"), "{text}");
}

#[test]
fn no_config_is_a_failure_and_writes_nothing() {
    let env = Env::new();
    let mut out = Vec::new();
    assert_eq!(run_shadow_guide_with(&Ours, DATE, &answers, &mut out), 1);
    assert!(!path(&env).exists());
}

#[test]
fn an_error_page_is_not_a_day_without_an_episode() {
    let env = Env::new();
    write_config(&env, "http://127.0.0.1:1");
    let cfg = load_config(&news::guide::config_file()).unwrap();
    assert!(find_episode("<html>503</html>", &cfg, FILE_DATE).is_err());
}

#[test]
fn answers_parse_with_or_without_a_label() {
    let got = numbered_fields("好的：\n題目 1 | 2,3\n#2 | a | b\n- 3. | c\n4 |\nSTAR | 1,2");
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!((got[&1][0].as_str(), got[&2].len(), got[&3][0].as_str()), ("2,3", 2, "c"));
}

#[test]
fn figures_compare_without_separators() {
    assert!(figures_supported("增加 3000%", "jumped 3,000% since"));
    assert!(!figures_supported("增加 300%", "jumped 3,000% since"));
    assert!(figures_supported("沒有數字", ""));
    assert!(figures_supported("約5.5億美元", "about $550 million"));
    assert!(figures_supported("1億美元、90萬英鎊", "$100M in compute and £900,000"));
    assert!(figures_supported("7500 億參數", "a 750-billion-parameter model"));
    assert!(figures_supported("成立 2 年", "the two-year-old company"));
    assert!(!figures_supported("約1千萬美元", "about $100 million over 1 year"));
    assert!(figures_supported("自12月1日起", "since Dec. 1"));
    assert!(figures_supported("自 12 月 1 日起", "since December 1"));
    assert!(!figures_supported("自12月1日起", "since Nov. 1"));
}

#[test]
fn page_text_prefers_paragraphs_over_chrome() {
    let t = page_text(&article("真正的內文在這裡，說明了整件事情的經過與影響"));
    assert!(t.starts_with("真正的內文") && !t.contains("menu"), "{t}");
}
