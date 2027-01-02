//! What happened in a game, told after you played. Every game you play is one session.
//! Old sessions also show if the same laptop got slower, which nobody notices day by day.

use crate::frames::Frames;
use crate::gpu::{Brake, Stats};
use crate::limit::Limit;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// One time playing one game.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Days since 1970.
    pub day: u64,
    pub program: String,
    /// The mode and its values. Only sessions with the same ones can be compared.
    pub setup: String,
    pub mode: String,
    pub driver: String,
    pub secs: u32,
    pub fps: f64,
    pub low: f64,
    /// How long the GPU was full, and its average clock then.
    pub full: u32,
    pub mhz: f64,
    /// How much of the time each of these held the game back, in percent.
    pub processor: u32,
    pub vram: u32,
    pub heat: u32,
    pub power: u32,
    pub cap: u32,
}

/// The one thing that is worth doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Vram,
    Processor,
    Heat,
    Power,
    /// A frame limit held it. That is on purpose.
    Cap,
    Nothing,
}

impl Session {
    pub fn next(&self) -> Next {
        match self {
            s if s.vram >= 30 => Next::Vram,
            s if s.heat >= 20 => Next::Heat,
            s if s.processor >= 40 => Next::Processor,
            s if s.power >= 40 => Next::Power,
            s if s.cap >= 50 => Next::Cap,
            _ => Next::Nothing,
        }
    }

    /// Like "You played game.exe for 1 h 5 min at 82 fps."
    pub fn played(&self) -> String {
        let minutes = self.secs / 60;
        let time = match minutes / 60 {
            0 => format!("{minutes} min"),
            h => format!("{h} h {} min", minutes % 60),
        };
        format!("You played {} for {time} at {:.0} fps.", self.program, self.fps)
    }

    /// What held it back, in one sentence.
    pub fn why(&self) -> String {
        match self.next() {
            Next::Vram => format!("The VRAM was full {} % of the time.", self.vram),
            Next::Heat => format!("Heat slowed the GPU down {} % of the time.", self.heat),
            Next::Processor => {
                format!("The GPU waited for the processor {} % of the time.", self.processor)
            }
            Next::Power => format!("The GPU was at its watt limit {} % of the time.", self.power),
            Next::Cap => "A frame limit held it, and that is fine.".into(),
            Next::Nothing => "Nothing held it back for long.".into(),
        }
    }
}

/// Everything about one second of a game.
pub struct Second<'a> {
    pub frames: &'a Frames,
    pub stats: &'a Stats,
    /// What holds the game back, as far as we know it already.
    pub limit: Option<Limit>,
    pub mode: &'a str,
    pub setup: String,
    pub driver: &'a str,
}

/// Away from the game for this long means you are done.
const AWAY: Duration = Duration::from_secs(120);

/// The session that goes on right now. `fps`, `mhz` and the percents are still sums in here.
#[derive(Debug, Default)]
pub struct Live {
    sum: Option<Session>,
    last: Option<Instant>,
    /// You switched the mode in between, so these numbers belong to no setup.
    mixed: bool,
}

impl Live {
    /// One more second. Gives back the session before if this is another game.
    pub fn add(&mut self, now: Instant, s: Second) -> Option<Session> {
        let other = self.sum.as_ref().is_some_and(|o| o.program != s.frames.program);
        let before = if other { self.end() } else { None };
        let sum = self.sum.get_or_insert_with(|| Session {
            program: s.frames.program.clone(),
            setup: s.setup.clone(),
            mode: s.mode.into(),
            driver: s.driver.into(),
            ..Default::default()
        });
        self.last = Some(now);
        self.mixed |= sum.setup != s.setup;
        sum.secs += 1;
        sum.fps += f64::from(s.frames.fps);
        sum.low += f64::from(s.frames.low);
        if s.stats.load_pct.is_some_and(|l| l >= 90)
            && let Some(mhz) = s.stats.core_mhz
        {
            sum.full += 1;
            sum.mhz += f64::from(mhz);
        }
        match s.limit {
            Some(Limit::Processor) => sum.processor += 1,
            Some(Limit::Vram) => sum.vram += 1,
            Some(Limit::Cap(_)) => sum.cap += 1,
            _ => {}
        }
        match s.stats.brake {
            Some(Brake::Heat) => sum.heat += 1,
            Some(Brake::Power) => sum.power += 1,
            _ => {}
        }
        before
    }

