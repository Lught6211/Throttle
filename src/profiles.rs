//! The profiles and how they turn into real values for your GPU.

use crate::fans::FanPlan;
use crate::gpu::{
    CPU_LIMITS, CPU_MV_MIN, Cap, CapRange, Control, Controls, Fan, HEAT_RANGE, Settings, Volt,
    cpu_limit, no_turbo, turbo_is_off, with_cpu_limit,
};
use crate::os::power_plan::{BALANCED, HIGH_PERFORMANCE, Plan};
use crate::tune::logic::Best;
use crate::watchdog::messages::Help;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Gaming,
    Dev,
    Quiet,
    Balanced,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Gaming, Kind::Dev, Kind::Quiet, Kind::Balanced];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Gaming => "Gaming",
            Kind::Dev => "AI work",
            Kind::Quiet => "Quiet",
            Kind::Balanced => "Balanced",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Kind::Gaming => "As fast as your GPU can go.",
            Kind::Dev => "Steady and exact for long jobs.",
            Kind::Quiet => "Cool and silent, a bit slower.",
            Kind::Balanced => "How it came from the factory.",
        }
    }
}

/// How much power a profile wants. Works on any card because it is not a fixed watt number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Power {
    Default,
    Max,
    /// Percent of the factory limit.
    Percent(u32),
    /// Exact value, used once you save your own.
    Milliwatts(u32),
}

/// The clock limit of a profile. Percent works on any card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Limit {
    #[default]
    Off,
    /// Percent of the fastest clock.
    Percent(u32),
    Mhz(u32),
    Heat(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub power: Power,
    pub core_mhz: i32,
    pub mem_mhz: i32,
    pub fan: Fan,
    #[serde(default)]
    pub limit: Limit,
    /// Processor turbo off, so the GPU gets more of the cooling.
    #[serde(default)]
    pub calm_cpu: bool,
    /// Top speed of the processor in MHz. Leaves more heat and watts for the GPU of a laptop.
    #[serde(default)]
    pub cpu_mhz: Option<u32>,
    /// While a game runs, other programs have to save power.
    #[serde(default)]
    pub calm_others: bool,
    /// The game stays on the fast cores of the processor.
    #[serde(default)]
    pub fast_cores: bool,
    /// Undervolt of the GPU.
    #[serde(default)]
    pub volt: Volt,
    /// What the fans do in this mode. None is the same as always.
    #[serde(default)]
    pub fan_plan: Option<FanPlan>,
    /// All the watts an HP laptop can give the GPU.
    #[serde(default)]
    pub boost: bool,
    /// Processor voltage, zero or below.
    #[serde(default)]
    pub cpu_mv: i32,
    /// Power plan id. None leaves the plan alone.
    pub plan: Option<String>,
    /// You kept these values with this driver, so they do not need a countdown any more.
    #[serde(default)]
    pub tested_with: Option<String>,
}

impl Profile {
    /// The values we ship with. On the careful side.
    pub fn built_in(kind: Kind) -> Self {
        match kind {
            Kind::Gaming => Self {
                power: Power::Max,
                core_mhz: 50,
                mem_mhz: 100,
                plan: Some(HIGH_PERFORMANCE.into()),
                ..Self::factory()
            },
            // Clock offsets can silently break math, so AI work stays at factory speed.
            Kind::Dev => Self {
                power: Power::Percent(90),
                limit: Limit::Heat(80),
                plan: Some(HIGH_PERFORMANCE.into()),
                ..Self::factory()
            },
            Kind::Quiet => {
                Self { power: Power::Percent(70), limit: Limit::Percent(60), ..Self::factory() }
            }
            Kind::Balanced => Self::factory(),
        }
    }

    fn factory() -> Self {
        Self {
            power: Power::Default,
            core_mhz: 0,
            mem_mhz: 0,
            fan: Fan::Auto,
            limit: Limit::Off,
            calm_cpu: false,
            cpu_mhz: None,
            calm_others: false,
            fast_cores: false,
            volt: Volt::Off,
            fan_plan: None,
            boost: false,
            cpu_mv: 0,
            plan: Some(BALANCED.into()),
            tested_with: None,
        }
    }

