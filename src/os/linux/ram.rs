//! Who uses the RAM. Linux gets it back from programs by itself, so there is no button for that.

use super::process::{Process, may_close, name_of};
use super::read;
use crate::shared::MemUser;
use std::collections::HashSet;

pub fn can_free() -> bool {
    false
}

pub fn free(_games: &HashSet<String>, _us: &[u32]) -> usize {
    0
}

/// Used and total.
pub fn level() -> (u64, u64) {
    let text = read("/proc/meminfo").unwrap_or_default();
    let total = kb(&text, "MemTotal:").unwrap_or(0);
    (total.saturating_sub(kb(&text, "MemAvailable:").unwrap_or(0)), total)
}

/// A number in kB from a list in /proc, as bytes.
pub(super) fn kb(text: &str, key: &str) -> Option<u64> {
    let v = text.lines().find_map(|l| l.strip_prefix(key))?;
    Some(v.trim().trim_end_matches(" kB").parse::<u64>().ok()? * 1024)
}

pub fn users() -> Vec<MemUser> {
    let Ok(list) = std::fs::read_dir("/proc") else { return vec![] };
    let me = unsafe { libc::getuid() };
    let look = |pid: u32| {
        use std::os::unix::fs::MetadataExt;
        let mine = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid() == me;
        // Parts of the kernel have no such line.
        let bytes = kb(&read(format!("/proc/{pid}/status"))?, "RssAnon:")?;
        let name = name_of(pid)?;
        let started = Process::open(pid).ok()?.started()?;
        Some(MemUser { pid, bytes, started, closable: mine && may_close(pid, &name), name })
    };
    list.flatten().filter_map(|d| look(d.file_name().to_str()?.parse().ok()?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_has_numbers() {
        let (used, total) = level();
        assert!(used > 0 && used < total);
        let all = users();
        let me = all.iter().find(|u| u.pid == std::process::id()).expect("we run");
        assert!(me.bytes > 0 && !me.closable, "{me:?}");
    }
}
