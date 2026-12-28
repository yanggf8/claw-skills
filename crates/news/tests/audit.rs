//! `news audit`: one guide file beside everything needed to check it.

mod support;

use news::audit::run_audit;
use serde_json::json;
use support::*;

const DATE: &str = "2026-12-28";
const JOB: &str = "skill-guide:1";

fn article(p: &str) -> String {
    format!("<html><body><p>{}</p></body></html>", format!("{p} ").repeat(30))
}

fn write_day(env: &Env, date: &str, md: &str, rows: serde_json::Value) {
    let md_path = env.shadow_dir().join(format!("{date}-guide.md"));
    std::fs::create_dir_all(env.shadow_dir()).unwrap();
    std::fs::write(&md_path, md).unwrap();
    std::fs::write(md_path.with_extension("audit.json"), rows.to_string()).unwrap();
}

/// Two stories: one the episode's, sent back once; one ours, whose link died.
fn day(env: &Env, stub: &Stub) {
    let b = &stub.base;
    let md = format!("*🤖 AI 新聞 {DATE}*\n📺 主看：[AI 日報]({b}/video)\n\n*一、主播報的，附原文*\n\
1. ⭐ *火箭上市*\nAcme 推出火箭。 [x]({b}/rocket)\n\n*二、我們的補充（主播沒報）*\n\
1. *Neutrino-2 壓縮模型*\nFermion Research 稱 Neutrino-2 只要 4.8GB。 [x]({b}/gone)\n");
    write_day(env, DATE, &md, json!([
        {"heading": "火箭上市", "sentence": "Acme 推出火箭。", "url": format!("{b}/rocket"),
         "source": "ROCKET SOURCE", "by_reviewer": true, "review": [
            {"verdict": "NO", "heading": "火箭升空", "sentence": "火箭已經升空。", "notes": ["升空", "內文只說上市"]},
            {"verdict": "OK", "heading": "火箭上市", "sentence": "Acme 推出火箭。", "notes": []}]},
        {"heading": "Neutrino-2 壓縮模型", "sentence": "Fermion Research 稱 Neutrino-2 只要 4.8GB。",
         "url": format!("{b}/gone"), "source": "NEUTRINO SOURCE", "by_reviewer": false, "review": []},
    ]));
}

fn site() -> Stub {
    Stub::start(|_| vec![("/video", ok("<html></html>")), ("/rocket", ok(&article("Acme ships its Rocket")))])
}

fn audit(story: Option<usize>) -> (i32, String) {
    let mut out = Vec::new();
    let code = run_audit(DATE, story, &mut out);
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn each_story_is_shown_with_its_source_its_rejections_and_its_link() {
    let env = Env::new();
    let stub = site();
    day(&env, &stub);
    let before = env.shadow_listing();
    let (code, text) = audit(None);
    assert_eq!(code, 0);
    let (first, second) = text.split_once("=== 2. ").unwrap();
    assert!(first.contains("=== 1. 火箭上市（主看 1）==="), "{text}");
    assert!(first.contains(&format!("連結：打得開 {}/rocket", stub.base)), "{text}");
    assert!(first.contains("重點由審稿的 Claude 補寫"), "{text}");
    assert!(first.contains("火箭已經升空。\n  原因：升空；內文只說上市"), "{text}");
    assert_eq!(first.matches("退稿（").count(), 1, "the approved draft is not a rejection: {text}");
    assert!(first.contains("ROCKET SOURCE"), "{text}");
    assert!(second.contains("（補充 1）") && second.contains("連結：⚠️ 程式讀不到（fetch: "), "{text}");
    assert!(text.contains(&format!("主看影片：打得開 {}/video", stub.base)), "{text}");
    assert!(!text.contains("疑似重複") && !text.contains("審稿檔"), "{text}");
    assert_eq!(env.shadow_listing(), before, "reads only");
    assert!(env.all_traces().is_empty(), "reads only");
}

#[test]
fn a_story_of_the_last_seven_days_is_flagged_but_one_shared_name_is_not() {
    let env = Env::new();
    let stub = site();
    day(&env, &stub);
    let old = "*一、主播報的，附原文*\n1. *Neutrino-2 推理模型*\nFermion Research 發布，權重僅 4.8 GB。 [y](https://other.example/a)\n\n2. *Acme 裁員*\nAcme 說明。 [y](https://other.example/b)\n";
    write_day(&env, "2026-12-20", old, json!([]));
    assert!(!audit(None).1.contains("疑似重複"), "eight days ago");
    write_day(&env, "2026-12-21", old, json!([]));
    let (_, text) = audit(None);
    assert_eq!(text.matches("疑似重複").count(), 1, "{text}");
    assert!(text.contains("疑似重複：2026-12-21 主看 1"), "{text}");
}

#[test]
fn an_edit_to_only_one_of_the_two_files_is_flagged() {
    let env = Env::new();
    let stub = site();
    day(&env, &stub);
    let path = env.shadow_dir().join(format!("{DATE}-guide.md"));
    let md = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, md.replace("Acme 推出火箭。", "Acme 改了。").replace("/gone", "/swapped")
        .replace("*Neutrino-2 壓縮模型*", "*新標題*")).unwrap();
    let (_, text) = audit(None);
    assert!(text.contains("檔裡印的重點和審稿檔不同"), "{text}");
    assert!(text.contains("（檔裡沒有這個標題）"), "{text}");
    assert!(text.contains(&format!("審稿檔沒有的連結：{}/swapped", stub.base)), "{text}");
}

