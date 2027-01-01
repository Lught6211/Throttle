//! Tests Resizable BAR in one game. NVIDIA only turns it on in games it checked.
//! A game only looks at this setting when it starts, so it plays once without and once with it.

use crate::frames::Frames;
use serde::{Deserialize, Serialize};

/// Values of the driver setting.
pub const OFF: u32 = 0;
pub const ON: u32 = 2;

/// Seconds after the start of the game that do not count: menus, loading, first shaders.
const WARM_UP: u32 = 60;
const MEASURE: u32 = 150;
/// For so long the game must be gone before we believe it is closed.
const GONE: u32 = 3;
/// Two runs are never the same, so less than this is just luck.
const CLEAR: f64 = 0.03;

/// The driver has a switch for it since version 616.56.
pub fn supported(driver: &str) -> bool {
    let mut parts = driver.trim().split('.').map(|p| p.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(a), Some(b)) => (a, b) >= (616, 56),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Test {
    pub program: String,
    /// What was set before. Comes back if there is no winner.
    pub old: Option<u32>,
    /// 0 is the run without, 1 the run with it, 2 is done.
    pub run: usize,
    /// The game was closed since the last change.
    pub closed: bool,
    gone: u32,
    secs: u32,
    /// Sums of the average and of the slowest frames, for each run.
    sums: [(f64, f64); 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    Wait,
    /// Give this value to the driver now.
    Set(Option<u32>),
}

impl Test {
    /// Set `OFF` in the driver right after this.
    pub fn new(program: String, old: Option<u32>) -> Self {
        Self { program, old, run: 0, closed: false, gone: 0, secs: 0, sums: Default::default() }
    }

    pub fn is_done(&self) -> bool {
        self.run >= 2
    }

    /// 0 to 1 for the run that goes on now.
    pub fn progress(&self) -> f32 {
        self.secs as f32 / (WARM_UP + MEASURE) as f32
    }

    /// How much faster it is with Resizable BAR, in percent: average and slowest frames.
    pub fn gain(&self) -> (f64, f64) {
        let [without, with] = self.sums;
        let percent = |a: f64, b: f64| (b / a.max(0.001) - 1.0) * 100.0;
        (percent(without.0, with.0), percent(without.1, with.1))
    }

    /// What the driver should have after the test.
    pub fn winner(&self) -> Option<u32> {
        let (fps, low) = self.gain();
        match (fps + low) / 200.0 {
            g if g > CLEAR => Some(ON),
            g if g < -CLEAR => Some(OFF),
            _ => self.old,
        }
    }

    /// Call this once per second. `running` says if the game is there at all.
    pub fn second(&mut self, running: bool, f: Option<&Frames>) -> Order {
        if self.is_done() {
            return Order::Wait;
        }
        self.gone = if running { 0 } else { self.gone + 1 };
        if self.gone >= GONE {
            self.closed = true;
            // You closed it in the middle, so this run starts again.
            self.secs = 0;
            self.sums[self.run] = (0.0, 0.0);
        }
        let playing = f.filter(|f| f.program.eq_ignore_ascii_case(&self.program));
        let Some(f) = playing.filter(|_| self.closed && running) else { return Order::Wait };
        self.secs += 1;
        if self.secs > WARM_UP {
            let sum = &mut self.sums[self.run];
            sum.0 += f64::from(f.fps);
            sum.1 += f64::from(f.low);
        }
        if self.secs < WARM_UP + MEASURE {
            return Order::Wait;
        }
        self.run += 1;
        self.secs = 0;
        self.closed = false;
        Order::Set(if self.is_done() { self.winner() } else { Some(ON) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays both runs with these frame rates.
    fn play(without: f32, with: f32) -> (Test, Order) {
        let mut t = Test::new("game.exe".into(), None);
        let frames = |fps: f32| Frames { program: "Game.exe".into(), fps, low: fps * 0.7 };
        for _ in 0..500 {
            assert_eq!(t.second(true, Some(&frames(500.0))), Order::Wait, "not closed yet");
        }
        let mut last = Order::Wait;
        for fps in [without, with] {
            (0..5).for_each(|_| assert_eq!(t.second(false, None), Order::Wait));
            // Slow while it loads. That must not count.
            (0..60).for_each(|_| assert_eq!(t.second(true, Some(&frames(9.0))), Order::Wait));
            // A look at the desktop in between does no harm.
            (0..30).for_each(|_| assert_eq!(t.second(true, None), Order::Wait));
            last = (0..150).map(|_| t.second(true, Some(&frames(fps)))).last().unwrap();
            if !t.is_done() {
                assert_eq!(last, Order::Set(Some(ON)));
            }
        }
        (t, last)
    }

    #[test]
    fn the_faster_side_wins() {
        let (t, last) = play(100.0, 110.0);
        assert!(t.is_done() && (t.gain().0 - 10.0).abs() < 0.1, "{:?}", t.gain());
        assert_eq!(last, Order::Set(Some(ON)));
        assert_eq!(play(100.0, 80.0).1, Order::Set(Some(OFF)));
        assert_eq!(play(100.0, 101.0).1, Order::Set(None), "just luck, so back to before");
    }

    #[test]
    fn a_crash_in_the_middle_starts_the_run_again() {
        let mut t = Test::new("game.exe".into(), None);
        let f = Frames { program: "game.exe".into(), fps: 60.0, low: 50.0 };
        (0..5).for_each(|_| _ = t.second(false, None));
        (0..200).for_each(|_| _ = t.second(true, Some(&f)));
        assert!(t.progress() > 0.9);
        (0..5).for_each(|_| _ = t.second(false, None));
        assert_eq!((t.progress(), t.run), (0.0, 0));
    }

    #[test]
    fn only_drivers_with_the_switch() {
        assert!(supported("616.56") && supported("621.47") && supported("700.10"));
        assert!(!supported("616.40") && !supported("595.59") && !supported("") && !supported("x"));
    }
}
