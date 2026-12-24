//! Rules and alert episodes. All holdings here are made up.

use fin_watch::alert::{step, State};
use fin_watch::checks::*;
use fin_watch::config::Config;
use fin_watch::overview::parse;
use inflation_con::analysis::Obs;
use market_fetch::yahoo::PriceQuote;

const TODAY: &str = "2026-12-24";
const BOOK: &str = "overview\taccount demo\tcapture 1\t2026-12-20T00:00:00Z\tregime risk-on\n\
position\tshares\tvalue\tweight%\tgoal\tband\n\
AAA\t20.0000\t2000.00\t20.0\t18-22 all\tIN (2026-12-18)\n\
BBB\t10.0000\t1000.00\t10.0\t-\t- (2026-12-18 stale)\n\
cash\t-\t7000.00\t70.0\t-\t-\n\
TOTAL\t-\t10000.00\t100\t-\t-\n\
bucket\tattack-sleeve\t-\t20.0\t18-22 all\tIN\n";

fn cfg() -> Config {
    Config::parse(include_str!("../../../fin-watch/config.example.json")).unwrap()
}
fn q(date: &str, close: f64, adj: Option<f64>) -> PriceQuote {
    PriceQuote { close, adj_close: adj, date: date.into() }
}
fn months(from: (i32, i32), v: &[f64]) -> Vec<Obs> {
    v.iter()
        .enumerate()
        .map(|(i, v)| {
            let m = from.0 * 12 + from.1 - 1 + i as i32;
            Obs { day: format!("{:04}-{:02}-01", m / 12, m % 12 + 1), value: *v }
        })
        .collect()
}
fn index(steps: &[f64]) -> Vec<f64> {
    steps.iter().fold(vec![100.0], |mut v, s| {
        v.push(v.last().unwrap() * (1.0 + s / 100.0));
        v
    })
}

#[test]
fn slots_are_repriced_and_the_band_edges_are_inside() {
    let book = parse(BOOK, "demo").unwrap();
    assert_eq!(book.captured, "2026-12-20");
    let at = |a: f64| {
        slots(&book, &|t| Ok(vec![q("2026-12-22", if t == "AAA" { a } else { 100.0 }, None)]), TODAY, 10)
            .unwrap()
    };
    let same = at(100.0);
    assert_eq!(same.len(), 1, "a holding without a band is not a slot");
    assert_eq!(same[0].level, 0);
    assert!(same[0].text.contains("20.0%"));
    // 20 shares at 120 = 2400 of 10400 = 23.1%; the cached 20.0% would hide it.
    assert_eq!(at(120.0)[0].level, 1);
    assert_eq!(at(80.0)[0].level, 1); // 16.7%
}

#[test]
fn one_missing_or_stale_price_voids_every_weight() {
    let book = parse(BOOK, "demo").unwrap();
    let e = slots(&book, &|t| if t == "BBB" { Err("x".into()) } else { Ok(vec![q("2026-12-22", 1.0, None)]) }, TODAY, 10);
    assert!(e.unwrap_err().contains("BBB"));
    let e = slots(&book, &|_| Ok(vec![q("2026-12-01", 1.0, None)]), TODAY, 10);
    assert!(e.unwrap_err().contains("2026-12-01"));
}

#[test]
fn overview_refuses_the_wrong_account_and_empty_output() {
    assert!(parse(BOOK, "other").is_err());
    assert!(parse("", "demo").is_err());
}

#[test]
fn a_distribution_is_not_a_drawdown() {
    // Close falls 30%, but 10 of it was paid out.
    let rows = Ok(vec![q("2026-10-05", 100.0, Some(90.0)), q("2026-12-22", 70.0, Some(72.0))]);
    let c = drawdown_check(&rows, &cfg(), TODAY).unwrap();
    assert!(c.text.contains("-20.0%"), "{}", c.text);
    assert_eq!(c.level, 1, "the threshold itself triggers");
    let rows = Ok(vec![q("2026-10-05", 100.0, Some(90.0)), q("2026-12-22", 70.0, Some(73.0))]);
    assert_eq!(drawdown_check(&rows, &cfg(), TODAY).unwrap().level, 0);
    let rows = Ok(vec![q("2026-10-05", 100.0, Some(90.0)), q("2026-12-22", 70.0, None)]);
    assert!(drawdown_check(&rows, &cfg(), TODAY).is_err(), "never fall back to the plain close");
}

