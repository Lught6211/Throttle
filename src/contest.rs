//! Finds out which setup is really faster in your game. It switches back and forth between two
//! of them while you play and compares the frames. Nobody can feel a difference of 3 percent,
//! and two long runs are never the same. Many short turns are fair to both sides.

use crate::fans::FanPlan;
use crate::frames::Frames;
use crate::gpu::{CapRange, Volt};
use crate::limit::Limit;
use crate::os::power_plan::id_of;
use crate::profiles::{self, Profile};
use crate::shared::Level;

/// Who has a turn. This order is fair even if the game slowly gets heavier.
const TURNS: [bool; 8] = [false, true, true, false, false, true, true, false];
/// How long one turn takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    /// Seconds after a switch that do not count. The slow frames look back ten seconds.
    pub settle: u32,
    pub measure: u32,
}

pub const NORMAL: Turn = Turn { settle: 12, measure: 30 };
/// Without the game for this long, we stop.
const GONE: u32 = 15 * 60;
/// Smaller than this is not worth a word.
const SMALLEST: f64 = 0.01;
/// From the table of the t distribution: four pairs, 95 percent sure.
const SURE: f64 = 3.18;

/// Something that could help in a game. None of these pushes the GPU further than you did.
#[derive(Debug, Clone, PartialEq)]
pub enum Idea {
    TurboOff,
    /// The other way around, for a game that waits for the processor.
    TurboOn,
    FastCores,
    CalmOthers,
    FullFans,
    /// Our own power plan, the one without any brakes.
    HighestPower,
    /// Top speed of the processor in MHz, 0 is none. In a laptop both chips share heat and watts,
    /// so a slower processor can make the game faster.
    CpuLimit(u32),
    /// Top speed in MHz. Lower can be faster when the GPU is too hot.
    TopSpeed(u32),
    /// A whole other mode, to compare two of them.
    Mode(&'static str, Box<Profile>),
}

impl Idea {
    pub fn name(&self) -> String {
        match self {
            Idea::TurboOff => "Processor turbo off".into(),
            Idea::TurboOn => "Processor turbo on".into(),
            Idea::HighestPower => "Highest power plan".into(),
            Idea::FastCores => "Game on the fast cores".into(),
            Idea::CalmOthers => "Other programs save power".into(),
            Idea::FullFans => "Fans at full speed".into(),
            Idea::CpuLimit(0) => "Processor without a limit".into(),
            Idea::CpuLimit(v) => format!("Processor at most {:.1} GHz", f64::from(*v) / 1000.0),
            Idea::TopSpeed(v) => format!("GPU at most {v} MHz"),
            Idea::Mode(name, _) => (*name).into(),
        }
    }

    pub fn put_into(&self, p: &Profile) -> Profile {
        let mut p = p.clone();
        match self {
            Idea::TurboOff => p.calm_cpu = true,
            Idea::TurboOn => p.calm_cpu = false,
            Idea::HighestPower => p.plan = Some(id_of(Level::Highest).into()),
            Idea::FastCores => p.fast_cores = true,
            Idea::CalmOthers => p.calm_others = true,
            Idea::FullFans => p.fan_plan = Some(FanPlan::Full),
            Idea::CpuLimit(v) => p.cpu_mhz = Some(*v).filter(|v| *v != 0),
            Idea::TopSpeed(v) => p.limit = profiles::Limit::Mhz(*v),
            Idea::Mode(_, other) => p = (**other).clone(),
        }
        p
    }
}

/// What this PC can do, so we do not waste time on the rest.
#[derive(Debug, Clone, Copy, Default)]
pub struct Can {
    pub turbo: bool,
    /// The clock of the processor while you play, if both chips share the cooling.
    pub cpu_mhz: Option<u32>,
    pub fast_cores: bool,
    pub calm_others: bool,
    pub full_fans: bool,
    pub highest_power: bool,
    pub cap: Option<CapRange>,
    /// The clock of the GPU while you play.
    pub core_mhz: Option<u32>,
}

/// Everything that is not in the setup yet. `limit` is what holds the game back, if we know it.
pub fn ideas(p: &Profile, can: &Can, limit: Option<Limit>) -> Vec<Idea> {
    // Then these would only make it worse or do nothing.
    let waits = matches!(limit, Some(Limit::Processor | Limit::Vram));
    let mut all = vec![];
    let mut add = |ok: bool, i: Idea| {
        if ok {
            all.push(i);
        }
    };
    // The mild one first. If that wins, the next one has to beat it.
    for percent in [85, 70] {
        let mhz = can.cpu_mhz.map_or(0, |v| v * percent / 100 / 100 * 100);
        let new = mhz >= 1500 && p.cpu_mhz.is_none_or(|now| mhz < now);
        add(new && !p.calm_cpu && !waits, Idea::CpuLimit(mhz));
    }
    add(p.cpu_mhz.is_some() && waits, Idea::CpuLimit(0));
    add(can.turbo && !p.calm_cpu && !waits, Idea::TurboOff);
    // Somebody may have turned it off by hand without a test.
    add(can.turbo && p.calm_cpu, Idea::TurboOn);
    add(can.fast_cores && !p.fast_cores, Idea::FastCores);
    add(can.calm_others && !p.calm_others, Idea::CalmOthers);
    let has = p.plan.as_deref() == Some(id_of(Level::Highest));
    add(can.highest_power && !has, Idea::HighestPower);
    add(can.full_fans && p.fan_plan != Some(FanPlan::Full), Idea::FullFans);
    let now = match p.volt {
        Volt::At { mhz, .. } => Some(mhz),
        Volt::Off => can.core_mhz,
    };
    if let (Some(r), Some(now)) = (can.cap, now) {
        let v = now * 95 / 100 / 15 * 15;
        add(v > r.max / 3 && !waits, Idea::TopSpeed(v.clamp(r.min, r.max)));
    }
    all
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Faster,
    Slower,
    /// Too close to tell.
    Same,
}

/// How one idea did, in percent.
#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    pub name: String,
    pub fps: f64,
    pub low: f64,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub program: String,
    pub rounds: Vec<Round>,
    /// The best setup we found.
    pub winner: Profile,
    /// Average frames per second with the setup from before.
    pub fps: f64,
    /// Name of the setup you started with.
    pub start: String,
    /// The winner becomes the setup of this game. Not after comparing two modes.
    pub saves: bool,
}

