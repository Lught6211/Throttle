//! While a game runs full screen, other programs move to the efficiency mode of Windows.
//! They keep running, but on slow and cool cores. That leaves more cooling for the game.

use super::process::{Process, everything};
use super::{raw, window};
use crate::watchdog::messages::Help;
use std::collections::HashMap;
use windows::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::Threading::{
    GetProcessInformation, OpenProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_LIMITED_INFORMATION,
    ProcessPowerThrottling, SetProcessDefaultCpuSets, SetProcessInformation,
};

pub fn supported() -> bool {
    true
}

/// These are part of playing, or Windows needs them to stay quick.
const LEAVE: [&str; 27] = [
    // Windows
    "dwm.exe",
    "csrss.exe",
    "winlogon.exe",
    "explorer.exe",
    "ctfmon.exe",
    "sihost.exe",
    "fontdrvhost.exe",
    "audiodg.exe",
    "textinputhost.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    "xboxgamebar.exe",
    // Voice, sound and recording
    "discord.exe",
    "ts3client_win64.exe",
    "teamspeak.exe",
    "obs64.exe",
    "obs32.exe",
    "streamlabs obs.exe",
    "voicemeeter.exe",
    "voicemeeterpro.exe",
    "voicemeeter8x64.exe",
    "steelseriesggclient.exe",
    // Graphics and controllers
    "nvcontainer.exe",
    "nvidia overlay.exe",
    "steamvr.exe",
    "vrserver.exe",
    "ds4windows.exe",
];

/// One line of the process list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

/// Which programs may slow down while `game` runs. The game, everything it started
/// and everything that started it stay as they are.
pub(super) fn who(list: &[Entry], game: u32, us: &[u32]) -> Vec<u32> {
    let parent = |pid: u32| list.iter().find(|e| e.pid == pid).map(|e| e.parent);
    // Old process ids get used again, so a chain can turn into a circle.
    let above = |pid: u32| {
        let mut chain = vec![pid];
        while let Some(p) = parent(chain[chain.len() - 1])
            && p != 0
            && !chain.contains(&p)
        {
            chain.push(p);
        }
        chain
    };
    let game_line = above(game);
    list.iter()
        .filter(|e| {
            e.pid > 4
                && !us.contains(&e.pid)
                && !game_line.contains(&e.pid)
                && !above(e.pid).contains(&game)
                && !LEAVE.contains(&e.name.to_lowercase().as_str())
        })
        .map(|e| e.pid)
        .collect()
}

/// The ids of the fast cores. None if all cores are the same.
fn fast_cores() -> Option<Vec<u32>> {
    let mut size = 0;
    unsafe {
        let _ = GetSystemCpuSetInformation(None, 0, &mut size, None, None);
        // Numbers of 8 bytes, because Windows wants the list to start at such a place.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let first: *mut SYSTEM_CPU_SET_INFORMATION = buf.as_mut_ptr().cast();
        GetSystemCpuSetInformation(Some(first), size, &mut size, None, None).ok().ok()?;
        let (mut list, mut at) = (vec![], 0usize);
        while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= size as usize {
            let one = &*first.byte_add(at);
            let c = one.Anonymous.CpuSet;
            list.push((c.Id, c.EfficiencyClass));
            // Each entry says how long it is.
            at += (one.Size as usize).max(1);
        }
        fast(&list)
    }
}

/// A higher class is a faster core.
fn fast(list: &[(u32, u8)]) -> Option<Vec<u32>> {
    let top = list.iter().map(|c| c.1).max()?;
    let fast: Vec<u32> = list.iter().filter(|c| c.1 == top).map(|c| c.0).collect();
    (fast.len() < list.len()).then_some(fast)
}

/// Does this processor have fast and slow cores?
pub fn has_two_kinds_of_cores() -> bool {
    fast_cores().is_some()
}

/// Asks Windows to run a program on these cores. An empty list means everywhere.
fn use_cores(pid: u32, cores: &[u32]) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SET_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        let h = OwnedHandle::from_raw_handle(h.0);
        let list = Some(cores).filter(|c| !c.is_empty());
        SetProcessDefaultCpuSets(raw(&h), list).as_bool()
    }
}

pub struct Saver {
    help: Help,
    /// Empty if there is nothing to choose from.
    fast: Vec<u32>,
    /// We moved the game to the fast cores.
    moved: bool,
    /// The game that is running, once we saw it full screen.
    game: Option<Process>,
    /// What we changed: process id and start time.
    calmed: HashMap<u32, u64>,
}

