//! Runs a contest between setups while you play. The contest decides, we do the switching.

use super::*;
use crate::contest::{Contest, Idea, NORMAL, Step, Turn};
use crate::profiles::Profile;

/// The first frame has to show up in this time.
const HELPER_TIME: Duration = Duration::from_secs(5);

pub(super) struct Compare {
    contest: Contest,
    /// What was on when you started. We go back to it if you stop.
    before: Profile,
    kind: Kind,
    fans: FanPlan,
    last_second: Instant,
}

impl Worker {
    pub(super) fn start_compare(
        &mut self,
        program: String,
        kind: Kind,
        profile: Profile,
        ideas: Vec<Idea>,
        fans: FanPlan,
    ) {
        // Tests should not take minutes.
        let turn = if self.is_pretend() { Turn { settle: 1, measure: 1 } } else { NORMAL };
        let wants_plan = ideas.contains(&Idea::HighestPower);
        let Some(contest) = Contest::new(turn, program, kind.name().into(), profile.clone(), ideas)
        else {
            return self.say(Mood::Info, "There is nothing left to try. Your setup has it all.");
        };
        if lock(&self.view).phase != Phase::Ready || !self.need_dog(true) {
            return;
        }
        if wants_plan {
            self.make_highest();
        }
        self.set(|v| {
            v.notice = None;
            v.report = None;
        });
        self.tell_dog(ToDog::CountFrames(true));
        self.compare =
            Some(Compare { contest, before: profile, kind, fans, last_second: Instant::now() });
        self.compare_apply();
    }

    /// The plan has to be there before its turn comes.
    fn make_highest(&mut self) {
        let there = |w: &Self| {
            let id = power_plan::id_of(Level::Highest);
            plans(&w.source).iter().any(|p| p.id.eq_ignore_ascii_case(id))
        };
        if !self.is_pretend() && !there(self) && power_plan::make_level(Level::Highest).is_err() {
            self.tell_dog(ToDog::MakePower(Level::Highest));
            let end = Instant::now() + Duration::from_secs(2);
            while !there(self) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.new_plans();
        self.tell_dog(ToDog::PlansChanged);
    }

    /// Turns on the setup that has its turn now.
    fn compare_apply(&mut self) {
        let Some(c) = &self.compare else { return };
        let (profile, kind, fans) = (c.contest.now(), c.kind, c.fans);
        let progress = c.contest.progress();
        self.set(|v| {
            v.phase = Phase::Comparing;
            v.comparing = Some(progress);
        });
        if let Err(e) = self.turn_on_quietly(&profile, kind, fans) {
            self.end_compare(Mood::Bad, format!("The test stopped. {e}"));
        }
    }

    /// Only values you kept before or calmer ones, so no countdown.
    fn turn_on_quietly(&mut self, p: &Profile, kind: Kind, fans: FanPlan) -> Result<(), String> {
        let want = {
            let v = lock(&self.view);
            p.to_settings(&v.controls, &v.plans)
        };
        let now = self.read().map_err(|e| e.to_string())?;
        self.mode_next = Some(kind);
        self.help = p.help(fans);
        self.tell_dog(ToDog::Help(self.help));
        let change = want.changes_from(&now);
        if change.is_empty() { Ok(()) } else { self.send_change(change, 60, true) }
    }

    /// Called with every new count of frames, about once per second.
    pub(super) fn compare_second(&mut self, f: Option<&Frames>) {
        let Some(c) = &mut self.compare else { return };
        c.last_second = Instant::now();
        let step = c.contest.second(f);
        let (progress, before) = (c.contest.progress(), c.before.clone());
        let (kind, fans) = (c.kind, c.fans);
        self.set(|v| v.comparing = Some(progress));
        match step {
            Step::Go => {}
            Step::Switch => self.compare_apply(),
            Step::Gone => self.stop_compare("The test stopped, because the game was gone."),
            Step::Done(report) => {
                self.compare = None;
                // After a comparison of two modes you go on with the one you had.
                let next = if report.saves { &report.winner } else { &before };
                let result = self.turn_on_quietly(next, kind, fans);
                let text = match report.found_something() {
                    _ if !report.saves => "The comparison is done.".into(),
                    true => format!("Found a better setup for {}.", report.program),
                    false => "Nothing was clearly faster. Your setup is already good.".into(),
                };
                self.set(|v| {
                    v.phase = Phase::Ready;
                    v.comparing = None;
                    v.report = Some(*report);
                });
                match result {
                    Ok(()) => self.after_quiet(Mood::Good, text),
                    Err(e) => self.say(Mood::Bad, e),
                }
                self.tell_dog(ToDog::CountFrames(self.count_frames));
            }
        }
    }

    /// The watchdog says "Gaming is on" in a moment. This text is more useful.
    fn after_quiet(&mut self, mood: Mood, text: String) {
        self.say(mood, text.clone());
        self.after_confirm = Some((mood, text, Instant::now()));
    }

    /// Without frames for a while the counter is dead, not the game.
    pub(super) fn compare_poll(&mut self) {
        let no_frames = lock(&self.view).no_frames.clone();
        let silent = |c: &Compare| c.last_second.elapsed() > HELPER_TIME * 3;
        if self.compare.as_ref().is_some_and(silent)
            || (self.compare.is_some() && no_frames.is_some())
        {
            let why = no_frames.unwrap_or_else(|| "no frames came in".into());
            self.stop_compare(&format!("The test can not count frames here: {why}."));
        }
    }

    pub(super) fn stop_compare(&mut self, text: &str) {
        let Some(c) = self.compare.take() else { return };
        let r = self.turn_on_quietly(&c.before, c.kind, c.fans);
        self.set(|v| {
            v.phase = Phase::Ready;
            v.comparing = None;
        });
        match r {
            Ok(()) => self.after_quiet(Mood::Info, text.into()),
            Err(e) => self.say(Mood::Bad, e),
        }
        self.tell_dog(ToDog::CountFrames(self.count_frames));
    }

    /// The old values are back already, or there is nobody left to ask.
    pub(super) fn end_compare(&mut self, mood: Mood, text: String) {
        if self.compare.take().is_none() {
            return;
        }
        self.set(|v| {
            v.phase = Phase::Ready;
            v.comparing = None;
        });
        self.say(mood, text);
        self.tell_dog(ToDog::CountFrames(self.count_frames));
    }
}
