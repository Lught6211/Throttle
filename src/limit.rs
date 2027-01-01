//! Finds out what holds a game back while you play. Overclocking only helps if it is the GPU.
//! Only looks at numbers, so it works with every NVIDIA card.

use crate::gpu::{Brake, Stats};
use std::collections::VecDeque;

/// One second of playing.
#[derive(Debug, Clone, Default)]
pub struct Second {
    pub stats: Stats,
    pub fps: f32,
    /// The busiest thread of the game, in percent of one core.
    pub thread: Option<f32>,
    /// All cores together.
    pub cpu: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The GPU works as hard as it can. That is how it should be.
    Gpu,
    /// The GPU waits for the processor.
    Processor,
    /// Something holds the frames at this number on purpose.
    Cap(u32),
    /// The VRAM is full, so the GPU waits for data from the normal RAM.
    Vram,
    /// Hard work at almost no clock. A known fault of some laptops.
    Stuck(u32),
    /// Nobody is busy. A menu, a loading screen, or a limit inside of the game.
    Game,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub limit: Limit,
    pub load: u32,
    pub fps: f32,
    pub thread: Option<f32>,
    /// The VRAM was full most of the time. Also good to know next to another limit.
    pub vram_full: bool,
    /// Used and total, in bytes.
    pub vram: Option<(u64, u64)>,
    /// How much of the time heat or the watts held the clock down, in percent.
    pub heat: u32,
    pub power: u32,
}

/// Shorter than this says nothing.
pub const ENOUGH: usize = 20;
/// Only the last minute counts, because every place in a game is different.
const WINDOW: usize = 60;

/// Rates at which a game can be held on purpose. `hertz` is the screen, `limit` the one in the driver.
pub fn caps(hertz: Option<u32>, limit: Option<u32>) -> Vec<f32> {
    let mut all = vec![30.0, 60.0, 90.0, 120.0, 144.0, 165.0, 240.0];
    if let Some(h) = hertz.map(|h| h as f32) {
        // With G SYNC and low latency the driver stops a bit below the screen.
        all.extend([h, h / 2.0, h - h * h / 3600.0]);
    }
    all.extend(limit.filter(|l| *l > 0).map(|l| l as f32));
    all
}

/// What held the game back in these seconds. None if it is too early to tell.
pub fn look(all: &VecDeque<Second>, caps: &[f32]) -> Option<Answer> {
    let n = all.len();
    if n < ENOUGH {
        return None;
    }
    let share = |f: &dyn Fn(&Second) -> bool| all.iter().filter(|s| f(s)).count() * 100 / n;
    let middle = |f: &dyn Fn(&Second) -> Option<f32>| {
        let mut v: Vec<f32> = all.iter().filter_map(f).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied()
    };
    let load = middle(&|s| s.stats.load_pct.map(|l| l as f32))? as u32;
    let fps = middle(&|s| Some(s.fps)).unwrap_or(0.0);
    let thread = middle(&|s| s.thread);
    let cpu = middle(&|s| s.cpu);
    let clock = middle(&|s| s.stats.core_mhz.map(|c| c as f32)).unwrap_or(f32::MAX) as u32;
    let vram_full = share(&|s| {
        s.stats.vram_used.zip(s.stats.vram_total).is_some_and(|(u, t)| u >= t / 100 * 96)
    }) >= 50;
    // Real frames jump around. Frames that are held stay where they are.
    let cap = caps.iter().copied().find(|c| {
        (fps - c).abs() <= c * 0.015 && share(&|s| (s.fps - c).abs() <= (c * 0.03).max(1.5)) >= 75
    });
    let limit = match () {
        _ if load >= 50 && clock <= 300 => Limit::Stuck(clock),
        _ if load >= 93 => Limit::Gpu,
        _ if vram_full => Limit::Vram,
        _ if cap.is_some() => Limit::Cap(fps.round() as u32),
        _ if thread.is_some_and(|t| t >= 70.0) || cpu.is_some_and(|c| c >= 85.0) => {
            Limit::Processor
        }
        _ => Limit::Game,
    };
    let last = &all[n - 1].stats;
    Some(Answer {
        limit,
        load,
        fps,
        thread,
        vram_full,
        vram: last.vram_used.zip(last.vram_total),
        heat: share(&|s| s.stats.brake == Some(Brake::Heat)) as u32,
        power: share(&|s| s.stats.brake == Some(Brake::Power)) as u32,
    })
}

/// Watches one game. Another game starts from zero.
#[derive(Debug, Default)]
pub struct Watch {
    program: String,
    seconds: VecDeque<Second>,
    caps: Vec<f32>,
}

