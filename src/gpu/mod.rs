//! Everything about the GPU: what it can do, what it is set to, and how to change it.

mod curve;
pub mod driver_settings;
mod nvapi;
pub mod nvml;
#[cfg(debug_assertions)]
pub mod sim;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// How one fan is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fan {
    /// The driver picks the speed from the temperature.
    Auto,
    /// Stuck at this percent.
    Fixed(u32),
}

/// How fast the core may go at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cap {
    /// The driver decides alone.
    Off,
    /// Never above this many MHz.
    Mhz(u32),
    /// The watchdog lowers the clock just enough to stay at this temperature.
    Heat(u32),
}

/// Undervolt: the GPU gets less voltage than NVIDIA planned for a clock. Never more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Volt {
    #[default]
    Off,
    /// Run `mhz` at `mv` millivolts and never go above that voltage.
    At { mv: u32, mhz: u32 },
}

/// Two switches in the BIOS of HP gaming laptops that give the GPU more watts:
/// the higher base power, and the part the processor does not need.
pub type Boost = [bool; 2];

/// How far the processor voltage may go down, in millivolts.
pub const CPU_MV_MIN: i32 = -125;

/// Processor turbo for each power plan of the PC. 0 is off, everything else is some kind of on.
/// All plans at once, so it does not matter which one is active.
/// Names with `CPU_LIMIT` in them are the top speed of the processor in MHz, where 0 is no limit.
pub type Turbo = BTreeMap<String, u32>;

/// Comes after the name of the plan.
pub const CPU_LIMIT: &str = "/mhz";
/// Slower than this is no fun, and no processor is faster than the other one.
pub const CPU_LIMITS: std::ops::RangeInclusive<u32> = 1000..=9000;

/// The same plans, with turbo off.
pub fn no_turbo(normal: &Turbo) -> Turbo {
    normal.iter().map(|(k, v)| (k.clone(), if k.contains(CPU_LIMIT) { *v } else { 0 })).collect()
}

pub fn turbo_is_off(t: &Turbo) -> bool {
    t.iter().all(|(k, v)| k.contains(CPU_LIMIT) || *v == 0)
}

/// The top speed of the processor, if there is a limit.
pub fn cpu_limit(t: &Turbo) -> Option<u32> {
    t.iter().filter(|(k, v)| k.contains(CPU_LIMIT) && **v != 0).map(|(_, v)| *v).min()
}

pub fn can_limit_cpu(t: &Turbo) -> bool {
    t.keys().any(|k| k.contains(CPU_LIMIT))
}

pub fn with_cpu_limit(mut t: Turbo, mhz: u32) -> Turbo {
    t.iter_mut().filter(|(k, _)| k.contains(CPU_LIMIT)).for_each(|(_, v)| *v = mhz);
    t
}

/// An older Throttle did not know all of the values, so only the wanted ones count.
pub fn same_turbo(want: &Turbo, now: &Turbo) -> bool {
    want.iter().all(|(k, v)| now.get(k) == Some(v))
}

/// Below this an undervolt makes no sense.
pub const MIN_VOLT_MHZ: u32 = 900;

/// Temperatures you can pick for `Cap::Heat`.
pub const HEAT_RANGE: std::ops::RangeInclusive<u32> = 60..=86;

/// The things a GPU may let us change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    Power,
    Core,
    Mem,
    Fan,
    Cap,
    /// Turbo of the processor. Not a part of the GPU, but both share the same cooling in a laptop.
    Turbo,
    /// Undervolt of the GPU.
    Volt,
    /// GPU power switches of an HP laptop.
    Boost,
    /// Undervolt of the processor.
    CpuVolt,
}

impl Control {
    pub const ALL: [Control; 9] = [
        Control::Power,
        Control::Core,
        Control::Mem,
        Control::Fan,
        Control::Cap,
        Control::Turbo,
        Control::Volt,
        Control::Boost,
        Control::CpuVolt,
    ];

    /// These live on the Lab page and may just not exist on a PC. Nobody misses them then.
    pub fn is_lab(self) -> bool {
        matches!(self, Control::Volt | Control::Boost | Control::CpuVolt)
    }

