//! The real thing: a real watchdog process, a real pipe, real crashes. Only the GPU is pretend.
//! The pretend GPU is a file, so we can see what the watchdog did after the app is dead.
//! It only exists in debug builds, so `cargo test --release` skips this file.
#![cfg(debug_assertions)]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use throttle::contest::Idea;
use throttle::engine::{Cmd, Engine, LeftoverWhy, Phase, Setup, View};
use throttle::fans::{COOL, Can, FanPlan};
use throttle::gpu::driver_settings::Knob;
use throttle::gpu::sim::SimState;
use throttle::gpu::{
    Cap, Control, Controls, Fan, Notes, OffsetRange, Settings, Support, Turbo, Volt,
};
use throttle::os::power_plan::HIGH_PERFORMANCE;
use throttle::profiles::{Kind, Profile};
use throttle::shared::Level;
use throttle::store::{Saved, Store, Trying};
use throttle::tune::logic::Load;
use throttle::watchdog::client::Client;
use throttle::watchdog::messages::{FromDog, Help, ToDog, Why};
use throttle::watchdog::rig::Source;

const APP: &str = env!("CARGO_BIN_EXE_throttle");

/// A folder with a pretend GPU in it. Gone when the test is done.
struct Bench {
    dir: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("throttle_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b = Self { dir };
        SimState::default().save(&b.gpu());
        b
    }

    fn gpu(&self) -> PathBuf {
        self.dir.join("gpu.json")
    }

    fn state(&self) -> SimState {
        SimState::load(&self.gpu()).unwrap()
    }

    fn change(&self, f: impl FnOnce(&mut SimState)) {
        let mut s = self.state();
        f(&mut s);
        s.save(&self.gpu());
    }

    fn store(&self) -> Store {
        Store::new(self.dir.join("store"))
    }

    fn engine(&self) -> Engine {
        engine(self.gpu(), self.store())
    }

    fn is_stock(&self) -> bool {
        self.state().settings == SimState::default().settings
    }

