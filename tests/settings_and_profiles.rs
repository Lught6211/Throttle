//! Profiles, limits, saved files and the driver list. No GPU needed.

use throttle::drivers;
use throttle::fans::FanPlan;
use throttle::gpu::{
    Brake, Cap, CapRange, Controls, Fan, FanRange, OffsetRange, PowerRange, Settings, Stats,
    Support, Turbo, Volt, VoltRange,
};
use throttle::os::power_plan::{BALANCED, HIGH_PERFORMANCE, Plan};
use throttle::profiles::{Feedback, Kind, Limit, Power, Profile, Profiles};
use throttle::store::{Config, Learned, Saved, Store, Trying};

fn turbo(mode: u32, mhz: u32) -> Turbo {
    [("plan".to_owned(), mode), ("plan/mhz".to_owned(), mhz)].into()
}

fn full() -> Controls {
    Controls {
        power: Support::Yes(PowerRange { min_mw: 100_000, max_mw: 240_000, default_mw: 200_000 }),
        core: Support::Yes(OffsetRange { min: -500, max: 500 }),
        mem: Support::Yes(OffsetRange { min: -1000, max: 2000 }),
        fan: Support::Yes(FanRange { min: 30, max: 100, count: 2 }),
        cap: Support::Yes(CapRange { min: 210, max: 3000 }),
        turbo: Support::Yes(turbo(2, 0)),
        volt: Support::Yes(VoltRange { min: 600, max: 1100 }),
        boost: Support::Yes([false, true]),
        cpu_volt: Support::Yes(()),
    }
}

fn plans() -> Vec<Plan> {
    [BALANCED, HIGH_PERFORMANCE].map(|id| Plan { id: id.into(), name: "a plan".into() }).to_vec()
}

#[test]
fn built_in_profiles_stay_inside_the_limits() {
    for kind in Kind::ALL {
        let s = Profile::built_in(kind).to_settings(&full(), &plans());
        full().check(&s).unwrap();
        assert_eq!(s.fans, Some(vec![Fan::Auto; 2]), "one entry per fan");
    }
}

#[test]
fn profiles_give_the_expected_power() {
    let watts = |k| Profile::built_in(k).to_settings(&full(), &plans()).power_mw.unwrap() / 1000;
    assert_eq!(watts(Kind::Gaming), 240);
    assert_eq!(watts(Kind::Dev), 180);
    assert_eq!(watts(Kind::Quiet), 140);
    assert_eq!(watts(Kind::Balanced), 200);
}

#[test]
fn balanced_on_a_stock_gpu_changes_nothing() {
    let mut now = full().defaults();
    now.plan = Some(BALANCED.into());
    let want = Profile::built_in(Kind::Balanced).to_settings(&full(), &plans());
    assert!(want.changes_from(&now).is_empty());
}

#[test]
fn unsupported_controls_are_left_out() {
    // Like many laptops: only clock offsets work.
    let mut c = Controls::none("not here");
    c.core = Support::Yes(OffsetRange { min: -20, max: 20 });
    let s = Profile::built_in(Kind::Gaming).to_settings(&c, &[]);
    assert_eq!(s, Settings { core_mhz: Some(20), ..Default::default() });
}

#[test]
fn silly_profile_values_are_pulled_back() {
    let p = Profile {
        power: Power::Milliwatts(9_000_000),
        core_mhz: 99_999,
        mem_mhz: -99_999,
        fan: Fan::Fixed(5),
        limit: Limit::Mhz(1),
        calm_cpu: true,
        calm_others: false,
        plan: Some("not a plan".into()),
        tested_with: None,
        ..Profile::built_in(Kind::Balanced)
    };
    let s = p.to_settings(&full(), &plans());
    full().check(&s).unwrap();
    assert_eq!(s.power_mw, Some(240_000));
    assert_eq!(s.fans, Some(vec![Fan::Fixed(30); 2]));
    assert_eq!(s.cap, Some(Cap::Mhz(210)));
    assert_eq!(s.turbo, Some(turbo(0, 0)));
    assert_eq!(s.plan, None);
}