    pub fn name(self) -> &'static str {
        match self {
            Control::Power => "power limit",
            Control::Core => "core clock",
            Control::Mem => "memory clock",
            Control::Fan => "fan speed",
            Control::Cap => "clock limit",
            Control::Turbo => "processor turbo",
            Control::Volt => "GPU voltage",
            Control::Boost => "laptop GPU power",
            Control::CpuVolt => "processor voltage",
        }
    }
}

/// "power limit and fan speed"
pub fn name_list(list: &[Control]) -> String {
    let names: Vec<&str> = list.iter().map(|c| c.name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// A set of values. None means "leave this one alone".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub power_mw: Option<u32>,
    pub core_mhz: Option<i32>,
    pub mem_mhz: Option<i32>,
    /// One entry per fan.
    pub fans: Option<Vec<Fan>>,
    pub cap: Option<Cap>,
    pub turbo: Option<Turbo>,
    pub volt: Option<Volt>,
    pub boost: Option<Boost>,
    /// Zero or below.
    pub cpu_mv: Option<i32>,
    /// Windows power plan id.
    pub plan: Option<String>,
}

/// Values the app can not read by itself, because it has no admin rights or because
/// no driver tells them. The watchdog knows them and passes them on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub cap: Cap,
    pub volt: Volt,
    /// Core offset that belongs to the undervolt. The driver mixes the two up.
    pub core_mhz: i32,
    pub boost: Option<Boost>,
    pub cpu_mv: Option<i32>,
}

impl Default for Notes {
    fn default() -> Self {
        Self { cap: Cap::Off, volt: Volt::Off, core_mhz: 0, boost: None, cpu_mv: None }
    }
}

/// Drivers round the power limit a bit, so a gap under one watt is not a change.
const POWER_SLACK_MW: u32 = 1000;

fn same_power(a: u32, b: u32) -> bool {
    a.abs_diff(b) < POWER_SLACK_MW
}

fn same_fans(a: &[Fan], b: &[Fan]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Fan::Fixed(a), Fan::Fixed(b)) => a.abs_diff(*b) <= 1,
            (a, b) => a == b,
        })
}