impl Report {
    pub fn found_something(&self) -> bool {
        self.rounds.iter().any(|r| r.verdict == Verdict::Faster)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Go,
    /// Turn on what `now` says.
    Switch,
    Done(Box<Report>),
    /// The game did not come back.
    Gone,
}

/// For the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub program: String,
    pub idea: String,
    /// The new idea has its turn. Otherwise it is the old setup.
    pub idea_is_on: bool,
    pub round: usize,
    pub rounds: usize,
    /// 0 to 1.
    pub done: f32,
    /// Nothing counts while the game is not in front.
    pub paused: bool,
    pub report: Vec<Round>,
}

pub struct Contest {
    turn: Turn,
    program: String,
    start: String,
    best: Profile,
    ideas: Vec<Idea>,
    /// Which idea and which turn.
    at: (usize, usize),
    /// Seconds in this turn that passed, also the ones that do not count.
    secs: u32,
    away: u32,
    sum: (f64, f64),
    /// Averages of the finished turns.
    turns: Vec<(f64, f64)>,
    rounds: Vec<Round>,
    first_fps: Vec<f64>,
}

impl Contest {
    /// None if there is nothing to try.
    pub fn new(
        turn: Turn,
        program: String,
        start: String,
        best: Profile,
        ideas: Vec<Idea>,
    ) -> Option<Self> {
        (!ideas.is_empty()).then(|| Self {
            turn,
            program,
            start,
            best,
            ideas,
            at: (0, 0),
            secs: 0,
            away: 0,
            sum: (0.0, 0.0),
            turns: vec![],
            rounds: vec![],
            first_fps: vec![],
        })
    }

    fn idea_is_on(&self) -> bool {
        TURNS[self.at.1]
    }

    /// The setup that has to be on in this moment.
    pub fn now(&self) -> Profile {
        match self.idea_is_on() {
            true => self.ideas[self.at.0].put_into(&self.best),
            false => self.best.clone(),
        }
    }

    pub fn progress(&self) -> Progress {
        let turn = (self.secs as f32 / (self.turn.settle + self.turn.measure) as f32).min(1.0);
        let all = (self.ideas.len() * TURNS.len()) as f32;
        // After the last round there is no next idea.
        let idea = self.at.0.min(self.ideas.len() - 1);
        Progress {
            program: self.program.clone(),
            idea: self.ideas[idea].name(),
            idea_is_on: self.idea_is_on(),
            round: idea + 1,
            rounds: self.ideas.len(),
            done: ((self.at.0 * TURNS.len() + self.at.1) as f32 + turn) / all,
            paused: self.away > 2,
            report: self.rounds.clone(),
        }
    }

    pub fn minutes(ideas: usize) -> usize {
        (ideas * TURNS.len() * (NORMAL.settle + NORMAL.measure) as usize).div_ceil(60)
    }