#[test]
fn rate_thresholds_face_opposite_ways() {
    let o = |v| Ok(vec![Obs { day: "2026-12-22".into(), value: v }]);
    assert_eq!(breakeven(&o(2.5), &cfg(), TODAY).unwrap().level, 0);
    assert_eq!(breakeven(&o(2.51), &cfg(), TODAY).unwrap().level, 1);
    assert_eq!(nominal(&o(4.3), &cfg(), TODAY).unwrap().level, 0);
    assert_eq!(nominal(&o(4.29), &cfg(), TODAY).unwrap().level, 1);
}

#[test]
fn oil_to_core_needs_two_rises_and_rising_energy() {
    let core = |s: &[f64]| Ok(months((2026, 8), &index(s)));
    let up = Ok(months((2026, 5), &[100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 101.0]));
    let down = Ok(months((2026, 5), &[100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 99.0]));
    assert_eq!(oil_to_core(&core(&[0.2, 0.3, 0.4]), &up).unwrap().level, 1);
    assert_eq!(oil_to_core(&core(&[0.2, 0.3, 0.4]), &down).unwrap().level, 0);
    assert_eq!(oil_to_core(&core(&[0.3, 0.3, 0.4]), &up).unwrap().level, 0);
    // 0.26 -> 0.29 -> 0.34 all publish as 0.3.
    assert_eq!(oil_to_core(&core(&[0.26, 0.29, 0.34]), &up).unwrap().level, 0);
}

#[test]
fn a_month_that_was_never_collected_is_not_bridged() {
    let mut core = months((2026, 7), &index(&[0.2, 0.2, 0.3, 0.4]));
    core.remove(2);
    let energy = Ok(months((2026, 5), &[100.0; 7]));
    assert!(oil_to_core(&Ok(core), &energy).unwrap_err().contains("不連續"));
}

#[test]
fn inflation_levels_follow_the_classifier() {
    let mk = |s: f64| Ok(months((2026, 1), &index(&[s; 9])));
    let be = Ok(vec![Obs { day: "2026-12-22".into(), value: 2.6 }]);
    let lv = |s| inflation(&mk(s), &mk(s), &be, "restrictive").unwrap().level;
    assert_eq!((lv(0.1), lv(0.26), lv(0.4)), (0, 1, 2));
    assert!(inflation(&Err("down".into()), &mk(0.1), &be, "unclear").is_err());
}

#[test]
fn an_episode_is_announced_once_and_closes_only_after_distinct_clear_days() {
    let c = |level, date: &str| Check { key: "k".into(), level, date: date.into(), text: String::new() };
    let run = |st: &State, level, date: &str| step(st, &[c(level, date)], 2);
    let (f, s) = run(&State::new(), 1, "d1");
    assert_eq!(f.len(), 1);
    let (f, s) = run(&s, 1, "d2");
    assert!(f.is_empty(), "still open");
    let (_, s) = run(&s, 0, "d3");
    let (f, s) = run(&s, 1, "d4");
    assert!(f.is_empty(), "one clear day does not close it");
    let (_, s) = run(&s, 0, "d5");
    let (_, s) = run(&s, 0, "d5"); // a holiday repeats the same observation
    let (f, s) = run(&s, 1, "d6");
    assert!(f.is_empty(), "the same date must not count twice");
    let (_, s) = run(&s, 0, "d7");
    let (_, s) = run(&s, 0, "d8");
    assert_eq!(run(&s, 1, "d9").0.len(), 1, "a new episode");
    let (_, s) = run(&State::new(), 1, "d1");
    assert_eq!(run(&s, 2, "d2").0.len(), 1, "YELLOW to RED is news");
    let (_, kept) = step(&s, &[], 2);
    assert_eq!(kept, s, "no data is not 'cleared'");
}
