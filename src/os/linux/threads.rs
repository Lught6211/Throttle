//! How busy the busiest thread of a program is.

use super::{process, read};
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default)]
pub struct Busiest {
    /// Work of each thread so far, in ticks.
    before: HashMap<u32, u64>,
    at: Option<Instant>,
}

impl Busiest {
    /// Percent of one core since the last call. None the first time, or if the program is gone.
    pub fn step(&mut self, program: &str) -> Option<f32> {
        let now = threads(program);
        let secs = self.at.replace(Instant::now()).map(|t| t.elapsed().as_secs_f64());
        let before = std::mem::replace(&mut self.before, now);
        let most = self
            .before
            .iter()
            .filter_map(|(id, work)| Some(work.saturating_sub(*before.get(id)?)))
            .max()?;
        let secs = secs.filter(|s| (0.2..10.0).contains(s))?;
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        Some((most as f64 / ticks / secs * 100.0).min(100.0) as f32)
    }
}

fn numbers(dir: &str) -> impl Iterator<Item = u32> {
    let list = std::fs::read_dir(dir).into_iter().flatten().flatten();
    list.filter_map(|d| d.file_name().to_str()?.parse().ok())
}

fn threads(program: &str) -> HashMap<u32, u64> {
    let mine = |pid: &u32| process::name_of(*pid).is_some_and(|n| n.eq_ignore_ascii_case(program));
    let mut found = HashMap::new();
    for pid in numbers("/proc").filter(mine) {
        for id in numbers(&format!("/proc/{pid}/task")) {
            let Some(text) = read(format!("/proc/{pid}/task/{id}/stat")) else { continue };
            // The name can hold spaces and brackets, so start after the last bracket.
            let Some(end) = text.rfind(')') else { continue };
            let work = text[end + 1..].split_whitespace().skip(11).take(2);
            found.insert(id, work.filter_map(|v| v.parse::<u64>().ok()).sum());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_thread_is_seen() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().into_owned();
        let mut b = Busiest::default();
        assert_eq!(b.step(&me), None, "nothing to compare with yet");
        let end = Instant::now() + std::time::Duration::from_millis(600);
        while Instant::now() < end {
            std::hint::black_box(0);
        }
        let busy = b.step(&me).unwrap();
        assert!((50.0..=100.0).contains(&busy), "{busy}");
        assert_eq!(b.step("no such program"), None);
    }
}
