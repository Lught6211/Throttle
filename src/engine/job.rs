//! Auto optimize, step by step. Each step changes the offsets through the watchdog,
//! runs the GPU test and asks the tuner what to do next.

use super::*;
use crate::gpu::{Cap, Fan, Volt};
use crate::os;
use crate::profiles::Kind;
use crate::store::Trying;
use crate::tune::logic::{Best, Load, Next, Outcome, Plan as TunePlan, Try, Tuner};
use crate::tune::prove::{Gain, Prover};
use crate::tune::runner::Test;
use crate::tune::stress::Card;
use crate::tune::volt::VoltTuner;

/// The driver gets a moment to settle after each change and after a crash.
const SETTLE: Duration = Duration::from_millis(700);
const AFTER_CRASH: Duration = Duration::from_secs(4);
/// Hotter than this and we stop.
const TOO_HOT_C: u32 = 92;
/// Time to look at the result at the end.
const LOOK_SECS: u64 = 60;

/// What the window shows while it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub stage: &'static str,
    pub part: Part,
    /// 0 to 1.
    pub done: f32,
    pub core_mhz: i32,
    pub mem_mhz: i32,
    pub cap_mhz: Option<u32>,
    pub volt: Volt,
}

/// What the scan is busy with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Clocks,
    Voltage,
    Proof,
}

/// The two searches and the last check. All say what to try next and learn from the result.
enum Search {
    Clocks(Tuner),
    Voltage(VoltTuner),
    Proof(Prover),
}

impl Search {
    fn watch(&mut self, s: &Stats) {
        match self {
            Search::Clocks(t) => t.watch(s),
            Search::Voltage(t) => t.watch(s),
            Search::Proof(_) => {}
        }
    }

    fn stage_name(&self) -> &'static str {
        match self {
            Search::Clocks(t) => t.stage_name(),
            Search::Voltage(t) => t.stage_name(),
            Search::Proof(t) => t.stage_name(),
        }
    }

    fn progress(&self) -> f32 {
        match self {
            Search::Clocks(t) => t.progress(),
            Search::Voltage(t) => t.progress(),
            Search::Proof(t) => t.progress(),
        }
    }

    fn next(&mut self, o: Outcome) -> Next {
        match self {
            Search::Clocks(t) => t.next(o),
            Search::Voltage(t) => t.next(o),
            Search::Proof(t) => t.next(o),
        }
    }
}

enum Step {
    /// Waiting for the watchdog to write the values.
    Applying,
    /// Wait until this time, then test.
    TestAt(Instant),
    /// Wait until this time, then write the values.
    ApplyAt(Instant),
    Testing(Test),
}

pub(super) struct Job {
    tuner: Search,
    now: Try,
    step: Step,
    /// Everything apart from the offsets: full power and no limits, like in the Gaming mode.
    base: Settings,
    card: Card,
    /// How long the long and the short tests take.
    secs: (u32, u32),
    /// Look for the lowest voltage after the clocks.
    volt_next: bool,
    /// Measure against factory settings at the end.
    prove: bool,
    /// The clocks we found before the search for the voltage began.
    clocks: Option<Best>,
}

impl Job {
    fn progress(&self) -> f32 {
        // Where this part starts and ends on the bar.
        let (from, to) = match (self.part(), self.volt_next, self.prove) {
            (Part::Clocks, true, _) => (0.0, 0.6),
            (Part::Clocks, _, true) => (0.0, 0.85),
            (Part::Voltage, _, true) => (0.6, 0.85),
            (Part::Proof, ..) => (0.85, 1.0),
            _ => (0.0, 1.0),
        };
        from + self.tuner.progress() * (to - from)
    }

    fn part(&self) -> Part {
        match self.tuner {
            Search::Clocks(_) => Part::Clocks,
            Search::Voltage(_) => Part::Voltage,
            Search::Proof(_) => Part::Proof,
        }
    }
}

impl Worker {
    pub(super) fn start_optimize(&mut self, volt: bool) {
        self.start_job(None);
        let can = lock(&self.view).controls.has(Control::Volt);
        if let Some(j) = &mut self.job {
            j.volt_next = volt && can;
            j.prove = true;
        }
    }

    pub(super) fn start_voltage(&mut self, core_mhz: i32, mem_mhz: i32, cap_mhz: Option<u32>) {
        let volt = Volt::Off;
        let clocks = Try { core_mhz, mem_mhz, cap_mhz, volt, load: Load::Both, secs: 45 };
        self.start_job(Some(clocks));
    }