#[test]
fn the_run_summary_counts_only_the_run_that_wrote_the_file() {
    let env = Env::new();
    let stub = site();
    day(&env, &stub);
    let path = env.shadow_dir().join(format!("{DATE}-guide.md")).display().to_string();
    let ev = |job: &str, event: &str, rest: serde_json::Value| {
        let mut e = rest;
        e["job_id"] = json!(job);
        e["event"] = json!(event);
        e.to_string()
    };
    let page = |job: &str, reason: &str| ev(job, "guide_page_unusable", json!({"title": "T", "reason": reason}));
    let end = |job: &str, path: &str| ev(job, "ai_guide_shadow", json!({
        "path": path, "topics": 2, "sourced": 1, "supplement": 1, "elapsed_ms": 9000, "problems": ["壞了"]}));
    let lines = [
        page(JOB, "paywall: https://old.example"), end(JOB, &path),
        page(JOB, "fetch: HTTP 403: https://a.example"), page("other:2", "bot check: https://c.example"),
        page(JOB, "fetch: HTTP 403: https://b.example"),
        ev(JOB, "guide_asked_again", json!({"variant": "guide_match"})),
        ev(JOB, "guide_topic", json!({"topic": "鬼題目", "query": "ghost", "matched": [], "link": null})),
        end(JOB, &path), end("other:2", "/another/day-guide.md"),
    ];
    std::fs::write(news::config::trace_file(), lines.join("\n")).unwrap();
    let (_, text) = audit(None);
    let run = text.split_once("=== 產生過程 ===").unwrap().1;
    assert!(run.contains("2 題有 1 題找到來源，補充 1 則，9 秒") && run.contains("⚠️ 壞了"), "{run}");
    assert!(run.contains("不能用的網頁：2 個\n  fetch: HTTP 403：2 個"), "{run}");
    assert!(run.contains("重問模型：1 次（guide_match）"), "{run}");
    assert!(run.contains("沒找到來源：鬼題目\n  查詢：ghost"), "{run}");
}

#[test]
fn one_story_can_be_asked_for_and_a_missing_one_is_an_error() {
    let env = Env::new();
    let stub = site();
    day(&env, &stub);
    let (code, text) = audit(Some(2));
    assert_eq!(code, 0);
    assert!(text.contains("NEUTRINO SOURCE") && !text.contains("ROCKET SOURCE") && !text.contains("產生過程"), "{text}");
    assert_eq!(audit(Some(3)), (1, String::new()));
    std::fs::remove_file(env.shadow_dir().join(format!("{DATE}-guide.md"))).unwrap();
    assert_eq!(audit(None), (1, String::new()));
}
