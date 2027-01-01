//! Which programs use VRAM. On Linux NVML knows this itself.

use super::process::{Process, may_close, name_of};
use crate::gpu::GpuInfo;

pub use crate::shared::VramUser;

/// Programs that use VRAM on this GPU, biggest first.
pub fn users(gpu: &GpuInfo) -> Result<Vec<VramUser>, String> {
    let mut list: Vec<VramUser> = crate::gpu::nvml::memory_users(&gpu.uuid)?
        .into_iter()
        .map(|(pid, bytes)| {
            let name = name_of(pid);
            let started = Process::open(pid).ok().and_then(|p| p.started());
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