/// For the window. Stays there after you left the game.
#[derive(Debug, Clone, PartialEq)]
pub struct Why {
    pub program: String,
    /// How many seconds we have. The answer needs `ENOUGH` of them.
    pub secs: usize,
    pub answer: Option<Answer>,
}

impl Watch {
    /// `caps` is only asked for when a new game shows up, because that can take a moment.
    pub fn add(&mut self, program: &str, s: Second, caps: impl FnOnce() -> Vec<f32>) -> Why {
        if self.program != program {
            *self = Self { program: program.into(), seconds: VecDeque::new(), caps: caps() };
        }
        // Under five frames per second is a loading screen.
        if s.fps >= 5.0 {
            self.seconds.push_back(s);
        }
        if self.seconds.len() > WINDOW {
            self.seconds.pop_front();
        }
        Why {
            program: self.program.clone(),
            secs: self.seconds.len(),
            answer: look(&self.seconds, &self.caps),
        }
    }

    /// Something changed, so the old seconds do not count any more.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn second(load: u32, fps: f32, thread: f32) -> Second {
        let stats = Stats {
            load_pct: Some(load),
            core_mhz: Some(2100),
            vram_used: Some(3 * GB),
            vram_total: Some(6 * GB),
            brake: Some(Brake::Free),
            ..Default::default()
        };
        Second { stats, fps, thread: Some(thread), cpu: Some(40.0) }
    }

    /// Numbers that jump around, like in a real game.
    fn play(make: impl Fn(f32) -> Second) -> Answer {
        let all = (0..60).map(|i| make((i * 37 % 11) as f32 - 5.0)).collect();
        look(&all, &caps(Some(165), None)).unwrap()
    }

    #[test]
    fn a_full_gpu_is_the_good_case() {
        assert_eq!(play(|w| second(97, 88.0 + w, 60.0)).limit, Limit::Gpu);
    }

    #[test]
    fn a_waiting_gpu_is_the_fault_of_the_processor() {
        let a = play(|w| second((66.0 + w) as u32, 94.0 + w * 2.0, 91.0));
        assert_eq!((a.limit, a.load), (Limit::Processor, 66));
        // Without a view into the game, all cores together have to do.
        let a = play(|w| {
            let s = second(60, 94.0 + w * 2.0, 0.0);
            Second { thread: None, cpu: Some(96.0), ..s }
        });
        assert_eq!(a.limit, Limit::Processor);
    }

    #[test]
    fn a_frame_limit_is_not_a_problem() {
        assert_eq!(play(|w| second(55, 165.0 + w / 5.0, 80.0)).limit, Limit::Cap(165));
        assert_eq!(play(|w| second(55, 157.4 + w / 5.0, 80.0)).limit, Limit::Cap(157), "G SYNC");
        // Close to 165 by chance, but it jumps around.
        assert_eq!(play(|w| second(70, 165.0 + w * 4.0, 90.0)).limit, Limit::Processor);
        let all = (0..60).map(|_| second(50, 97.0, 80.0)).collect();
        assert_eq!(look(&all, &caps(None, Some(97))).unwrap().limit, Limit::Cap(97));
    }

    #[test]
    fn full_vram_is_found_and_told_next_to_a_full_gpu() {
        let full = |load| {
            move |w: f32| {
                let mut s = second(load, 40.0 + w * 2.0, 60.0);
                s.stats.vram_used = Some(6 * GB - 100_000_000);
                s
            }
        };
        assert_eq!(play(full(70)).limit, Limit::Vram);
        let a = play(full(98));
        assert_eq!((a.limit, a.vram_full), (Limit::Gpu, true));
    }

    #[test]
    fn a_gpu_that_is_stuck_does_not_look_busy() {
        let a = play(|w| {
            let mut s = second(99, 20.0 + w, 50.0);
            s.stats.core_mhz = Some(210);
            s
        });
        assert_eq!(a.limit, Limit::Stuck(210));
    }

    #[test]
    fn nobody_is_busy_in_a_menu() {
        assert_eq!(play(|w| second(30, 77.0 + w, 25.0)).limit, Limit::Game);
    }

    #[test]
    fn a_new_game_starts_from_zero() {
        let mut w = Watch::default();
        for _ in 0..30 {
            w.add("a.exe", second(97, 80.0, 50.0), || caps(None, None));
        }
        let why = w.add("a.exe", second(97, 1.0, 50.0), || panic!("only once per game"));
        assert_eq!(why.secs, 30, "a loading screen does not count");
        assert!(why.answer.is_some());
        let why = w.add("b.exe", second(97, 80.0, 50.0), || caps(None, None));
        assert_eq!((why.secs, why.answer), (1, None));
    }
}