    /// Real values for this GPU. Everything stays inside the driver limits,
    /// and controls or power plans that do not exist here are left out.
    pub fn to_settings(&self, controls: &Controls, plans: &[Plan]) -> Settings {
        Settings {
            power_mw: controls.power.yes().map(|r| {
                let want = match self.power {
                    Power::Default => r.default_mw,
                    Power::Max => r.max_mw,
                    Power::Percent(p) => (r.default_mw as u64 * p as u64 / 100) as u32,
                    Power::Milliwatts(v) => v,
                };
                want.clamp(r.min_mw, r.max_mw)
            }),
            core_mhz: controls.core.yes().map(|r| self.core_mhz.clamp(r.min, r.max)),
            mem_mhz: controls.mem.yes().map(|r| self.mem_mhz.clamp(r.min, r.max)),
            fans: controls.fan.yes().map(|r| {
                let fan = match self.fan {
                    Fan::Auto => Fan::Auto,
                    Fan::Fixed(p) => Fan::Fixed(p.clamp(r.min, r.max)),
                };
                vec![fan; r.count as usize]
            }),
            cap: controls.cap.yes().map(|r| match self.limit {
                Limit::Off => Cap::Off,
                Limit::Percent(p) => Cap::Mhz((r.max * p / 100).clamp(r.min, r.max)),
                Limit::Mhz(v) => Cap::Mhz(v.clamp(r.min, r.max)),
                Limit::Heat(t) => Cap::Heat(t.clamp(*HEAT_RANGE.start(), *HEAT_RANGE.end())),
            }),
            turbo: controls.turbo.yes().map(|normal| {
                let t = if self.calm_cpu { no_turbo(normal) } else { normal.clone() };
                match self.cpu_mhz {
                    Some(v) => with_cpu_limit(t, v.clamp(*CPU_LIMITS.start(), *CPU_LIMITS.end())),
                    None => t,
                }
            }),
            volt: controls.volt.yes().map(|r| match self.volt {
                Volt::At { mv, mhz } => Volt::At { mv: mv.clamp(r.min, r.max), mhz },
                Volt::Off => Volt::Off,
            }),
            boost: controls.boost.yes().map(|normal| match self.boost {
                true => [true, true],
                false => *normal,
            }),
            cpu_mv: controls.cpu_volt.yes().map(|_| self.cpu_mv.clamp(CPU_MV_MIN, 0)),
            plan: self
                .plan
                .clone()
                .filter(|id| plans.iter().any(|p| p.id.eq_ignore_ascii_case(id))),
        }
    }

    /// Takes over the values you set in the window. Controls this GPU does not
    /// have keep their old value.
    pub fn update_from(&mut self, s: &Settings) {
        if let Some(p) = s.power_mw {
            self.power = Power::Milliwatts(p);
        }
        if let Some(v) = s.core_mhz {
            self.core_mhz = v;
        }
        if let Some(v) = s.mem_mhz {
            self.mem_mhz = v;
        }
        if let Some(f) = s.fans.as_ref().and_then(|f| f.first()) {
            self.fan = *f;
        }
        if let Some(c) = s.cap {
            self.limit = match c {
                Cap::Off => Limit::Off,
                Cap::Mhz(v) => Limit::Mhz(v),
                Cap::Heat(t) => Limit::Heat(t),
            };
        }
        if let Some(t) = &s.turbo {
            self.calm_cpu = turbo_is_off(t);
            self.cpu_mhz = cpu_limit(t);
        }
        if let Some(v) = s.volt {
            self.volt = v;
        }
        if let Some(b) = s.boost {
            self.boost = b == [true, true];
        }
        if let Some(mv) = s.cpu_mv {
            self.cpu_mv = mv;
        }
        self.plan = s.plan.clone();
    }

    /// `always` is what the fans do without a mode.
    pub fn help(&self, always: FanPlan) -> Help {
        Help {
            calm_others: self.calm_others,
            fast_cores: self.fast_cores,
            fans: self.fan_plan.unwrap_or(always),
        }
    }

    /// Takes the values out that can freeze a PC. True if there were any.
    pub fn no_undervolt(&mut self) -> bool {
        let had = self.volt != Volt::Off || self.cpu_mv != 0;
        if had {
            self.volt = Volt::Off;
            self.cpu_mv = 0;
            self.tested_with = None;
        }
        had
    }

    /// Did you keep these values with this driver before?
    pub fn is_tested(&self, driver: Option<&str>) -> bool {
        self.tested_with.is_some() && self.tested_with.as_deref() == driver
    }