fn same_plan(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Keeps the wanted value only when it is not what we already have.
fn if_new<T: Clone>(want: &Option<T>, now: &Option<T>, same: impl Fn(&T, &T) -> bool) -> Option<T> {
    match (want, now) {
        (Some(w), Some(n)) if same(w, n) => None,
        (w, _) => w.clone(),
    }
}

impl Settings {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The power plan is the only thing that works without admin rights.
    pub fn needs_admin(&self) -> bool {
        self.touches_gpu() || self.turbo.is_some() || self.boost.is_some() || self.cpu_mv.is_some()
    }

    /// Only the part that the graphics driver takes care of.
    pub fn gpu_part(&self) -> Settings {
        Settings { plan: None, turbo: None, boost: None, cpu_mv: None, ..self.clone() }
    }

    /// The part that is not about the GPU and that we always put back when we close.
    pub fn whole_pc(&self) -> Settings {
        Settings {
            turbo: self.turbo.clone(),
            boost: self.boost,
            cpu_mv: self.cpu_mv,
            ..Default::default()
        }
    }

    pub fn touches_gpu(&self) -> bool {
        self.power_mw.is_some()
            || self.core_mhz.is_some()
            || self.mem_mhz.is_some()
            || self.fans.is_some()
            || self.cap.is_some()
            || self.volt.is_some()
    }

    pub fn has(&self, c: Control) -> bool {
        match c {
            Control::Power => self.power_mw.is_some(),
            Control::Core => self.core_mhz.is_some(),
            Control::Mem => self.mem_mhz.is_some(),
            Control::Fan => self.fans.is_some(),
            Control::Cap => self.cap.is_some(),
            Control::Turbo => self.turbo.is_some(),
            Control::Volt => self.volt.is_some(),
            Control::Boost => self.boost.is_some(),
            Control::CpuVolt => self.cpu_mv.is_some(),
        }
    }

    pub fn remove(&mut self, c: Control) {
        match c {
            Control::Power => self.power_mw = None,
            Control::Core => self.core_mhz = None,
            Control::Mem => self.mem_mhz = None,
            Control::Fan => self.fans = None,
            Control::Cap => self.cap = None,
            Control::Turbo => self.turbo = None,
            Control::Volt => self.volt = None,
            Control::Boost => self.boost = None,
            Control::CpuVolt => self.cpu_mv = None,
        }
    }

    /// The same values, without the ones this GPU can not take. The power plan stays.
    pub fn without_unsupported(mut self, controls: &Controls) -> Settings {
        for c in Control::ALL {
            if !controls.has(c) {
                self.remove(c);
            }
        }
        self
    }

    /// Only the values that differ from `now`.
    pub fn changes_from(&self, now: &Settings) -> Settings {
        Settings {
            power_mw: if_new(&self.power_mw, &now.power_mw, |a, b| same_power(*a, *b)),
            core_mhz: if_new(&self.core_mhz, &now.core_mhz, |a, b| a == b),
            mem_mhz: if_new(&self.mem_mhz, &now.mem_mhz, |a, b| a == b),
            fans: if_new(&self.fans, &now.fans, |a, b| same_fans(a, b)),
            cap: if_new(&self.cap, &now.cap, |a, b| a == b),
            turbo: if_new(&self.turbo, &now.turbo, same_turbo),
            volt: if_new(&self.volt, &now.volt, |a, b| a == b),
            boost: if_new(&self.boost, &now.boost, |a, b| a == b),
            cpu_mv: if_new(&self.cpu_mv, &now.cpu_mv, |a, b| a == b),
            plan: if_new(&self.plan, &now.plan, |a, b| same_plan(a, b)),
        }
    }

    /// Keeps only the values that `other` also sets.
    pub fn only_where(&self, other: &Settings) -> Settings {
        Settings {
            power_mw: self.power_mw.filter(|_| other.power_mw.is_some()),
            core_mhz: self.core_mhz.filter(|_| other.core_mhz.is_some()),
            mem_mhz: self.mem_mhz.filter(|_| other.mem_mhz.is_some()),
            fans: self.fans.clone().filter(|_| other.fans.is_some()),
            cap: self.cap.filter(|_| other.cap.is_some()),
            turbo: self.turbo.clone().filter(|_| other.turbo.is_some()),
            volt: self.volt.filter(|_| other.volt.is_some()),
            boost: self.boost.filter(|_| other.boost.is_some()),
            cpu_mv: self.cpu_mv.filter(|_| other.cpu_mv.is_some()),
            plan: self.plan.clone().filter(|_| other.plan.is_some()),
        }
    }

    /// Fills the gaps from `other`. Values we already have stay.
    pub fn fill_from(&mut self, other: &Settings) {
        self.power_mw = self.power_mw.or(other.power_mw);
        self.core_mhz = self.core_mhz.or(other.core_mhz);
        self.mem_mhz = self.mem_mhz.or(other.mem_mhz);
        self.fans = self.fans.take().or_else(|| other.fans.clone());
        self.cap = self.cap.or(other.cap);
        self.turbo = self.turbo.take().or_else(|| other.turbo.clone());
        self.volt = self.volt.or(other.volt);
        self.boost = self.boost.or(other.boost);
        self.cpu_mv = self.cpu_mv.or(other.cpu_mv);
        self.plan = self.plan.take().or_else(|| other.plan.clone());
    }

    /// One short line, like "250 W, core offset 50 MHz, fan auto".
    pub fn describe(&self) -> String {
        let mut parts = vec![];
        if let Some(p) = self.power_mw {
            parts.push(format!("{} W", (p + 500) / 1000));
        }
        if let Some(v) = self.core_mhz {
            parts.push(format!("core offset {v} MHz"));
        }
        if let Some(v) = self.mem_mhz {
            parts.push(format!("memory offset {v} MHz"));
        }
        if let Some(f) = self.fans.as_ref().and_then(|f| f.first()) {
            parts.push(match f {
                Fan::Auto => "fan auto".into(),
                Fan::Fixed(p) => format!("fan {p} percent"),
            });
        }
        match self.cap {
            Some(Cap::Off) | None => {}
            Some(Cap::Mhz(v)) => parts.push(format!("at most {v} MHz")),
            Some(Cap::Heat(t)) => parts.push(format!("kept at {t} °C")),
        }
        if let Some(t) = &self.turbo {
            let on = if turbo_is_off(t) { "off" } else { "on" };
            parts.push(format!("processor turbo {on}"));
            if let Some(mhz) = cpu_limit(t) {
                parts.push(format!("processor at most {:.1} GHz", f64::from(mhz) / 1000.0));
            }
        }
        if let Some(Volt::At { mv, mhz }) = self.volt {
            parts.push(format!("{mhz} MHz at {mv} mV"));
        }
        if let Some(b) = self.boost {
            parts.push(format!(
                "laptop GPU power {}",
                if b == [true; 2] { "full" } else { "normal" }
            ));
        }
        if let Some(mv) = self.cpu_mv.filter(|v| *v != 0) {
            parts.push(format!("processor voltage {mv} mV"));
        }
        if self.plan.is_some() {
            parts.push("power plan".into());
        }
        if parts.is_empty() {
            parts.push("nothing".into());
        }
        parts.join(", ")
    }

    pub fn has_fixed_fan(&self) -> bool {
        self.fans.iter().flatten().any(|f| matches!(f, Fan::Fixed(_)))
    }
}

/// Can we use this control or not, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Support<T> {
    Yes(T),
    No(String),
}