    /// Call this once per second with the frames of the program in front.
    pub fn second(&mut self, f: Option<&Frames>) -> Step {
        let Some(f) = f.filter(|f| f.program.eq_ignore_ascii_case(&self.program)) else {
            self.away += 1;
            // The first seconds back in the game are not normal either.
            self.secs = self.secs.min(self.turn.settle / 2);
            self.sum = (0.0, 0.0);
            return if self.away > GONE { Step::Gone } else { Step::Go };
        };
        self.away = 0;
        self.secs += 1;
        if self.secs <= self.turn.settle {
            return Step::Go;
        }
        self.sum.0 += f64::from(f.fps);
        self.sum.1 += f64::from(f.low);
        if self.secs < self.turn.settle + self.turn.measure {
            return Step::Go;
        }
        let n = f64::from(self.turn.measure);
        self.turns.push((self.sum.0 / n, self.sum.1 / n));
        self.sum = (0.0, 0.0);
        self.secs = 0;
        let was_on = self.idea_is_on();
        self.at.1 += 1;
        if self.at.1 < TURNS.len() {
            return if self.idea_is_on() == was_on { Step::Go } else { Step::Switch };
        }
        self.end_round();
        self.at = (self.at.0 + 1, 0);
        if self.at.0 < self.ideas.len() {
            return Step::Switch;
        }
        Step::Done(Box::new(Report {
            program: self.program.clone(),
            rounds: std::mem::take(&mut self.rounds),
            winner: self.best.clone(),
            fps: self.first_fps.iter().sum::<f64>() / self.first_fps.len().max(1) as f64,
            start: self.start.clone(),
            saves: !self.ideas.iter().any(|i| matches!(i, Idea::Mode(..))),
        }))
    }

    fn end_round(&mut self) {
        let turns = std::mem::take(&mut self.turns);
        // Turn one and two are a pair, three and four, and so on. One of each side.
        let pairs: Vec<[(f64, f64); 2]> = turns
            .as_chunks::<2>()
            .0
            .iter()
            .zip(TURNS.as_chunks::<2>().0)
            .map(|(t, on)| if on[0] { [t[1], t[0]] } else { [t[0], t[1]] })
            .collect();
        if self.first_fps.is_empty() {
            self.first_fps = pairs.iter().map(|p| p[0].0).collect();
        }
        let idea = &self.ideas[self.at.0];
        // Smooth counts as much as fast.
        let score = |t: (f64, f64)| (t.0 + t.1) / 2.0;
        let verdict = judge(&pairs.iter().map(|p| (score(p[0]), score(p[1]))).collect::<Vec<_>>());
        let percent = |part: fn(&(f64, f64)) -> f64| {
            let sum = |side: usize| pairs.iter().map(|p| part(&p[side])).sum::<f64>();
            (sum(1) / sum(0).max(0.001) - 1.0) * 100.0
        };
        self.rounds.push(Round {
            name: idea.name(),
            fps: percent(|t| t.0),
            low: percent(|t| t.1),
            verdict,
        });
        if verdict == Verdict::Faster {
            self.best = idea.put_into(&self.best);
        }
    }
}

