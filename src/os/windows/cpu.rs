//! Processor numbers, from the same Windows counters Task Manager uses.

use super::{from_wide, wide};
use crate::shared::CpuStats;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::{PCWSTR, w};

const KEY: PCWSTR = w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");

pub struct Cpu {
    name: String,
    graphics: Option<String>,
    base_mhz: Option<u32>,
    counters: Option<Counters>,
}

struct Counters {
    query: PDH_HQUERY,
    threads: PDH_HCOUNTER,
    /// Speed in percent of the base clock. Goes over 100 with turbo.
    speed: PDH_HCOUNTER,
    /// Temperature sensors of the mainboard, in Kelvin.
    zones: PDH_HCOUNTER,
}

// The handles are only used from the thread that owns `Cpu`.
unsafe impl Send for Counters {}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Counters {
    fn open() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let none = PDH_HCOUNTER::default();
            let mut c = Self { query, threads: none, speed: none, zones: none };
            let add = |path: &str, counter: &mut PDH_HCOUNTER| {
                let path = wide(path);
                PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, counter) == 0
            };
            if !add(r"\Processor Information(*)\% Processor Time", &mut c.threads) {
                return None;
            }
            add(r"\Processor Information(_Total)\% Processor Performance", &mut c.speed);
            add(r"\Thermal Zone Information(*)\Temperature", &mut c.zones);
            PdhCollectQueryData(query);
            Some(c)
        }
    }

    /// All values of a counter that has several of them.
    fn all(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
        let (mut bytes, mut count) = (0u32, 0u32);
        unsafe {
            let r =
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
            if r != PDH_MORE_DATA {
                return vec![];
            }
            let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut items =
                vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item)];
            let r = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(items.as_mut_ptr()),
            );
            if r != 0 {
                return vec![];
            }
            let good = items.iter().take(count as usize).filter(|i| i.FmtValue.CStatus <= 1);
            let value = |i: &PDH_FMT_COUNTERVALUE_ITEM_W| i.FmtValue.Anonymous.doubleValue;
            good.map(|i| (i.szName.to_string().unwrap_or_default(), value(i))).collect()
        }
    }

    /// Load of each thread and of everything together.
    fn load(&self) -> (Vec<f32>, Option<f32>) {
        let mut threads = vec![];
        let mut all = None;
        for (name, value) in Self::all(self.threads) {
            let value = (value as f32).clamp(0.0, 100.0);
            // Names look like "0,3". The sums are "_Total" and "0,_Total".
            if name == "_Total" {
                all = Some(value);
            } else if let Some((group, n)) = name.split_once(',')
                && let (Ok(group), Ok(n)) = (group.parse::<u32>(), n.parse::<u32>())
            {
                threads.push(((group, n), value));
            }
        }
        threads.sort_by_key(|t| t.0);
        (threads.into_iter().map(|t| t.1).collect(), all)
    }

    fn speed_pct(&self) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        let r = unsafe { PdhGetFormattedCounterValue(self.speed, PDH_FMT_DOUBLE, None, &mut v) };
        (r == 0 && v.CStatus <= 1).then_some(unsafe { v.Anonymous.doubleValue })
    }
}

impl Cpu {
    pub fn open() -> Self {
        let mut buf = [0u16; 128];
        let mut size = size_of_val(&buf) as u32;
        let mut mhz = 0u32;
        let mut four = 4u32;
        unsafe {
            let _ = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                KEY,
                w!("ProcessorNameString"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            );
            if RegGetValueW(
                HKEY_LOCAL_MACHINE,
                KEY,
                w!("~MHz"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut mhz).cast()),
                Some(&mut four),
            ) != ERROR_SUCCESS
            {
                mhz = 0;
            }
        }
        Self {
            name: from_wide(&buf).trim().to_owned(),
            graphics: super::vram::built_in(),
            base_mhz: (mhz > 0).then_some(mhz),
            counters: Counters::open(),
        }
    }

    /// The hottest sensor of the mainboard. On most laptops that is the processor.
    pub fn hottest_zone(&mut self) -> Option<u32> {
        let c = self.counters.as_ref()?;
        unsafe { PdhCollectQueryData(c.query) };
        let zones = Counters::all(c.zones).into_iter().map(|(_, kelvin)| kelvin - 273.15);
        zones.filter(|t| (15.0..=115.0).contains(t)).map(|t| t.round() as u32).max()
    }

    pub fn stats(&mut self) -> CpuStats {
        let (name, graphics) = (self.name.clone(), self.graphics.clone());
        let mut s = CpuStats { name, graphics, ..Default::default() };
        if let Some(c) = &self.counters
            && unsafe { PdhCollectQueryData(c.query) } == 0
        {
            (s.threads, s.load_pct) = c.load();
            if let (Some(base), Some(pct)) = (self.base_mhz, c.speed_pct()) {
                s.mhz = Some((base as f64 * pct / 100.0) as u32).filter(|m| *m > 0);
            }
        }
        let mut m =
            MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            s.ram_total = m.ullTotalPhys;
            s.ram_used = m.ullTotalPhys.saturating_sub(m.ullAvailPhys);
        }
        s
    }
}
