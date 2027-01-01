//! Which programs use VRAM, and how much.
//!
//! On Windows NVML can not say how much each program uses, because Windows owns that memory.
//! So the numbers come from the Windows counters that Task Manager shows too.

use super::process::{Process, may_close};
use super::wide;
use crate::gpu::GpuInfo;
use std::collections::HashMap;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::core::PCWSTR;

pub use crate::shared::VramUser;

/// Windows names a counter like "pid_1234_luid_0x00000000_0x0000C3F2_phys_0".
/// Gives back the program id and the graphics card id.
fn parse_counter(name: &str) -> Option<(u32, u64)> {
    let mut parts = name.strip_prefix("pid_")?.split('_');
    let pid = parts.next()?.parse().ok()?;
    if parts.next()? != "luid" {
        return None;
    }
    let mut hex = || u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok();
    let high = hex()? as u64;
    let low = hex()? as u64;
    Some((pid, high << 32 | low))
}

/// Windows ids of the graphics cards that match this GPU.
/// Two identical cards can not be told apart, then both count.
fn card_ids(gpu: &GpuInfo) -> Vec<u64> {
    let mut found = vec![];
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return found };
        let mut i = 0;
        while let Ok(card) = factory.EnumAdapters1(i) {
            i += 1;
            if let Ok(d) = card.GetDesc1()
                && (d.DeviceId << 16 | d.VendorId) == gpu.pci_id
                && d.SubSysId == gpu.pci_sub_id
            {
                let id = d.AdapterLuid;
                found.push((id.HighPart as u32 as u64) << 32 | id.LowPart as u64);
            }
        }
    }
    found
}

/// Name of the graphics chip that is not from NVIDIA. On most PCs it sits in the processor.
pub fn built_in() -> Option<String> {
    const NVIDIA: u32 = 0x10DE;
    const MICROSOFT: u32 = 0x1414;
    unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        (0..).map_while(|i| factory.EnumAdapters1(i).ok()).find_map(|card| {
            let d = card.GetDesc1().ok()?;
            let real = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0;
            let other = d.VendorId != NVIDIA && d.VendorId != MICROSOFT;
            (real && other).then(|| super::from_wide(&d.Description).trim().to_owned())
        })
    }
}

/// Reads one Windows counter for all programs at once.
fn read_counter(path: &str) -> Result<Vec<(String, u64)>, String> {
    struct Query(PDH_HQUERY);
    impl Drop for Query {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.0) };
        }
    }
    let ok = |r: u32| match r {
        0 => Ok(()),
        e => Err(format!("Windows has no VRAM numbers for us (error {e:#x})")),
    };
    unsafe {
        let mut q = PDH_HQUERY::default();
        ok(PdhOpenQueryW(PCWSTR::null(), 0, &mut q))?;
        let q = Query(q);
        let path = wide(path);
        let mut counter = PDH_HCOUNTER::default();
        ok(PdhAddEnglishCounterW(q.0, PCWSTR(path.as_ptr()), 0, &mut counter))?;
        ok(PdhCollectQueryData(q.0))?;

        // Ask for the size first, then for the data.
        let (mut bytes, mut count) = (0u32, 0u32);
        let r = PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut count, None);
        if r != PDH_MORE_DATA {
            ok(r)?;
            return Ok(vec![]);
        }
        // The names sit behind the items in the same block, so make room for both.
        let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut items =
            vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item)];
        ok(PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut bytes,
            &mut count,
            Some(items.as_mut_ptr()),
        ))?;
        Ok(items[..count as usize]
            .iter()
            .filter(|i| i.FmtValue.CStatus <= 1)
            .filter_map(|i| {
                let name = i.szName.to_string().ok()?;
                Some((name, i.FmtValue.Anonymous.largeValue.max(0) as u64))
            })
            .collect())
    }
}

/// Programs that use VRAM on this GPU, biggest first.
pub fn users(gpu: &GpuInfo) -> Result<Vec<VramUser>, String> {
    let cards = card_ids(gpu);
    let mut per_program: HashMap<u32, u64> = HashMap::new();
    for (name, bytes) in read_counter(r"\GPU Process Memory(*)\Dedicated Usage")? {
        if let Some((pid, card)) = parse_counter(&name)
            && cards.contains(&card)
        {
            *per_program.entry(pid).or_default() += bytes;
        }
    }
    let mut list: Vec<VramUser> = per_program
        .into_iter()
        .filter(|(_, bytes)| *bytes >= 1024 * 1024)
        .map(|(pid, bytes)| {
            let process = Process::open(pid).ok();
            let name = process
                .as_ref()
                .and_then(|p| p.path())
                .and_then(|p| p.rsplit('\\').next().map(str::to_owned));
            let started = process.and_then(|p| p.started());
            VramUser {
                pid,
                bytes,
                closable: started.is_some() && name.as_deref().is_some_and(|n| may_close(pid, n)),
                name: name.unwrap_or_else(|| "Protected program".into()),
                started: started.unwrap_or(0),
            }
        })
        .collect();
    list.sort_by_key(|u| std::cmp::Reverse(u.bytes));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_windows_counter_name() {
        assert_eq!(
            parse_counter("pid_1234_luid_0x00000001_0x0000C3F2_phys_0"),
            Some((1234, 0x1_0000_C3F2))
        );
    }

    #[test]
    fn odd_counter_names_are_skipped() {
        for bad in ["", "pid_", "pid_x_luid_0x0_0x1", "luid_0x0_0x1_phys_0", "pid_12_engine_3"] {
            assert_eq!(parse_counter(bad), None, "{bad}");
        }
    }
}
