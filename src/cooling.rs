//! Remembers how hot the GPU gets for its watts. If the same work makes it hotter than some
//! weeks ago, dust or old paste is the usual reason. You would not notice that by yourself.

use crate::gpu::Stats;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Average of one day, only from times with steady work.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Days since 1970.
    pub day: u64,
    pub watts: f64,
    pub temp: f64,
    pub minutes: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cooling {
    pub days: Vec<Day>,
}

const OLD_DAYS: usize = 4;
const NEW_DAYS: usize = 2;
/// One good day needs this much steady work.
const ENOUGH_MINUTES: u32 = 3;
/// About the temperature of a room. Heat above that grows with the watts.
const ROOM_C: f64 = 28.0;

/// Average watts and temperature, if the GPU worked hard and nothing moved for two minutes.
pub fn steady<'a>(list: impl Iterator<Item = (Duration, &'a Stats)>) -> Option<(f64, f64)> {
    let mut oldest = Duration::ZERO;
    let mut all = vec![];
    for (age, s) in list {
        if s.load_pct? < 80 {
            return None;
        }
        oldest = oldest.max(age);
        all.push((f64::from(s.power_mw?) / 1000.0, f64::from(s.temp_c?)));
    }
    if oldest < Duration::from_secs(110) || all.len() < 15 {
        return None;
    }
    let n = all.len() as f64;
    let (watts, temp) =
        (all.iter().map(|a| a.0).sum::<f64>() / n, all.iter().map(|a| a.1).sum::<f64>() / n);
    let calm = all.iter().all(|a| (a.0 - watts).abs() < watts * 0.2 && (a.1 - temp).abs() <= 3.0);
    (calm && watts > 10.0).then_some((watts, temp))
}

impl Cooling {
    /// One more minute of steady work.
    pub fn add(&mut self, day: u64, watts: f64, temp: f64) {
        if self.days.last().is_none_or(|d| d.day != day) {
            self.days.push(Day { day, watts: 0.0, temp: 0.0, minutes: 0 });
            // The oldest days are the ones we compare with, so throw away from the middle.
            if self.days.len() > 60 {
                self.days.remove(OLD_DAYS);
            }
        }
        if let Some(d) = self.days.last_mut() {
            let n = f64::from(d.minutes);
            d.watts = (d.watts * n + watts) / (n + 1.0);
            d.temp = (d.temp * n + temp) / (n + 1.0);
            d.minutes += 1;
        }
    }

    /// How many degrees hotter than in the beginning, for the same watts.
    pub fn hotter_by(&self) -> Option<f64> {
        let days: Vec<&Day> = self.days.iter().filter(|d| d.minutes >= ENOUGH_MINUTES).collect();
        if days.len() < OLD_DAYS + NEW_DAYS {
            return None;
        }
        let (old, new) = (&days[..OLD_DAYS], &days[days.len() - NEW_DAYS..]);
        let watts = old.iter().map(|d| d.watts).sum::<f64>() / OLD_DAYS as f64;
        let as_if = |list: &[&Day]| {
            list.iter().map(|d| ROOM_C + (d.temp - ROOM_C) * watts / d.watts).sum::<f64>()
                / list.len() as f64
        };
        Some(as_if(new) - as_if(old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(days: &[(f64, f64)]) -> Cooling {
        let mut c = Cooling::default();
        for (i, (watts, temp)) in days.iter().enumerate() {
            (0..5).for_each(|_| c.add(i as u64, *watts, *temp));
        }
        c
    }

    #[test]
    fn dust_shows_after_some_days() {
        let clean = [(70.0, 78.0); 4];
        let dusty = [&clean[..], &[(70.0, 86.0); 2]].concat();
        assert_eq!(fill(&dusty).hotter_by().map(f64::round), Some(8.0));
        // A laptop at its heat limit does not get hotter. It loses watts instead.
        let slower = [&clean[..], &[(60.0, 78.0); 2]].concat();
        assert!(fill(&slower).hotter_by().unwrap() > 7.0);
        assert!(fill(&[(70.0, 78.0); 8]).hotter_by().unwrap().abs() < 0.1);
        assert_eq!(fill(&clean).hotter_by(), None, "too early to say");
    }

    #[test]
    fn a_lighter_day_is_not_better_cooling() {
        let days =
            [(70.0, 78.0), (70.0, 78.0), (70.0, 78.0), (70.0, 78.0), (35.0, 53.0), (35.0, 53.0)];
        assert!(fill(&days).hotter_by().unwrap().abs() < 1.0);
    }

    #[test]
    fn only_steady_work_counts() {
        let s = |load, watts: u32, temp| Stats {
            load_pct: Some(load),
            power_mw: Some(watts * 1000),
            temp_c: Some(temp),
            ..Default::default()
        };
        let run = |list: &[Stats]| {
            steady(list.iter().enumerate().map(|(i, s)| (Duration::from_secs(i as u64 * 5), s)))
        };
        let calm = vec![s(95, 70, 80); 24];
        assert_eq!(run(&calm), Some((70.0, 80.0)));
        assert_eq!(run(&calm[..10]), None, "too short");
        let mut menu = calm.clone();
        menu[7] = s(20, 30, 70);
        assert_eq!(run(&menu), None);
        let mut warming = calm;
        warming[23] = s(95, 70, 70);
        assert_eq!(run(&warming), None, "still getting warm");
    }

    #[test]
    fn the_file_stays_small() {
        let mut c = Cooling::default();
        (0..500).for_each(|d| c.add(d, 70.0, 80.0));
        assert_eq!(c.days.len(), 60);
        assert_eq!((c.days[0].day, c.days[59].day), (0, 499));
    }
}
