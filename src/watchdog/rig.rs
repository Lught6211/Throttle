//! The GPU, the power plan and the laptop around it, handled as one thing.

use crate::cpu_volt::CpuVolt;
#[cfg(debug_assertions)]
use crate::gpu::sim::{SimGpu, SimState};
use crate::gpu::{
    Boost, CPU_LIMIT, Cap, Control, Controls, Fan, Gpu, GpuError, GpuInfo, Link, Notes, Settings,
    Stats, Support, Turbo, not_checked, nvml::NvmlGpu, same_turbo, turbo_is_off,
};
use crate::os::hp::Hp;
use crate::os::power_plan;
use serde::{Deserialize, Serialize};

/// Which GPU to work with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// No GPU, just the power plan.
    PlanOnly,
    /// A real GPU, by its NVML id.
    Nvidia(String),
    /// A pretend GPU in a file. Release builds do not know this one.
    #[cfg(debug_assertions)]
    Sim(std::path::PathBuf),
}

pub struct Rig {
    source: Source,
    gpu: Option<Box<dyn Gpu>>,
    /// Controls that look fine but do not really work, and why.
    blocked: Vec<(Control, String)>,
    /// What we set but can not read back. Has to survive a new connection to the driver.
    notes: Notes,
    /// Processor turbo from before we touched it.
    normal_turbo: Option<Turbo>,
    lab: Lab,
    /// We turned the performance mode of the laptop on.
    full_watts: bool,
}

/// Hardware that only the watchdog can open, because it needs admin rights.
struct Lab {
    hp: Option<Hp>,
    cpu: Option<CpuVolt>,
    boost: Support<Boost>,
    cpu_volt: Support<()>,
}

fn support<T, U>(r: &Result<T, String>, yes: impl Fn(&T) -> U) -> Support<U> {
    match r {
        Ok(t) => Support::Yes(yes(t)),
        Err(e) => Support::No(e.clone()),
    }
}

impl Rig {
    pub fn open(source: Source) -> Result<Self, GpuError> {
        let mut rig = Self {
            source,
            gpu: None,
            blocked: vec![],
            notes: Notes::default(),
            normal_turbo: None,
            lab: Lab { hp: None, cpu: None, boost: not_checked(), cpu_volt: not_checked() },
            full_watts: false,
        };
        rig.reopen()?;
        rig.normal_turbo = rig.turbo();
        Ok(rig)
    }

    /// Reads the normal turbo values again, because there are new power plans.
    /// Only while turbo is on, or "off" would look normal.
    pub fn learn_turbo(&mut self) {
        let now = self.turbo();
        let normal = self.normal_turbo.clone().unwrap_or_default();
        // A limit that differs from the normal one is ours.
        let calm = |t: &Turbo| {
            let ours = |(k, v): (&String, &u32)| {
                k.contains(CPU_LIMIT) && normal.get(k).is_some_and(|n| n != v)
            };
            turbo_is_off(t) || t.iter().any(ours)
        };
        if now.as_ref().is_some_and(|t| !calm(t)) {
            self.normal_turbo = now;
        }
    }

    /// Starts over with the driver. Needed after a driver reset.
    pub fn reopen(&mut self) -> Result<(), GpuError> {
        // Let go of the old connection first.
        self.gpu = None;
        self.gpu = match &self.source {
            Source::PlanOnly => None,
            Source::Nvidia(uuid) => Some(Box::new(NvmlGpu::open(uuid)?)),
            #[cfg(debug_assertions)]
            Source::Sim(path) => Some(Box::new(SimGpu::open(path)?)),
        };
        self.note(self.notes);
        Ok(())
    }

    /// The driver should be here but is not.
    fn is_lost(&self) -> bool {
        self.gpu.is_none() && self.source != Source::PlanOnly
    }

