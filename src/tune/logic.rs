//! The brain of auto optimize. Goes up in small steps until the GPU makes a mistake,
//! then goes back to a safe value and checks that one for longer.
//!
//! A hot GPU is slower than a cool one. So factory speed is measured again right before the
//! last check, for the same time. Otherwise a faster setting can look slower than it is.
//!
//! If heat or power holds the GPU back, we also try lower top speeds. They need less power,
//! so the GPU can come out faster in the end.

use crate::gpu::{Brake, CapRange, OffsetRange, Stats, Volt};
use serde::{Deserialize, Serialize};

/// What the GPU test should load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Load {
    Core,
    Mem,
    Both,
}

/// One thing to try.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Try {
    pub core_mhz: i32,
    pub mem_mhz: i32,
    pub cap_mhz: Option<u32>,
    pub volt: Volt,
    pub load: Load,
    pub secs: u32,
}

/// How it went. Scores are work per second, higher is better.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    Good {
        core: f64,
        mem: f64,
    },
    /// The GPU gave wrong answers.
    Wrong,
    /// The driver gave up or the test did not come back.
    Crashed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    Try(Try),
    Done(Best),
    /// Even factory settings fail. That is not something tuning can fix.
    Broken,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Best {
    pub core_mhz: i32,
    pub mem_mhz: i32,
    /// How much faster than factory settings, in percent, in our own test.
    pub core_gain: f64,
    pub mem_gain: f64,
    /// Top speed that was fastest on a hot GPU, and what it brought on top.
    #[serde(default)]
    pub cap_mhz: Option<u32>,
    #[serde(default)]
    pub cap_gain: f64,
    /// Only from the search for the lowest voltage, with the voltage from before.
    #[serde(default)]
    pub volt: Volt,
    #[serde(default)]
    pub mv_before: u32,
}

impl Best {
    /// Can these numbers be true? A few percent more clock never makes a GPU twice as fast.
    /// If it looks like that, something slowed the GPU down while we measured factory speed.
    pub fn is_believable(&self) -> bool {
        // No RTX card runs slower than these under load, so the real gain is always below this.
        let most = |mhz: i32, clock: i32| f64::from(mhz * 100 / clock) + 5.0;
        // At its watt limit a GPU can also get faster from less voltage alone.
        let volt = if self.volt == Volt::Off { 0.0 } else { 20.0 };
        self.core_gain <= most(self.core_mhz, 1200) + volt
            && self.mem_gain <= most(self.mem_mhz, 4000)
            && self.cap_gain <= 30.0
    }

    /// One part got slower than with factory settings.
    pub fn is_slower(&self) -> bool {
        self.core_gain < LOSS || self.mem_gain < LOSS
    }
}

/// How far we go at most and in which steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub core_max: i32,
    pub mem_max: i32,
    /// Range for the top speed, if this GPU has that control.
    pub cap: Option<CapRange>,
    pub short_secs: u32,
    pub cap_secs: u32,
    pub long_secs: u32,
}

const CORE_STEP: i32 = 30;
const MEM_STEP: i32 = 200;
/// More than this rarely helps and only makes it risky.
const CORE_LIMIT: i32 = 300;
const MEM_LIMIT: i32 = 2000;
/// Two tests never come out exactly the same. A bigger loss than this in percent is real.
const LOSS: f64 = -2.0;
const CAP_STEP: u32 = 90;
/// NVIDIA clocks move in steps of this size.
const CLOCK_GRID: u32 = 15;
/// A lower top speed has to win by at least this much in percent.
const CAP_WIN: f64 = 1.0;

