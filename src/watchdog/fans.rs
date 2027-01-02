//! Talks to the fans. Laptops from HP take a speed through their BIOS, graphics cards
//! through the NVIDIA driver. Everything goes back to automatic when the watchdog ends.

use super::rig::{Rig, Source};
use super::rules::Strikes;
use crate::cpu_volt;
use crate::fans::{Brain, Can, FanPlan, FanState, NORMAL};
use crate::os::{cpu::Cpu, hp::Hp, msr::Msr};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(2);
/// While the fans are on their way to a new speed.
const EVERY_ON_THE_WAY: Duration = Duration::from_secs(1);
/// HP forgets our speed after two minutes, so we say it again well before that.
const SAY_AGAIN: Duration = Duration::from_secs(45);
/// Some models take their fans back much sooner. Then we have to insist.
const INSIST: Duration = Duration::from_secs(4);
/// A fan needs this long to get to a new speed.
const SPIN_UP: Duration = Duration::from_secs(12);
/// How long we look if the fans really go on after we let go of them.
const LOOK_AFTER: Duration = Duration::from_secs(180);
/// A hot chip and fans that stand still do not go together.
const MUST_TURN_C: u32 = 65;

enum Who {
    Nobody(String),
    /// Fans of the graphics card.
    Card,
    /// `max` is the highest step, in 100 turns per minute. None if only full speed works.
    Laptop {
        hp: Hp,
        max: Option<u8>,
    },
}

pub struct FanDriver {
    who: Who,
    plan: FanPlan,
    brain: Brain,
    cpu: Option<Cpu>,
    msr: Option<Msr>,
    /// Somebody looks at the numbers.
    watched: bool,
    next: Instant,
    /// The last speed we asked for and when.
    said: Option<(u32, Instant)>,
    /// Since when the fans should run at this speed.
    asked_since: Instant,
    took: Option<Duration>,
    arrived: Option<Duration>,
    /// From the last look, so a new plan does not have to wait for all sensors.
    temp: Option<u32>,
    let_go: Option<Instant>,
    stand: Strikes,
    /// The fans did not come back alone. The number counts what we tried.
    rescue: u32,
}

impl FanDriver {
    pub fn open(rig: &Rig) -> Self {
        let who = if rig.controls().fan.yes().is_some() {
            Who::Card
        } else if !matches!(rig.source(), Source::Nvidia(_)) || !crate::os::is_admin() {
            Who::Nobody("needs administrator rights".into())
        } else {
            match Hp::open() {
                Ok(hp) => Who::Laptop { max: hp.top_level(), hp },
                Err(e) => Who::Nobody(e),
            }
        };
        let laptop = matches!(who, Who::Laptop { .. });
        Self {
            who,
            plan: FanPlan::Auto,
            brain: Brain::default(),
            // The fans of a laptop also cool the processor, so we have to know both.
            cpu: laptop.then(Cpu::open),
            msr: laptop.then(|| Msr::open().ok()).flatten(),
            watched: false,
            next: Instant::now(),
            said: None,
            asked_since: Instant::now(),
            took: None,
            arrived: None,
            temp: None,
            let_go: None,
            stand: Strikes::new(3),
            rescue: 0,
        }
    }

    fn can(&self) -> Can {
        match &self.who {
            Who::Nobody(why) => Can::No(why.clone()),
            Who::Laptop { max: None, .. } => Can::FullOnly,
            _ => Can::Everything,
        }
    }

    pub fn watch(&mut self, on: bool) {
        self.watched = on;
        self.next = Instant::now();
    }

    /// Something else may have changed the fans, so say our speed again.
    pub fn say_again(&mut self) {
        self.said = None;
    }

    pub fn set_plan(&mut self, plan: FanPlan, rig: &mut Rig) {
        let fits = match self.can() {
            Can::No(_) => false,
            Can::FullOnly => plan == FanPlan::Full,
            Can::Everything => plan.is_ok(),
        };
        let plan = if fits { plan } else { FanPlan::Auto };
        if plan == self.plan {
            return;
        }
        let was = std::mem::replace(&mut self.plan, plan);
        self.brain = Brain::default();
        self.said = None;
        self.next = Instant::now();
        if plan != FanPlan::Auto {
            // Right away. Reading all sensors first would cost a second or two.
            let temp = self.temp.or(rig.stats().temp_c);
            self.say(plan.percent(temp), SAY_AGAIN, rig);
        } else if was != FanPlan::Auto && !self.must_steer(rig) {
            self.let_go(rig);
        }
    }

    /// The BIOS waits for our speeds while its performance mode is on, so the fans are our job then.
    fn must_steer(&self, rig: &Rig) -> bool {
        rig.has_full_watts() && matches!(self.who, Who::Laptop { max: Some(_), .. })
    }

    /// The performance mode of the laptop is over.
    pub fn full_watts_ended(&mut self, rig: &mut Rig) {
        self.said = None;
        if self.plan == FanPlan::Auto {
            self.let_go(rig);
        }
    }

    fn let_go(&mut self, rig: &mut Rig) {
        match &self.who {
            Who::Nobody(_) => {}
            Who::Card => {
                let _ = rig.set_card_fans(None);
            }
            Who::Laptop { hp, .. } => {
                let _ = hp.automatic();
                self.let_go = Some(Instant::now());
                self.rescue = 0;
            }
        }
    }

    /// True while the fans still need us, also after the app is gone.
    pub fn is_busy(&self) -> bool {
        self.let_go.is_some_and(|t| t.elapsed() < LOOK_AFTER)
    }