#[test]
fn a_saved_profile_comes_back_the_same() {
    let mut profiles = Profiles::default();
    let mine = Settings {
        power_mw: Some(175_000),
        core_mhz: Some(-50),
        mem_mhz: Some(300),
        fans: Some(vec![Fan::Fixed(70); 2]),
        cap: Some(Cap::Heat(75)),
        turbo: Some(turbo(0, 0)),
        volt: Some(Volt::At { mv: 800, mhz: 2100 }),
        boost: Some([true, true]),
        cpu_mv: Some(-40),
        plan: Some(BALANCED.into()),
    };
    profiles.get_mut(Kind::Dev).update_from(&mine);
    assert_eq!(profiles.get(Kind::Dev).to_settings(&full(), &plans()), mine);
    assert_eq!(*profiles.get(Kind::Gaming), Profile::built_in(Kind::Gaming));
}

#[test]
fn values_outside_the_limits_are_refused() {
    let bad = [
        Settings { power_mw: Some(240_001), ..Default::default() },
        Settings { turbo: Some([("plan".to_owned(), 7)].into()), ..Default::default() },
        Settings { turbo: Some(turbo(2, 400)), ..Default::default() },
        Settings { turbo: Some([("other".to_owned(), 0)].into()), ..Default::default() },
        Settings { power_mw: Some(0), ..Default::default() },
        Settings { core_mhz: Some(501), ..Default::default() },
        Settings { mem_mhz: Some(-1001), ..Default::default() },
        Settings { fans: Some(vec![Fan::Fixed(29); 2]), ..Default::default() },
        Settings { fans: Some(vec![Fan::Fixed(50)]), ..Default::default() },
        Settings { cap: Some(Cap::Mhz(3001)), ..Default::default() },
        Settings { cap: Some(Cap::Heat(95)), ..Default::default() },
    ];
    for s in bad {
        assert!(full().check(&s).is_err(), "{s:?}");
    }
    let any = Settings { power_mw: Some(200_000), ..Default::default() };
    assert!(Controls::none("no").check(&any).is_err());
}

#[test]
fn only_real_differences_count() {
    let mut now = full().defaults();
    now.plan = Some(BALANCED.to_uppercase());
    let mut want = now.clone();
    want.power_mw = Some(200_400); // less than a watt off
    want.plan = Some(BALANCED.into());
    assert!(want.changes_from(&now).is_empty());
    want.core_mhz = Some(15);
    assert_eq!(want.changes_from(&now), Settings { core_mhz: Some(15), ..Default::default() });
}

#[test]
fn the_power_plan_alone_needs_no_admin() {
    assert!(!Settings { plan: Some(BALANCED.into()), ..Default::default() }.touches_gpu());
    assert!(Settings { fans: Some(vec![Fan::Auto]), ..Default::default() }.touches_gpu());
}