impl Plan {
    /// Stays inside the driver limits. `None` for a control that does not exist.
    /// The last two are values that crashed the PC before. We stay below those.
    pub fn new(
        core: Option<&OffsetRange>,
        mem: Option<&OffsetRange>,
        cap: Option<&CapRange>,
        crashed_core: Option<i32>,
        crashed_mem: Option<i32>,
    ) -> Self {
        let top = |r: Option<&OffsetRange>, limit: i32, crashed: Option<i32>, step: i32| {
            let top = r.map_or(0, |r| r.max.min(limit));
            crashed.map_or(top, |c| top.min(c - step)).max(0)
        };
        Self {
            core_max: top(core, CORE_LIMIT, crashed_core, CORE_STEP),
            mem_max: top(mem, MEM_LIMIT, crashed_mem, MEM_STEP),
            cap: cap.copied(),
            short_secs: 8,
            cap_secs: 20,
            long_secs: 45,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Baseline,
    Core,
    Mem,
    Warm,
    Final,
    /// Factory speed once more, right after the result.
    Again,
    /// Lower top speeds on a hot GPU.
    Cap,
    /// The best top speed against no limit, once more.
    CapAgain,
    /// Turns the winner on again and makes sure it runs.
    Last,
}

#[derive(Debug, Clone)]
pub struct Tuner {
    plan: Plan,
    stage: Stage,
    base: (f64, f64),
    /// Highest values that passed.
    core: i32,
    mem: i32,
    best_mem_score: f64,
    /// The last memory test was slow, so the same step runs once more.
    second_look: bool,
    /// What we are trying right now.
    trying: i32,
    steps_done: u32,
    /// Fastest clock and any brake we saw in the last check.
    peak: u32,
    held_back: bool,
    /// Scores of the top speeds so far. The first one is without a limit.
    caps: Vec<(Option<u32>, f64)>,
    /// The numbers made no sense once already, so everything was measured again.
    measured_twice: bool,
    /// The top speeds had their turn. Never do that twice.
    caps_done: bool,
    best: Option<Best>,
}

impl Tuner {
    pub fn new(plan: Plan) -> Self {
        Self {
            plan,
            stage: Stage::Baseline,
            base: (0.0, 0.0),
            core: 0,
            mem: 0,
            best_mem_score: 0.0,
            second_look: false,
            trying: 0,
            steps_done: 0,
            peak: 0,
            held_back: false,
            caps: vec![],
            measured_twice: false,
            caps_done: false,
            best: None,
        }
    }

    pub fn first(&self) -> Try {
        Try {
            core_mhz: 0,
            mem_mhz: 0,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Both,
            secs: self.plan.short_secs * 2,
        }
    }

    /// Live numbers while a test runs.
    pub fn watch(&mut self, s: &Stats) {
        if self.stage == Stage::Final {
            self.peak = self.peak.max(s.core_mhz.unwrap_or(0));
            self.held_back |= matches!(s.brake, Some(Brake::Heat | Brake::Power));
        }
    }

    /// Rough share that is done, 0 to 1. Counts the long test at the end as several steps.
    pub fn progress(&self) -> f32 {
        let core = (self.plan.core_max / CORE_STEP) as f32;
        let mem = (self.plan.mem_max / MEM_STEP) as f32;
        let long = 5.0;
        let caps = if self.plan.cap.is_some() { 7.0 } else { 0.0 };
        let all = 4.0 + core + mem + long * 2.0 + caps;
        let done = match self.stage {
            Stage::Baseline => 0.0,
            Stage::Core => 2.0 + (self.trying / CORE_STEP - 1).max(0) as f32,
            Stage::Mem => 2.0 + core + (self.trying / MEM_STEP - 1).max(0) as f32,
            Stage::Warm => 2.0 + core + mem,
            Stage::Final => 2.0 + core + mem + long,
            Stage::Again => 2.0 + core + mem + long * 2.0,
            Stage::Cap => 4.0 + core + mem + long * 2.0 + self.caps.len() as f32,
            Stage::CapAgain => all - 1.0,
            Stage::Last => all - 0.5,
        };
        (done / all).clamp(0.0, 1.0)
    }

    pub fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Baseline => "Measuring factory speed",
            Stage::Core => "Finding the best core clock",
            Stage::Mem => "Finding the best memory clock",
            Stage::Warm => "Measuring factory speed on a warm GPU",
            Stage::Final => "Checking the result for longer",
            Stage::Again => "Measuring factory speed once more",
            Stage::Cap => "Finding the best top speed on a hot GPU",
            Stage::CapAgain => "Making sure the top speed really helps",
            Stage::Last => "Last look at the result",
        }
    }