/// Is the second number of each pair really different, or is it just noise?
fn judge(pairs: &[(f64, f64)]) -> Verdict {
    let n = pairs.len() as f64;
    let d: Vec<f64> = pairs.iter().map(|(a, b)| (b.max(0.001) / a.max(0.001)).ln()).collect();
    let mean = d.iter().sum::<f64>() / n;
    let spread = (d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
    let limit = (SURE * spread / n.sqrt()).max(SMALLEST);
    match mean {
        m if m > limit => Verdict::Faster,
        m if m < -limit => Verdict::Slower,
        _ => Verdict::Same,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Kind;

    fn gaming() -> Profile {
        Profile::built_in(Kind::Gaming)
    }

    /// Plays a whole contest. `fps` says how fast the game runs with a setup at a moment.
    fn play(ideas: Vec<Idea>, fps: impl Fn(&Profile, u32) -> f32) -> (Report, u32) {
        let mut c =
            Contest::new(NORMAL, "game.exe".into(), "Gaming".into(), gaming(), ideas).unwrap();
        let mut on = c.now();
        for t in 0..100_000 {
            assert_eq!(on, c.now(), "every change has to be announced");
            assert!((0.0..=1.0).contains(&c.progress().done));
            let v = fps(&on, t);
            match c.second(Some(&Frames { program: "Game.exe".into(), fps: v, low: v * 0.7 })) {
                Step::Go => {}
                Step::Switch => on = c.now(),
                Step::Done(r) => {
                    assert_eq!(c.progress().done, 1.0);
                    return (*r, t);
                }
                Step::Gone => panic!("the game was there"),
            }
        }
        panic!("never ends");
    }

    /// Numbers that jump around but are the same in every run.
    fn noise(t: u32) -> f32 {
        ((t.wrapping_mul(2_654_435_761) >> 16) % 100) as f32 / 100.0 - 0.5
    }

    #[test]
    fn a_real_win_is_found_and_kept() {
        let ideas = vec![Idea::TurboOff, Idea::CalmOthers];
        let (r, secs) = play(ideas, |p, t| {
            let turbo = if p.calm_cpu { 4.0 } else { 0.0 };
            let others = if p.calm_others { -5.0 } else { 0.0 };
            90.0 + turbo + others + noise(t) * 8.0
        });
        assert_eq!(r.rounds[0].verdict, Verdict::Faster);
        assert!((3.0..6.0).contains(&r.rounds[0].fps), "{:?}", r.rounds);
        assert_eq!(r.rounds[1].verdict, Verdict::Slower);
        assert!(r.winner.calm_cpu && !r.winner.calm_others);
        assert!((88.0..92.0).contains(&r.fps));
        assert_eq!(secs as usize / 60 + 1, Contest::minutes(2));
    }

    #[test]
    fn noise_is_never_called_a_win() {
        // The game slowly gets heavier and jumps around, but the setup makes no difference.
        let (r, _) = play(vec![Idea::TurboOff], |_, t| 100.0 - t as f32 / 40.0 + noise(t) * 20.0);
        assert_eq!(r.rounds[0].verdict, Verdict::Same, "{:?}", r.rounds);
        assert!(!r.found_something());
        assert_eq!(r.winner, gaming());
    }

    #[test]
    fn the_clock_stops_outside_of_the_game() {
        let ideas = vec![Idea::TurboOff];
        let mut c =
            Contest::new(NORMAL, "game.exe".into(), "Gaming".into(), gaming(), ideas).unwrap();
        for _ in 0..30 {
            c.second(Some(&Frames { program: "game.exe".into(), fps: 60.0, low: 50.0 }));
        }
        let before = c.progress().done;
        for _ in 0..100 {
            let other = Frames { program: "chrome.exe".into(), fps: 144.0, low: 140.0 };
            assert_eq!(c.second(Some(&other)), Step::Go);
        }
        assert!(c.progress().paused && c.progress().done <= before);
        let end = (0..2000).map(|_| c.second(None)).find(|s| *s != Step::Go);
        assert_eq!(end, Some(Step::Gone));
    }

    #[test]
    fn only_ideas_that_can_help_here() {
        let mut p = gaming();
        p.calm_cpu = true;
        let can = Can {
            turbo: true,
            calm_others: true,
            cap: Some(CapRange { min: 210, max: 3105 }),
            core_mhz: Some(2100),
            ..Default::default()
        };
        assert_eq!(
            ideas(&p, &can, None),
            [Idea::TurboOn, Idea::CalmOthers, Idea::TopSpeed(1995)],
            "turbo may be off by hand, so that gets tested too"
        );
        assert_eq!(ideas(&p, &Can::default(), None), []);
        p.volt = Volt::At { mv: 800, mhz: 1905 };
        assert_eq!(ideas(&p, &can, None)[2], Idea::TopSpeed(1800), "below the undervolt");
    }

    #[test]
    fn a_laptop_looks_for_the_balance_between_both_chips() {
        let can = Can { turbo: true, cpu_mhz: Some(4450), ..Default::default() };
        let mut p = gaming();
        let list = ideas(&p, &can, Some(Limit::Gpu));
        assert_eq!(list, [Idea::CpuLimit(3700), Idea::CpuLimit(3100), Idea::TurboOff]);
        assert!(!ideas(&p, &can, Some(Limit::Processor)).contains(&Idea::CpuLimit(3700)));
        p = list[0].put_into(&p);
        assert_eq!(p.cpu_mhz, Some(3700));
        assert_eq!(ideas(&p, &can, None)[0], Idea::CpuLimit(3100), "only lower ones are new");
        assert_eq!(ideas(&p, &can, Some(Limit::Processor)), [Idea::CpuLimit(0)]);
        assert_eq!(Idea::CpuLimit(0).put_into(&p).cpu_mhz, None);
    }

    #[test]
    fn a_game_that_waits_for_the_processor_gets_more_processor() {
        let mut p = gaming();
        p.calm_cpu = true;
        p.plan = None;
        let can = Can {
            turbo: true,
            fast_cores: true,
            highest_power: true,
            cap: Some(CapRange { min: 210, max: 3105 }),
            core_mhz: Some(2100),
            ..Default::default()
        };
        let list = ideas(&p, &can, Some(Limit::Processor));
        assert_eq!(list, [Idea::TurboOn, Idea::FastCores, Idea::HighestPower]);
        let done = list.iter().fold(p, |p, i| i.put_into(&p));
        assert!(!done.calm_cpu && done.fast_cores);
        assert_eq!(ideas(&done, &can, Some(Limit::Processor)), []);
        assert_eq!(ideas(&done, &can, Some(Limit::Gpu))[0], Idea::TurboOff);
    }
}
