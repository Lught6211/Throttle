//! The real GPU, through NVML. This is the official NVIDIA library that ships with the driver.

use super::curve::Curve;
use super::*;
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState, TemperatureSensor};
use nvml_wrapper::enums::device::{FanControlPolicy, GpuLockedClocksSetting, UsedGpuMemory};
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::{Device, Nvml};

pub struct NvmlGpu {
    nvml: Nvml,
    info: GpuInfo,
    controls: Controls,
    notes: Notes,
    /// Only there if this driver lets us at the voltage.
    curve: Option<Curve>,
}

/// Turns an NVML error into words a normal person can read.
fn explain(e: &NvmlError) -> String {
    match e {
        NvmlError::NotSupported => "this GPU or driver does not support it".into(),
        NvmlError::NoPermission => "needs administrator rights".into(),
        NvmlError::FailedToLoadSymbol(_) | NvmlError::FunctionNotFound => {
            "this driver is too old for it".into()
        }
        NvmlError::GpuLost => "the GPU is not answering".into(),
        NvmlError::DriverNotLoaded => "the NVIDIA driver is not running".into(),
        NvmlError::LibloadingError(_) | NvmlError::LibraryNotFound => {
            "the NVIDIA driver is not installed".into()
        }
        other => other.to_string(),
    }
}

fn convert(e: NvmlError) -> GpuError {
    match e {
        NvmlError::NotSupported
        | NvmlError::NoPermission
        | NvmlError::InvalidArg
        | NvmlError::FunctionNotFound
        | NvmlError::FailedToLoadSymbol(_)
        | NvmlError::UnexpectedVariant(_)
        | NvmlError::InsufficientPower => GpuError::Refused(explain(&e)),
        _ => GpuError::Lost(explain(&e)),
    }
}