    pub fn next(&mut self, o: Outcome) -> Next {
        self.steps_done += 1;
        // Never run forever, whatever the driver does.
        if self.steps_done > 80 {
            return Next::Broken;
        }
        match self.stage {
            Stage::Baseline => match o {
                Outcome::Good { core, mem } => {
                    self.base = (core, mem);
                    self.best_mem_score = mem;
                    self.stage = Stage::Core;
                    self.trying = 0;
                    self.climb_core()
                }
                _ => Next::Broken,
            },
            Stage::Core => match o {
                Outcome::Good { .. } => {
                    self.core = self.trying;
                    self.climb_core()
                }
                _ => self.core_found(),
            },
            Stage::Mem => match o {
                // Modern VRAM repairs its own mistakes. It gets slower instead of wrong,
                // so a falling score is the sign that it was too much.
                Outcome::Good { mem, .. } if mem >= self.best_mem_score * 0.985 => {
                    self.best_mem_score = self.best_mem_score.max(mem);
                    self.mem = self.trying;
                    self.second_look = false;
                    self.climb_mem()
                }
                // One slow test can be heat or some other program. Two in a row are not.
                Outcome::Good { .. } if !self.second_look => {
                    self.second_look = true;
                    self.trying -= MEM_STEP;
                    self.climb_mem()
                }
                _ => self.mem_found(),
            },
            Stage::Warm => match o {
                Outcome::Good { core, mem } => {
                    self.base = (core, mem);
                    self.stage = Stage::Final;
                    self.last_check()
                }
                _ => Next::Broken,
            },
            Stage::Final => match o {
                Outcome::Good { core, mem } => {
                    let best = Best {
                        core_mhz: self.core,
                        mem_mhz: self.mem,
                        core_gain: gain(self.base.0, core),
                        mem_gain: gain(self.base.1, mem),
                        ..Default::default()
                    };
                    if !best.is_slower() {
                        self.best = Some(best);
                        self.stage = Stage::Again;
                        let secs = self.plan.cap_secs;
                        return Next::Try(Try { secs, ..self.first() });
                    }
                    // Fast memory needs power and makes heat. On laptops the core pays for that.
                    if self.mem > 0 {
                        self.mem = self.mem / 2 / MEM_STEP * MEM_STEP;
                    } else {
                        self.core = 0;
                    }
                    self.last_check()
                }
                _ => self.step_back(),
            },
            // A laptop can slow down for a while all by itself. If that happens during one of the
            // two factory runs, the result looks much better than it is. So the faster one counts.
            Stage::Again => match (o, &mut self.best) {
                (Outcome::Good { core, mem }, Some(best)) => {
                    let base = (self.base.0.max(core), self.base.1.max(mem));
                    let real =
                        |g: f64, old: f64, new: f64| ((g / 100.0 + 1.0) * old / new - 1.0) * 100.0;
                    best.core_gain = real(best.core_gain, self.base.0, base.0);
                    best.mem_gain = real(best.mem_gain, self.base.1, base.1);
                    self.base = base;
                    if (best.is_slower() || !best.is_believable()) && !self.measured_twice {
                        self.measured_twice = true;
                        self.stage = Stage::Final;
                        return self.last_check();
                    }
                    self.after_final()
                }
                _ => Next::Broken,
            },
            Stage::CapAgain => match (o, &mut self.best) {
                (Outcome::Good { core, .. }, Some(best)) => {
                    let won = self.caps.iter().find(|c| c.0 == best.cap_mhz).map_or(0.0, |c| c.1);
                    let free = self.caps[0].1.max(core);
                    best.cap_gain = gain(free, won);
                    if best.cap_gain < CAP_WIN {
                        (best.cap_mhz, best.cap_gain) = (None, 0.0);
                    }
                    let cap = best.cap_mhz;
                    self.stage = Stage::Last;
                    self.try_cap(cap, self.plan.short_secs)
                }
                _ => self.step_back(),
            },
            Stage::Cap => match o {
                Outcome::Good { core, .. } => {
                    self.caps.push((self.next_cap(), core));
                    self.climb_down()
                }
                _ => self.step_back(),
            },
            Stage::Last => match (o, self.best) {
                (Outcome::Good { .. }, Some(best)) => Next::Done(best),
                _ => self.step_back(),
            },
        }
    }

