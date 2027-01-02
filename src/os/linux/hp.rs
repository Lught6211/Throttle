//! Fans of HP gaming laptops, through the HP driver of the Linux kernel.
//! The kernel couples the GPU power to its own power profiles, so we leave that alone.

use super::read;
use crate::gpu::Boost;
use std::path::PathBuf;

/// Values of `pwm1_enable`, like for every fan driver in the kernel.
const FULL: &str = "0";
const MANUAL: &str = "1";
const AUTO: &str = "2";

pub fn is_hp() -> bool {
    read("/sys/class/dmi/id/sys_vendor").is_some_and(|v| v == "HP" || v.contains("Hewlett"))
}

pub struct Hp {
    switch: PathBuf,
}

impl Hp {
    pub fn open() -> Result<Self, String> {
        if !is_hp() {
            return Err("this is not an HP laptop".into());
        }
        std::fs::read_dir("/sys/devices/platform/hp-wmi/hwmon")
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join("pwm1_enable"))
            .find(|p| p.exists())
            .map(|switch| Self { switch })
            .ok_or_else(|| "your kernel does not offer it for this HP".into())
    }

    /// The kernel uses 0 to 255 instead of real steps, so we just say 100.
    pub fn top_level(&self) -> Option<u8> {
        self.switch.with_file_name("pwm1").exists().then_some(100)
    }

    fn set_mode(&self, mode: &str) -> Result<(), String> {
        std::fs::write(&self.switch, mode).map_err(|e| e.to_string())
    }

    pub fn full_speed(&self) -> Result<(), String> {
        self.set_mode(FULL)
    }

    pub fn set_level(&self, level: u8) -> Result<(), String> {
        self.set_mode(MANUAL)?;
        let value = u32::from(level.min(100)) * 255 / 100;
        for fan in ["pwm1", "pwm2"] {
            let file = self.switch.with_file_name(fan);
            if file.exists() {
                std::fs::write(file, value.to_string()).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub fn automatic(&self) -> Result<(), String> {
        self.set_mode(AUTO)
    }

    /// The kernel looks after that by itself.
    pub fn normal_mode(&self) -> Result<(), String> {
        self.automatic()
    }

    /// The power profile of the system does this on Linux.
    pub fn full_watts(&self) -> Result<(), String> {
        self.boost().map(|_| ())
    }

    pub fn temperature(&self) -> Option<u32> {
        None
    }

    /// Both fans in steps of 100 turns per minute.
    pub fn fan_levels(&self) -> Option<[u8; 2]> {
        let fan = |n: u8| {
            let turns: u32 =
                read(self.switch.with_file_name(format!("fan{n}_input")))?.parse().ok()?;
            Some((turns / 100).min(255) as u8)
        };
        Some([fan(1)?, fan(2)?])
    }

    pub fn boost(&self) -> Result<Boost, String> {
        Err("on Linux the power profile of the system decides that".into())
    }

    pub fn set_boost(&self, _: Boost) -> Result<(), String> {
        self.boost().map(|_| ())
    }
}
