//! A pretend GPU that lives in a small file. Only in debug builds, for tests and `--demo`.
//! Two processes can share the file, so tests can crash one and look at what the other did.

use super::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimState {
    pub settings: Settings,
    /// The clock limit that is really on. Moves by itself with `Cap::Heat`.
    pub real_cap: Option<u32>,
    /// Core and memory offsets up to here are fine. Above it the GPU test fails.
    pub stable: (i32, i32),
    /// Above the first number plus this, the driver crashes instead.
    pub crash_after: i32,
    pub controls: Controls,
    pub temp_c: u32,
    /// Act like the driver is resetting.
    pub lost: bool,
    /// Say yes to writes but do nothing.
    pub ignore_writes: bool,
    /// Show a range for these but refuse every change, like some laptops do.
    pub refuses: Vec<Control>,
    /// The laptop is hot. This top speed gives the best score then.
    #[serde(default)]
    pub hot_best: Option<u32>,
    /// With less voltage than this the pretend chip makes mistakes.
    #[serde(default)]
    pub needs_mv: u32,
    /// The laptop allows this many milliwatts, and this many are normal.
    #[serde(default)]
    pub limit_mw: Option<(u32, u32)>,
    /// How many times something was written.
    pub writes: u32,
}

impl Default for SimState {
    fn default() -> Self {
        let controls = Controls {
            power: Support::Yes(PowerRange {
                min_mw: 100_000,
                max_mw: 240_000,
                default_mw: 200_000,
            }),
            core: Support::Yes(OffsetRange { min: -500, max: 500 }),
            mem: Support::Yes(OffsetRange { min: -1000, max: 2000 }),
            fan: Support::Yes(FanRange { min: 30, max: 100, count: 2 }),
            cap: Support::Yes(CapRange { min: 210, max: 3105 }),
            turbo: Support::Yes([("plan".to_owned(), 2), ("plan/mhz".to_owned(), 0)].into()),
            volt: Support::Yes(VoltRange { min: 600, max: 1100 }),
            boost: Support::Yes([false, false]),
            cpu_volt: Support::Yes(()),
        };
        Self {
            settings: Settings {
                plan: Some(crate::os::power_plan::BALANCED.into()),
                ..controls.defaults()
            },
            controls,
            real_cap: None,
            stable: (165, 900),
            crash_after: 60,
            temp_c: 48,
            lost: false,
            ignore_writes: false,
            refuses: vec![],
            hot_best: None,
            limit_mw: None,
            needs_mv: 790,
            writes: 0,
        }
    }
}

impl SimState {
    /// What the GPU test would say with the offsets that are on now.
    pub fn outcome(&self) -> crate::tune::logic::Outcome {
        use crate::tune::logic::Outcome;
        let core = self.settings.core_mhz.unwrap_or(0);
        let mem = self.settings.mem_mhz.unwrap_or(0);
        let low = match self.settings.volt {
            Some(Volt::At { mv, .. }) => mv < self.needs_mv,
            _ => false,
        };
        if core > self.stable.0 + self.crash_after {
            Outcome::Crashed
        } else if low || core > self.stable.0 || mem > self.stable.1 {
            Outcome::Wrong
        } else {
            let top = self.real_cap.unwrap_or(2835);
            let lost = self.hot_best.map_or(0.0, |best| top.abs_diff(best) as f64 / 2.0);
            Outcome::Good { core: 2000.0 + core as f64 - lost, mem: 8000.0 + mem as f64 }
        }
    }