/// A control that just is not there gives None. A sick driver gives an error.
fn optional<T>(r: Result<T, NvmlError>) -> Result<Option<T>, GpuError> {
    match r.map_err(convert) {
        Ok(v) => Ok(Some(v)),
        Err(GpuError::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn load() -> Result<Nvml, NvmlError> {
    let path = crate::os::nvml_library();
    Nvml::builder().lib_path(path.as_os_str()).init()
}

/// All NVIDIA GPUs in this PC.
pub fn list() -> Result<Vec<GpuInfo>, GpuError> {
    let nvml = load().map_err(convert)?;
    let count = nvml.device_count().map_err(convert)?;
    (0..count)
        .map(|i| {
            let d = nvml.device_by_index(i).map_err(convert)?;
            read_info(&nvml, &d).map_err(convert)
        })
        .collect()
}

/// VRAM of each program. Only Linux drivers know this.
pub fn memory_users(uuid: &str) -> Result<Vec<(u32, u64)>, String> {
    let run = || -> Result<Vec<(u32, u64)>, NvmlError> {
        let nvml = load()?;
        let d = nvml.device_by_uuid(uuid)?;
        let mut found = std::collections::HashMap::new();
        for p in d.running_graphics_processes()?.into_iter().chain(d.running_compute_processes()?) {
            if let UsedGpuMemory::Used(bytes) = p.used_gpu_memory {
                // A program can be in both lists with the same number.
                let old = found.entry(p.pid).or_insert(0);
                *old = bytes.max(*old);
            }
        }
        Ok(found.into_iter().collect())
    };
    run().map_err(|e| explain(&e))
}

fn read_info(nvml: &Nvml, d: &Device) -> Result<GpuInfo, NvmlError> {
    let pci = d.pci_info().ok();
    Ok(GpuInfo {
        name: d.name()?,
        uuid: d.uuid()?,
        driver: nvml.sys_driver_version()?,
        pci_id: pci.as_ref().map_or(0, |p| p.pci_device_id),
        pci_bus: pci.as_ref().map_or(0, |p| p.bus),
        pci_sub_id: pci.and_then(|p| p.pci_sub_system_id).unwrap_or(0),
        cores: d.num_cores().ok(),
    })
}

/// Reads one control. "Not supported" is an answer. A sick driver is an error,
/// or a driver reset would look like a GPU that can do nothing.
fn control<T>(r: Result<Support<T>, NvmlError>) -> Result<Support<T>, GpuError> {
    match r.map_err(convert) {
        Err(GpuError::Refused(why)) => Ok(Support::No(why)),
        other => other,
    }
}

fn read_controls(d: &Device) -> Result<Controls, GpuError> {
    let no_room = || "the driver gives no room to move".to_string();
    let power = || {
        let c = d.power_management_limit_constraints()?;
        let now = d.power_management_limit()?;
        if c.min_limit >= c.max_limit {
            return Ok(Support::No(no_room()));
        }
        Ok(Support::Yes(PowerRange {
            min_mw: c.min_limit,
            max_mw: c.max_limit,
            default_mw: d.power_management_limit_default().unwrap_or(now),
        }))
    };
    let offset = |clock| {
        let o = d.clock_offset(clock, PerformanceState::Zero)?;
        if o.min_clock_offset_mhz >= o.max_clock_offset_mhz {
            return Ok(Support::No(no_room()));
        }
        Ok(Support::Yes(OffsetRange { min: o.min_clock_offset_mhz, max: o.max_clock_offset_mhz }))
    };
    let fan = || {
        let count = d.num_fans()?;
        if count == 0 {
            return Ok(Support::No("no fan that the driver controls".into()));
        }
        let (min, max) = d.min_max_fan_speed()?;
        if min >= max {
            return Ok(Support::No(no_room()));
        }
        // No way to know the old mode means no way to put it back.
        d.fan_control_policy(0)?;
        Ok(Support::Yes(FanRange { min, max, count }))
    };
    let cap = || {
        // The range the driver gives for the fastest state.
        let (min, max) = d.min_max_clock_of_pstate(Clock::Graphics, PerformanceState::Zero)?;
        if min >= max {
            return Ok(Support::No(no_room()));
        }
        Ok(Support::Yes(CapRange { min, max }))
    };
    Ok(Controls {
        cap: control(cap())?,
        power: control(power())?,
        core: control(offset(Clock::Graphics))?,
        mem: control(offset(Clock::Memory))?,
        fan: control(fan())?,
        // The rig and the voltage curve fill in the rest.
        ..Controls::none("")
    })
}

/// The driver can name several reasons. We show the one that matters most.
fn brake(r: ThrottleReasons) -> Brake {
    use ThrottleReasons as R;
    if r.intersects(R::SW_THERMAL_SLOWDOWN | R::HW_THERMAL_SLOWDOWN) {
        Brake::Heat
    } else if r.intersects(R::SW_POWER_CAP | R::HW_POWER_BRAKE_SLOWDOWN | R::HW_SLOWDOWN) {
        Brake::Power
    } else if r.contains(R::GPU_IDLE) {
        Brake::Idle
    } else {
        Brake::Free
    }
}

impl NvmlGpu {
    /// Opens a GPU by its id.
    pub fn open(uuid: &str) -> Result<Self, GpuError> {
        let nvml = load().map_err(convert)?;
        let (info, mut controls) = {
            let d = nvml.device_by_uuid(uuid).map_err(convert)?;
            (read_info(&nvml, &d).map_err(convert)?, read_controls(&d)?)
        };
        let curve = Curve::open(info.pci_bus);
        controls.volt = match &curve {
            _ if controls.core.yes().is_none() => {
                Support::No("it needs the core clock offset".into())
            }
            Ok(c) => Support::Yes(c.range()),
            Err(e) => Support::No(e.clone()),
        };
        Ok(Self { nvml, info, controls, notes: Notes::default(), curve: curve.ok() })
    }

    /// The undervolt that is on. The driver restarting or another tool can remove it.
    fn volt(&self) -> Volt {
        match &self.curve {
            Some(c) if self.notes.volt != Volt::Off && c.is_bent().unwrap_or(false) => {
                self.notes.volt
            }
            _ => Volt::Off,
        }
    }

    /// Writes the voltage curve. Has to come last, because clock offsets wipe it.
    fn write_curve(&mut self, want: Volt) -> Result<(), GpuError> {
        let no = |e: String| GpuError::Refused(format!("GPU voltage: {e}"));
        let c = self.curve.as_ref().ok_or_else(|| no("not available".into()))?;
        if self.notes.volt == Volt::Off && want != Volt::Off && c.is_bent().map_err(no)? {
            return Err(no(
                "another tool has set its own voltage curve. Reset it there first".into()
            ));
        }
        // Nothing to undo. So without an undervolt we never write to the curve at all.
        if want != Volt::Off || c.is_bent().map_err(no)? {
            c.set(want, self.notes.core_mhz).map_err(no)?;
        }
        self.notes.volt = want;
        Ok(())
    }

    fn device(&self) -> Result<Device<'_>, GpuError> {
        self.nvml.device_by_uuid(self.info.uuid.as_str()).map_err(convert)
    }
}

impl Gpu for NvmlGpu {
    fn info(&self) -> GpuInfo {
        self.info.clone()
    }

    fn controls(&self) -> Controls {
        self.controls.clone()
    }

    fn read(&self) -> Result<Settings, GpuError> {
        let d = self.device()?;
        let mut s = Settings::default();
        if self.controls.power.yes().is_some() {
            s.power_mw = optional(d.power_management_limit())?;
        }
        if self.controls.core.yes().is_some() {
            s.core_mhz = optional(d.clock_offset(Clock::Graphics, PerformanceState::Zero))?
                .map(|o| o.clock_offset_mhz);
        }
        if self.controls.volt.yes().is_some() {
            let volt = self.volt();
            s.volt = Some(volt);
            // The driver can not give a good answer while the curve is bent.
            if volt != Volt::Off {
                s.core_mhz = Some(self.notes.core_mhz);
            }
        }
        if self.controls.mem.yes().is_some() {
            s.mem_mhz = optional(d.clock_offset(Clock::Memory, PerformanceState::Zero))?
                .map(|o| o.clock_offset_mhz);
        }
        if let Some(r) = self.controls.fan.yes() {
            let fans: Result<Vec<Fan>, GpuError> = (0..r.count)
                .map(|i| {
                    Ok(match optional(d.fan_control_policy(i))? {
                        Some(FanControlPolicy::Manual) => {
                            Fan::Fixed(d.fan_speed(i).map_err(convert)?.clamp(r.min, r.max))
                        }
                        _ => Fan::Auto,
                    })
                })
                .collect();
            s.fans = Some(fans?);
        }
        if self.controls.cap.yes().is_some() {
            s.cap = Some(self.notes.cap);
        }
        Ok(s)
    }

    fn note(&mut self, n: &Notes) {
        self.notes = *n;
    }

    fn notes(&self) -> Notes {
        self.notes
    }

    fn limit_clock(&mut self, mhz: Option<u32>) -> Result<(), GpuError> {
        let Some(range) = self.controls.cap.yes().copied() else {
            return Err(GpuError::Refused("Clock limit: not available".into()));
        };
        let mut d = self.device()?;
        let r = match mhz {
            None => d.reset_gpu_locked_clocks(),
            // The low end stays open, so the GPU can still slow down when it has nothing to do.
            Some(max) => d.set_gpu_locked_clocks(GpuLockedClocksSetting::Numeric {
                min_clock_mhz: range.min,
                max_clock_mhz: max.clamp(range.min, range.max),
            }),
        };
        r.map_err(|e| match convert(e) {
            GpuError::Lost(m) => GpuError::Lost(format!("Clock limit: {m}")),
            GpuError::Refused(m) => GpuError::Refused(format!("Clock limit: {m}")),
        })
    }

    fn write(&mut self, s: &Settings) -> Result<(), GpuError> {
        let mut cap_result = Ok(());
        let volt_before = self.volt();
        let named = |name: &str, r: Result<(), NvmlError>| {
            r.map_err(|e| match convert(e) {
                GpuError::Lost(m) => GpuError::Lost(format!("{name}: {m}")),
                GpuError::Refused(m) => GpuError::Refused(format!("{name}: {m}")),
            })
        };
        if let Some(cap) = s.cap {
            // Heat starts without a limit. The watchdog lowers it when it gets warm.
            let r = self.limit_clock(match cap {
                Cap::Mhz(v) => Some(v),
                Cap::Off | Cap::Heat(_) => None,
            });
            match r {
                Ok(()) => self.notes.cap = cap,
                Err(e) => cap_result = Err(e),
            }
        }
        let mut d = self.device()?;
        let core_now = d
            .clock_offset(Clock::Graphics, PerformanceState::Zero)
            .map_or(0, |o| o.clock_offset_mhz);
        // Do not stop at the first error. When we put old values back,
        // one stubborn control should not block the others.
        let mut results = vec![cap_result];
        if let Some(fans) = &s.fans {
            for (i, fan) in fans.iter().enumerate() {
                let r = match fan {
                    Fan::Auto => d.set_default_fan_speed(i as u32),
                    Fan::Fixed(p) => d.set_fan_speed(i as u32, *p),
                };
                results.push(named("Fan speed", r));
            }
        }
        if let Some(v) = s.core_mhz {
            let r = d.set_clock_offset(Clock::Graphics, PerformanceState::Zero, v);
            results.push(named("Core clock offset", r));
        }
        if let Some(v) = s.mem_mhz {
            let r = d.set_clock_offset(Clock::Memory, PerformanceState::Zero, v);
            results.push(named("Memory clock offset", r));
        }
        if let Some(v) = s.power_mw {
            results.push(named("Power limit", d.set_power_management_limit(v)));
        }
        let volt = s.volt.unwrap_or(volt_before);
        let wiped = volt != Volt::Off && (s.core_mhz.is_some() || s.mem_mhz.is_some());
        if s.volt.is_some() || wiped {
            self.notes.core_mhz = s.core_mhz.unwrap_or(match volt_before {
                // The curve was flat, so the normal offset is the right one.
                Volt::Off => core_now,
                Volt::At { .. } => self.notes.core_mhz,
            });
            results.push(self.write_curve(volt));
        }
        results.into_iter().collect()
    }

    fn link(&self) -> Link {
        let Ok(d) = self.device() else { return Link::default() };
        Link {
            lanes: d.current_pcie_link_width().ok().zip(d.max_pcie_link_width().ok()),
            generation: d.current_pcie_link_gen().ok().zip(d.max_pcie_link_gen().ok()),
            window: d.bar1_memory_info().ok().map(|b| b.total),
        }
    }

    fn stats(&self) -> Stats {
        let Ok(d) = self.device() else { return Stats::default() };
        let mem = d.memory_info().ok();
        Stats {
            brake: d.current_throttle_reasons().ok().map(brake),
            temp_c: d.temperature(TemperatureSensor::Gpu).ok(),
            power_mw: d.power_usage().ok(),
            limit_mw: d.enforced_power_limit().ok().zip(d.power_management_limit_default().ok()),
            core_mhz: d.clock_info(Clock::Graphics).ok(),
            mem_mhz: d.clock_info(Clock::Memory).ok(),
            core_mv: self.curve.as_ref().and_then(|c| c.now_mv()),
            load_pct: d.utilization_rates().ok().map(|u| u.gpu),
            fan_pct: d.fan_speed(0).ok(),
            vram_used: mem.as_ref().map(|m| m.used),
            vram_total: mem.as_ref().map(|m| m.total),
        }
    }
}