    /// Not good enough for the long run. Take a bit off both and check again.
    fn step_back(&mut self) -> Next {
        // No more top speeds after this, the time is better spent on being stable.
        self.caps_done |= self.stage != Stage::Final;
        self.stage = Stage::Final;
        self.core = (self.core - CORE_STEP).max(0);
        self.mem = (self.mem - MEM_STEP).max(0);
        self.last_check()
    }

    fn after_final(&mut self) -> Next {
        // A GPU that runs free only gets slower with a lower top speed.
        if self.plan.cap.is_none() || self.caps_done || !self.held_back || self.peak == 0 {
            // Factory speed was on for the last test, so the result has to come back.
            self.stage = Stage::Last;
            return self.try_cap(None, self.plan.short_secs);
        }
        self.stage = Stage::Cap;
        self.try_cap(None, self.plan.cap_secs)
    }

    /// The top speed that is being tried. None is the first round without a limit.
    fn next_cap(&self) -> Option<u32> {
        let n = self.caps.len() as u32;
        (n > 0).then(|| self.peak.saturating_sub(CAP_STEP * n) / CLOCK_GRID * CLOCK_GRID)
    }

    fn try_cap(&self, cap_mhz: Option<u32>, secs: u32) -> Next {
        Next::Try(Try {
            core_mhz: self.core,
            mem_mhz: self.mem,
            cap_mhz,
            volt: Volt::Off,
            load: Load::Core,
            secs,
        })
    }

    /// One top speed lower, as long as that can still help.
    fn climb_down(&mut self) -> Next {
        let free = self.caps[0].1;
        let top =
            self.caps.iter().copied().fold(self.caps[0], |a, b| if b.1 > a.1 { b } else { a });
        let bad = self.caps.iter().rev().take_while(|c| c.1 < top.1).count();
        let next = self.next_cap().filter(|v| self.plan.cap.is_some_and(|r| *v >= r.min));
        if let Some(v) = next
            && bad < 2
            && self.caps.len() < 6
        {
            return self.try_cap(Some(v), self.plan.cap_secs);
        }
        self.caps_done = true;
        let won = gain(free, top.1) >= CAP_WIN;
        let cap_mhz = top.0.filter(|_| won);
        if let Some(b) = &mut self.best {
            b.cap_mhz = cap_mhz;
            b.cap_gain = if won { gain(free, top.1) } else { 0.0 };
        }
        if won {
            self.stage = Stage::CapAgain;
            return self.try_cap(None, self.plan.cap_secs);
        }
        self.stage = Stage::Last;
        self.try_cap(None, self.plan.short_secs)
    }

    fn climb_core(&mut self) -> Next {
        self.trying += CORE_STEP;
        if self.trying > self.plan.core_max {
            return self.core_found();
        }
        Next::Try(Try {
            core_mhz: self.trying,
            mem_mhz: 0,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Core,
            secs: self.plan.short_secs,
        })
    }

