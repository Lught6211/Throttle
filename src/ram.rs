//! Who uses the RAM, and when it is time to get some back.

use crate::shared::MemUser;
use std::collections::BTreeMap;
use std::time::Duration;

/// A program with all of its processes. A browser alone can have thirty.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub name: String,
    pub bytes: u64,
    pub parts: Vec<MemUser>,
}

impl Program {
    pub fn new(parts: Vec<MemUser>) -> Self {
        let name = parts.first().map(|p| p.name.clone()).unwrap_or_default();
        Self { name, bytes: parts.iter().map(|p| p.bytes).sum(), parts }
    }

    pub fn closable(&self) -> bool {
        self.parts.iter().all(|p| p.closable)
    }
}

/// Puts the processes of each program together, the biggest program first.
pub fn programs(all: Vec<MemUser>) -> Vec<Program> {
    let mut by_name: BTreeMap<String, Vec<MemUser>> = BTreeMap::new();
    for p in all {
        by_name.entry(p.name.to_lowercase()).or_default().push(p);
    }
    let mut list: Vec<Program> = by_name.into_values().map(Program::new).collect();
    list.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    list
}

/// With more free RAM than this nothing gets faster, so we leave it alone.
pub fn is_tight((used, total): (u64, u64)) -> bool {
    total > 0 && used >= total / 100 * 85
}

/// Taking RAM away all the time would only keep the disk busy.
pub const PAUSE: Duration = Duration::from_secs(10 * 60);

#[cfg(test)]
mod tests {
    use super::*;

    fn part(pid: u32, name: &str, bytes: u64, closable: bool) -> MemUser {
        MemUser { pid, name: name.into(), bytes, started: 1, closable }
    }

    #[test]
    fn a_program_is_the_sum_of_its_processes() {
        let all = vec![
            part(1, "game.exe", 500, true),
            part(2, "Chrome.exe", 300, true),
            part(3, "chrome.exe", 400, true),
            part(4, "host.exe", 50, true),
            part(5, "host.exe", 50, false),
        ];
        let list = programs(all);
        let short: Vec<_> = list.iter().map(|p| (p.name.as_str(), p.bytes, p.closable())).collect();
        assert_eq!(
            short,
            [("Chrome.exe", 700, true), ("game.exe", 500, true), ("host.exe", 100, false)]
        );
    }

    #[test]
    fn enough_free_ram_is_left_alone() {
        assert!(is_tight((14 << 30, 16 << 30)));
        assert!(!is_tight((12 << 30, 16 << 30)));
        assert!(!is_tight((0, 0)), "the system did not tell");
    }
}
