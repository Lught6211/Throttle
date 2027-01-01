//! Processor numbers from /proc and /sys.

use super::read;
use crate::shared::CpuStats;
use std::path::PathBuf;

/// Busy time and total time of one line in /proc/stat.
type Times = (u64, u64);

pub struct Cpu {
    name: String,
    graphics: Option<String>,
    last: Vec<Times>,
    sensor: Option<PathBuf>,
}

/// First entry is everything together, then one per thread.
fn times(stat: &str) -> Vec<Times> {
    stat.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            let n: Vec<u64> = l.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
            // Entries 3 and 4 are "idle" and "waiting for the disk".
            let idle = n.get(3).unwrap_or(&0) + n.get(4).unwrap_or(&0);
            let total: u64 = n.iter().take(8).sum();
            (total - idle, total)
        })
        .collect()
}

fn load(old: Times, new: Times) -> f32 {
    let total = new.1.saturating_sub(old.1);
    if total == 0 {
        return 0.0;
    }
    (new.0.saturating_sub(old.0) as f32 / total as f32 * 100.0).min(100.0)
}

fn info(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| v.trim().to_owned())
    })
}

/// The temperature file of the processor, if there is one.
fn find_sensor() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/hwmon").ok()?.flatten().map(|d| d.path()).find_map(|dir| {
        let name = read(dir.join("name"))?;
        ["coretemp", "k10temp", "zenpower"]
            .contains(&name.as_str())
            .then(|| dir.join("temp1_input"))
    })
}

/// The maker of the graphics chip that is not from NVIDIA. Linux has no name for it here.
fn built_in() -> Option<String> {
    std::fs::read_dir("/sys/class/drm").ok()?.flatten().find_map(|d| {
        match read(d.path().join("device/vendor"))?.as_str() {
            "0x8086" => Some("Intel graphics".into()),
            "0x1002" => Some("AMD graphics".into()),
            _ => None,
        }
    })
}

impl Cpu {
    pub fn open() -> Self {
        let text = read("/proc/cpuinfo").unwrap_or_default();
        Self {
            name: info(&text, "model name").unwrap_or_else(|| "Processor".into()),
            graphics: built_in(),
            last: times(&read("/proc/stat").unwrap_or_default()),
            sensor: find_sensor(),
        }
    }

    pub fn hottest_zone(&mut self) -> Option<u32> {
        self.sensor.as_ref().and_then(|p| read(p)?.parse::<u32>().ok()).map(|milli| milli / 1000)
    }

    pub fn stats(&mut self) -> CpuStats {
        let new = times(&read("/proc/stat").unwrap_or_default());
        let loads: Vec<f32> = self.last.iter().zip(&new).map(|(a, b)| load(*a, *b)).collect();
        self.last = new;
        let speeds: Vec<f32> = read("/proc/cpuinfo")
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("cpu MHz"))
            .filter_map(|l| l.split_once(':')?.1.trim().parse().ok())
            .collect();
        let mem = read("/proc/meminfo").unwrap_or_default();
        let kb = |key| {
            info(&mem, key).and_then(|v| v.trim_end_matches(" kB").parse::<u64>().ok()).unwrap_or(0)
                * 1024
        };
        let total = kb("MemTotal");
        CpuStats {
            name: self.name.clone(),
            graphics: self.graphics.clone(),
            load_pct: loads.first().copied(),
            threads: loads.into_iter().skip(1).collect(),
            // The fastest thread says more than the average.
            mhz: speeds.into_iter().reduce(f32::max).map(|m| m as u32),
            temp_c: self.hottest_zone(),
            ram_used: total.saturating_sub(kb("MemAvailable")),
            ram_total: total,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_is_the_busy_part_of_the_time() {
        let a = times("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 100 0 100 800 0 0 0 0 0 0\nintr 5");
        let b = times("cpu  150 0 150 900 0 0 0 0 0 0\ncpu0 150 0 150 900 0 0 0 0 0 0\nintr 5");
        assert_eq!(a.len(), 2);
        assert_eq!(load(a[0], b[0]), 50.0);
        assert_eq!(load(a[0], a[0]), 0.0);
    }

    #[test]
    fn this_pc_has_numbers() {
        let s = Cpu::open().stats();
        assert!(!s.threads.is_empty() && s.ram_total > s.ram_used);
    }
}