    /// Games are harder on the GPU than any test, so stay one step below what passed.
    fn core_found(&mut self) -> Next {
        self.core = (self.core - CORE_STEP).max(0);
        self.stage = Stage::Mem;
        self.trying = 0;
        self.climb_mem()
    }

    fn climb_mem(&mut self) -> Next {
        self.trying += MEM_STEP;
        if self.trying > self.plan.mem_max {
            return self.mem_found();
        }
        Next::Try(Try {
            core_mhz: self.core,
            mem_mhz: self.trying,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Mem,
            secs: self.plan.short_secs,
        })
    }

    fn mem_found(&mut self) -> Next {
        self.mem = (self.mem - MEM_STEP).max(0);
        if self.core == 0 && self.mem == 0 {
            return self.last_check();
        }
        self.stage = Stage::Warm;
        Next::Try(Try {
            core_mhz: 0,
            mem_mhz: 0,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Both,
            secs: self.plan.long_secs,
        })
    }

    fn last_check(&self) -> Next {
        if self.core == 0 && self.mem == 0 {
            // Factory settings passed at the start, so there is nothing left to check.
            return Next::Done(Best::default());
        }
        Next::Try(Try {
            core_mhz: self.core,
            mem_mhz: self.mem,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Both,
            secs: self.plan.long_secs,
        })
    }
}