impl Saver {
    pub fn new(help: Help) -> Self {
        let fast = if help.fast_cores { fast_cores().unwrap_or_default() } else { vec![] };
        Self { help, fast, moved: false, game: None, calmed: HashMap::new() }
    }

    /// Call this every few seconds. Gives back how many programs save power now.
    pub fn step(&mut self, us: &[u32]) -> usize {
        if self.game.as_ref().is_some_and(|g| g.has_ended()) {
            self.release();
        }
        let front = window::in_front().filter(|p| !us.contains(p));
        // You switched to this one, so it gets its full speed back.
        if let Some(started) = front.and_then(|p| self.calmed.remove(&p)) {
            set(front.unwrap_or(0), Some(started), false);
        }
        let Some(front) = front.filter(|_| window::front_is_full_screen()) else {
            return self.calmed.len();
        };
        if self.game.as_ref().is_none_or(|g| g.id() != front) {
            self.release();
            self.game = Process::open(front).ok();
            // Some games guard themselves against this. Then it just stays as it is.
            self.moved = !self.fast.is_empty() && use_cores(front, &self.fast);
        }
        if !self.help.calm_others {
            return 0;
        }
        let session = super::process::session(std::process::id());
        for pid in who(&everything(), front, us) {
            if !self.calmed.contains_key(&pid)
                && super::process::session(pid) == session
                && let Some(started) = set(pid, None, true)
            {
                self.calmed.insert(pid, started);
            }
        }
        self.calmed.len()
    }

    fn release(&mut self) {
        if let Some(g) = self.game.take()
            && std::mem::take(&mut self.moved)
            && !g.has_ended()
        {
            use_cores(g.id(), &[]);
        }
        for (pid, started) in self.calmed.drain() {
            set(pid, Some(started), false);
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.release();
    }
}

/// Turns the efficiency mode of one program on or off. Gives back its start time if that worked.
fn set(pid: u32, started: Option<u64>, on: bool) -> Option<u64> {
    let rights = PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION;
    let p = Process::from_handle(unsafe {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        OwnedHandle::from_raw_handle(OpenProcess(rights, false, pid).ok()?.0)
    });
    let now = p.started()?;
    // Not the same program any more, just the same number.
    if started.is_some_and(|s| s != now) {
        return None;
    }
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    if on {
        // This program or Windows picked a mode already. Leave that alone.
        let asked = unsafe {
            GetProcessInformation(
                raw(p.handle()),
                ProcessPowerThrottling,
                (&raw mut state).cast(),
                size,
            )
        };
        if asked.is_ok() && state.ControlMask != 0 {
            return None;
        }
        state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
    }
    // All zero means Windows decides again.
    let r = unsafe {
        SetProcessInformation(
            raw(p.handle()),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size,
        )
    };
    r.ok().map(|_| now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_and_its_family_keep_their_speed() {
        let e = |pid, parent, name: &str| Entry { pid, parent, name: name.into() };
        let list = [
            e(4, 0, "System"),
            e(10, 0, "explorer.exe"),
            e(20, 10, "steam.exe"),
            e(21, 20, "game.exe"),
            e(22, 21, "gamehelper.exe"),
            e(23, 20, "steamwebhelper.exe"),
            e(30, 10, "chrome.exe"),
            e(31, 30, "chrome.exe"),
            e(40, 10, "Discord.exe"),
            e(50, 10, "throttle.exe"),
            // A circle of old process ids must not hang us.
            e(60, 61, "a.exe"),
            e(61, 60, "b.exe"),
        ];
        assert_eq!(who(&list, 21, &[50]), [23, 30, 31, 60, 61]);
    }

    #[test]
    fn only_a_mixed_processor_has_fast_cores() {
        assert_eq!(fast(&[(256, 1), (257, 1), (258, 0)]), Some(vec![256, 257]));
        assert_eq!(fast(&[(256, 0), (257, 0)]), None);
        assert_eq!(fast(&[]), None);
        // Must not crash on any PC.
        fast_cores();
    }

    #[test]
    fn a_program_goes_to_efficiency_mode_and_back() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Wine may not know this call. Then there is nothing to put back either.
        if let Some(started) = set(child.id(), None, true) {
            assert_eq!(set(child.id(), Some(started + 1), false), None, "another program");
            assert_eq!(set(child.id(), Some(started), false), Some(started));
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
