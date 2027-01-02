//! Turns "a frame was shown now" events into frames per second.
//! The events come from Windows itself. Nothing is put into the game.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::Write;

/// How playing without a mode is called in the list.
pub const NO_MODE: &str = "No mode";

/// What we know about the game in front, once per second.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Frames {
    pub program: String,
    /// Average of the last second.
    pub fps: f32,
    /// Speed of the slowest 1 percent of the last seconds. Low means stutter.
    pub low: f32,
}

/// Everything we measured for one program in one mode.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Played {
    pub program: String,
    /// Name of the mode, or "No mode".
    pub mode: String,
    pub secs: u32,
    /// Sums, so it is easy to add more seconds later.
    pub fps_sum: f64,
    pub low_sum: f64,
}

impl Played {
    pub fn fps(&self) -> f64 {
        self.fps_sum / self.secs.max(1) as f64
    }

    pub fn low(&self) -> f64 {
        self.low_sum / self.secs.max(1) as f64
    }
}

/// These draw a lot of frames too, but nobody plays them.
const NO_GAMES: [&str; 34] = [
    "applicationframehost",
    "brave",
    "chrome",
    "claude",
    "code",
    "devenv",
    "discord",
    "epicgameslauncher",
    "explorer",
    "firefox",
    "mpc-hc64",
    "ms-teams",
    "msedge",
    "msedgewebview2",
    "nvidia app",
    "nvidia overlay",
    "obs64",
    "opera",
    "photoshop",
    "powerpnt",
    "robloxstudiobeta",
    "searchhost",
    "slack",
    "spotify",
    "startmenuexperiencehost",
    "steam",
    "steamwebhelper",
    "taskmgr",
    "telegram",
    "vivaldi",
    "vlc",
    "whatsapp",
    "windowsterminal",
    "zoom",
];

/// Is this a game? One with a frame limit hardly loads the GPU, so the load alone says little.
/// `known` means you added it yourself or it has a mode.
pub fn is_game(f: &Frames, load: Option<u32>, known: bool) -> bool {
    let name = f.program.to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let other = NO_GAMES.contains(&name) || name.starts_with("throttle");
    known || (!other && f.fps >= 25.0 && load.is_some_and(|l| l >= 15))
}

/// Shorter than this says nothing about a game.
const PROOF_SECS: u32 = 60;

/// The same game without a mode and with your best one.
#[derive(Debug, Clone, PartialEq)]
pub struct Proof {
    pub program: String,
    pub mode: String,
    pub before: f64,
    pub after: f64,
}

impl Proof {
    pub fn percent(&self) -> f64 {
        (self.after / self.before - 1.0) * 100.0
    }
}

/// What your best mode brings in the game you played last. This is the number that counts,
/// because it comes from your own game.
pub fn proof(list: &[Played]) -> Option<Proof> {
    let long = |p: &&Played| p.secs >= PROOF_SECS && p.fps() > 0.0;
    list.iter().filter(long).find_map(|p| {
        let same = || list.iter().filter(long).filter(|o| o.program == p.program);
        let before = same().find(|o| o.mode == NO_MODE)?.fps();
        let best =
            same().filter(|o| o.mode != NO_MODE).max_by(|a, b| a.fps().total_cmp(&b.fps()))?;
        let (program, mode) = (p.program.clone(), best.mode.clone());
        Some(Proof { program, mode, before, after: best.fps() })
    })
}

/// Adds one second to the list. The program you played last comes first.
pub fn add_second(list: &mut Vec<Played>, f: &Frames, mode: &str) {
    let at = list.iter().position(|p| p.program == f.program && p.mode == mode);
    let mut p = match at {
        Some(i) => list.remove(i),
        None => Played { program: f.program.clone(), mode: mode.into(), ..Default::default() },
    };
    p.secs += 1;
    p.fps_sum += f.fps as f64;
    p.low_sum += f.low as f64;
    list.insert(0, p);
    list.truncate(40);
}

/// Time in steps of 100 nanoseconds, the way Windows counts.
const SECOND: u64 = 10_000_000;
/// The slowest frames are picked from this much time.
const WINDOW: u64 = 10 * SECOND;

/// Who told us about a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// DirectX. Exactly one event per frame.
    DirectX,
    /// The Windows graphics core. Also sees Vulkan and OpenGL.
    Core,
}

#[derive(Default)]
pub struct Meter {
    seen: HashMap<(u32, Source), VecDeque<u64>>,
}

impl Meter {
    pub fn add(&mut self, pid: u32, source: Source, at: u64) {
        self.seen.entry((pid, source)).or_default().push_back(at);
    }

    /// Frames per second and the slowest 1 percent for one program.
    /// Also forgets everything that is too old, so call it once per second.
    pub fn read(&mut self, pid: u32, now: u64) -> Option<(f32, f32)> {
        for list in self.seen.values_mut() {
            while list.front().is_some_and(|t| t + WINDOW < now) {
                list.pop_front();
            }
        }
        self.seen.retain(|_, l| !l.is_empty());
        // DirectX games show up in both lists, so only one of them may count.
        [Source::DirectX, Source::Core]
            .into_iter()
            .find_map(|s| self.seen.get(&(pid, s)).and_then(|l| numbers(l, now)))
    }
}