    pub fn load(path: &Path) -> Option<Self> {
        // The other process may be swapping the file right now.
        for _ in 0..50 {
            if let Ok(text) = std::fs::read(path)
                && let Ok(s) = serde_json::from_slice(&text)
            {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    pub fn save(&self, path: &Path) {
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec(self).unwrap()).unwrap();
        for _ in 0..50 {
            if std::fs::rename(&temp, path).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("could not save the pretend GPU");
    }
}

pub struct SimGpu {
    path: PathBuf,
    notes: Notes,
}

impl SimGpu {
    pub fn open(path: &Path) -> Result<Self, GpuError> {
        let gpu = Self { path: path.into(), notes: Notes::default() };
        gpu.state().map(|_| gpu)
    }

    fn state(&self) -> Result<SimState, GpuError> {
        match SimState::load(&self.path) {
            Some(s) if !s.lost => Ok(s),
            _ => Err(GpuError::Lost("the pretend driver is resetting".into())),
        }
    }
}

impl Gpu for SimGpu {
    fn info(&self) -> GpuInfo {
        GpuInfo {
            name: "Pretend GPU".into(),
            uuid: "sim".into(),
            driver: "595.59".into(),
            ..Default::default()
        }
    }

    fn controls(&self) -> Controls {
        self.state().map_or_else(|e| Controls::none(&e.to_string()), |s| s.controls)
    }

    fn read(&self) -> Result<Settings, GpuError> {
        let s = self.state()?;
        // Like the real driver: the file knows the cap, but it does not tell.
        let cap = s.controls.cap.yes().map(|_| self.notes.cap);
        Ok(Settings { cap, ..s.settings.gpu_part() })
    }

    fn write(&mut self, s: &Settings) -> Result<(), GpuError> {
        let mut state = self.state()?;
        state.writes += 1;
        if !state.ignore_writes {
            let mut new = s.gpu_part();
            state.refuses.iter().for_each(|c| new.remove(*c));
            if let Some(cap) = new.cap {
                self.notes.cap = cap;
                state.real_cap = match cap {
                    Cap::Mhz(v) => Some(v),
                    _ => None,
                };
            }
            new.fill_from(&state.settings);
            state.settings = new;
        }
        state.save(&self.path);
        match state.refuses.iter().find(|c| s.has(**c)) {
            Some(c) => Err(GpuError::Refused(format!("{}: not supported", c.name()))),
            None => Ok(()),
        }
    }

    fn note(&mut self, n: &Notes) {
        self.notes = *n;
    }

    fn notes(&self) -> Notes {
        self.notes
    }

    fn limit_clock(&mut self, mhz: Option<u32>) -> Result<(), GpuError> {
        let mut state = self.state()?;
        state.real_cap = mhz;
        state.save(&self.path);
        Ok(())
    }

    fn link(&self) -> Link {
        Link { lanes: Some((8, 8)), generation: Some((4, 4)), window: Some(8 << 30) }
    }

    fn stats(&self) -> Stats {
        let Ok(s) = self.state() else { return Stats::default() };
        // Numbers that move a bit, so the graph has something to show.
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| (d.as_millis() % 1_000_000) as f64 / 1000.0);
        let wave = (secs / 9.0).sin() + (secs / 3.1).sin() * 0.35;
        let busy = wave > -0.2;
        let fan = s.settings.fans.as_ref().and_then(|f| f.first());
        Stats {
            brake: Some(match (busy, wave > 0.9) {
                _ if s.hot_best.is_some() => Brake::Heat,
                (true, _) if s.limit_mw.is_some_and(|l| l.0 < l.1) => Brake::Power,
                (false, _) => Brake::Idle,
                (true, true) => Brake::Power,
                (true, false) => Brake::Free,
            }),
            limit_mw: s.limit_mw,
            temp_c: Some((s.temp_c as f64 + wave * 9.0) as u32),
            power_mw: Some((48_000.0 + wave * 26_000.0) as u32),
            core_mhz: Some(if s.hot_best.is_some() {
                2835
            } else {
                (1700.0 + wave * 500.0) as u32 + s.settings.core_mhz.unwrap_or(0).max(0) as u32
            }),
            mem_mhz: Some(8001),
            core_mv: Some(match s.settings.volt {
                Some(Volt::At { mv, .. }) => mv,
                _ => (820.0 + wave * 60.0) as u32,
            }),
            load_pct: Some((50.0 + wave * 36.0) as u32),
            fan_pct: fan.map(|f| match f {
                Fan::Fixed(p) => *p,
                Fan::Auto => 34,
            }),
            vram_used: Some(1_750_000_000),
            vram_total: Some(6_442_450_944),
        }
    }
}
