//! Finds the lowest voltage your GPU can live with. First it looks at what the hot GPU does
//! on its own. Then it asks for a little more speed at less and less voltage, until the GPU
//! makes a mistake. The result stays a safe step above that.

use super::logic::{Best, Load, Next, Outcome, Try, gain};
use crate::gpu::{MIN_VOLT_MHZ, Stats, Volt, VoltRange};

const STEP_MV: u32 = 15;
/// Less heat leaves room for a bit more speed than before.
const EXTRA_MHZ: u32 = 45;
const CLOCK_GRID: u32 = 15;
/// Nobody gets further than this, so do not even try.
const DEEPEST_MV: u32 = 150;
/// Slower than this at the picked clock means the chip stumbles.
const STUMBLE: f64 = 0.97;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Look,
    Down,
    Final,
}

#[derive(Debug, Clone)]
pub struct VoltTuner {
    /// The clocks of your Gaming mode.
    base: Try,
    range: VoltRange,
    /// This much voltage took the PC down before.
    crashed_mv: Option<u32>,
    short_secs: u32,
    stage: Stage,
    seen: Vec<(u32, u32)>,
    before: (f64, f64),
    before_mv: u32,
    mhz: u32,
    mv: u32,
    good: Option<u32>,
    best_score: f64,
    final_tries: u32,
}

impl VoltTuner {
    pub fn new(base: Try, range: VoltRange, crashed_mv: Option<u32>, short_secs: u32) -> Self {
        Self {
            base,
            range,
            crashed_mv,
            short_secs,
            stage: Stage::Look,
            seen: vec![],
            before: (0.0, 0.0),
            before_mv: 0,
            mhz: 0,
            mv: 0,
            good: None,
            best_score: 0.0,
            final_tries: 0,
        }
    }

    pub fn first(&self) -> Try {
        self.base
    }

    pub fn watch(&mut self, s: &Stats) {
        if let (Stage::Look, Some(mhz), Some(mv)) = (self.stage, s.core_mhz, s.core_mv) {
            self.seen.push((mhz, mv));
        }
    }