fn numbers(times: &VecDeque<u64>, now: u64) -> Option<(f32, f32)> {
    let fps = times.iter().rev().take_while(|t| **t + SECOND > now).count();
    if fps < 2 {
        return None;
    }
    let mut gaps: Vec<u64> =
        times.iter().zip(times.iter().skip(1)).map(|(a, b)| b.saturating_sub(*a)).collect();
    gaps.sort_unstable_by(|a, b| b.cmp(a));
    let worst = gaps.len().div_ceil(100);
    let sum: u64 = gaps[..worst].iter().sum();
    let low = worst as f64 * SECOND as f64 / sum.max(1) as f64;
    // With few frames the slowest ones can look faster than the average. That makes no sense.
    Some((fps as f32, (low as f32).min(fps as f32)))
}

/// Runs as its own process, so a problem in here can never touch the watchdog.
/// Writes one line per second and ends when the watchdog is gone.
pub fn main(pretend: bool) -> i32 {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        crate::os::frames::stop();
        std::process::exit(0);
    });
    let send = |f: Option<Frames>| {
        let mut out = std::io::stdout().lock();
        let line = serde_json::to_string(&f).unwrap_or_default();
        writeln!(out, "{line}").and_then(|_| out.flush()).is_ok()
    };
    if pretend && cfg!(debug_assertions) {
        let mut n = 0.0f32;
        while send(Some(pretend_frames(n))) {
            n += 1.0;
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        return 0;
    }
    match crate::os::frames::run(send) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// For the pretend GPU, so there is something to look at.
fn pretend_frames(n: f32) -> Frames {
    let fps = 92.0 + (n / 4.0).sin() * 9.0;
    Frames { program: "game.exe".into(), fps, low: fps * 0.72 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_000 * SECOND;

    #[test]
    fn a_light_game_is_still_a_game() {
        let f = |program: &str, fps| Frames { program: program.into(), fps, low: 20.0 };
        assert!(is_game(&f("RobloxPlayerBeta.exe", 200.0), Some(22), false));
        assert!(is_game(&f("RobloxPlayerBeta.exe", 60.0), Some(4), true), "you added it");
        assert!(!is_game(&f("Chrome.exe", 240.0), Some(60), false));
        assert!(!is_game(&f("Throttle-3.0.0.exe", 240.0), Some(60), false));
        assert!(!is_game(&f("notepad.exe", 60.0), Some(3), false));
    }

    #[test]
    fn the_proof_needs_the_same_game_with_and_without_a_mode() {
        let p = |program: &str, mode: &str, secs: u32, fps: f64| Played {
            program: program.into(),
            mode: mode.into(),
            secs,
            fps_sum: fps * f64::from(secs),
            low_sum: 0.0,
        };
        let mut list = vec![p("b.exe", "Gaming", 300, 90.0), p("a.exe", NO_MODE, 300, 60.0)];
        assert!(proof(&list).is_none(), "two different games");
        list.push(p("b.exe", NO_MODE, 20, 60.0));
        assert!(proof(&list).is_none(), "too short");
        list[2] = p("b.exe", NO_MODE, 200, 75.0);
        list.push(p("b.exe", "Quiet", 200, 70.0));
        let p = proof(&list).unwrap();
        assert_eq!((p.mode.as_str(), p.before, p.after), ("Gaming", 75.0, 90.0));
        assert_eq!(p.percent().round(), 20.0);
    }

    fn meter(source: Source, gaps_ms: impl Iterator<Item = u64>) -> (Meter, u64) {
        let mut m = Meter::default();
        let mut now = START;
        for g in gaps_ms {
            now += g * SECOND / 1000;
            m.add(7, source, now);
        }
        (m, now)
    }

    #[test]
    fn a_smooth_game() {
        let (mut m, now) = meter(Source::DirectX, (0..500).map(|_| 10));
        let (fps, low) = m.read(7, now).unwrap();
        assert!((99.0..=101.0).contains(&fps), "{fps}");
        assert!((99.0..=101.0).contains(&low), "{low}");
        assert_eq!(m.read(8, now), None, "another program");
    }

    #[test]
    fn a_stutter_shows_in_the_slow_number_only() {
        let (mut m, now) =
            meter(Source::DirectX, (0..500).map(|i| if i % 100 == 50 { 50 } else { 10 }));
        let (fps, low) = m.read(7, now).unwrap();
        assert!(fps > 95.0, "{fps}");
        assert!((19.0..=21.0).contains(&low), "{low}");
    }

    #[test]
    fn a_game_that_reports_twice_counts_once() {
        let (mut m, now) = meter(Source::DirectX, (0..200).map(|_| 10));
        for i in 0..200 {
            m.add(7, Source::Core, now - i * SECOND / 100);
        }
        assert!(m.read(7, now).unwrap().0 < 102.0);
    }

    #[test]
    fn old_frames_are_forgotten() {
        let (mut m, now) = meter(Source::Core, (0..200).map(|_| 10));
        assert!(m.read(7, now).is_some());
        assert_eq!(m.read(7, now + 2 * SECOND), None, "the game stopped");
        m.read(7, now + 30 * SECOND);
        assert!(m.seen.is_empty());
    }

    #[test]
    fn seconds_add_up_per_mode() {
        let mut list = vec![];
        let f = |fps| Frames { program: "game.exe".into(), fps, low: fps / 2.0 };
        add_second(&mut list, &f(60.0), "Gaming");
        add_second(&mut list, &f(80.0), "Gaming");
        add_second(&mut list, &f(50.0), "Quiet");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].mode, "Quiet");
        assert_eq!((list[1].secs, list[1].fps(), list[1].low()), (2, 70.0, 35.0));
    }
}
