//! Looking at and closing other programs.

use super::read;
use std::cell::RefCell;
use std::collections::HashSet;
use std::process::Child;

pub use crate::shared::Memory;

/// A process we watch. The start time makes sure it is still the same one.
pub struct Process {
    pid: u32,
    started: u64,
    /// Only for processes we started ourselves.
    child: RefCell<Option<Child>>,
}

// Only one thread uses it at a time, it just moves between threads once.
/// State letter and start time from /proc.
fn state(pid: u32) -> Option<(char, u64)> {
    let text = read(format!("/proc/{pid}/stat"))?;
    // The name can hold spaces and brackets, so start after the last bracket.
    let rest = &text[text.rfind(')')? + 1..];
    let mut parts = rest.split_whitespace();
    let letter = parts.next()?.chars().next()?;
    Some((letter, parts.nth(18)?.parse().ok()?))
}

impl Process {
    pub fn from_child(child: Child) -> Self {
        let pid = child.id();
        let started = state(pid).map_or(0, |s| s.1);
        Self { pid, started, child: RefCell::new(Some(child)) }
    }

    pub fn open(pid: u32) -> Result<Self, String> {
        let (_, started) = state(pid).ok_or("that process is gone")?;
        Ok(Self { pid, started, child: RefCell::new(None) })
    }

    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn has_ended(&self) -> bool {
        if let Some(c) = self.child.borrow_mut().as_mut() {
            return !matches!(c.try_wait(), Ok(None));
        }
        match state(self.pid) {
            Some((letter, started)) => started != self.started || matches!(letter, 'Z' | 'X'),
            None => true,
        }
    }

    /// Waits up to `ms` for the process to end.
    pub fn ended_within(&self, ms: u32) -> bool {
        for _ in 0..ms / 20 {
            if self.has_ended() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.has_ended()
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.child.borrow_mut().as_mut()?.try_wait().ok()??.code()
    }

    pub fn started(&self) -> Option<u64> {
        Some(self.started)
    }
}

/// Name of a running program.
pub fn name_of(pid: u32) -> Option<String> {
    // The link is best. For programs of other users we only get the short name.
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| {
            Some(p.file_name()?.to_string_lossy().trim_end_matches(" (deleted)").to_owned())
        })
        .or_else(|| read(format!("/proc/{pid}/comm")))
}

/// Names of everything that runs right now, in small letters.
pub fn running() -> HashSet<String> {
    let Ok(list) = std::fs::read_dir("/proc") else { return HashSet::new() };
    list.flatten()
        .filter_map(|d| d.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(name_of)
        .map(|n| n.to_lowercase())
        .collect()
}

/// Closing one of these would take down your session, so we never offer it.
const KEEP_ALIVE: [&str; 14] = [
    "systemd",
    "init",
    "xorg",
    "xwayland",
    "gnome-shell",
    "kwin_wayland",
    "kwin_x11",
    "plasmashell",
    "gdm",
    "sddm",
    "lightdm",
    "mutter",
    "sway",
    "hyprland",
];

pub fn may_close(pid: u32, name: &str) -> bool {
    let name = name.to_lowercase();
    pid > 1
        && pid != std::process::id()
        && !name.is_empty()
        && name != "throttle"
        && !KEEP_ALIVE.contains(&name.as_str())
}

/// Sends a signal, but only if it is still the same program you saw in the list.
fn signal(pid: u32, name: &str, started: u64, what: i32) -> Result<(), String> {
    if !may_close(pid, name) {
        return Err(format!("{name} is part of the system or Throttle, so it stays open"));
    }
    if state(pid).map(|s| s.1) != Some(started) {
        return Err(format!("{name} is already gone"));
    }
    if unsafe { libc::kill(pid as i32, what) } != 0 {
        return Err(format!("Could not close {name}: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

pub fn force_close(pid: u32, name: &str, started: u64) -> Result<(), String> {
    signal(pid, name, started, libc::SIGKILL)
}

/// The polite way. The program can still save your work.
pub fn ask_to_close(pid: u32, name: &str, started: u64) -> Result<(), String> {
    signal(pid, name, started, libc::SIGTERM)
}

pub fn own_memory() -> Memory {
    let text = read("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches(" kB").parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    Memory { task_manager: Some(kb("RssAnon:")), in_ram: kb("VmRSS:"), private: kb("VmData:") }
}

/// Gives RAM we do not need right now back to the system.
pub fn give_back_memory() {
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting_program() -> (Child, u64) {
        let c = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let started = state(c.id()).unwrap().1;
        (c, started)
    }

    #[test]
    fn system_parts_are_never_closed() {
        for name in ["systemd", "Xorg", "gnome-shell", "throttle", ""] {
            assert!(!may_close(1234, name), "{name}");
        }
        assert!(!may_close(1, "game"));
        assert!(!may_close(std::process::id(), "game"));
        assert!(may_close(1234, "game"));
    }

    #[test]
    fn a_reused_process_id_is_not_closed() {
        let (mut c, started) = waiting_program();
        assert!(force_close(c.id(), "sleep", started + 1).is_err());
        assert!(c.try_wait().unwrap().is_none(), "should still run");
        force_close(c.id(), "sleep", started).unwrap();
        c.wait().unwrap();
    }

    #[test]
    fn a_dead_process_counts_as_ended() {
        let (mut c, _) = waiting_program();
        let p = Process::open(c.id()).unwrap();
        assert!(!p.has_ended());
        c.kill().unwrap();
        // Still in the list until its parent picks it up, but it is dead.
        assert!(p.ended_within(2000));
        c.wait().unwrap();
        assert!(p.has_ended());
    }

    #[test]
    fn we_find_ourselves_and_our_memory() {
        let me = name_of(std::process::id()).unwrap().to_lowercase();
        assert!(running().contains(&me));
        assert!(own_memory().in_ram > 1024 * 1024);
    }
}