    pub fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Look => "Watching the GPU at normal voltage",
            Stage::Down => "Finding the lowest voltage",
            Stage::Final => "Checking the result for longer",
        }
    }

    pub fn progress(&self) -> f32 {
        match self.stage {
            Stage::Look => 0.0,
            Stage::Down => {
                let way = (self.before_mv - self.mv.min(self.before_mv)) as f32;
                0.2 + 0.55 * way / DEEPEST_MV as f32
            }
            Stage::Final => 0.8,
        }
    }

    fn lowest(&self) -> u32 {
        let crashed = self.crashed_mv.map_or(0, |v| v + 2 * STEP_MV);
        (self.before_mv.saturating_sub(DEEPEST_MV)).max(self.range.min).max(crashed)
    }

    fn try_now(&self, load: Load, secs: u32) -> Next {
        let volt = Volt::At { mv: self.mv, mhz: self.mhz };
        Next::Try(Try { volt, load, secs, ..self.base })
    }

    fn down(&mut self) -> Next {
        let next = self.mv.saturating_sub(STEP_MV);
        if next < self.lowest() {
            return self.last_check();
        }
        self.mv = next;
        self.try_now(Load::Core, self.short_secs)
    }

    /// Games are harder than any test, so go up again before the long check.
    fn last_check(&mut self) -> Next {
        let Some(good) = self.good else { return Next::Done(Best::default()) };
        self.stage = Stage::Final;
        self.final_tries += 1;
        self.mv = good + STEP_MV * self.final_tries;
        if self.final_tries > 4 || self.mv >= self.before_mv {
            return Next::Done(Best::default());
        }
        self.try_now(Load::Both, self.base.secs)
    }

    pub fn next(&mut self, o: Outcome) -> Next {
        match (self.stage, o) {
            (Stage::Look, Outcome::Good { core, mem }) => {
                // The first seconds are cold and say little.
                let late = &self.seen[self.seen.len() * 2 / 5..];
                let n = late.len().max(1) as u32;
                let avg = |part: fn(&(u32, u32)) -> u32| late.iter().map(part).sum::<u32>() / n;
                (self.before, self.best_score) = ((core, mem), core);
                self.before_mv = avg(|s| s.1);
                self.mhz = (avg(|s| s.0) + EXTRA_MHZ) / CLOCK_GRID * CLOCK_GRID;
                if self.mhz < MIN_VOLT_MHZ || self.before_mv <= self.range.min {
                    return Next::Done(Best::default());
                }
                self.mv = self.before_mv;
                self.stage = Stage::Down;
                self.down()
            }
            (Stage::Look, _) => Next::Broken,
            (Stage::Down, Outcome::Good { core, .. }) if core >= self.best_score * STUMBLE => {
                self.best_score = self.best_score.max(core);
                self.good = Some(self.mv);
                self.down()
            }
            (Stage::Down, _) => self.last_check(),
            (Stage::Final, Outcome::Good { core, mem }) => Next::Done(Best {
                core_mhz: self.base.core_mhz,
                mem_mhz: self.base.mem_mhz,
                core_gain: gain(self.before.0, core),
                mem_gain: gain(self.before.1, mem),
                volt: Volt::At { mv: self.mv, mhz: self.mhz },
                mv_before: self.before_mv,
                ..Default::default()
            }),
            (Stage::Final, _) => self.last_check(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: VoltRange = VoltRange { min: 600, max: 1100 };

    fn base() -> Try {
        Try {
            core_mhz: 200,
            mem_mhz: 400,
            cap_mhz: None,
            volt: Volt::Off,
            load: Load::Both,
            secs: 45,
        }
    }

    /// A chip that runs 2100 MHz at 850 mV and needs at least this voltage.
    fn find(needs: u32, needs_long: u32, crashed: Option<u32>) -> (Best, u32) {
        let mut t = VoltTuner::new(base(), RANGE, crashed, 15);
        let mut now = t.first();
        let mut lowest = u32::MAX;
        for _ in 0..60 {
            let o = match now.volt {
                Volt::Off => {
                    let s =
                        Stats { core_mhz: Some(2100), core_mv: Some(850), ..Default::default() };
                    (0..100).for_each(|_| t.watch(&s));
                    Outcome::Good { core: 2100.0, mem: 8000.0 }
                }
                Volt::At { mv, mhz } => {
                    assert!(mv < 850, "never more voltage than before");
                    lowest = lowest.min(mv);
                    let needs = if now.secs > 20 { needs_long } else { needs };
                    match mv >= needs {
                        true => Outcome::Good { core: f64::from(mhz), mem: 8000.0 },
                        false => Outcome::Wrong,
                    }
                }
            };
            assert!((0.0..=1.0).contains(&t.progress()));
            match t.next(o) {
                Next::Try(t) => now = t,
                Next::Done(b) => return (b, lowest),
                Next::Broken => panic!("this chip is fine"),
            }
        }
        panic!("never ends");
    }

    #[test]
    fn stays_a_step_above_the_limit() {
        let (b, _) = find(780, 780, None);
        assert_eq!(b.volt, Volt::At { mv: 805, mhz: 2145 });
        assert_eq!(b.mv_before, 850);
        assert!(b.core_gain > 1.0);
    }

    #[test]
    fn the_long_check_can_ask_for_more() {
        let (b, _) = find(780, 815, None);
        assert_eq!(b.volt, Volt::At { mv: 820, mhz: 2145 });
    }

    #[test]
    fn a_chip_without_room_stays_as_it_is() {
        assert_eq!(find(849, 849, None).0.volt, Volt::Off);
        assert_eq!(find(780, 900, None).0.volt, Volt::Off, "never passes the long check");
    }

    #[test]
    fn never_goes_near_a_voltage_that_crashed_the_pc() {
        let (b, lowest) = find(600, 600, Some(760));
        assert!(lowest >= 790, "{lowest}");
        assert_ne!(b.volt, Volt::Off);
        assert!(find(0, 0, None).1 >= 700, "and never deeper than 150 mV");
    }
}
