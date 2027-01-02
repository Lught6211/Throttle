//! Who uses the RAM, and asking programs in the background to give some back.

use super::calm::{Entry, who};
use super::process::{self, Process, everything, may_close, memory};
use super::{raw, window};
use crate::shared::MemUser;
use std::collections::HashSet;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA};

pub fn can_free() -> bool {
    true
}

/// Used and total. Both are 0 if Windows does not tell.
pub fn level() -> (u64, u64) {
    let mut m =
        MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => (m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys),
        Err(_) => (0, 0),
    }
}

/// Every process that Windows lets us look at.
pub fn users() -> Vec<MemUser> {
    let windows = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()).to_lowercase();
    let ours = process::session(std::process::id());
    let look = |e: Entry| {
        let p = Process::open(e.pid).ok()?;
        let (m, started) = (memory(raw(p.handle())), p.started()?);
        // What comes with Windows can look useless and still be important.
        let part_of_windows = p.path().is_none_or(|p| p.to_lowercase().starts_with(&windows));
        Some(MemUser {
            pid: e.pid,
            bytes: m.task_manager.unwrap_or(m.in_ram),
            started,
            closable: !part_of_windows
                && process::session(e.pid) == ours
                && may_close(e.pid, &e.name),
            name: e.name,
        })
    };
    everything().into_iter().filter_map(look).collect()
}

/// Which processes can give RAM back. Games and everything around them keep theirs.
fn background(list: &[Entry], front: u32, games: &HashSet<String>, us: &[u32]) -> Vec<u32> {
    let mut all = who(list, front, us);
    for g in list.iter().filter(|e| games.contains(&e.name.to_lowercase())) {
        let others: HashSet<u32> = who(list, g.pid, us).into_iter().collect();
        all.retain(|p| others.contains(p));
    }
    all
}

/// Takes the RAM that programs in the background do not use right now. What they need comes
/// back by itself, so nothing gets lost and nothing closes. `games` has small letters.
/// Gives back how many programs that were.
pub fn free(games: &HashSet<String>, us: &[u32]) -> usize {
    let front = window::in_front().filter(|p| !us.contains(p)).unwrap_or(0);
    let ours = process::session(std::process::id());
    let list = everything();
    background(&list, front, games, us)
        .into_iter()
        .filter(|p| process::session(*p) == ours)
        .filter(|p| {
            let rights = PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION;
            Process::open_with(*p, rights)
                .is_ok_and(|p| unsafe { K32EmptyWorkingSet(raw(p.handle())) }.as_bool())
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_keep_their_ram() {
        let e = |pid, parent, name: &str| Entry { pid, parent, name: name.into() };
        let list = [
            e(10, 0, "explorer.exe"),
            e(20, 10, "steam.exe"),
            e(21, 20, "Game.exe"),
            e(22, 21, "gamehelper.exe"),
            e(30, 10, "chrome.exe"),
            e(40, 10, "discord.exe"),
            e(50, 10, "throttle.exe"),
        ];
        let games = HashSet::from(["game.exe".to_owned()]);
        // You click the button in our window while the game waits behind it.
        assert_eq!(background(&list, 0, &games, &[50]), [30]);
        // A game that we do not know, but it is in front.
        assert_eq!(background(&list, 21, &HashSet::new(), &[50]), [30]);
    }

    #[test]
    fn this_pc_has_numbers() {
        let (used, total) = level();
        assert!(used > 0 && used < total);
        let all = users();
        let me = all.iter().find(|u| u.pid == std::process::id()).expect("we run");
        assert!(me.bytes > 0 && !me.closable, "{me:?}");
    }
}