#[test]
fn files_survive_a_round_trip_and_damage() {
    let dir = std::env::temp_dir().join(format!("throttle_store_{}", std::process::id()));
    let store = Store::new(dir.clone());
    assert_eq!(store.config(), Config::default(), "no file yet");
    assert_eq!(store.saved(), None);

    let config = Config { keep_on_close: true, last_profile: Kind::Dev, ..Default::default() };
    store.save_config(&config).unwrap();
    assert_eq!(store.config(), config);

    let saved = Saved {
        gpu: "GPU 1".into(),
        old: Settings { core_mhz: Some(0), ..Default::default() },
        kept: false,
        ..Default::default()
    };
    store.set_saved(&saved).unwrap();
    assert_eq!(store.saved(), Some(saved));
    store.set_saved(&Saved::default()).unwrap();
    assert_eq!(store.saved(), None, "nothing to save removes the file");

    std::fs::write(dir.join("settings.json"), "{ broken").unwrap();
    assert_eq!(store.config(), Config::default());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn feedback_moves_a_mode_in_the_right_direction() {
    let range = CapRange { min: 210, max: 3000 };
    let mut p = Profile::built_in(Kind::Gaming);
    p.listen_to(Feedback::TooHot, Some(&range));
    assert_eq!(p.limit, Limit::Heat(78));
    p.listen_to(Feedback::TooHot, Some(&range));
    assert_eq!(p.limit, Limit::Heat(74));
    for _ in 0..4 {
        p.listen_to(Feedback::TooSlow, Some(&range));
    }
    assert_eq!(p.limit, Limit::Off);

    let mut q = Profile::built_in(Kind::Quiet);
    q.listen_to(Feedback::TooHot, Some(&range));
    assert_eq!(q.limit, Limit::Mhz(1620));
    for _ in 0..30 {
        q.listen_to(Feedback::TooHot, Some(&range));
    }
    assert_eq!(q.limit, Limit::Mhz(1000), "it stays usable");
}

#[test]
fn a_crash_takes_the_overclock_down_and_asks_again() {
    let mut p = Profile::built_in(Kind::Gaming);
    p.tested_with = Some("600.00".into());
    p.listen_to(Feedback::Crashed, None);
    assert_eq!((p.core_mhz, p.mem_mhz), (20, 0));
    assert!(!p.is_tested(Some("600.00")));
    p.core_mhz = -40;
    p.listen_to(Feedback::Crashed, None);
    assert_eq!(p.core_mhz, -40, "slower than factory is already safe");
}

#[test]
fn a_new_driver_needs_a_new_countdown() {
    let mut p = Profile::built_in(Kind::Gaming);
    assert!(!p.is_tested(None) && !p.is_tested(Some("600.00")));
    p.tested_with = Some("600.00".into());
    assert!(p.is_tested(Some("600.00")));
    assert!(!p.is_tested(Some("610.00")));
}

#[test]
fn settings_from_the_first_version_still_load() {
    let dir = std::env::temp_dir().join(format!("throttle_old_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let old = r#"{"profiles":{"gaming":{"power":"Max","core_mhz":75,"mem_mhz":100,"fan":"Auto","plan":null}},
        "last_profile":"Gaming","keep_on_close":true,"gpu":null}"#;
    std::fs::write(dir.join("settings.json"), old).unwrap();
    let c = Store::new(dir.clone()).config();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(c.profiles.gaming.core_mhz, 75);
    assert_eq!(c.profiles.quiet, Profile::built_in(Kind::Quiet));
    assert!(c.keep_on_close && !c.advanced);
}

#[test]
fn an_optimize_result_is_stored_but_still_asks_once() {
    let mut p = Profiles::default();
    p.gaming.tested_with = Some("1".into());
    let best = throttle::tune::logic::Best {
        core_mhz: 270,
        mem_mhz: 200,
        core_gain: 6.0,
        mem_gain: 3.2,
        cap_mhz: Some(2655),
        cap_gain: 2.0,
        ..Default::default()
    };
    p.use_result(&best);
    assert_eq!((p.gaming.core_mhz, p.gaming.mem_mhz), (270, 200));
    assert_eq!((p.quiet.core_mhz, p.quiet.mem_mhz), (270, 0));
    assert_eq!(p.gaming.limit, Limit::Mhz(2655));
    assert!(!p.gaming.is_tested(Some("1")), "nobody pressed Keep for these values yet");
    p.use_result(&throttle::tune::logic::Best { cap_mhz: None, ..best });
    assert_eq!(p.gaming.limit, Limit::Off, "a top speed from an older run is gone");
}

#[test]
fn uninstalling_with_everything_leaves_no_file() {
    let dir = std::env::temp_dir().join(format!("throttle_wipe_{}", std::process::id()));
    let store = Store::new(dir.clone());
    let fill = || {
        store.save_config(&Default::default()).unwrap();
        store.set_crashed(&store.crashed("gpu")).unwrap();
        let old = Settings { core_mhz: Some(0), ..Default::default() };
        store.set_saved(&Saved { old, ..Default::default() }).unwrap();
        let (gpu, driver) = ("gpu".into(), "1".into());
        let controls = Controls::none("test");
        store.set_learned(&Learned { gpu, driver, controls }).unwrap();
        let load = throttle::tune::logic::Load::Core;
        let t = Trying { gpu: "gpu".into(), core_mhz: 30, mem_mhz: 0, load, volt: Volt::Off };
        store.set_trying(Some(&t)).unwrap();
        std::fs::write(dir.join("lock"), "").unwrap();
        store.save_played(&[Default::default()]).unwrap();
    };
    fill();
    store.delete_all().unwrap();
    assert!(!dir.exists());
    fill();
    std::fs::write(dir.join("my notes.txt"), "keep me").unwrap();
    store.delete_all().unwrap();
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "files we do not know stay");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_gpu_at_battery_watts_is_noticed() {
    let s = |now, brake| Stats { limit_mw: Some((now, 80_000)), brake, ..Default::default() };
    assert!(s(30_000, Some(Brake::Power)).is_starved());
    assert!(!s(30_000, Some(Brake::Idle)).is_starved(), "it does not want more");
    assert!(!s(83_440, Some(Brake::Power)).is_starved(), "the normal limit of a real RTX 4050");
    assert!(!Stats::default().has_low_limit(), "the driver does not tell");
}

#[test]
fn a_profile_can_slow_the_processor_down() {
    let p = Profile { cpu_mhz: Some(3600), ..Profile::built_in(Kind::Gaming) };
    let s = p.to_settings(&full(), &plans());
    full().check(&s).unwrap();
    assert_eq!(s.turbo, Some(turbo(2, 3600)), "turbo itself stays on");
    assert!(s.describe().contains("processor at most 3.6 GHz"), "{}", s.describe());
    // Windows without that setting: nothing to limit.
    let old = Controls { turbo: Support::Yes([("plan".to_owned(), 2)].into()), ..full() };
    assert_eq!(p.to_settings(&old, &plans()).turbo, Some([("plan".to_owned(), 2)].into()));
    // Old values of a crash do not know the limit, and that is no change.
    let before = Settings { turbo: Some([("plan".to_owned(), 2)].into()), ..Default::default() };
    assert!(
        before
            .changes_from(&Settings { turbo: Some(turbo(2, 0)), ..Default::default() })
            .is_empty()
    );
}

#[test]
fn factory_values_bring_a_lost_turbo_back() {
    let mut c = full();
    assert_eq!(c.defaults().turbo, Some(turbo(2, 0)));
    c.turbo = Support::Yes(turbo(0, 0));
    assert_eq!(c.defaults().turbo, Some(turbo(2, 0)));
}

#[test]
fn files_from_older_versions_still_load() {
    let old = r#"{"power":"Max","core_mhz":270,"mem_mhz":200,"fan":"Auto","plan":null}"#;
    let p: Profile = serde_json::from_str(old).unwrap();
    assert_eq!((p.core_mhz, p.calm_cpu, p.calm_others), (270, false, false));
    let old = r#"{"core_mhz":270,"mem_mhz":200,"core_gain":6.0,"mem_gain":3.2}"#;
    let b: throttle::tune::logic::Best = serde_json::from_str(old).unwrap();
    assert_eq!(b.cap_mhz, None);
}

#[test]
fn every_bad_driver_has_a_source() {
    let list = drivers::all();
    assert!(!list.is_empty(), "the list must be valid JSON");
    for d in &list {
        assert!(!d.versions.is_empty());
        assert!(d.source.starts_with("https://"), "{:?}", d.versions);
        assert!(!d.problem.is_empty() && !d.advice.is_empty());
        for v in &d.versions {
            let (a, b) = v.split_once('.').unwrap();
            assert!(a.len() == 3 && b.len() == 2, "{v}");
        }
    }
}

#[test]
fn only_the_exact_driver_version_is_flagged() {
    assert_eq!(drivers::problems_with("595.59").len(), 1);
    assert!(drivers::problems_with("595.5").is_empty());
    assert!(drivers::problems_with("591.86").is_empty());
    assert!(drivers::problems_with("").is_empty());
}

#[test]
fn lab_values_only_go_the_safe_way() {
    let c = full();
    let bad = [
        Settings { cpu_mv: Some(5), ..Default::default() },
        Settings { cpu_mv: Some(-200), ..Default::default() },
        Settings { volt: Some(Volt::At { mv: 1150, mhz: 2000 }), ..Default::default() },
        Settings { volt: Some(Volt::At { mv: 800, mhz: 100 }), ..Default::default() },
    ];
    for s in bad {
        assert!(c.check(&s).is_err(), "{s:?}");
    }
    let none = Controls::none("not here");
    let all = Settings { boost: Some([true, true]), ..Default::default() };
    assert!(c.check(&all).is_ok() && none.check(&all).is_err());
}

#[test]
fn lab_values_are_off_until_you_turn_them_on() {
    let mut p = Profile::built_in(Kind::Gaming);
    let s = p.to_settings(&full(), &plans());
    assert_eq!((s.volt, s.cpu_mv), (Some(Volt::Off), Some(0)));
    assert_eq!(
        p.help(FanPlan::Full).fans,
        FanPlan::Full,
        "without an own wish it does the same as always"
    );
    assert_eq!(s.boost, Some([false, true]), "how HP had it");
    p.boost = true;
    p.volt = Volt::At { mv: 800, mhz: 2100 };
    p.cpu_mv = -50;
    p.tested_with = Some("595.59".into());
    let s = p.to_settings(&full(), &plans());
    assert_eq!((s.boost, s.cpu_mv), (Some([true, true]), Some(-50)));
    full().check(&s).unwrap();

    // The PC froze.
    assert!(p.no_undervolt());
    assert_eq!((p.volt, p.cpu_mv, p.tested_with.is_none()), (Volt::Off, 0, true));
    assert!(p.boost, "that one can not freeze a PC");
    assert!(!p.no_undervolt());
}

#[test]
fn files_from_older_versions_still_work() {
    let mut old = serde_json::to_value(Config::default()).unwrap();
    let gaming = old["profiles"]["gaming"].as_object_mut().unwrap();
    for new in ["fast_cores", "volt", "fan_plan", "boost", "cpu_mv"] {
        gaming.remove(new).expect("the name changed");
    }
    old["switches"] = serde_json::json!([{ "program": "game.exe", "mode": "Gaming" }]);
    // Version 2.1 had a switch here that is gone now.
    old["profiles"]["gaming"]["full_fans"] = true.into();
    for new in [
        "lab",
        "look",
        "fans",
        "curve",
        "power",
        "plan_before",
        "games",
        "bar_test",
        "look_for_updates",
        "seen_update",
        "updating",
        "stay_in_tray",
        "knows_tray",
    ] {
        old.as_object_mut().unwrap().remove(new).expect("the name changed");
    }
    let c: Config = serde_json::from_value(old).unwrap();
    assert_eq!(c.profiles, Config::default().profiles);
    assert!(c.switches[0].own.is_none() && !c.lab);
    assert_eq!((c.look, c.fans), Default::default());
}

#[test]
fn a_mode_from_last_time_is_recognized() {
    let c = Controls {
        power: Support::No("a laptop".into()),
        fan: Support::No("a laptop".into()),
        ..full()
    };
    let mut p = Profiles::default();
    for (kind, mhz) in [(Kind::Gaming, 2355), (Kind::Quiet, 2025)] {
        let one = p.get_mut(kind);
        *one = Profile { core_mhz: 270, mem_mhz: 0, limit: Limit::Mhz(mhz), ..one.clone() };
        one.plan = None;
    }
    let factory = Settings { turbo: Some(turbo(2, 0)), ..c.defaults() };
    let look = |last: Kind, now: &Settings| p.recognize(last, now, &c, &plans());
    assert_eq!(look(Kind::Gaming, &factory), None, "factory is no mode");

    let on = Settings { core_mhz: Some(270), cap: Some(Cap::Mhz(2355)), ..factory.clone() };
    assert_eq!(look(Kind::Gaming, &on), Some((Kind::Gaming, true)));
    assert_eq!(look(Kind::Balanced, &on), Some((Kind::Gaming, true)), "no matter what was last");

    // The driver forgot the top speed. The overclock is still there, so say so.
    let part = Settings { cap: Some(Cap::Off), ..on.clone() };
    assert_eq!(look(Kind::Gaming, &part), Some((Kind::Gaming, false)));
    assert_eq!(look(Kind::Quiet, &part), Some((Kind::Quiet, false)), "both fit, the last one wins");

    let other = Settings { core_mhz: Some(111), ..part };
    assert_eq!(look(Kind::Gaming, &other), None, "some other tool did that");
    assert!(!c.not_factory(&other).is_empty());
}