    /// The finished session, once you are away for long enough.
    pub fn poll(&mut self, now: Instant) -> Option<Session> {
        let gone = self.last.is_some_and(|l| now.duration_since(l) >= AWAY);
        if gone { self.end() } else { None }
    }

    /// Ends it now and makes averages out of the sums.
    pub fn end(&mut self) -> Option<Session> {
        let mixed = std::mem::take(&mut self.mixed);
        self.last = None;
        let mut s = self.sum.take()?;
        let n = f64::from(s.secs.max(1));
        (s.fps, s.low) = (s.fps / n, s.low / n);
        s.mhz /= f64::from(s.full.max(1));
        for part in [&mut s.processor, &mut s.vram, &mut s.heat, &mut s.power, &mut s.cap] {
            *part = *part * 100 / s.secs.max(1);
        }
        if mixed {
            (s.mode, s.setup) = ("Mixed".into(), String::new());
        }
        s.day = crate::shared::unix_time() / 86_400;
        Some(s)
    }
}

/// Shorter than this is a look at the menu, not playing.
pub const ENOUGH_SECS: u32 = 5 * 60;
/// More than this only makes the file big.
const KEEP: usize = 200;

/// Adds a finished session. False if it was too short.
pub fn remember(list: &mut Vec<Session>, s: Session, enough: u32) -> bool {
    if s.secs < enough {
        return false;
    }
    list.push(s);
    if list.len() > KEEP {
        list.remove(0);
    }
    true
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cause {
    /// The old and the new driver.
    Driver(String, String),
    Heat,
    Unknown,
}

/// The same game with the same setup, but the GPU does not reach its old clock any more.
#[derive(Debug, Clone, PartialEq)]
pub struct Slower {
    pub program: String,
    pub percent: u32,
    pub cause: Cause,
}

const OLD: usize = 3;
const NEW: usize = 2;
/// Every session is a bit different. Less than this is normal.
const LOSS_PERCENT: f64 = 6.0;

/// Compares the last two sessions of the game you played last with the ones before.
/// Frames depend on the place in the game, but the clock of a full GPU does not.
pub fn slower(list: &[Session]) -> Option<Slower> {
    let last = list.last()?;
    let same: Vec<&Session> = list
        .iter()
        .filter(|s| s.program == last.program && s.setup == last.setup && !s.setup.is_empty())
        .filter(|s| s.full >= 120)
        .collect();
    if same.len() < OLD + NEW {
        return None;
    }
    let (old, new) = same.split_at(same.len() - NEW);
    let mut clocks: Vec<f64> = old.iter().map(|s| s.mhz).collect();
    clocks.sort_by(f64::total_cmp);
    let normal = clocks[clocks.len() / 2];
    // Both have to be slower. One bad evening can be a hot room.
    let best = new.iter().map(|s| s.mhz).fold(0.0, f64::max);
    let loss = (1.0 - best / normal) * 100.0;
    if loss < LOSS_PERCENT {
        return None;
    }
    let heat = |l: &[&Session]| l.iter().map(|s| s.heat).sum::<u32>() / l.len() as u32;
    let driver = &last.driver;
    let cause = match old.last() {
        Some(o)
            if new.iter().all(|s| s.driver == *driver)
                && old.iter().all(|s| s.driver != *driver) =>
        {
            Cause::Driver(o.driver.clone(), driver.clone())
        }
        _ if heat(new) >= heat(old) + 15 => Cause::Heat,
        _ => Cause::Unknown,
    };
    Some(Slower { program: last.program.clone(), percent: loss.round() as u32, cause })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(
        live: &mut Live,
        start: Instant,
        secs: u32,
        program: &str,
        setup: &str,
    ) -> Option<Session> {
        let frames = Frames { program: program.into(), fps: 80.0, low: 60.0 };
        let stats = Stats {
            load_pct: Some(95),
            core_mhz: Some(2400),
            brake: Some(Brake::Power),
            ..Default::default()
        };
        let mut before = None;
        for i in 0..secs {
            let limit = Some(if i % 2 == 0 { Limit::Processor } else { Limit::Gpu });
            let (setup, frames, stats) = (setup.to_owned(), &frames, &stats);
            let s = Second { frames, stats, limit, mode: "Gaming", setup, driver: "1" };
            before = live.add(start + Duration::from_secs(i.into()), s).or(before);
        }
        before
    }

    #[test]
    fn a_session_ends_when_you_leave() {
        let (mut live, start) = (Live::default(), Instant::now());
        assert!(play(&mut live, start, 3900, "a.exe", "x").is_none());
        let end = start + Duration::from_secs(3899);
        assert!(live.poll(end + Duration::from_secs(60)).is_none(), "only a short break");
        let s = live.poll(end + AWAY).unwrap();
        assert_eq!((s.secs, s.fps, s.low, s.mhz), (3900, 80.0, 60.0, 2400.0));
        assert_eq!((s.processor, s.power, s.heat), (50, 100, 0));
        assert_eq!(s.played(), "You played a.exe for 1 h 5 min at 80 fps.");
        assert_eq!(s.next(), Next::Processor);
        assert!(live.poll(end + AWAY * 2).is_none(), "only once");
    }

    #[test]
    fn another_game_starts_a_new_session() {
        let (mut live, start) = (Live::default(), Instant::now());
        play(&mut live, start, 400, "a.exe", "x");
        let first = play(&mut live, start, 10, "b.exe", "x").unwrap();
        assert_eq!((first.program.as_str(), first.secs), ("a.exe", 400));
        play(&mut live, start, 10, "b.exe", "y");
        let second = live.end().unwrap();
        assert!(second.setup.is_empty() && second.secs == 20, "two setups in one session");
        let mut list = vec![];
        assert!(remember(&mut list, first, 300) && !remember(&mut list, second, 300));
    }

    fn night(mhz: f64, driver: &str, heat: u32) -> Session {
        let (program, setup) = ("a.exe".into(), "x".into());
        Session {
            program,
            setup,
            mhz,
            driver: driver.into(),
            heat,
            full: 900,
            ..Default::default()
        }
    }

    #[test]
    fn a_slower_laptop_is_noticed_with_the_reason() {
        let good = [night(2400.0, "1", 5), night(2390.0, "1", 5), night(2420.0, "1", 5)];
        let with = |new: [Session; 2]| slower(&[&good[..], &new[..]].concat());
        let s = with([night(2150.0, "2", 5), night(2160.0, "2", 5)]).unwrap();
        assert_eq!((s.percent, s.cause), (10, Cause::Driver("1".into(), "2".into())));
        let s = with([night(2150.0, "1", 40), night(2160.0, "1", 45)]).unwrap();
        assert_eq!(s.cause, Cause::Heat);
        assert_eq!(with([night(2150.0, "1", 5), night(2395.0, "1", 5)]), None, "one bad evening");
        assert_eq!(with([night(2330.0, "1", 5), night(2340.0, "1", 5)]), None, "normal");
        let mut other = night(1900.0, "1", 5);
        other.setup = "y".into();
        assert_eq!(with([other.clone(), other]), None, "other values, other clock");
        assert_eq!(slower(&good), None);
    }
}