    fn lost() -> GpuError {
        GpuError::Lost("the GPU is not answering".into())
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn info(&self) -> Option<GpuInfo> {
        self.gpu.as_ref().map(|g| g.info())
    }

    /// What really works, as far as we know by now.
    pub fn controls(&self) -> Controls {
        let mut c = match &self.gpu {
            Some(gpu) => gpu.controls(),
            None => Controls::none("no NVIDIA GPU"),
        };
        if let Some(t) = &self.normal_turbo {
            c.turbo = Support::Yes(t.clone());
        }
        // The pretend GPU brings its own answers.
        if matches!(self.source, Source::Nvidia(_)) {
            c.boost = self.lab.boost.clone();
            c.cpu_volt = self.lab.cpu_volt.clone();
        }
        for (control, why) in &self.blocked {
            c.block(*control, why);
        }
        c
    }

    pub fn block(&mut self, c: Control, why: &str) {
        self.blocked.retain(|(old, _)| *old != c);
        self.blocked.push((c, why.into()));
    }

    /// Opens the things that need admin rights. Only the watchdog calls this.
    pub fn open_lab(&mut self) {
        if !matches!(self.source, Source::Nvidia(_)) {
            return;
        }
        let lab = &mut self.lab;
        match Hp::open() {
            Ok(hp) => {
                let boost = hp.boost();
                lab.boost = support(&boost, |b| *b);
                self.notes.boost = boost.ok();
                lab.hp = Some(hp);
            }
            Err(e) => lab.boost = Support::No(e),
        }
        self.open_cpu();
    }

    /// Also needed again after PawnIO got installed.
    pub fn open_cpu(&mut self) {
        let lab = &mut self.lab;
        let cpu = CpuVolt::open().and_then(|c| Ok((c.read()?, c)));
        lab.cpu_volt = support(&cpu, |_| ());
        if let Ok((mv, c)) = cpu {
            self.notes.cpu_mv = Some(mv);
            lab.cpu = Some(c);
        }
    }

    /// The app's side: what the watchdog found out, now or in an earlier session.
    pub fn learn_lab(&mut self, c: &Controls) {
        self.lab.boost = c.boost.clone();
        self.lab.cpu_volt = c.cpu_volt.clone();
    }

    /// Some things end by themselves or get lost when the PC sleeps. Call this once a minute.
    pub fn keep_alive(&mut self, live: &Settings) {
        if let (Some(hp), Some(want)) = (&self.lab.hp, live.boost)
            && hp.boost().is_ok_and(|now| now != want)
        {
            let _ = hp.set_boost(want);
        }
        if let (Some(cpu), Some(want)) = (&self.lab.cpu, live.cpu_mv)
            && cpu.read().is_ok_and(|now| (now - want).abs() > 1)
        {
            let _ = cpu.set(want);
        }
    }

    /// Fans the graphics driver takes care of. None gives them back to it.
    pub fn set_card_fans(&mut self, percent: Option<u32>) -> Result<(), String> {
        let gpu = self.gpu.as_mut().ok_or("the GPU is not answering")?;
        let range = *gpu.controls().fan.yes().ok_or("this card does not let us")?;
        let fan = percent.map_or(Fan::Auto, |p| Fan::Fixed(p.clamp(range.min, range.max)));
        let fans = Some(vec![fan; range.count as usize]);
        gpu.write(&Settings { fans, ..Default::default() }).map_err(|e| e.to_string())
    }

    fn set_boost(&mut self, b: Boost) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if self.sim(|s| s.settings.boost = Some(b)) {
            return Ok(());
        }
        let hp = self.lab.hp.as_ref().ok_or("laptop GPU power: not available")?;
        let r = hp.set_boost(b).and_then(|_| hp.boost());
        self.notes.boost = hp.boost().ok();
        match r? == b {
            true => Ok(()),
            false => Err("The laptop did not take the GPU power".into()),
        }
    }