    /// Without clocks this looks for the best ones. With clocks it looks for the lowest voltage.
    fn start_job(&mut self, clocks: Option<Try>) {
        let (info, controls, ready) = {
            let v = lock(&self.view);
            (v.info.clone(), v.controls.clone(), v.phase == Phase::Ready)
        };
        let Some(info) = info.filter(|_| ready) else { return };
        if !controls.has(Control::Core) && !controls.has(Control::Mem) {
            return self.say(
                Mood::Info,
                "Your driver does not allow clock changes, so there is nothing to optimize.",
            );
        }
        if os::on_battery() {
            return self
                .say(Mood::Info, "Plug in the charger first. On battery the GPU is much slower.");
        }
        if !self.need_dog(true) {
            return;
        }
        let controls = lock(&self.view).controls.clone();
        // The whole scan is worth little if the laptop holds the GPU down.
        let low = lock(&self.view).stats.has_low_limit();
        if low && controls.boost.yes().is_some() {
            self.tell_dog(ToDog::WakeWatts);
        }
        let bad = self.store.crashed(&info.uuid);
        let mut plan = TunePlan::new(
            controls.core.yes(),
            controls.mem.yes(),
            controls.cap.yes(),
            bad.core_mhz,
            bad.mem_mhz,
        );
        let mut card = Card::from_nvml(info.pci_id);
        if self.is_pretend() {
            // Tests should not take minutes, and any Vulkan driver will do.
            (plan.short_secs, plan.cap_secs, plan.long_secs) = (1, 1, 1);
            card = Card::Any;
        }
        let short = if self.is_pretend() { 1 } else { 15 };
        let secs = (plan.long_secs, short);
        let base = Settings {
            power_mw: controls.power.yes().map(|r| r.max_mw),
            fans: controls.fan.yes().map(|r| vec![Fan::Auto; r.count as usize]),
            cap: controls.cap.yes().map(|_| Cap::Off),
            plan: lock(&self.view)
                .plans
                .iter()
                .find(|p| p.id == power_plan::HIGH_PERFORMANCE)
                .map(|p| p.id.clone()),
            ..Default::default()
        };
        let (now, tuner) = match (clocks, controls.volt.yes()) {
            (None, _) => {
                let t = Tuner::new(plan);
                (t.first(), Search::Clocks(t))
            }
            (Some(base), Some(range)) => {
                let base = Try { secs: plan.long_secs, ..base };
                let t = VoltTuner::new(base, *range, bad.mv, short);
                (t.first(), Search::Voltage(t))
            }
            (Some(_), None) => {
                let why = controls.reason(Control::Volt).unwrap_or_default();
                return self
                    .say(Mood::Info, format!("The voltage can not be changed here: {why}."));
            }
        };
        self.set(|v| {
            v.notice = None;
            v.found = None;
            v.gain = None;
        });
        let step = Step::Applying;
        let (volt_next, prove, clocks) = (false, false, None);
        self.job = Some(Job { now, tuner, step, base, card, secs, volt_next, prove, clocks });
        self.job_apply();
    }

    pub(super) fn is_pretend(&self) -> bool {
        #[cfg(debug_assertions)]
        return matches!(self.source, Source::Sim(_));
        #[cfg(not(debug_assertions))]
        false
    }

    /// Stops and puts back what was on before.
    pub(super) fn stop_job(&mut self, text: Option<(Mood, String)>) {
        if self.job.take().is_none() {
            return;
        }
        let _ = self.store.set_trying(None);
        self.set(|v| {
            v.tuning = None;
            v.phase = Phase::Busy("Putting the old settings back");
        });
        self.after_restore = text;
        self.tell_dog(ToDog::Undo);
        // Nothing was changed yet, so there will be no answer.
        if self.session.is_empty() && !lock(&self.view).on {
            self.set(|v| v.phase = Phase::Ready);
            if let Some((mood, text)) = self.after_restore.take() {
                self.say(mood, text);
            }
        }
    }

    /// Writes the values of the current step.
    fn job_apply(&mut self) {
        let Some(job) = &mut self.job else { return };
        let progress = Progress {
            stage: job.tuner.stage_name(),
            part: job.part(),
            done: job.progress(),
            core_mhz: job.now.core_mhz,
            mem_mhz: job.now.mem_mhz,
            cap_mhz: job.now.cap_mhz,
            volt: job.now.volt,
        };
        let factory = matches!(&job.tuner, Search::Proof(p) if p.is_factory());
        let mut want = match factory {
            true => lock(&self.view).controls.defaults().gpu_part(),
            false => job.base.clone(),
        };
        want.core_mhz = Some(job.now.core_mhz);
        want.mem_mhz = Some(job.now.mem_mhz);
        want.cap = Some(job.now.cap_mhz.map_or(Cap::Off, Cap::Mhz));
        want.volt = Some(job.now.volt);
        let secs = u64::from(job.now.secs) + 40;
        let trying = Trying {
            gpu: String::new(),
            core_mhz: job.now.core_mhz,
            mem_mhz: job.now.mem_mhz,
            load: job.now.load,
            volt: job.now.volt,
        };
        self.set(|v| {
            v.phase = Phase::Tuning;
            v.tuning = Some(progress);
        });
        let controls = lock(&self.view).controls.clone();
        let want = want.without_unsupported(&controls);
        let change = match self.read() {
            Ok(now) => want.changes_from(&now),
            Err(e) => {
                return self.stop_job(Some((Mood::Bad, format!("Auto optimize stopped: {e}."))));
            }
        };
        // Written to disk first. If the PC goes down now, we know why at the next start.
        let _ = self.store.set_trying(Some(&Trying { gpu: self.gpu_id(), ..trying }));
        if change.is_empty() {
            self.job_step(Step::TestAt(Instant::now()));
            return;
        }
        if let Err(e) = self.send_change(change, secs, false) {
            return self.stop_job(Some((Mood::Bad, e)));
        }
        self.job_step(Step::Applying);
    }