pub(super) fn gain(before: f64, after: f64) -> f64 {
    if before <= 0.0 { 0.0 } else { (after / before - 1.0) * 100.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: OffsetRange = OffsetRange { min: -1000, max: 1000 };
    const MEM_RANGE: OffsetRange = OffsetRange { min: -2000, max: 6000 };

    fn plan() -> Plan {
        Plan::new(Some(&RANGE), Some(&MEM_RANGE), None, None, None)
    }

    /// A pretend chip that is fine up to these offsets.
    fn tune(plan: Plan, core_ok: i32, mem_ok: i32, long_run_loss: i32) -> (Next, u32) {
        let mut t = Tuner::new(plan);
        let mut now = t.first();
        for n in 1..100 {
            let long = now.secs > 20;
            let core_ok = if long { core_ok - long_run_loss } else { core_ok };
            let o = if now.core_mhz > core_ok + 60 {
                Outcome::Crashed
            } else if now.core_mhz > core_ok {
                Outcome::Wrong
            } else {
                let slow = if now.mem_mhz > mem_ok { 0.9 } else { 1.0 };
                Outcome::Good {
                    core: 2000.0 + now.core_mhz as f64,
                    mem: (8000.0 + now.mem_mhz as f64) * slow,
                }
            };
            assert!((0.0..=1.0).contains(&t.progress()));
            match t.next(o) {
                Next::Try(t) => now = t,
                end => return (end, n),
            }
        }
        panic!("never ends");
    }

    fn best(n: Next) -> Best {
        match n {
            Next::Done(b) => b,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn finds_a_value_below_the_edge() {
        let (end, tests) = tune(plan(), 170, 900, 0);
        let b = best(end);
        // 150 passes, 180 fails, one step of safety.
        assert_eq!((b.core_mhz, b.mem_mhz), (120, 600));
        assert!((b.core_gain - 6.0).abs() < 0.01 && (b.mem_gain - 7.5).abs() < 0.01);
        assert!(tests < 20, "{tests}");
    }

    #[test]
    fn a_great_chip_stops_at_our_own_limit() {
        let b = best(tune(plan(), 9999, 9999, 0).0);
        assert_eq!((b.core_mhz, b.mem_mhz), (270, 1800));
    }

    #[test]
    fn a_chip_with_no_room_stays_at_factory_values() {
        let b = best(tune(plan(), 10, 50, 0).0);
        assert_eq!((b.core_mhz, b.mem_mhz), (0, 0));
    }

    #[test]
    fn the_long_check_can_still_lower_it() {
        let b = best(tune(plan(), 170, 900, 80).0);
        assert_eq!((b.core_mhz, b.mem_mhz), (90, 400));
    }

    #[test]
    fn one_slow_memory_test_does_not_end_the_search() {
        let run = |slow: &[u32]| {
            let mut t = Tuner::new(plan());
            let mut now = t.first();
            let mut tests = 0;
            loop {
                let mut mem = 8000.0 + now.mem_mhz as f64;
                if now.load == Load::Mem {
                    tests += 1;
                    if slow.contains(&tests) {
                        mem *= 0.9;
                    }
                }
                match t.next(Outcome::Good { core: 2000.0 + now.core_mhz as f64, mem }) {
                    Next::Try(t) => now = t,
                    end => return best(end).mem_mhz,
                }
            }
        };
        assert_eq!(run(&[3]), 1800);
        assert_eq!(run(&[3, 5]), 1800);
        assert_eq!(run(&[3, 4]), 200, "600 was slow twice, so 400 and one step back");
    }

    /// A laptop that is fast for a moment, then hot. Fast memory takes power from the core.
    fn laptop(core_per_mem: f64) -> Best {
        let mut t = Tuner::new(plan());
        let mut now = t.first();
        for n in 0..100 {
            let heat = if n == 0 { 1.0 } else { 0.85 };
            let core = (2000.0 + now.core_mhz as f64 - now.mem_mhz as f64 * core_per_mem) * heat;
            match t.next(Outcome::Good { core, mem: 8000.0 + now.mem_mhz as f64 }) {
                Next::Try(t) => now = t,
                end => return best(end),
            }
        }
        panic!("never ends");
    }

    #[test]
    fn heat_does_not_make_a_good_result_look_bad() {
        let b = laptop(0.0);
        assert_eq!((b.core_mhz, b.mem_mhz), (270, 1800));
        assert!((b.core_gain - 13.5).abs() < 0.01, "{b:?}");
    }

    #[test]
    fn the_result_is_never_slower_than_factory() {
        let b = laptop(0.25);
        assert_eq!((b.core_mhz, b.mem_mhz), (270, 800), "half of the memory clock is gone");
        assert!(!b.is_slower());
        let b = Best {
            core_mhz: 270,
            mem_mhz: 1800,
            core_gain: -9.8,
            mem_gain: 9.5,
            ..Default::default()
        };
        assert!(b.is_slower());
    }

    /// A hot GPU with a score for each top speed. Gives back the result and the last try.
    fn hot(brake: Brake, crash_at: Option<u32>, score: impl Fn(u32) -> f64) -> (Best, Try) {
        let range = CapRange { min: 210, max: 3105 };
        let mut t = Tuner::new(Plan { cap: Some(range), ..plan() });
        let mut now = t.first();
        for _ in 0..100 {
            t.watch(&Stats { core_mhz: Some(2835), brake: Some(brake), ..Default::default() });
            let core = match now.load {
                Load::Core if now.mem_mhz > 0 => score(now.cap_mhz.unwrap_or(2835)),
                _ => 2000.0 + now.core_mhz as f64,
            };
            let o = match crash_at.is_some() && now.cap_mhz == crash_at {
                true => Outcome::Wrong,
                false => Outcome::Good { core, mem: 8000.0 + now.mem_mhz as f64 },
            };
            match t.next(o) {
                Next::Try(t) => now = t,
                end => return (best(end), now),
            }
        }
        panic!("never ends");
    }

    #[test]
    fn a_lower_top_speed_wins_on_a_hot_gpu() {
        let peak_at = |best: u32| move |v: u32| 2000.0 - v.abs_diff(best) as f64 / 2.0;
        let (b, last) = hot(Brake::Heat, None, peak_at(2655));
        assert_eq!(b.cap_mhz, Some(2655));
        assert!(b.cap_gain > 4.0);
        assert_eq!(last.cap_mhz, b.cap_mhz, "the winner has to be on at the end");
        // Full speed is best, so there is no limit.
        let (b, last) = hot(Brake::Heat, None, peak_at(2835));
        assert_eq!((b.cap_mhz, b.cap_gain, last.cap_mhz), (None, 0.0, None));
        // Too small to be more than luck.
        assert_eq!(
            hot(Brake::Power, None, |v| if v == 2745 { 2005.0 } else { 2000.0 }).0.cap_mhz,
            None
        );
        // Nothing holds it back, so do not waste time.
        assert_eq!(hot(Brake::Free, None, peak_at(2655)).0.cap_mhz, None);
    }

    #[test]
    fn a_mistake_while_testing_top_speeds_takes_a_step_back() {
        let (b, last) = hot(Brake::Heat, Some(2745), |v| 4000.0 - v as f64);
        assert_eq!((b.core_mhz, b.mem_mhz, b.cap_mhz), (240, 1600, None));
        assert_eq!((last.core_mhz, last.cap_mhz), (240, None));
    }

    #[test]
    fn a_laptop_that_slows_down_by_itself_does_not_fool_us() {
        // Everything drops to half in these tests, whatever is set.
        let run = |slow: &dyn Fn(u32, &Try) -> bool| {
            let range = CapRange { min: 210, max: 3105 };
            let mut t = Tuner::new(Plan { cap: Some(range), ..plan() });
            let mut now = t.first();
            for n in 0..100 {
                let s =
                    Stats { core_mhz: Some(2235), brake: Some(Brake::Power), ..Default::default() };
                t.watch(&s);
                let part = if slow(n, &now) { 0.35 } else { 1.0 };
                let core = (2000.0 + now.core_mhz as f64) * part;
                match t.next(Outcome::Good { core, mem: 8000.0 * part }) {
                    Next::Try(t) => now = t,
                    end => return best(end),
                }
            }
            panic!("never ends");
        };
        // The long factory run before the result, like on a real RTX 4050 Laptop.
        let b = run(&|_, t| t.secs == 45 && t.core_mhz == 0);
        assert!(b.is_believable() && b.core_gain < 15.0 && b.mem_gain.abs() < 0.1, "{b:?}");
        // The run without a limit, before the top speeds.
        let b = run(&|n, _| n == 24);
        assert!(b.is_believable() && b.cap_mhz.is_none(), "{b:?}");
        let b = Best {
            core_mhz: 270,
            core_gain: 27.6,
            mem_gain: 185.7,
            cap_mhz: Some(1785),
            cap_gain: 104.5,
            ..Default::default()
        };
        assert!(!b.is_believable());
        assert!(
            Best { core_gain: 9.0, mem_gain: 9.5, mem_mhz: 1800, cap_gain: 6.0, ..b }
                .is_believable()
        );
    }

    #[test]
    fn a_sick_gpu_is_not_tuned() {
        let mut t = Tuner::new(plan());
        assert_eq!(t.next(Outcome::Wrong), Next::Broken);
        let mut t = Tuner::new(plan());
        assert_eq!(t.next(Outcome::Crashed), Next::Broken);
    }

    #[test]
    fn values_that_crashed_before_are_not_tried_again() {
        let p = Plan::new(Some(&RANGE), Some(&MEM_RANGE), None, Some(120), Some(600));
        assert_eq!((p.core_max, p.mem_max), (90, 400));
        let p = Plan::new(Some(&RANGE), None, None, Some(30), None);
        assert_eq!((p.core_max, p.mem_max), (0, 0));
    }

    #[test]
    fn a_small_driver_range_is_respected() {
        let small = OffsetRange { min: 0, max: 70 };
        let b = best(tune(Plan::new(Some(&small), None, None, None, None), 9999, 9999, 0).0);
        assert_eq!((b.core_mhz, b.mem_mhz), (30, 0));
    }
}
