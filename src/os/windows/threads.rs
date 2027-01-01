//! How busy the busiest thread of a program is. We ask Windows for its list of everything,
//! the same one Task Manager uses. So we never open the game, and anti cheat has no reason to care.

use std::collections::HashMap;
use std::time::Instant;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows::Win32::System::WindowsProgramming::{
    SYSTEM_PROCESS_INFORMATION, SYSTEM_THREAD_INFORMATION,
};

#[derive(Default)]
pub struct Busiest {
    /// Work of each thread so far, in steps of 100 nanoseconds.
    before: HashMap<usize, u64>,
    at: Option<Instant>,
    /// Kept, so we do not ask for new memory every second.
    buffer: Vec<u64>,
}

impl Busiest {
    /// Percent of one core since the last call. None the first time, or if the program is gone.
    pub fn step(&mut self, program: &str) -> Option<f32> {
        let now = self.read(program)?;
        let secs = self.at.replace(Instant::now()).map(|t| t.elapsed().as_secs_f64());
        let before = std::mem::replace(&mut self.before, now);
        let most = self
            .before
            .iter()
            .filter_map(|(id, work)| Some(work.saturating_sub(*before.get(id)?)))
            .max()?;
        let secs = secs.filter(|s| (0.2..10.0).contains(s))?;
        Some((most as f64 / 1e7 / secs * 100.0).min(100.0) as f32)
    }

    fn read(&mut self, program: &str) -> Option<HashMap<usize, u64>> {
        if self.buffer.is_empty() {
            self.buffer = vec![0; 64 * 1024];
        }
        let size = loop {
            let bytes = (self.buffer.len() * 8) as u32;
            let mut need = 0;
            let to = self.buffer.as_mut_ptr().cast();
            let r =
                unsafe { NtQuerySystemInformation(SystemProcessInformation, to, bytes, &mut need) };
            if r == STATUS_INFO_LENGTH_MISMATCH && bytes < 64 << 20 {
                // Some room on top, because new threads can show up in between.
                self.buffer = vec![0; need.max(bytes) as usize / 8 + 16 * 1024];
                continue;
            }
            r.ok().ok()?;
            break bytes as usize;
        };
        let start = self.buffer.as_ptr().cast::<u8>();
        let (head, line) =
            (size_of::<SYSTEM_PROCESS_INFORMATION>(), size_of::<SYSTEM_THREAD_INFORMATION>());
        let mut at = 0;
        let mut found = HashMap::new();
        while at + head <= size {
            // Windows filled this, and we never read past its end. The entries may sit anywhere.
            let p = unsafe { start.add(at).cast::<SYSTEM_PROCESS_INFORMATION>().read_unaligned() };
            let letters = p.ImageName.Buffer.0.cast::<u8>();
            let name: Vec<u16> = match letters.is_null() {
                true => vec![],
                false => (0..p.ImageName.Length as usize / 2)
                    .map(|i| unsafe { letters.add(i * 2).cast::<u16>().read_unaligned() })
                    .collect(),
            };
            let name = String::from_utf16_lossy(&name);
            if name.eq_ignore_ascii_case(program) {
                for i in 0..p.NumberOfThreads as usize {
                    let here = at + head + i * line;
                    if here + line > size {
                        break;
                    }
                    let t = unsafe {
                        start.add(here).cast::<SYSTEM_THREAD_INFORMATION>().read_unaligned()
                    };
                    // The first two numbers are the time in Windows itself and in the program.
                    let work = t.Reserved1[0].max(0) as u64 + t.Reserved1[1].max(0) as u64;
                    found.insert(t.ClientId.UniqueThread.0 as usize, work);
                }
            }
            match p.NextEntryOffset {
                0 => break,
                next => at += next as usize,
            }
        }
        (!found.is_empty()).then_some(found)
    }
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
