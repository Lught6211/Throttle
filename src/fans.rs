//! What the fans should do, and how fast they have to be for a temperature.
//! Only decides. The watchdog is the one who talks to the fans.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Temperatures of a curve. Each one has its own speed in percent.
pub const TEMPS: [u32; 6] = [40, 50, 60, 70, 80, 90];
/// Never slower than this. A fan that stands still is no fan.
pub const SLOWEST: u32 = 20;

pub const SILENT: [u32; 6] = [20, 20, 28, 42, 68, 100];
pub const NORMAL: [u32; 6] = [25, 32, 42, 58, 82, 100];
pub const COOL: [u32; 6] = [35, 48, 62, 80, 100, 100];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FanPlan {
    /// The laptop or the driver decides, like without Throttle.
    #[default]
    Auto,
    /// Always this percent.
    Fixed(u32),
    /// One speed for each of `TEMPS`.
    Curve([u32; 6]),
    Full,
}

impl FanPlan {
    pub fn is_ok(&self) -> bool {
        let range = SLOWEST..=100;
        match self {
            FanPlan::Auto | FanPlan::Full => true,
            FanPlan::Fixed(p) => range.contains(p),
            // Hotter must never mean slower.
            FanPlan::Curve(c) => {
                c.iter().all(|p| range.contains(p)) && c.windows(2).all(|w| w[0] <= w[1])
            }
        }
    }

    /// Speed for a temperature. Without a temperature we play it safe.
    pub fn percent(&self, temp: Option<u32>) -> u32 {
        let wish = match (self, temp) {
            (FanPlan::Full, _) => 100,
            (FanPlan::Fixed(p), _) => *p,
            (FanPlan::Curve(c), Some(t)) => on_curve(c, t),
            _ => 70,
        };
        // No setting may cook the chips.
        wish.max(match temp {
            Some(95..) => 100,
            Some(88..) => 80,
            None => 50,
            _ => SLOWEST,
        })
    }
}

fn on_curve(c: &[u32; 6], temp: u32) -> u32 {
    let Some(i) = TEMPS.iter().position(|t| temp < *t) else { return c[5] };
    if i == 0 {
        return c[0];
    }
    let (from, to) = (TEMPS[i - 1], TEMPS[i]);
    c[i - 1] + (c[i] - c[i - 1]) * (temp - from) / (to - from)
}

/// Moves one point of a curve and takes the neighbors along, so it always goes up.
pub fn move_point(c: &mut [u32; 6], at: usize, percent: u32) {
    let p = percent.clamp(SLOWEST, 100);
    c[at] = p;
    c[..at].iter_mut().for_each(|v| *v = p.min(*v));
    c[at + 1..].iter_mut().for_each(|v| *v = p.max(*v));
}

/// How long it has to be cooler before the fans slow down.
const PATIENCE: Duration = Duration::from_secs(8);
const DOWN_STEP: u32 = 4;
/// Smaller changes than this are not worth hearing.
const TINY: u32 = 3;

/// Turns temperatures into a calm fan. Up at once, down slowly, so it does not howl up and down.
#[derive(Debug, Default)]
pub struct Brain {
    now: Option<u32>,
    cooler_since: Option<Instant>,
}

impl Brain {
    pub fn step(&mut self, plan: &FanPlan, temp: Option<u32>, at: Instant) -> u32 {
        let want = plan.percent(temp);
        let Some(now) = self.now else {
            self.now = Some(want);
            return want;
        };
        if want + TINY > now {
            self.cooler_since = None;
            if want >= now + TINY || want == 100 {
                self.now = Some(want);
            }
        } else if at - *self.cooler_since.get_or_insert(at) >= PATIENCE {
            self.now = Some(want.max(now.saturating_sub(DOWN_STEP)));
        }
        self.now.unwrap_or(want)
    }
}

/// What we can do with the fans of this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Can {
    No(String),
    /// Only full speed or automatic.
    FullOnly,
    Everything,
}

/// For the window, every two seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanState {
    pub can: Can,
    /// Turns per minute. The first one belongs to the processor.
    pub rpm: Option<[u32; 2]>,
    /// What we ask for right now. None while the laptop decides.
    pub percent: Option<u32>,
    /// The hottest chip.
    pub temp: Option<u32>,
    /// Did the fans do what we asked for? None if it is too early to tell.
    pub answers: Option<bool>,
    /// Turns per minute we asked for. Only laptops tell.
    pub goal: Option<u32>,
    /// How long the PC needed to take our last order, in milliseconds.
    pub took_ms: Option<u32>,
    /// Seconds until the fans were as fast as we asked for.
    pub arrived: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_goes_up_with_the_heat() {
        let p = FanPlan::Curve(NORMAL);
        assert_eq!(p.percent(Some(20)), 25);
        assert_eq!(p.percent(Some(65)), 50);
        assert_eq!(p.percent(Some(100)), 100);
        let all: Vec<u32> = (0..120).map(|t| p.percent(Some(t))).collect();
        assert!(all.windows(2).all(|w| w[0] <= w[1]));
        for c in [SILENT, NORMAL, COOL] {
            assert!(FanPlan::Curve(c).is_ok());
        }
    }

    #[test]
    fn nothing_can_cook_the_chips() {
        for p in [FanPlan::Fixed(20), FanPlan::Curve([20; 6])] {
            assert_eq!(p.percent(Some(60)), 20);
            assert_eq!(p.percent(Some(90)), 80);
            assert_eq!(p.percent(Some(97)), 100);
            assert!(p.percent(None) >= 50, "no sensor is no reason to be quiet");
        }
        assert!(!FanPlan::Fixed(0).is_ok() && !FanPlan::Fixed(101).is_ok());
        assert!(!FanPlan::Curve([50, 40, 50, 60, 70, 80]).is_ok());
    }

    #[test]
    fn points_take_their_neighbors_along() {
        let mut c = NORMAL;
        move_point(&mut c, 2, 90);
        assert_eq!(c, [25, 32, 90, 90, 90, 100]);
        move_point(&mut c, 4, 5);
        assert_eq!(c, [20, 20, 20, 20, 20, 100]);
        assert!(FanPlan::Curve(c).is_ok());
    }

    #[test]
    fn fans_go_up_at_once_and_down_slowly() {
        let (mut b, p) = (Brain::default(), FanPlan::Curve(NORMAL));
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        assert_eq!(b.step(&p, Some(50), at(0)), 32);
        assert_eq!(b.step(&p, Some(80), at(2)), 82, "right away");
        assert_eq!(b.step(&p, Some(60), at(4)), 82, "maybe just a loading screen");
        assert_eq!(b.step(&p, Some(80), at(8)), 82);
        assert_eq!(b.step(&p, Some(60), at(10)), 82, "the clock starts again");
        assert_eq!(b.step(&p, Some(60), at(19)), 78);
        let end = (0..40).fold(0, |_, i| b.step(&p, Some(60), at(21 + i * 2)));
        assert!((42..=45).contains(&end), "{end}");
    }
}