    fn job_step(&mut self, step: Step) {
        if let Some(j) = &mut self.job {
            j.step = step;
        }
    }

    /// The watchdog wrote the values.
    pub(super) fn job_applied(&mut self) {
        self.job_step(Step::TestAt(Instant::now() + SETTLE));
    }

    /// The watchdog had to put the old values back in the middle of a step.
    pub(super) fn job_restored(&mut self, why: &Why) {
        match why {
            Why::DriverReset | Why::ValuesChanged => self.job_result(Outcome::Crashed),
            other => {
                // The old values are already back.
                self.job = None;
                let _ = self.store.set_trying(None);
                self.set(|v| {
                    v.tuning = None;
                    v.phase = Phase::Ready;
                });
                self.say(Mood::Bad, format!("Auto optimize stopped. {}", other.text()));
            }
        }
    }

    /// Called all the time. Moves the job forward when something is due.
    pub(super) fn job_poll(&mut self) {
        let stats = lock(&self.view).stats.clone();
        let hot = stats.temp_c.is_some_and(|t| t >= TOO_HOT_C);
        let Some(job) = &mut self.job else { return };
        if matches!(job.step, Step::Testing(_)) {
            job.tuner.watch(&stats);
        }
        if hot {
            return self.stop_job(Some((
                Mood::Bad,
                format!("Auto optimize stopped because the GPU reached {TOO_HOT_C} °C. Clean the fans or lift the laptop, then try again."),
            )));
        }
        let now = Instant::now();
        match &mut job.step {
            Step::Applying => {}
            Step::ApplyAt(at) if now >= *at => self.job_apply(),
            Step::TestAt(at) if now >= *at => {
                match Test::start(&self.exe, job.card, job.now.load, job.now.secs) {
                    Ok(t) => job.step = Step::Testing(t),
                    Err(e) => self.stop_job(Some((Mood::Bad, format!("{e}.")))),
                }
            }
            Step::Testing(test) => match test.poll() {
                None => {}
                Some(Ok(o)) => {
                    let o = self.pretend_outcome(o);
                    self.job_result(o);
                }
                Some(Err(e)) => self.stop_job(Some((Mood::Bad, format!("{e}.")))),
            },
            _ => {}
        }
    }

    /// The pretend GPU can not really fail, so its file says what would happen.
    fn pretend_outcome(&self, o: Outcome) -> Outcome {
        #[cfg(debug_assertions)]
        if let Source::Sim(path) = &self.source
            && let Some(s) = crate::gpu::sim::SimState::load(path)
        {
            return s.outcome();
        }
        o
    }

    fn job_result(&mut self, o: Outcome) {
        let Some(job) = &mut self.job else { return };
        let _ = self.store.set_trying(None);
        // Dropping an old test also ends its process.
        job.step = Step::Applying;
        match job.tuner.next(o) {
            Next::Try(t) => {
                job.now = t;
                let wait = if o == Outcome::Crashed { AFTER_CRASH } else { Duration::ZERO };
                job.step = Step::ApplyAt(Instant::now() + wait);
            }
            Next::Done(best) => self.job_done(best),
            // The clocks passed their test, but not this one. Games would crash sooner or later.
            Next::Broken if job.clocks.is_some() => {
                let c = Best { volt: Volt::Off, ..job.clocks.unwrap_or_default() };
                let less = Best {
                    core_mhz: (c.core_mhz - 30).max(0),
                    mem_mhz: (c.mem_mhz - 200).max(0),
                    ..c
                };
                self.set(|v| v.found = Some(less));
                self.stop_job(Some((
                    Mood::Info,
                    "The new clocks were a bit too high in the second test, so Gaming got lower ones. Click Gaming to try them.".into(),
                )));
            }
            Next::Broken => self.stop_job(Some((
                Mood::Bad,
                "The GPU already makes mistakes with factory settings. Do not overclock it. Check the temperature and the driver first.".into(),
            ))),
        }
    }

