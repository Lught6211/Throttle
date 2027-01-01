//! The brain of the watchdog, with a made up clock.

use std::time::{Duration, Instant};
use throttle::gpu::Settings;
use throttle::watchdog::rules::{Rules, Stage, Strikes, confirm_time};

fn core(v: i32) -> Settings {
    Settings { core_mhz: Some(v), ..Default::default() }
}

fn stock() -> Settings {
    Settings { power_mw: Some(200_000), core_mhz: Some(0), mem_mhz: Some(0), ..Default::default() }
}

/// Rules with one change that waits for an OK.
fn waiting(change: &Settings) -> (Rules, Instant, Instant) {
    let start = Instant::now();
    let until = start + Duration::from_secs(20);
    let mut r = Rules::default();
    r.before_change(&stock(), change, until);
    (r, start, until)
}

#[test]
fn time_runs_out_exactly_once() {
    let (mut r, start, until) = waiting(&core(50));
    assert!(!r.is_too_late(start));
    assert!(r.is_too_late(until));
    assert_eq!(r.undo_last(), core(0), "only what we touched goes back");
    assert_eq!(r.stage(), Stage::Idle);
    assert!(!r.is_too_late(until));
}

#[test]
fn confirming_in_time_keeps_it() {
    let (mut r, start, until) = waiting(&core(50));
    assert!(r.confirm(start));
    assert_eq!(r.stage(), Stage::On);
    assert!(!r.is_too_late(until));
    assert_eq!(r.undo_all(), core(0));
}

#[test]
fn confirming_too_late_does_not_count() {
    let (mut r, _, until) = waiting(&core(50));
    assert!(!r.confirm(until));
    assert!(r.is_too_late(until));
}

#[test]
fn a_second_change_falls_back_to_the_first() {
    let (mut r, start, until) = waiting(&core(50));
    r.confirm(start);
    let now = Settings { core_mhz: Some(50), ..stock() };
    r.before_change(&now, &core(100), until);
    assert_eq!(r.live(), &core(100));

    assert_eq!(r.undo_last(), core(50), "back to the confirmed one");
    assert_eq!(r.stage(), Stage::On);
    assert_eq!(r.live(), &core(50));
    assert_eq!(r.undo_all(), core(0), "a crash still goes all the way back");
}

#[test]
fn a_crash_restores_everything_from_all_changes() {
    let (mut r, start, until) = waiting(&core(50));
    r.confirm(start);
    let now = Settings { core_mhz: Some(50), ..stock() };
    let power = Settings { power_mw: Some(240_000), ..Default::default() };
    r.before_change(&now, &power, until);
    let all = Settings { core_mhz: Some(0), power_mw: Some(200_000), ..Default::default() };
    assert_eq!(r.undo_all(), all);
}

#[test]
fn two_changes_without_an_ok_go_back_to_the_start() {
    let (mut r, _, until) = waiting(&core(50));
    let now = Settings { core_mhz: Some(50), ..stock() };
    r.before_change(&now, &core(100), until);
    assert_eq!(r.undo_last(), core(0));
}

#[test]
fn nothing_to_undo_when_idle() {
    let mut r = Rules::default();
    assert!(!r.confirm(Instant::now()));
    assert!(r.undo_last().is_empty());
    assert!(r.undo_all().is_empty());
}

#[test]
fn strikes_need_to_be_in_a_row() {
    let mut s = Strikes::new(3);
    assert!(!s.add(true));
    assert!(!s.add(true));
    assert!(!s.add(false), "one good check starts over");
    assert!(!s.add(true));
    assert!(!s.add(true));
    assert!(s.add(true));
    assert!(!s.add(true), "starts over after it fired");
}

#[test]
fn the_wait_is_never_endless() {
    assert_eq!(confirm_time(0), Duration::from_secs(1));
    assert_eq!(confirm_time(20), Duration::from_secs(20));
    assert_eq!(confirm_time(u64::MAX), Duration::from_secs(120));
}