    fn hottest(&mut self, rig: &Rig) -> Option<u32> {
        let mut all = vec![rig.stats().temp_c];
        if let Who::Laptop { hp, .. } = &self.who {
            all.push(hp.temperature());
        }
        all.push(self.cpu.as_mut().and_then(|c| c.hottest_zone()));
        all.push(self.msr.as_ref().and_then(cpu_volt::temperature));
        // Some sensors show nonsense. A chip in a running PC is never that cold or hot.
        all.into_iter().flatten().filter(|t| (15..=115).contains(t)).max()
    }

    /// Call this all the time. Gives back the news every two seconds, and a warning if needed.
    pub fn step(&mut self, rig: &mut Rig) -> Option<(FanState, Option<String>)> {
        let active = self.plan != FanPlan::Auto;
        let must = self.must_steer(rig);
        if Instant::now() < self.next || !(active || must || self.watched || self.is_busy()) {
            return None;
        }
        let on_the_way = active && self.arrived.is_none() && self.asked_since.elapsed() < SPIN_UP;
        self.next = Instant::now() + if on_the_way { EVERY_ON_THE_WAY } else { EVERY };
        let temp = self.hottest(rig);
        self.temp = temp;
        let levels = match &self.who {
            Who::Laptop { hp, .. } => hp.fan_levels(),
            _ => None,
        };
        let mut warning = None;
        // After three tries we steer them ourselves until the PC restarts.
        let steer = active || must || self.rescue >= 3;
        if !steer && self.is_busy() && self.stand.add(stopped(temp, levels)) {
            warning = self.wake_fans();
        }
        let percent = steer.then(|| {
            let plan = if active { self.plan } else { FanPlan::Curve(NORMAL) };
            self.brain.step(&plan, temp, Instant::now())
        });
        if let Some(p) = percent {
            let ignored = self.answers(p, levels) == Some(false);
            self.say(p, if ignored { INSIST } else { SAY_AGAIN }, rig);
        }
        let max = match &self.who {
            Who::Laptop { max, .. } => Some(max.unwrap_or(55)),
            _ => None,
        };
        if let (Some(p), Some(l), Some(max)) = (percent, levels, max)
            && self.arrived.is_none()
            && follows(p, l, max)
        {
            self.arrived = Some(self.asked_since.elapsed());
        }
        let state = FanState {
            can: self.can(),
            rpm: levels.map(|l| l.map(|v| u32::from(v) * 100)),
            percent,
            temp,
            answers: percent.and_then(|p| self.answers(p, levels)),
            goal: percent.zip(max).map(|(p, max)| u32::from(level(p, max)) * 100),
            took_ms: self.took.map(|t| t.as_millis() as u32),
            arrived: self.arrived.map(|t| t.as_secs() as u32),
        };
        Some((state, warning))
    }

    /// Asks for a speed. If we did that already, only again after `again`.
    fn say(&mut self, percent: u32, again: Duration, rig: &mut Rig) {
        let same = self.said.filter(|s| s.0 == percent);
        if same.is_some_and(|s| s.1.elapsed() < again) {
            return;
        }
        let start = Instant::now();
        if same.is_none() {
            self.asked_since = start;
            self.arrived = None;
        }
        let r = match &self.who {
            Who::Nobody(_) => Ok(()),
            Who::Card => rig.set_card_fans(Some(percent)),
            Who::Laptop { hp, max } => match max {
                Some(max) if percent < 100 => hp.set_level(level(percent, *max)),
                _ => hp.full_speed(),
            },
        };
        self.took = Some(start.elapsed());
        // A no from the BIOS is not the end. We just try again next time.
        self.said = r.is_ok().then(|| (percent, Instant::now()));
    }

    fn answers(&self, percent: u32, levels: Option<[u8; 2]>) -> Option<bool> {
        let Who::Laptop { max, .. } = &self.who else { return None };
        if self.asked_since.elapsed() < SPIN_UP {
            return None;
        }
        levels.map(|l| follows(percent, l, max.unwrap_or(55)))
    }

    /// Tries stronger and stronger ways to get the fans going again.
    fn wake_fans(&mut self) -> Option<String> {
        let Who::Laptop { hp, .. } = &self.who else { return None };
        self.rescue += 1;
        self.let_go = Some(Instant::now());
        match self.rescue {
            1 => {
                let _ = hp.automatic();
                None
            }
            2 => {
                let _ = hp.normal_mode();
                None
            }
            _ => Some("Your laptop did not take its fans back, so Throttle keeps steering them. Restart the PC when you are done, then everything is normal again.".into()),
        }
    }
}

fn stopped(temp: Option<u32>, levels: Option<[u8; 2]>) -> bool {
    temp.is_some_and(|t| t >= MUST_TURN_C) && levels == Some([0, 0])
}

fn level(percent: u32, max: u8) -> u8 {
    (percent * u32::from(max)).div_ceil(100) as u8
}

/// Is the speed we read about the one we asked for? One fan is enough,
/// because many laptops run the second one a bit slower.
fn follows(percent: u32, levels: [u8; 2], max: u8) -> bool {
    let want = level(percent, max);
    levels.iter().any(|l| l.abs_diff(want) <= max / 6 || (percent == 100 && *l >= max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standing_fans_are_only_a_problem_when_it_is_hot() {
        assert!(stopped(Some(80), Some([0, 0])));
        assert!(!stopped(Some(40), Some([0, 0])));
        assert!(!stopped(Some(80), Some([0, 22])));
        assert!(!stopped(Some(80), None), "we can not see them");
        assert!(!stopped(None, Some([0, 0])));
    }

    #[test]
    fn percent_turns_into_steps_of_the_laptop() {
        assert_eq!((level(100, 55), level(50, 55), level(20, 55)), (55, 28, 11));
        assert!(follows(50, [27, 30], 55));
        assert!(follows(100, [60, 57], 55), "faster than the table says is fine");
        assert!(!follows(100, [24, 26], 55), "nothing happened");
    }
}