    fn job_done(&mut self, best: Best) {
        let voltage = matches!(self.job, Some(Job { tuner: Search::Voltage(_), .. }));
        if self.volt_after(best) {
            return;
        }
        let clocks = self.job.as_ref().and_then(|j| j.clocks);
        // No room for less voltage, but the clocks are still good.
        let winner = clocks.filter(|_| best.volt == Volt::Off).unwrap_or(best);
        if self.prove(winner) {
            return;
        }
        if voltage
            && best.volt == Volt::Off
            && clocks.is_some_and(|c| c.core_mhz != 0 || c.mem_mhz != 0)
        {
            return self.stop_job(Some((
                Mood::Good,
                "Gaming has the best clocks for your GPU now. It needs all of its voltage, so that stays. Click Gaming to turn it on.".into(),
            )));
        }
        if voltage && best.volt == Volt::Off {
            return self.stop_job(Some((
                Mood::Info,
                "Your GPU needs all of its voltage, so nothing was changed.".into(),
            )));
        }
        if !voltage && best.core_mhz == 0 && best.mem_mhz == 0 {
            self.set(|v| v.found = Some(best));
            return self.stop_job(Some((
                Mood::Info,
                "Your GPU has no safe room to go faster, so factory clocks are the best for it."
                    .into(),
            )));
        }
        let proved = matches!(self.job, Some(Job { tuner: Search::Proof(_), .. }));
        self.job = None;
        self.mode_next = Some(Kind::Gaming);
        self.set(|v| {
            v.tuning = None;
            v.found = Some(best);
            v.gain = proved.then_some(Gain { core: best.core_gain, mem: best.mem_gain });
            v.phase = Phase::Busy("Almost done");
        });
        // The values are on already. Now it is your turn to look at them.
        self.tell_dog(ToDog::AskAgain { confirm_secs: LOOK_SECS });
    }

    /// Measures the result against factory settings. False if there is nothing to measure.
    fn prove(&mut self, best: Best) -> bool {
        let same = best.core_mhz == 0 && best.mem_mhz == 0 && best.volt == Volt::Off;
        let Some(job) = self.job.as_mut().filter(|j| j.prove && !same) else { return false };
        let p = Prover::new(best, job.secs.1 * 2);
        job.prove = false;
        job.now = p.first();
        job.tuner = Search::Proof(p);
        job.step = Step::ApplyAt(Instant::now());
        job.clocks = Some(best);
        true
    }

    /// Goes on with the search for the lowest voltage. False if nobody asked for that.
    fn volt_after(&mut self, best: Best) -> bool {
        let range = lock(&self.view).controls.volt.yes().copied();
        let crashed = self.store.crashed(&self.gpu_id()).mv;
        let Some((job, range)) = self.job.as_mut().filter(|j| j.volt_next).zip(range) else {
            return false;
        };
        let (secs, short) = job.secs;
        let (core_mhz, mem_mhz) = (best.core_mhz, best.mem_mhz);
        // Less voltage holds the heat down by itself, so the top speed is not needed here.
        let base =
            Try { core_mhz, mem_mhz, cap_mhz: None, volt: Volt::Off, load: Load::Both, secs };
        let t = VoltTuner::new(base, range, crashed, short);
        job.now = t.first();
        job.tuner = Search::Voltage(t);
        job.step = Step::ApplyAt(Instant::now());
        job.volt_next = false;
        job.clocks = Some(best);
        // The window saves the clocks right away, whatever happens next.
        self.set(|v| v.found = Some(best));
        true
    }

    /// If the PC went down during a test, remember these values as too high.
    pub(super) fn look_for_crash(&mut self) {
        let Some(t) = self.store.trying() else { return };
        let _ = self.store.set_trying(None);
        if t.gpu != self.gpu_id() || (t.core_mhz == 0 && t.mem_mhz == 0 && t.volt == Volt::Off) {
            return;
        }
        let mut c = self.store.crashed(&t.gpu);
        if let Volt::At { mv, .. } = t.volt {
            c.mv = Some(c.mv.map_or(mv, |old| old.max(mv)));
            let _ = self.store.set_crashed(&c);
            return self.say(
                Mood::Info,
                format!("The PC went down at {mv} mV. The search stays above that from now on, so you can start it again."),
            );
        }
        let lower = |old: Option<i32>, new: i32| {
            if new <= 0 { old } else { Some(old.map_or(new, |o| o.min(new))) }
        };
        if t.load != Load::Mem {
            c.core_mhz = lower(c.core_mhz, t.core_mhz);
        }
        if t.load != Load::Core {
            c.mem_mhz = lower(c.mem_mhz, t.mem_mhz);
        }
        let _ = self.store.set_crashed(&c);
        self.say(
            Mood::Info,
            "Auto optimize was cut off last time. It will stay below those values from now on, so you can start it again.",
        );
    }
}