    fn is_tuned(&self) -> bool {
        tuned().changes_from(&self.state().settings).is_empty()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn engine(gpu: PathBuf, store: Store) -> Engine {
    let setup =
        Setup { source: Source::Sim(gpu), gpus: vec![], gpu_problem: None, store, exe: APP.into() };
    Engine::start(setup, || {})
}

fn apply(e: &Engine, want: Settings, confirm_secs: u64, trusted: bool) {
    e.send(Cmd::Apply { want, mode: Some(Kind::Gaming), trusted, confirm_secs });
}

/// Everything from the Lab page.
fn lab() -> Settings {
    Settings {
        volt: Some(Volt::At { mv: 850, mhz: 2100 }),
        boost: Some([true, true]),
        cpu_mv: Some(-60),
        ..Default::default()
    }
}

fn turbo_map(mode: u32, mhz: u32) -> Turbo {
    [("plan".to_owned(), mode), ("plan/mhz".to_owned(), mhz)].into()
}

fn tuned() -> Settings {
    Settings {
        power_mw: Some(240_000),
        core_mhz: Some(50),
        mem_mhz: Some(100),
        fans: Some(vec![Fan::Fixed(70); 2]),
        cap: Some(Cap::Mhz(2400)),
        turbo: Some(turbo_map(0, 3600)),
        plan: Some(HIGH_PERFORMANCE.into()),
        ..lab()
    }
}

fn wait_for(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < end, "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn see(e: &Engine, what: &str, secs: u64, ok: impl Fn(&View) -> bool) {
    wait_for(what, secs, || ok(&e.view()));
}

fn is_waiting(v: &View) -> bool {
    matches!(v.phase, Phase::Waiting { .. })
}

fn says(v: &View, part: &str) -> bool {
    v.notice.as_ref().is_some_and(|n| n.text.contains(part))
}

fn apply_and_keep(e: &Engine) {
    apply(e, tuned(), 10, false);
    see(e, "the countdown", 20, is_waiting);
    e.send(Cmd::Confirm);
    see(e, "the confirm", 5, |v| v.on);
}

#[test]
fn no_answer_brings_the_old_settings_back() {
    let b = Bench::new("timeout");
    let e = b.engine();
    apply(&e, tuned(), 2, false);
    see(&e, "the countdown", 20, is_waiting);
    assert!(b.is_tuned());
    assert!(b.store().saved().is_some(), "old values are on disk first");
    see(&e, "the restore", 10, |v| says(v, "did not confirm"));
    assert!(b.is_stock());
    assert!(b.store().saved().is_none());
    e.quit(false);
}

#[test]
fn go_back_works_during_the_countdown() {
    let b = Bench::new("undo");
    let e = b.engine();
    apply(&e, tuned(), 30, false);
    see(&e, "the countdown", 20, is_waiting);
    e.send(Cmd::Undo);
    see(&e, "the restore", 5, |v| v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn kept_settings_stay_until_a_normal_close() {
    let b = Bench::new("close");
    let e = b.engine();
    apply_and_keep(&e);
    std::thread::sleep(Duration::from_secs(4));
    assert!(b.is_tuned(), "confirmed, so the countdown must not fire");
    e.quit(false);
    assert!(b.is_stock());
    assert!(b.store().saved().is_none());
}

#[test]
fn keep_on_close_can_be_undone_next_time() {
    let b = Bench::new("keep");
    let e = b.engine();
    apply_and_keep(&e);
    e.quit(true);
    let mut kept = tuned();
    let stock = SimState::default().settings;
    for c in [Control::Turbo, Control::Boost, Control::CpuVolt] {
        kept.remove(c);
    }
    let on = b.state().settings;
    assert!(kept.changes_from(&on).is_empty(), "the GPU part stays: {on:?}");
    let whole_pc = stock.whole_pc();
    assert!(whole_pc.changes_from(&on).is_empty(), "this never stays without us: {on:?}");

    let e = b.engine();
    let left = e.view().leftover.expect("the app should offer the old settings");
    assert_eq!(left.why, LeftoverWhy::Kept);
    e.send(Cmd::PutBackLeftover);
    see(&e, "the old settings", 20, |v| v.leftover.is_none() && v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
    assert!(b.store().saved().is_none());
}

#[test]
fn a_kept_mode_gets_its_watchdog_back() {
    let b = Bench::new("adopt");
    let e = b.engine();
    apply_and_keep(&e);
    e.quit(true);

    let e = b.engine();
    assert!(e.view().leftover.is_some());
    apply(&e, tuned(), 10, true);
    see(&e, "the mode", 20, |v| v.on && v.mode == Some(Kind::Gaming) && v.leftover.is_none());
    wait_for("the parts that never stay", 5, || b.is_tuned());
    e.send(Cmd::TurnOff);
    see(&e, "the end of the mode", 10, |v| !v.on && v.phase == Phase::Ready);
    assert!(b.is_stock(), "back to the values from before the first session");
    e.quit(false);
}

#[test]
fn a_mode_that_is_on_already_is_shown_and_protected() {
    let b = Bench::new("adopt_same");
    let e = b.engine();
    apply_and_keep(&e);
    e.quit(true);

    // The old values are forgotten, like after "Keep it like this".
    let e = b.engine();
    e.send(Cmd::ForgetLeftover);
    let want = Settings { core_mhz: Some(50), mem_mhz: Some(100), ..Default::default() };
    apply(&e, want, 10, true);
    see(&e, "the mode without any change", 20, |v| v.on && v.mode == Some(Kind::Gaming));
    e.send(Cmd::TurnOff);
    see(&e, "the end of the mode", 10, |v| !v.on && v.phase == Phase::Ready);
    let now = b.state().settings;
    assert_eq!((now.core_mhz, now.mem_mhz), (Some(0), Some(0)), "factory is the way back");
    e.quit(false);
}

#[test]
fn leave_it_like_this_only_hides_the_message() {
    let b = Bench::new("leave");
    let e = b.engine();
    apply_and_keep(&e);
    e.quit(true);

    let e = b.engine();
    e.send(Cmd::ForgetLeftover);
    see(&e, "no message", 5, |v| v.leftover.is_none());
    e.quit(false);

    // Throttle still knows what was there before.
    let e = b.engine();
    let left = e.view().leftover.expect("the values are still on");
    assert_eq!((left.why, left.old.core_mhz), (LeftoverWhy::Kept, Some(0)));
    // A mode on top of it, and then Off. After that nothing of us may be left.
    apply(&e, Settings { core_mhz: Some(30), ..Default::default() }, 10, true);
    see(&e, "the mode", 20, |v| v.on);
    e.send(Cmd::TurnOff);
    see(&e, "the end of the mode", 10, |v| !v.on && v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn clocks_from_nobody_are_noticed() {
    let b = Bench::new("found");
    b.change(|s| s.settings.core_mhz = Some(270));
    let e = b.engine();
    let left = e.view().leftover.expect("this is not like from the factory");
    assert_eq!((left.why, left.old.core_mhz), (LeftoverWhy::Found, Some(0)));
    e.send(Cmd::PutBackLeftover);
    see(&e, "factory", 20, |v| v.leftover.is_none() && v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn modes_with_the_same_values_can_be_switched() {
    let b = Bench::new("same");
    let e = b.engine();
    let want = Settings { core_mhz: Some(0), ..Default::default() };
    for mode in [Kind::Dev, Kind::Balanced] {
        let want = want.clone();
        e.send(Cmd::Apply { want, mode: Some(mode), trusted: false, confirm_secs: 10 });
        see(&e, "the mode", 20, |v| v.on && v.mode == Some(mode) && v.phase == Phase::Ready);
    }
    e.send(Cmd::TurnOff);
    see(&e, "the end of the mode", 10, |v| !v.on && v.mode.is_none());
    e.quit(false);
}

#[test]
fn a_change_without_an_ok_is_never_kept_on_close() {
    let b = Bench::new("keep_waiting");
    let e = b.engine();
    apply(&e, tuned(), 30, false);
    see(&e, "the countdown", 20, is_waiting);
    e.quit(true);
    assert!(b.is_stock());
}

#[test]
fn defaults_work_during_the_countdown_and_after() {
    let b = Bench::new("defaults");
    // Start from values some other tool has set.
    b.change(|s| s.settings.core_mhz = Some(33));
    let e = b.engine();
    apply(&e, tuned(), 30, false);
    see(&e, "the countdown", 20, is_waiting);
    e.send(Cmd::Defaults);
    see(&e, "the defaults", 5, |v| says(v, "Default settings"));
    assert!(b.is_stock(), "{:?}", b.state().settings);
    e.quit(false);
    assert!(b.is_stock(), "closing must not bring the 33 back");
}

#[test]
fn a_driver_reset_restores_once_the_driver_is_back() {
    let b = Bench::new("reset");
    let e = b.engine();
    apply_and_keep(&e);
    b.change(|s| s.lost = true);
    std::thread::sleep(Duration::from_secs(4));
    b.change(|s| s.lost = false);
    see(&e, "the restore", 15, |v| says(v, "driver restarted"));
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn values_wiped_by_the_driver_are_noticed() {
    let b = Bench::new("wiped");
    let e = b.engine();
    apply_and_keep(&e);
    b.change(|s| s.settings.core_mhz = Some(0));
    see(&e, "the restore", 10, |v| says(v, "lost our values"));
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn too_hot_with_a_fixed_fan_goes_back_to_auto() {
    let b = Bench::new("hot");
    let e = b.engine();
    apply_and_keep(&e);
    b.change(|s| s.temp_c = 110);
    see(&e, "the restore", 10, |v| says(v, "too hot"));
    assert_eq!(b.state().settings.fans, Some(vec![Fan::Auto; 2]));
    e.quit(false);
}

#[test]
fn a_driver_that_only_pretends_to_listen_is_caught() {
    let b = Bench::new("ignore");
    b.change(|s| s.ignore_writes = true);
    let e = b.engine();
    apply(&e, tuned(), 10, false);
    // Only the things around the GPU really changed. The rest is found out and skipped.
    see(&e, "the countdown", 20, is_waiting);
    let v = e.view();
    let left: Vec<_> = Control::ALL.into_iter().filter(|c| v.controls.has(*c)).collect();
    let around = [Control::Turbo, Control::Boost, Control::CpuVolt];
    assert_eq!(left, around, "the controls that do nothing are off now");
    assert!(says(&v, "skipped"), "{:?}", v.notice);
    std::thread::sleep(Duration::from_secs(5));
    assert!(is_waiting(&e.view()), "missing values must not look like a driver reset");
    e.quit(false);
}

#[test]
fn a_laptop_that_refuses_power_and_fan_still_gets_the_rest() {
    let b = Bench::new("laptop");
    // The driver shows a range for both, but says no to every change.
    b.change(|s| s.refuses = vec![Control::Power, Control::Fan]);
    let e = b.engine();
    assert!(e.view().controls.has(Control::Power), "looks fine at first");
    apply_and_keep(&e);
    let now = b.state().settings;
    assert_eq!((now.core_mhz, now.mem_mhz), (Some(50), Some(100)));
    assert_eq!((now.power_mw, now.fans.unwrap()[0]), (Some(200_000), Fan::Auto));
    assert!(!e.view().controls.has(Control::Power));

    e.send(Cmd::Defaults);
    see(&e, "the defaults", 5, |v| says(v, "Default settings"));
    assert!(b.is_stock());
    e.quit(false);

    // Next time the app knows it from the start.
    let e = b.engine();
    assert!(!e.view().controls.has(Control::Power));
    assert!(!e.view().controls.has(Control::Fan));
    assert!(e.view().controls.has(Control::Core));
    e.quit(false);
}

#[test]
fn a_laptop_with_only_clock_offsets_works() {
    let b = Bench::new("offsets");
    b.change(|s| {
        s.controls = Controls::none("not on this laptop");
        s.controls.core = Support::Yes(OffsetRange { min: -1000, max: 1000 });
        let plan = s.settings.plan.clone();
        s.settings = Settings { core_mhz: Some(0), plan, ..Default::default() };
    });
    let before = b.state().settings;
    let e = b.engine();
    apply_and_keep(&e);
    assert_eq!(b.state().settings.core_mhz, Some(50));
    assert_eq!(b.state().settings.power_mw, None);
    e.quit(false);
    assert_eq!(b.state().settings, before);
}

#[test]
fn a_gpu_that_takes_nothing_still_switches_the_power_plan() {
    let b = Bench::new("nothing");
    b.change(|s| s.refuses = Control::ALL.to_vec());
    let e = b.engine();
    apply_and_keep(&e);
    let now = b.state().settings;
    assert_eq!(now.plan.as_deref(), Some(HIGH_PERFORMANCE));
    assert_eq!(now.core_mhz, Some(0));
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn your_own_power_plan_choice_is_respected() {
    let b = Bench::new("plan");
    let e = b.engine();
    apply_and_keep(&e);
    let yours = "11111111-2222-3333-4444-555555555555";
    b.change(|s| s.settings.plan = Some(yours.into()));
    e.quit(false);
    let now = b.state().settings;
    assert_eq!(now.plan.as_deref(), Some(yours));
    assert_eq!(now.core_mhz, Some(0));
}

#[test]
fn the_app_says_so_when_the_watchdog_dies() {
    let b = Bench::new("dog_gone");
    let e = b.engine();
    apply_and_keep(&e);
    let pid = e.view().watchdog_pid.unwrap().to_string();
    let killed = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid]).output().unwrap()
    } else {
        Command::new("kill").args(["-9", &pid]).output().unwrap()
    };
    assert!(killed.status.success());
    see(&e, "the warning", 5, |v| v.leftover.is_some());
    assert_eq!(e.view().leftover.unwrap().why, LeftoverWhy::WatchdogGone);
    // One click starts a new watchdog and cleans up.
    e.send(Cmd::PutBackLeftover);
    see(&e, "the old settings", 20, |v| v.leftover.is_none() && v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn the_watchdog_checks_the_limits_itself() {
    let b = Bench::new("limits");
    let mut dog =
        Client::start(APP.as_ref(), Source::Sim(b.gpu()), Notes::default(), false).ok().unwrap();
    let change = Settings { power_mw: Some(900_000), ..Default::default() };
    dog.send(&ToDog::Apply { change, confirm_secs: 5, trusted: false }).unwrap();
    let mut got = vec![];
    wait_for("an answer", 5, || {
        got.extend(dog.receive().unwrap());
        !got.is_empty()
    });
    assert!(matches!(&got[0], FromDog::Failed(e) if e.contains("Power limit")), "{got:?}");
    assert!(b.is_stock());
    dog.close(false, Duration::from_secs(5));
}

#[test]
fn closing_tells_us_the_old_settings_are_back() {
    let b = Bench::new("bye");
    let mut dog =
        Client::start(APP.as_ref(), Source::Sim(b.gpu()), Notes::default(), false).ok().unwrap();
    dog.send(&ToDog::Apply { change: tuned(), confirm_secs: 30, trusted: false }).unwrap();
    wait_for("the change", 5, || b.is_tuned());
    let last = dog.close(false, Duration::from_secs(5));
    let back = FromDog::Restored { why: Why::AppClosed, all: true, error: None };
    assert!(last.contains(&back), "{last:?}");
    assert_eq!(last.last(), Some(&FromDog::Done));
}

#[test]
fn values_you_kept_before_need_no_countdown() {
    let b = Bench::new("trusted");
    let e = b.engine();
    apply(&e, tuned(), 2, true);
    see(&e, "the mode", 20, |v| v.on && v.mode == Some(Kind::Gaming));
    std::thread::sleep(Duration::from_secs(3));
    assert!(b.is_tuned(), "no countdown may undo it");
    e.send(Cmd::TurnOff);
    see(&e, "off", 5, |v| !v.on && v.mode.is_none());
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn the_clock_limit_is_set_and_taken_away_again() {
    let b = Bench::new("cap");
    let e = b.engine();
    apply(&e, Settings { cap: Some(Cap::Mhz(1800)), ..Default::default() }, 30, false);
    see(&e, "the countdown", 20, is_waiting);
    assert_eq!(b.state().real_cap, Some(1800));
    see(&e, "the app to know about it", 5, |v| v.now.cap == Some(Cap::Mhz(1800)));
    e.send(Cmd::Undo);
    see(&e, "the restore", 5, |v| v.phase == Phase::Ready);
    assert_eq!(b.state().real_cap, None);
    see(&e, "the app to know about it", 5, |v| v.now.cap == Some(Cap::Off));
    e.quit(false);
}

#[test]
fn a_kept_clock_limit_is_still_known_next_time() {
    let b = Bench::new("cap_kept");
    let e = b.engine();
    apply(&e, Settings { cap: Some(Cap::Mhz(1800)), ..Default::default() }, 30, true);
    see(&e, "the mode", 20, |v| v.on);
    e.quit(true);
    let e = b.engine();
    assert_eq!(e.view().now.cap, Some(Cap::Mhz(1800)));
    e.send(Cmd::PutBackLeftover);
    see(&e, "the old settings", 20, |v| v.leftover.is_none() && v.phase == Phase::Ready);
    assert_eq!(b.state().real_cap, None);
    e.quit(false);
}

#[test]
fn a_temperature_limit_slows_a_hot_gpu_down() {
    let b = Bench::new("heat");
    b.change(|s| s.temp_c = 88);
    let e = b.engine();
    apply(&e, Settings { cap: Some(Cap::Heat(70)), ..Default::default() }, 30, true);
    see(&e, "the mode", 20, |v| v.on);
    wait_for("a limit", 10, || b.state().real_cap.is_some());
    // Lower than full speed, but never less than half.
    assert!((1552..3105).contains(&b.state().real_cap.unwrap()));
    e.quit(false);
    assert_eq!(b.state().real_cap, None, "closing takes the limit away");
}

/// Needs Vulkan, because it starts the real GPU test. False if there is none.
fn can_test_gpu() -> bool {
    let out = Command::new(APP).args(["--stress", "any", "Core", "0"]).output().unwrap();
    if !out.status.success() {
        println!("skipped, no Vulkan here");
    }
    out.status.success()
}

#[test]
fn auto_optimize_finds_a_safe_value_and_asks_you() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("optimize");
    // Fine up to 100, wrong answers up to 160, a crash above that.
    b.change(|s| s.stable = (100, 500));
    let e = b.engine();
    e.send(Cmd::Optimize { volt: false });
    see(&e, "the start", 20, |v| v.phase == Phase::Tuning && v.tuning.is_some());
    see(&e, "the result", 200, is_waiting);
    let best = e.view().found.unwrap();
    // 90 and 400 pass. One step back from there.
    assert_eq!((best.core_mhz, best.mem_mhz), (60, 200));
    let now = b.state().settings;
    assert_eq!((now.core_mhz, now.mem_mhz), (Some(60), Some(200)));
    assert_eq!(now.power_mw, Some(240_000), "with full power, like in a game");
    e.send(Cmd::Confirm);
    see(&e, "the confirm", 5, |v| v.on && v.mode == Some(Kind::Gaming));
    assert!(b.store().trying().is_none());
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn auto_optimize_finds_the_best_top_speed_when_hot() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("optimize_hot");
    b.change(|s| {
        s.stable = (100, 500);
        s.hot_best = Some(2520);
    });
    let e = b.engine();
    e.send(Cmd::Optimize { volt: false });
    see(&e, "the result", 200, is_waiting);
    let best = e.view().found.unwrap();
    let cap = best.cap_mhz.expect("a hot GPU has a best top speed");
    assert!(cap.abs_diff(2520) <= 45, "{cap}");
    assert_eq!(b.state().settings.cap, Some(Cap::Mhz(cap)), "and it is on");
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn frames_are_counted_per_mode() {
    let b = Bench::new("frames");
    let e = b.engine();
    e.send(Cmd::CountFrames(true));
    apply(&e, tuned(), 60, true);
    see(&e, "the mode", 20, |v| v.on);
    see(&e, "the first numbers", 20, |v| v.frames.as_ref().is_some_and(|f| f.fps > 60.0));
    see(&e, "a busy GPU", 60, |v| v.played.iter().any(|p| p.secs >= 2));
    let played = e.view().played;
    assert_eq!((played[0].program.as_str(), played[0].mode.as_str()), ("game.exe", "Gaming"));
    assert!(played[0].low() < played[0].fps());
    e.send(Cmd::CountFrames(false));
    see(&e, "the end of it", 10, |v| v.frames.is_none());
    e.quit(false);
    assert!(b.is_stock());
    assert!(!b.store().played().is_empty(), "saved for next time");
}

#[test]
fn auto_optimize_can_be_stopped() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("optimize_stop");
    let e = b.engine();
    e.send(Cmd::Optimize { volt: false });
    wait_for("the first real step", 60, || b.state().settings.core_mhz == Some(30));
    e.send(Cmd::StopOptimize);
    see(&e, "the old settings", 10, |v| v.phase == Phase::Ready && v.tuning.is_none());
    assert!(b.is_stock());
    assert!(b.store().trying().is_none());
    e.quit(false);
}

#[test]
fn a_mode_that_was_on_comes_back_after_auto_optimize_stops() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("optimize_over");
    let e = b.engine();
    apply_and_keep(&e);
    e.send(Cmd::Optimize { volt: false });
    wait_for("the first real step", 60, || b.state().settings.core_mhz == Some(30));
    e.send(Cmd::StopOptimize);
    see(&e, "the old settings", 10, |v| v.phase == Phase::Ready && v.tuning.is_none());
    assert!(b.is_tuned(), "{:?}", b.state().settings);
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn values_that_took_the_pc_down_are_remembered() {
    let b = Bench::new("pc_down");
    let volt = Volt::Off;
    let trying = Trying { gpu: "sim".into(), core_mhz: 120, mem_mhz: 0, load: Load::Core, volt };
    b.store().set_trying(Some(&trying)).unwrap();
    let e = b.engine();
    assert!(says(&e.view(), "cut off last time"));
    assert_eq!(b.store().crashed("sim").core_mhz, Some(120));
    assert_eq!(b.store().crashed("another").core_mhz, None);
    assert!(b.store().trying().is_none());
    e.quit(false);
}

// The next tests need a second app that we can crash or freeze.
// They start this same test program again and let it run `pretend_app` below.

fn start_app(b: &Bench, how: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "pretend_app", "--ignored", "--nocapture"])
        .env("THROTTLE_TEST_DIR", &b.dir)
        .env("THROTTLE_TEST_HOW", how)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
#[ignore = "helper for the crash and freeze tests"]
fn pretend_app() {
    let Some(dir) = std::env::var_os("THROTTLE_TEST_DIR").map(PathBuf::from) else { return };
    let how = std::env::var("THROTTLE_TEST_HOW").unwrap();
    let e = engine(dir.join("gpu.json"), Store::new(dir.join("store")));
    let _window = (how == "freeze").then(frozen_window);
    if how == "crash_waiting" {
        apply(&e, tuned(), 60, false);
        see(&e, "the countdown", 20, is_waiting);
    } else if how == "crash_fans" {
        e.send(Cmd::GetReady);
        e.send(Cmd::Help(Help { fans: FanPlan::Full, ..Default::default() }));
        see(&e, "loud fans", 20, |v| v.fans.as_ref().is_some_and(|f| f.percent == Some(100)));
    } else {
        apply_and_keep(&e);
    }
    std::fs::write(dir.join("ready"), "").unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

/// On Linux the test simply stops the whole process instead.
#[cfg(not(windows))]
fn frozen_window() {}

/// A window with our title that never answers, like a frozen app.
#[cfg(windows)]
fn frozen_window() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::w;
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Throttle"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            200,
            100,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    }
}

fn crash(name: &str) {
    let b = Bench::new(name);
    let mut app = start_app(&b, name);
    wait_for("the pretend app", 30, || b.dir.join("ready").exists());
    assert!(b.is_tuned());
    app.kill().unwrap();
    app.wait().unwrap();
    wait_for("the watchdog to clean up", 10, || b.is_stock());
}

#[test]
fn a_crash_after_the_confirm_restores_everything() {
    crash("crash_kept");
}

#[test]
fn a_crash_during_the_countdown_restores_everything() {
    crash("crash_waiting");
}

#[test]
fn a_frozen_app_restores_everything() {
    let b = Bench::new("freeze");
    let mut app = start_app(&b, "freeze");
    wait_for("the pretend app", 30, || b.dir.join("ready").exists());
    assert!(b.is_tuned());
    if cfg!(unix) {
        Command::new("kill").args(["-STOP", &app.id().to_string()]).status().unwrap();
    }
    wait_for("the watchdog to clean up", 20, || b.is_stock());
    assert!(app.try_wait().unwrap().is_none(), "the app was still running");
    app.kill().unwrap();
    app.wait().unwrap();
}

#[test]
fn after_a_crash_the_next_start_has_nothing_left_to_fix() {
    let b = Bench::new("crash_then_start");
    let mut app = start_app(&b, "crash_then_start");
    wait_for("the pretend app", 30, || b.dir.join("ready").exists());
    app.kill().unwrap();
    app.wait().unwrap();
    wait_for("the watchdog to clean up", 10, || b.is_stock());
    let e = b.engine();
    assert!(e.view().leftover.is_none());
    e.quit(false);
    assert!(b.store().saved().is_none());
}

/// Search for the lowest voltage, from the button to the kept result.
#[test]
fn the_voltage_search_finds_the_limit() {
    let b = Bench::new("voltage");
    // Its normal voltage goes up and down between 730 and 880.
    b.change(|s| s.needs_mv = 650);
    let e = b.engine();
    e.send(Cmd::FindVoltage { core_mhz: 120, mem_mhz: 400, cap_mhz: None });
    see(&e, "the result", 120, is_waiting);
    let best = e.view().found.expect("a result");
    let Volt::At { mv, mhz } = best.volt else { panic!("the pretend chip has room") };
    assert!(mv >= 660, "a bit above what the chip needs: {mv}");
    assert!(best.mv_before > mv + 15 && mhz >= 1100, "{best:?}");
    assert_eq!(b.state().settings.volt, Some(best.volt));
    e.send(Cmd::Undo);
    see(&e, "the old settings", 10, |v| v.phase == Phase::Ready);
    assert!(b.is_stock());
    e.quit(false);
}

#[test]
fn a_chip_without_room_keeps_its_voltage() {
    let b = Bench::new("no_room");
    b.change(|s| s.needs_mv = 2000);
    let e = b.engine();
    e.send(Cmd::FindVoltage { core_mhz: 0, mem_mhz: 0, cap_mhz: None });
    see(&e, "the message", 60, |v| says(v, "needs all of its voltage"));
    assert!(b.is_stock());
    e.quit(false);
}

/// The PC froze in the middle of the search.
#[test]
fn a_voltage_that_froze_the_pc_is_remembered() {
    let b = Bench::new("froze");
    let volt = Volt::At { mv: 760, mhz: 2100 };
    let t = Trying { gpu: "sim".into(), core_mhz: 0, mem_mhz: 0, load: Load::Core, volt };
    b.store().set_trying(Some(&t)).unwrap();
    let e = b.engine();
    assert!(says(&e.view(), "760 mV"));
    assert_eq!(b.store().crashed("sim").mv, Some(760));
    e.quit(false);
}

#[test]
fn the_app_knows_that_the_pc_went_down() {
    for (kept, boot, down) in
        [(false, 1, true), (true, 1, false), (false, throttle::os::boot_time(), false)]
    {
        let b = Bench::new("went_down");
        let old = SimState::default().settings;
        let s = Saved { gpu: "sim".into(), old, notes: None, boot, kept };
        b.store().set_saved(&s).unwrap();
        let e = b.engine();
        // On Windows the event log decides, and this PC did not crash.
        let sure = throttle::os::events::last_run_crashed() != Some(false);
        assert_eq!(e.view().went_down, down && sure);
        e.quit(false);
    }
}

fn compare(e: &Engine, ideas: Vec<Idea>) {
    let profile = Box::new(Profile::built_in(Kind::Gaming));
    e.send(Cmd::Compare {
        program: "game.exe".into(),
        kind: Kind::Gaming,
        profile,
        ideas,
        fans: FanPlan::Auto,
    });
}

#[test]
fn two_setups_take_turns_in_a_game() {
    let b = Bench::new("compare");
    let e = b.engine();
    compare(&e, vec![Idea::TurboOff]);
    let turbo = |v: u32| b.state().settings.turbo == Some(turbo_map(v, 0));
    see(&e, "the start", 20, |v| v.phase == Phase::Comparing);
    wait_for("the old setup", 10, || b.state().settings.core_mhz == Some(50) && turbo(2));
    wait_for("the idea", 20, || turbo(0));
    // Nothing else may touch the GPU now.
    apply(&e, tuned(), 5, false);
    see(&e, "the result", 60, |v| v.report.is_some());
    let v = e.view();
    let r = v.report.unwrap();
    assert_eq!(r.rounds.len(), 1);
    assert!(r.saves && r.fps > 50.0);
    assert_eq!(v.phase, Phase::Ready);
    // The pretend game always runs the same, but its frames go up and down a bit.
    assert!(turbo(if r.found_something() { 0 } else { 2 }));
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn a_slower_processor_is_tried_and_comes_back() {
    let b = Bench::new("balance");
    let e = b.engine();
    compare(&e, vec![Idea::CpuLimit(3600)]);
    let turbo = || b.state().settings.turbo;
    wait_for("the idea", 30, || turbo() == Some(turbo_map(2, 3600)));
    wait_for("the old setup", 30, || turbo() == Some(turbo_map(2, 0)));
    e.send(Cmd::StopCompare);
    see(&e, "the message", 10, |v| says(v, "Your setup from before is on"));
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn a_gpu_with_too_few_watts_gets_them_back() {
    let b = Bench::new("watts");
    b.change(|s| s.limit_mw = Some((30_000, 60_000)));
    let e = b.engine();
    // Nobody can ask the laptop yet, but you already see it.
    see(&e, "the problem", 60, |v| v.low_watts == Some((30_000, 60_000)));
    assert_eq!(b.state().limit_mw, Some((30_000, 60_000)));
    e.send(Cmd::GetReady);
    see(&e, "the normal watts", 60, |v| says(v, "normal watts again") && v.low_watts.is_none());
    assert_eq!(b.state().limit_mw, Some((60_000, 60_000)));
    e.quit(false);
}

#[test]
fn a_game_leaves_a_report() {
    let b = Bench::new("report");
    let e = b.engine();
    e.send(Cmd::CountFrames(true));
    e.send(Cmd::GetReady);
    see(&e, "some seconds of a game", 90, |v| v.played.iter().any(|p| p.secs >= 7));
    assert!(e.view().last_game.is_none(), "you still play");
    e.quit(false);
    let all = b.store().sessions();
    assert_eq!(all.len(), 1);
    assert!(all[0].secs >= 5 && all[0].fps > 50.0 && !all[0].setup.is_empty(), "{all:?}");
    assert_eq!(b.engine().view().last_game.as_ref(), Some(&all[0]), "still there next time");
}

#[test]
fn a_stopped_test_goes_back_to_your_setup() {
    let b = Bench::new("compare_stop");
    let e = b.engine();
    compare(&e, vec![Idea::TurboOff]);
    let off = Some(turbo_map(0, 0));
    wait_for("the idea", 30, || b.state().settings.turbo == off);
    e.send(Cmd::StopCompare);
    see(&e, "the message", 10, |v| says(v, "Your setup from before is on"));
    wait_for("the old setup", 10, || b.state().settings.turbo != off);
    assert!(e.view().comparing.is_none());
    e.quit(false);
    assert!(b.is_stock());
}

/// Tests may run on a PC with a real NVIDIA driver, and that one has to stay as it is.
#[test]
fn the_pretend_gpu_never_touches_the_real_driver() {
    let b = Bench::new("driver");
    let e = b.engine();
    e.send(Cmd::LookAtGame("game.exe".into()));
    see(&e, "the answer", 10, |v| v.game.as_ref().is_some_and(|g| g.1.is_ok()));
    e.send(Cmd::SetDriver { program: "game.exe".into(), knob: Knob::Fps, value: Some(60) });
    see(&e, "the message", 20, |v| says(v, "Nothing was changed"));
    assert!(b.is_stock());
    e.quit(false);
}

fn fans(b: &Bench) -> Vec<Fan> {
    b.state().settings.fans.unwrap()
}

#[test]
fn the_fans_follow_the_plan_and_come_back() {
    let b = Bench::new("fans");
    b.change(|s| s.temp_c = 60);
    let e = b.engine();
    let plan = |fans| e.send(Cmd::Help(Help { fans, ..Default::default() }));
    e.send(Cmd::GetReady);
    plan(FanPlan::Fixed(45));
    wait_for("the fixed speed", 20, || fans(&b) == [Fan::Fixed(45); 2]);
    see(&e, "the numbers", 10, |v| v.fans.as_ref().is_some_and(|f| f.percent == Some(45)));
    assert_eq!(e.view().fans.unwrap().can, Can::Everything);
    assert!(!e.view().on, "works without a mode");

    // A mode writes its own fan value. The plan has to win again right after it.
    apply_and_keep(&e);
    wait_for("the plan again", 10, || fans(&b) == [Fan::Fixed(45); 2]);

    plan(FanPlan::Curve(COOL));
    b.change(|s| s.temp_c = 99);
    wait_for("full speed for a hot chip", 10, || fans(&b) == [Fan::Fixed(100); 2]);
    plan(FanPlan::Auto);
    wait_for("automatic", 10, || fans(&b) == [Fan::Auto; 2]);

    b.change(|s| s.temp_c = 60);
    plan(FanPlan::Fixed(80));
    wait_for("the last one", 10, || fans(&b) == [Fan::Fixed(80); 2]);
    e.quit(false);
    wait_for("the fans after the end", 5, || fans(&b) == [Fan::Auto; 2]);
}

#[test]
fn power_levels_switch_the_plan() {
    let b = Bench::new("power");
    let e = b.engine();
    e.send(Cmd::UsePower(Level::Highest));
    let id = throttle::os::power_plan::id_of(Level::Highest);
    wait_for("the plan", 10, || b.state().settings.plan.as_deref() == Some(id));
    e.send(Cmd::UsePlan(HIGH_PERFORMANCE.into()));
    let old = Some(HIGH_PERFORMANCE);
    wait_for("the plan from before", 10, || b.state().settings.plan.as_deref() == old);
    assert!(e.view().watchdog_pid.is_none(), "no permission needed for that");
    e.quit(false);
}

#[test]
fn a_crash_gives_the_fans_back() {
    let b = Bench::new("crash_fans");
    let mut app = start_app(&b, "crash_fans");
    wait_for("the pretend app", 30, || b.dir.join("ready").exists());
    assert_eq!(fans(&b), [Fan::Fixed(100); 2]);
    app.kill().unwrap();
    app.wait().unwrap();
    wait_for("the fans after the crash", 20, || fans(&b) == [Fan::Auto; 2]);
}

/// Clocks first, then the voltage for them, with one click and one Keep.
#[test]
fn the_full_scan_finds_clocks_and_voltage() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("full_scan");
    b.change(|s| {
        s.stable = (100, 500);
        s.needs_mv = 650;
    });
    let e = b.engine();
    e.send(Cmd::Optimize { volt: true });
    // The window saves the clocks before the second search is over.
    see(&e, "the clocks", 200, |v| v.found.is_some() && v.phase == Phase::Tuning);
    let clocks = e.view().found.unwrap();
    assert_eq!((clocks.core_mhz, clocks.mem_mhz, clocks.volt), (60, 200, Volt::Off));
    see(&e, "the result", 200, is_waiting);
    let best = e.view().found.unwrap();
    assert_eq!((best.core_mhz, best.mem_mhz), (60, 200), "the voltage belongs to these clocks");
    let now = b.state().settings;
    assert_eq!((now.core_mhz, now.volt), (Some(60), Some(best.volt)));
    assert_ne!(best.volt, Volt::Off);
    // The pretend GPU has 2000 and 8000 points, and one more for each MHz.
    let gain = e.view().gain.expect("the scan ends with a proof");
    assert!((gain.core - 3.0).abs() < 0.01 && (gain.mem - 2.5).abs() < 0.01, "{gain:?}");
    e.send(Cmd::Confirm);
    see(&e, "the confirm", 5, |v| v.on && v.mode == Some(Kind::Gaming));
    e.quit(false);
    assert!(b.is_stock());
}

#[test]
fn the_full_scan_keeps_the_clocks_if_the_voltage_has_no_room() {
    if !can_test_gpu() {
        return;
    }
    let b = Bench::new("full_scan_no_room");
    b.change(|s| {
        s.stable = (100, 500);
        s.needs_mv = 2000;
    });
    let e = b.engine();
    e.send(Cmd::Optimize { volt: true });
    see(&e, "the result", 300, is_waiting);
    let best = e.view().found.unwrap();
    assert_eq!((best.core_mhz, best.mem_mhz, best.volt), (60, 200, Volt::Off));
    assert_eq!(b.state().settings.core_mhz, Some(60), "the clocks are still good");
    e.quit(false);
    assert!(b.is_stock());
}