impl<T> Support<T> {
    pub fn yes(&self) -> Option<&T> {
        match self {
            Support::Yes(t) => Some(t),
            Support::No(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerRange {
    pub min_mw: u32,
    pub max_mw: u32,
    pub default_mw: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffsetRange {
    pub min: i32,
    pub max: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanRange {
    pub min: u32,
    pub max: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapRange {
    pub min: u32,
    pub max: u32,
}

/// Voltages the GPU knows, in millivolts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoltRange {
    pub min: u32,
    pub max: u32,
}

/// What this GPU and driver let us change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Controls {
    pub power: Support<PowerRange>,
    pub core: Support<OffsetRange>,
    pub mem: Support<OffsetRange>,
    pub fan: Support<FanRange>,
    pub cap: Support<CapRange>,
    /// The normal turbo values of this PC.
    #[serde(default = "no_turbo_control")]
    pub turbo: Support<Turbo>,
    #[serde(default = "not_checked")]
    pub volt: Support<VoltRange>,
    /// How the switches were before we touched them.
    #[serde(default = "not_checked")]
    pub boost: Support<Boost>,
    #[serde(default = "not_checked")]
    pub cpu_volt: Support<()>,
}

fn no_turbo_control() -> Support<Turbo> {
    Support::No("this system does not offer it".into())
}

/// Stands for "the watchdog has not looked yet". Some things need admin rights to find out.
pub const NOT_CHECKED: &str = "not checked yet";

pub fn not_checked<T>() -> Support<T> {
    Support::No(NOT_CHECKED.into())
}

impl Controls {
    pub fn none(why: &str) -> Self {
        Self {
            power: Support::No(why.into()),
            core: Support::No(why.into()),
            mem: Support::No(why.into()),
            fan: Support::No(why.into()),
            cap: Support::No(why.into()),
            turbo: no_turbo_control(),
            volt: Support::No(why.into()),
            boost: not_checked(),
            cpu_volt: not_checked(),
        }
    }

    pub fn has(&self, c: Control) -> bool {
        match c {
            Control::Power => self.power.yes().is_some(),
            Control::Core => self.core.yes().is_some(),
            Control::Mem => self.mem.yes().is_some(),
            Control::Fan => self.fan.yes().is_some(),
            Control::Cap => self.cap.yes().is_some(),
            Control::Turbo => self.turbo.yes().is_some(),
            Control::Volt => self.volt.yes().is_some(),
            Control::Boost => self.boost.yes().is_some(),
            Control::CpuVolt => self.cpu_volt.yes().is_some(),
        }
    }

    pub fn any(&self) -> bool {
        Control::ALL.iter().any(|c| self.has(*c))
    }

    /// Turns a control off, because the driver does not really take it.
    pub fn block(&mut self, c: Control, why: &str) {
        match c {
            Control::Power => self.power = Support::No(why.into()),
            Control::Core => self.core = Support::No(why.into()),
            Control::Mem => self.mem = Support::No(why.into()),
            Control::Fan => self.fan = Support::No(why.into()),
            Control::Cap => self.cap = Support::No(why.into()),
            Control::Turbo => self.turbo = Support::No(why.into()),
            Control::Volt => self.volt = Support::No(why.into()),
            Control::Boost => self.boost = Support::No(why.into()),
            Control::CpuVolt => self.cpu_volt = Support::No(why.into()),
        }
    }

    /// Why a control is off. None if it works.
    pub fn reason(&self, c: Control) -> Option<&str> {
        fn no<T>(s: &Support<T>) -> Option<&str> {
            match s {
                Support::Yes(_) => None,
                Support::No(why) => Some(why),
            }
        }
        match c {
            Control::Power => no(&self.power),
            Control::Core => no(&self.core),
            Control::Mem => no(&self.mem),
            Control::Fan => no(&self.fan),
            Control::Cap => no(&self.cap),
            Control::Turbo => no(&self.turbo),
            Control::Volt => no(&self.volt),
            Control::Boost => no(&self.boost),
            Control::CpuVolt => no(&self.cpu_volt),
        }
    }

    /// Controls that work here but not in `newer`.
    pub fn lost_in(&self, newer: &Controls) -> Vec<Control> {
        Control::ALL.into_iter().filter(|c| self.has(*c) && !newer.has(*c)).collect()
    }

    /// Checks values against the driver limits. The watchdog does this too,
    /// so a broken app can not push silly values through.
    pub fn check(&self, s: &Settings) -> Result<(), String> {
        fn need<'a, T>(name: &str, c: &'a Support<T>) -> Result<&'a T, String> {
            match c {
                Support::Yes(t) => Ok(t),
                Support::No(why) => Err(format!("{name} can not be changed here: {why}")),
            }
        }
        if let Some(p) = s.power_mw {
            let r = need("Power limit", &self.power)?;
            if p < r.min_mw || p > r.max_mw {
                return Err("Power limit is outside what the driver allows".into());
            }
        }
        for (name, value, control) in [
            ("Core clock offset", s.core_mhz, &self.core),
            ("Memory clock offset", s.mem_mhz, &self.mem),
        ] {
            if let Some(v) = value {
                let r = need(name, control)?;
                if v < r.min || v > r.max {
                    return Err(format!("{name} is outside what the driver allows"));
                }
            }
        }
        if let Some(cap) = s.cap {
            let r = need("Clock limit", &self.cap)?;
            let ok = match cap {
                Cap::Off => true,
                Cap::Mhz(v) => (r.min..=r.max).contains(&v),
                Cap::Heat(t) => HEAT_RANGE.contains(&t),
            };
            if !ok {
                return Err("Clock limit is outside what makes sense for this GPU".into());
            }
        }
        if let Some(t) = &s.turbo {
            let normal = need("Processor turbo", &self.turbo)?;
            // Windows knows modes 0 to 6.
            let fine = |(k, v): (&String, &u32)| match k.contains(CPU_LIMIT) {
                true => *v == 0 || normal.get(k) == Some(v) || CPU_LIMITS.contains(v),
                false => *v <= 6,
            };
            if t.is_empty() || !t.keys().all(|k| normal.contains_key(k)) || !t.iter().all(fine) {
                return Err("The processor turbo values do not fit this PC".into());
            }
        }
        if let Some(v) = s.volt {
            let r = need("GPU voltage", &self.volt)?;
            if let Volt::At { mv, mhz } = v
                && (mv < r.min || mv > r.max || !(MIN_VOLT_MHZ..=4000).contains(&mhz))
            {
                return Err("GPU voltage is outside what this GPU knows".into());
            }
        }
        if s.boost.is_some() {
            need("Laptop GPU power", &self.boost)?;
        }
        if let Some(mv) = s.cpu_mv {
            need("Processor voltage", &self.cpu_volt)?;
            // Never above factory. That could damage the processor.
            if !(CPU_MV_MIN..=0).contains(&mv) {
                return Err("Processor voltage is outside the safe range".into());
            }
        }
        if let Some(fans) = &s.fans {
            let r = need("Fan speed", &self.fan)?;
            if fans.len() != r.count as usize {
                return Err("The number of fans does not match".into());
            }
            for f in fans {
                if let Fan::Fixed(v) = f
                    && (*v < r.min || *v > r.max)
                {
                    return Err("Fan speed is outside what the driver allows".into());
                }
            }
        }
        Ok(())
    }

    /// GPU values that are not like from the factory, no matter who set them.
    /// Fans are left out, because they have their own page.
    pub fn not_factory(&self, now: &Settings) -> Settings {
        let mut s = now.gpu_part().changes_from(&self.defaults());
        for c in [Control::Fan, Control::Boost] {
            s.remove(c);
        }
        s
    }

    /// Factory values for everything this GPU supports.
    pub fn defaults(&self) -> Settings {
        Settings {
            power_mw: self.power.yes().map(|r| r.default_mw),
            core_mhz: self.core.yes().map(|_| 0),
            mem_mhz: self.mem.yes().map(|_| 0),
            fans: self.fan.yes().map(|r| vec![Fan::Auto; r.count as usize]),
            cap: self.cap.yes().map(|_| Cap::Off),
            // 2 is what Windows ships with. Only used if the normal value got lost.
            turbo: self.turbo.yes().map(|t| match turbo_is_off(t) {
                true => {
                    let on = |k: &str| if k.contains(CPU_LIMIT) { 0 } else { 2 };
                    t.keys().map(|k| (k.clone(), on(k))).collect()
                }
                false => t.clone(),
            }),
            volt: self.volt.yes().map(|_| Volt::Off),
            boost: self.boost.yes().copied(),
            cpu_mv: self.cpu_volt.yes().map(|_| 0),
            plan: None,
        }
    }

    /// Plain text lines for the probe and the report.
    pub fn lines(&self) -> Vec<String> {
        fn line<T>(name: &str, s: &Support<T>, show: impl Fn(&T) -> String) -> String {
            match s {
                Support::Yes(t) => format!("{name:<20} YES   {}", show(t)),
                Support::No(why) => format!("{name:<20} NO    {why}"),
            }
        }
        let offset = |r: &OffsetRange| format!("{} to {} MHz", r.min, r.max);
        vec![
            line("Power limit", &self.power, |r| {
                format!(
                    "{} to {} W, default {} W",
                    r.min_mw / 1000,
                    r.max_mw / 1000,
                    r.default_mw / 1000
                )
            }),
            line("Core clock offset", &self.core, offset),
            line("Memory clock offset", &self.mem, offset),
            line("Fan speed", &self.fan, |r| {
                format!("{} to {} percent, {} fan(s)", r.min, r.max, r.count)
            }),
            line("Clock limit", &self.cap, |r| format!("{} to {} MHz", r.min, r.max)),
            line("Processor turbo", &self.turbo, |t| match can_limit_cpu(t) {
                true => "on or off, and a top speed".into(),
                false => "on or off".into(),
            }),
            line("GPU voltage", &self.volt, |r| format!("{} to {} mV", r.min, r.max)),
            line("Laptop GPU power", &self.boost, |b| match b {
                [true, true] => "already full".into(),
                _ => "can go up".into(),
            }),
            line("Processor voltage", &self.cpu_volt, |_| format!("{CPU_MV_MIN} to 0 mV")),
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub uuid: String,
    pub driver: String,
    /// PCI device and vendor id in one number, the way NVML gives it.
    pub pci_id: u32,
    pub pci_sub_id: u32,
    /// Which slot it sits in. The two NVIDIA libraries use different ids, this one is the same.
    pub pci_bus: u32,
    /// CUDA cores that are on.
    pub cores: Option<u32>,
}

/// All cores of the chip, also the ones NVIDIA turned off for this model.
/// Only laptops, because that is where the same name can hide a cut chip.
pub fn all_cores(name: &str) -> Option<u32> {
    let model = name.split("RTX ").nth(1).filter(|_| name.contains("Laptop"))?;
    let model = model.split(" Laptop").next()?.trim();
    Some(match model {
        "3050" | "3050 Ti" => 2560,
        "3060" => 3840,
        "3070" | "3070 Ti" | "3080" => 6144,
        "3080 Ti" => 7680,
        "4050" | "4060" => 3072,
        "4070" => 4608,
        "4080" => 7680,
        "4090" => 10240,
        _ => return None,
    })
}

/// What keeps the GPU from running faster right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brake {
    Idle,
    Power,
    Heat,
    Free,
}

/// Live numbers for the top of the window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub brake: Option<Brake>,
    pub temp_c: Option<u32>,
    pub power_mw: Option<u32>,
    /// The most it may use right now, and from the factory. A laptop can change the first one.
    pub limit_mw: Option<(u32, u32)>,
    pub core_mhz: Option<u32>,
    pub mem_mhz: Option<u32>,
    /// Core voltage in millivolts.
    pub core_mv: Option<u32>,
    pub load_pct: Option<u32>,
    pub fan_pct: Option<u32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

impl Stats {
    /// Far below the normal watts, like on battery.
    pub fn has_low_limit(&self) -> bool {
        self.limit_mw.is_some_and(|(now, normal)| now < normal / 100 * 80)
    }

    /// The limit is low, and the GPU would use more right now.
    pub fn is_starved(&self) -> bool {
        self.brake == Some(Brake::Power) && self.has_low_limit()
    }
}

/// The connection between the graphics card and the rest of the PC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Link {
    /// PCIe lanes: now and at most.
    pub lanes: Option<(u32, u32)>,
    /// PCIe generation: now and at most.
    pub generation: Option<(u32, u32)>,
    /// How much of the VRAM the processor can reach at once. With Resizable BAR that is all of it.
    pub window: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuError {
    /// The driver is gone, resetting or not installed. Trying again can help.
    Lost(String),
    /// The driver said no. Trying again will not help.
    Refused(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::Lost(m) | GpuError::Refused(m) => f.write_str(m),
        }
    }
}

/// One control and what the driver said when we wrote to it.
pub type WriteResult = (Control, Result<(), GpuError>);

/// A GPU we can read and change. The real one uses NVML, tests use a fake one.
pub trait Gpu: Send {
    fn info(&self) -> GpuInfo;
    fn controls(&self) -> Controls;
    /// Values that are active right now. Only the ones the graphics driver handles.
    fn read(&self) -> Result<Settings, GpuError>;
    /// Writes the values. Does not check if they stuck, see `apply_checked`.
    fn write(&mut self, s: &Settings) -> Result<(), GpuError>;
    fn stats(&self) -> Stats;
    /// How the card is connected to the PC.
    fn link(&self) -> Link {
        Link::default()
    }
    /// No driver can tell us the clock limit that is set. So we remember what we did,
    /// and one process tells the other with this. Same for the undervolt.
    fn note(&mut self, n: &Notes);
    fn notes(&self) -> Notes;
    /// Moves the real clock limit without changing what you asked for. Used for `Cap::Heat`.
    fn limit_clock(&mut self, mhz: Option<u32>) -> Result<(), GpuError>;

    /// Writes the values, then reads them back to make sure they are really on.
    /// There is no limit check in here, because putting old values back must always be tried.
    /// The watchdog calls `Controls::check` before every new change.
    fn apply_checked(&mut self, s: &Settings) -> Result<(), GpuError> {
        let want = s.gpu_part();
        if want.is_empty() {
            return Ok(());
        }
        let refused = match self.write(&want) {
            Ok(()) => None,
            Err(GpuError::Refused(e)) => Some(e),
            Err(e) => return Err(e),
        };
        // The driver can need a moment before the new values show up.
        for _ in 0..10 {
            // What counts is the real value, not what the driver said.
            if want.changes_from(&self.read()?).is_empty() {
                return Ok(());
            }
            if let Some(e) = refused {
                return Err(GpuError::Refused(e));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err(GpuError::Refused("The driver said yes but the values did not change".into()))
    }

    /// Writes every value back exactly as it is now. Nothing really changes,
    /// but we learn if the driver takes writes at all. Some laptop drivers show
    /// a nice range and then refuse every change.
    fn write_test(&mut self) -> Result<Vec<WriteResult>, GpuError> {
        let now = self.read()?;
        let mut results = vec![];
        // The clock limit and the voltage are left out. We can not really read them,
        // so writing "off" could remove something that another tool has set.
        let skip = [Control::Cap, Control::Volt];
        for c in Control::ALL.into_iter().filter(|c| !skip.contains(c)) {
            if now.has(c) {
                let mut one = now.clone();
                Control::ALL.into_iter().filter(|o| *o != c).for_each(|o| one.remove(o));
                results.push((c, self.write(&one)));
            }
        }
        Ok(results)
    }
}
