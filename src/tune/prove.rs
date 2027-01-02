//! The last part of the scan: is the PC really faster than without Throttle?
//! Runs our values and the factory ones in turns on a hot GPU, with the same test.

use super::logic::{Best, Load, Next, Outcome, Try};
use crate::gpu::Volt;
use serde::{Deserialize, Serialize};

/// A GPU gets hotter with time. In this order both sides get the same share of that.
/// It also ends with our values, so they are on already.
const OURS: [bool; 4] = [true, false, false, true];

/// How much faster than from the factory, in percent, in our own test.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Gain {
    pub core: f64,
    pub mem: f64,
}

impl Gain {
    /// One number for both. Games need both parts, so each one counts the same.
    pub fn percent(&self) -> f64 {
        (((self.core / 100.0 + 1.0) * (self.mem / 100.0 + 1.0)).sqrt() - 1.0) * 100.0
    }
}

pub struct Prover {
    best: Best,
    secs: u32,
    scores: Vec<(f64, f64)>,
}

impl Prover {
    pub fn new(best: Best, secs: u32) -> Self {
        Self { best, secs, scores: vec![] }
    }

    /// The next run is without anything from us.
    pub fn is_factory(&self) -> bool {
        OURS.get(self.scores.len()) == Some(&false)
    }

    pub fn first(&self) -> Try {
        let (load, secs, b) = (Load::Both, self.secs, self.best);
        let none = Try { core_mhz: 0, mem_mhz: 0, cap_mhz: None, volt: Volt::Off, load, secs };
        match self.is_factory() {
            true => none,
            false => Try {
                core_mhz: b.core_mhz,
                mem_mhz: b.mem_mhz,
                cap_mhz: b.cap_mhz,
                volt: b.volt,
                ..none
            },
        }
    }

    pub fn stage_name(&self) -> &'static str {
        match self.is_factory() {
            true => "Measuring without Throttle",
            false => "Measuring with Throttle",
        }
    }

    pub fn progress(&self) -> f32 {
        self.scores.len() as f32 / OURS.len() as f32
    }

    pub fn next(&mut self, o: Outcome) -> Next {
        let Outcome::Good { core, mem } = o else { return Next::Broken };
        self.scores.push((core, mem));
        if self.scores.len() < OURS.len() {
            return Next::Try(self.first());
        }
        let gain = self.gain();
        // These numbers come from a hot GPU with everything on, so they are better than the old ones.
        Next::Done(Best { core_gain: gain.core, mem_gain: gain.mem, cap_gain: 0.0, ..self.best })
    }

    fn gain(&self) -> Gain {
        let sum = |ours: bool, part: fn(&(f64, f64)) -> f64| {
            let runs = self.scores.iter().zip(OURS).filter(|(_, o)| *o == ours);
            runs.map(|(s, _)| part(s)).sum::<f64>()
        };
        let gain = |part: fn(&(f64, f64)) -> f64| {
            let before = sum(false, part);
            if before > 0.0 { (sum(true, part) / before - 1.0) * 100.0 } else { 0.0 }
        };
        Gain { core: gain(|s| s.0), mem: gain(|s| s.1) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_that_gets_slower_with_heat_is_measured_fairly() {
        let best = Best { core_mhz: 150, mem_mhz: 600, cap_gain: 2.0, ..Default::default() };
        let mut p = Prover::new(best, 1);
        let mut t = p.first();
        for run in 0.. {
            // 10 % faster with our values, and 20 points less with every run.
            let speed = if t.core_mhz == 150 { 1100.0 } else { 1000.0 } - f64::from(run) * 20.0;
            match p.next(Outcome::Good { core: speed, mem: 500.0 }) {
                Next::Try(next) => t = next,
                Next::Done(b) => {
                    assert!((b.core_gain - 10.0).abs() < 0.5, "{b:?}");
                    assert_eq!((b.mem_gain, b.cap_gain, b.core_mhz), (0.0, 0.0, 150));
                    assert_eq!((run, t.core_mhz), (3, 150), "ends with our values on");
                    return;
                }
                Next::Broken => panic!("nothing broke"),
            }
        }
    }

    #[test]
    fn a_mistake_in_the_last_test_counts() {
        let mut p = Prover::new(Best::default(), 1);
        assert_eq!(p.next(Outcome::Wrong), Next::Broken);
    }

    #[test]
    fn one_number_for_both_parts() {
        assert!((Gain { core: 10.0, mem: 10.0 }.percent() - 10.0).abs() < 1e-9);
        assert!(Gain { core: 8.0, mem: 0.0 }.percent() < 4.1);
    }
}
