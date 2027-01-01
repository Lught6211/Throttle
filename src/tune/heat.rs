//! Holds a temperature by moving the clock limit in small steps.

use crate::gpu::CapRange;

/// Warm air moves slowly, so small steps are enough.
const STEP: u32 = 15;
/// Only speed up again when it is this much cooler. Stops it from going up and down all the time.
const GAP: u32 = 2;

#[derive(Debug, Clone)]
pub struct HeatGuard {
    target: u32,
    range: CapRange,
    /// The limit we have set. None means no limit.
    now: Option<u32>,
}

impl HeatGuard {
    pub fn new(target: u32, range: CapRange) -> Self {
        Self { target, range, now: None }
    }

    /// Call it every two seconds. Gives back the new limit, but only if it changed.
    pub fn step(&mut self, temp: u32, core_mhz: u32) -> Option<Option<u32>> {
        // Never go below half speed. Hot at that point means blocked fans, not a high clock.
        let floor = self.range.min.max(self.range.max / 2);
        let new = if temp > self.target {
            // Further away means a bigger step.
            let step = STEP * (temp - self.target).min(6);
            let from = self.now.unwrap_or(core_mhz.min(self.range.max));
            Some(from.saturating_sub(step).max(floor))
        } else if temp + GAP <= self.target {
            self.now.map(|n| n + STEP).filter(|n| *n < self.range.max)
        } else {
            self.now
        };
        (new != self.now).then(|| {
            self.now = new;
            new
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: CapRange = CapRange { min: 210, max: 3000 };

    /// A simple laptop: faster means hotter, and it takes a while to warm up.
    fn run(target: u32, degrees_at_full_speed: f32) -> (f32, u32) {
        let mut g = HeatGuard::new(target, RANGE);
        let mut temp = 50.0f32;
        let mut clock = 2700;
        for _ in 0..600 {
            clock = g.now.unwrap_or(2700).min(2700);
            let end = 40.0 + (degrees_at_full_speed - 40.0) * clock as f32 / 2700.0;
            temp += (end - temp) * 0.06;
            g.step(temp.round() as u32, clock);
        }
        (temp, clock)
    }

    #[test]
    fn a_hot_laptop_ends_up_near_the_target() {
        for target in [70, 75, 80] {
            let (temp, clock) = run(target, 88.0);
            assert!((temp - target as f32).abs() <= 3.0, "{target}: {temp}");
            assert!(clock < 2700 && clock > 1500, "{clock}");
        }
    }

    #[test]
    fn a_cool_gpu_is_left_alone() {
        let (_, clock) = run(80, 65.0);
        assert_eq!(clock, 2700);
    }

    #[test]
    fn it_never_goes_below_half_speed() {
        let mut g = HeatGuard::new(70, RANGE);
        for _ in 0..500 {
            g.step(95, 2700);
        }
        assert_eq!(g.now, Some(1500));
    }

    #[test]
    fn the_limit_goes_away_when_it_is_cool_again() {
        let mut g = HeatGuard::new(70, RANGE);
        g.step(80, 2700);
        assert!(g.now.is_some());
        for _ in 0..200 {
            g.step(50, 1000);
        }
        assert_eq!(g.now, None);
    }
}