    /// Some HP laptops hold the GPU at a quarter of its watts in their normal mode.
    /// Their performance mode ends that. It stays on until `end_full_watts`.
    pub fn wake_watts(&mut self) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if self.sim(|s| s.limit_mw = s.limit_mw.map(|l| (l.1, l.1))) {
            return Ok(());
        }
        let hp = self.lab.hp.as_ref().ok_or("Only HP laptops can do that")?;
        if !hp.boost()?[0] {
            // Then it is off on purpose, and the Lab page has a switch for it.
            return Ok(());
        }
        // Also true after an error, because a part of it may be on.
        self.full_watts = true;
        hp.full_watts()
    }

    pub fn has_full_watts(&self) -> bool {
        self.full_watts
    }

    /// Back to the normal mode of the laptop. True if there was something to end.
    pub fn end_full_watts(&mut self) -> bool {
        let was = std::mem::take(&mut self.full_watts);
        if let (true, Some(hp)) = (was, &self.lab.hp) {
            let _ = hp.normal_mode();
        }
        was
    }

    fn set_cpu_mv(&mut self, mv: i32) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if self.sim(|s| s.settings.cpu_mv = Some(mv)) {
            return Ok(());
        }
        let cpu = self.lab.cpu.as_ref().ok_or("processor voltage: not available")?;
        let r = cpu.set(mv);
        self.notes.cpu_mv = match &r {
            // The processor rounds a bit. What counts is what you asked for.
            Ok(()) => Some(mv),
            Err(_) => cpu.read().ok(),
        };
        r
    }

    /// Changes the file of the pretend GPU, if there is one.
    #[cfg(debug_assertions)]
    fn sim(&self, f: impl FnOnce(&mut SimState)) -> bool {
        let Source::Sim(path) = &self.source else { return false };
        if let Some(mut s) = SimState::load(path) {
            f(&mut s);
            s.save(path);
        }
        true
    }

    /// Finds out which controls the driver only pretends to have. Needs admin rights.
    pub fn test_writes(&mut self) {
        let Some(gpu) = &mut self.gpu else { return };
        // A driver that is busy or gone tells us nothing, so only a clear no counts.
        for (control, result) in gpu.write_test().unwrap_or_default() {
            if let Err(GpuError::Refused(why)) = result {
                self.block(control, &format!("the driver refuses changes ({why})"));
            }
        }
    }

    /// After a failed change: turns off the controls that did not move.
    pub fn block_stuck(&mut self, change: &Settings) -> Vec<Control> {
        let Ok(now) = self.read() else { return vec![] };
        let stuck = change.changes_from(&now);
        let list: Vec<Control> = Control::ALL.into_iter().filter(|c| stuck.has(*c)).collect();
        for c in &list {
            self.block(*c, "the driver takes the value but nothing changes");
        }
        list
    }

    /// A session before this one left turbo off, so what we read is not the normal value.
    pub fn set_normal_turbo(&mut self, normal: Turbo) {
        self.normal_turbo = Some(normal);
    }

    pub fn link(&self) -> Link {
        self.gpu.as_ref().map(|g| g.link()).unwrap_or_default()
    }

    pub fn stats(&self) -> Stats {
        self.gpu.as_ref().map(|g| g.stats()).unwrap_or_default()
    }

    pub fn cap(&self) -> Cap {
        self.notes.cap
    }

    pub fn notes(&self) -> Notes {
        self.notes
    }

    /// Tells this side what the other process has set.
    pub fn note(&mut self, n: Notes) {
        self.notes = n;
        if let Some(g) = &mut self.gpu {
            g.note(&n);
        }
    }

    /// Moves the real clock limit for `Cap::Heat`.
    pub fn limit_clock(&mut self, mhz: Option<u32>) -> Result<(), GpuError> {
        self.gpu.as_mut().map_or_else(|| Err(Self::lost()), |g| g.limit_clock(mhz))
    }

    fn active_plan(&self) -> Option<String> {
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source {
            return SimState::load(path)?.settings.plan;
        }
        power_plan::active()
    }

    fn turbo(&self) -> Option<Turbo> {
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source {
            let s = SimState::load(path)?;
            return s.settings.turbo.or_else(|| s.controls.turbo.yes().cloned());
        }
        power_plan::turbo()
    }

    fn set_turbo(&self, t: &Turbo) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source {
            let mut s = SimState::load(path).ok_or("no pretend GPU")?;
            if s.refuses.contains(&Control::Turbo) {
                return Err("processor turbo: not supported".into());
            }
            s.settings.turbo.get_or_insert_default().extend(t.clone());
            s.save(path);
            return Ok(());
        }
        power_plan::set_turbo(t)?;
        match self.turbo().is_some_and(|now| same_turbo(t, &now)) {
            true => Ok(()),
            false => Err("The processor turbo did not change".into()),
        }
    }

    pub fn set_plan(&self, id: &str) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source {
            let mut s = SimState::load(path).ok_or("no pretend GPU")?;
            s.settings.plan = Some(id.into());
            s.save(path);
            return Ok(());
        }
        power_plan::set_active(id)
    }

    /// Everything that is active right now, power plan included.
    pub fn read(&self) -> Result<Settings, GpuError> {
        if self.is_lost() {
            return Err(Self::lost());
        }
        let mut s = match &self.gpu {
            Some(g) => g.read()?,
            None => Settings::default(),
        };
        s.plan = self.active_plan();
        s.turbo = self.turbo();
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source
            && let Some(sim) = SimState::load(path)
        {
            s.boost = sim.settings.boost;
            s.cpu_mv = sim.settings.cpu_mv;
            return Ok(s);
        }
        // Asking the BIOS every second would cost speed, so these come from our notes.
        let c = &self.lab;
        s.boost = c.boost.yes().map(|normal| self.notes.boost.unwrap_or(*normal));
        s.cpu_mv = c.cpu_volt.yes().map(|_| self.notes.cpu_mv.unwrap_or(0));
        Ok(s)
    }

    /// Writes the values and makes sure they are on.
    pub fn apply(&mut self, s: &Settings) -> Result<(), GpuError> {
        // Do all parts even if one fails. When we put things back, every bit counts.
        let plan = match &s.plan {
            Some(id) => self.set_plan(id).map_err(GpuError::Refused),
            None => Ok(()),
        };
        let turbo = match &s.turbo {
            Some(t) => self.set_turbo(t).map_err(GpuError::Refused),
            None => Ok(()),
        };
        let lab = [s.boost.map(|b| self.set_boost(b)), s.cpu_mv.map(|mv| self.set_cpu_mv(mv))];
        let lab: Result<(), String> = lab.into_iter().flatten().collect();
        let gpu = match &mut self.gpu {
            _ if !s.touches_gpu() => Ok(()),
            Some(g) => {
                let r = g.apply_checked(s);
                let n = g.notes();
                self.notes = Notes { boost: self.notes.boost, cpu_mv: self.notes.cpu_mv, ..n };
                r
            }
            None => Err(Self::lost()),
        };
        gpu.and(plan).and(turbo).and(lab.map_err(GpuError::Refused))
    }
}
