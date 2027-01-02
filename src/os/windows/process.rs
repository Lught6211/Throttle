//! Looking at and closing other programs.

use super::calm::Entry;
use super::{from_wide, raw};
use std::collections::HashSet;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::{FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessId, GetProcessTimes, IsProcessCritical, OpenProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};
use windows::core::{BOOL, PWSTR};

/// An open process. Keeping it open also stops Windows from reusing the id.
pub struct Process {
    handle: OwnedHandle,
}

impl Process {
    pub fn from_handle(handle: OwnedHandle) -> Self {
        Self { handle }
    }

    pub(super) fn open_with(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, String> {
        let h = unsafe { OpenProcess(rights, false, pid) }.map_err(|e| e.message())?;
        Ok(Self { handle: unsafe { OwnedHandle::from_raw_handle(h.0) } })
    }

    pub fn open(pid: u32) -> Result<Self, String> {
        Self::open_with(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)
    }

    pub fn id(&self) -> u32 {
        unsafe { GetProcessId(raw(&self.handle)) }
    }

    /// Waits up to `ms` for the process to end.
    pub fn ended_within(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(raw(&self.handle), ms) == WAIT_OBJECT_0 }
    }

    pub fn has_ended(&self) -> bool {
        self.ended_within(0)
    }

    pub fn exit_code(&self) -> Option<i32> {
        None
    }

    /// Full path of the exe.
    pub fn path(&self) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                raw(&self.handle),
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()?;
        Some(from_wide(&buf))
    }

    /// Start time as a plain number. Together with the id this is unique.
    pub fn started(&self) -> Option<u64> {
        let mut t = [FILETIME::default(); 4];
        let [a, b, c, d] = &mut t;
        unsafe { GetProcessTimes(raw(&self.handle), a, b, c, d) }.ok()?;
        Some((t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64)
    }

    pub(super) fn handle(&self) -> &OwnedHandle {
        &self.handle
    }

    fn is_critical(&self) -> bool {
        let mut yes = BOOL(0);
        let known = unsafe { IsProcessCritical(raw(&self.handle), &mut yes) }.is_ok();
        // If Windows will not tell us, act like it is critical.
        !known || yes.as_bool()
    }
}

/// Everything that runs right now.
pub(super) fn everything() -> Vec<Entry> {
    let mut all = vec![];
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let list = OwnedHandle::from_raw_handle(list.0);
        let mut e =
            PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(raw(&list), &mut e).is_ok();
        while more {
            all.push(Entry {
                pid: e.th32ProcessID,
                parent: e.th32ParentProcessID,
                name: from_wide(&e.szExeFile),
            });
            more = Process32NextW(raw(&list), &mut e).is_ok();
        }
    }
    all
}

/// Names of everything that runs right now, in small letters.
pub fn running() -> HashSet<String> {
    everything().into_iter().map(|e| e.name.to_lowercase()).collect()
}

/// Windows keeps every signed in user and its own services apart with this number.
pub(super) fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(pid, &mut id) }.ok().map(|_| id)
}

/// Closing one of these would take down your session, so we never offer it.
const KEEP_ALIVE: [&str; 13] = [
    "system",
    "registry",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "dwm.exe",
    "explorer.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "throttle.exe",
];

pub fn may_close(pid: u32, name: &str) -> bool {
    pid > 4
        && pid != std::process::id()
        && !name.is_empty()
        && !KEEP_ALIVE.contains(&name.to_lowercase().as_str())
}

/// The polite way, like clicking the X. The program can still ask you to save your work.
pub fn ask_to_close(pid: u32, name: &str, started: u64) -> Result<(), String> {
    if !may_close(pid, name) {
        return Err(format!("{name} has to stay open"));
    }
    if Process::open(pid).ok().and_then(|p| p.started()) != Some(started) {
        return Err(format!("{name} is already gone"));
    }
    if !super::window::close_windows(pid) {
        return Err(format!("{name} has no window to ask. You can force it to close"));
    }
    Ok(())
}

/// Force closes a program. `started` makes sure it is still the same program
/// you saw in the list and not a new one that got the same id.
pub fn force_close(pid: u32, name: &str, started: u64) -> Result<(), String> {
    if !may_close(pid, name) {
        return Err(format!("{name} is part of Windows or Throttle, so it stays open"));
    }
    let p = Process::open_with(
        pid,
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
    )
    .map_err(|e| format!("Windows did not let us close {name}: {e}"))?;
    if p.started() != Some(started) {
        return Err(format!("{name} is already gone"));
    }
    if p.is_critical() {
        return Err(format!("Windows needs {name}, so it stays open"));
    }
    unsafe { TerminateProcess(raw(&p.handle), 1) }
        .map_err(|e| format!("Could not close {name}: {}", e.message()))
}

pub use crate::shared::Memory;

pub fn own_memory() -> Memory {
    memory(unsafe { GetCurrentProcess() })
}

pub(super) fn memory(process: HANDLE) -> Memory {
    let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
    let mut ask = |size: usize| unsafe {
        m.cb = size as u32;
        K32GetProcessMemoryInfo(
            process,
            (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(),
            size as u32,
        )
        .as_bool()
    };
    // Try the newer, bigger answer first.
    let new = ask(size_of::<PROCESS_MEMORY_COUNTERS_EX2>());
    if !new {
        ask(size_of::<PROCESS_MEMORY_COUNTERS_EX>());
    }
    Memory {
        task_manager: (new && m.PrivateWorkingSetSize > 0)
            .then_some(m.PrivateWorkingSetSize as u64),
        in_ram: m.WorkingSetSize as u64,
        private: m.PrivateUsage as u64,
    }
}

/// Gives RAM we do not need right now back to Windows. Used when the window is minimized.
pub fn give_back_memory() {
    let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_parts_are_never_closed() {
        for name in ["csrss.exe", "DWM.exe", "Explorer.EXE", "throttle.exe", ""] {
            assert!(!may_close(1234, name), "{name}");
        }
        assert!(!may_close(4, "game.exe"));
        assert!(!may_close(std::process::id(), "game.exe"));
        assert!(may_close(1234, "game.exe"));
    }

    /// A harmless program that just waits.
    fn waiting_program() -> (std::process::Child, u64) {
        let child = std::process::Command::new("cmd.exe")
            .args(["/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let started = Process::open(child.id()).unwrap().started().unwrap();
        (child, started)
    }

    #[test]
    fn a_reused_process_id_is_not_closed() {
        let (mut child, started) = waiting_program();
        assert!(force_close(child.id(), "cmd.exe", started + 1).is_err());
        assert!(child.try_wait().unwrap().is_none(), "should still run");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    // Needs real Windows. Wine does not have IsProcessCritical.
    #[test]
    fn force_close_ends_the_program() {
        let (mut child, started) = waiting_program();
        let closed = force_close(child.id(), "cmd.exe", started);
        let _ = child.kill();
        child.wait().unwrap();
        closed.unwrap();
    }

    #[test]
    fn we_find_ourselves_in_the_list() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(running().contains(&me));
    }

    #[test]
    fn we_can_measure_our_own_memory() {
        let m = own_memory();
        assert!(m.in_ram > 1024 * 1024);
    }
}