    /// Changes the profile after you told us how it went.
    pub fn listen_to(&mut self, f: Feedback, cap: Option<&CapRange>) {
        let max = cap.map_or(2000, |r| r.max);
        let mhz = match self.limit {
            Limit::Percent(p) => Some(max * p / 100),
            Limit::Mhz(v) => Some(v),
            _ => None,
        };
        match f {
            Feedback::TooHot => {
                self.limit = match (self.limit, mhz) {
                    (_, Some(v)) => Limit::Mhz((v * 9 / 10).max(max / 3)),
                    (Limit::Heat(t), _) => {
                        Limit::Heat(t.saturating_sub(4).max(*HEAT_RANGE.start()))
                    }
                    _ => Limit::Heat(78),
                };
            }
            Feedback::TooSlow => {
                self.limit = match (self.limit, mhz) {
                    (_, Some(v)) if v * 11 / 10 < max => Limit::Mhz(v * 11 / 10),
                    (Limit::Heat(t), _) if t + 4 <= *HEAT_RANGE.end() => Limit::Heat(t + 4),
                    _ => Limit::Off,
                };
                self.power = match self.power {
                    Power::Percent(p) if p < 90 => Power::Percent(p + 10),
                    Power::Percent(_) => Power::Default,
                    other => other,
                };
            }
            Feedback::Crashed => {
                self.core_mhz = calmer(self.core_mhz, 30);
                self.mem_mhz = calmer(self.mem_mhz, 200);
                // Too little voltage is the most likely reason of all.
                if let Volt::At { mv, mhz } = self.volt {
                    self.volt = Volt::At { mv: mv + 20, mhz };
                }
                self.cpu_mv = (self.cpu_mv + 25).min(0);
                self.tested_with = None;
            }
        }
    }
}

impl Profiles {
    /// Puts the result of auto optimize into the modes. You did not look at it yet,
    /// so both ask for a Keep the first time.
    pub fn use_result(&mut self, best: &Best) {
        self.gaming.core_mhz = best.core_mhz;
        self.gaming.mem_mhz = best.mem_mhz;
        // Without a better top speed, one from an older run has to go.
        self.gaming.limit = match (best.cap_mhz, self.gaming.limit) {
            (Some(v), _) => Limit::Mhz(v),
            (None, Limit::Mhz(_)) => Limit::Off,
            (None, other) => other,
        };
        self.gaming.tested_with = None;
        // An undervolt belongs to the clocks it was found with.
        self.gaming.volt = Volt::Off;
        // A higher offset at a lower top speed means less voltage, so less heat.
        self.quiet.core_mhz = best.core_mhz;
        self.quiet.tested_with = None;
    }
}

/// Takes a step back from an overclock. Values below zero are already safe.
fn calmer(offset: i32, step: i32) -> i32 {
    if offset > 0 { (offset - step).max(0) } else { offset }
}

/// How a profile felt in real use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feedback {
    TooHot,
    TooSlow,
    Crashed,
}

/// All profiles, with your own changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub gaming: Profile,
    pub dev: Profile,
    pub quiet: Profile,
    pub balanced: Profile,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            gaming: Profile::built_in(Kind::Gaming),
            dev: Profile::built_in(Kind::Dev),
            quiet: Profile::built_in(Kind::Quiet),
            balanced: Profile::built_in(Kind::Balanced),
        }
    }
}

impl Profiles {
    /// Which mode the values belong to that are on right now, without asking the watchdog.
    /// `last` is the one you used last, it wins if several fit.
    /// False means that a part of the mode is missing. Windows loses the top speed for example.
    pub fn recognize(
        &self,
        last: Kind,
        now: &Settings,
        controls: &Controls,
        plans: &[Plan],
    ) -> Option<(Kind, bool)> {
        let odd = controls.not_factory(now);
        // Factory clocks are always there, so they say nothing about a mode.
        if odd.is_empty() {
            return None;
        }
        let all = || std::iter::once(last).chain(Kind::ALL);
        let want = |k: Kind| {
            let mut s = self.get(k).to_settings(controls, plans);
            // These never stay without the watchdog.
            for c in [Control::Turbo, Control::Boost, Control::CpuVolt] {
                s.remove(c);
            }
            s
        };
        let full = all().find(|k| want(*k).changes_from(now).is_empty());
        let part = || all().find(|k| odd.changes_from(&want(*k)).is_empty());
        full.map(|k| (k, true)).or_else(|| part().map(|k| (k, false)))
    }

    pub fn get(&self, kind: Kind) -> &Profile {
        match kind {
            Kind::Gaming => &self.gaming,
            Kind::Dev => &self.dev,
            Kind::Quiet => &self.quiet,
            Kind::Balanced => &self.balanced,
        }
    }

    pub fn get_mut(&mut self, kind: Kind) -> &mut Profile {
        match kind {
            Kind::Gaming => &mut self.gaming,
            Kind::Dev => &mut self.dev,
            Kind::Quiet => &mut self.quiet,
            Kind::Balanced => &mut self.balanced,
        }
    }
}
