//! The watchdog process. It runs next to the app, makes the changes and puts them back
//! when the app crashes or hangs, the driver resets, or you do not confirm in time.

use super::fans::FanDriver;
use super::helper::FrameHelper;
use super::messages::{FromDog, Help, ToDog, Why};
use super::rig::{Rig, Source};
use super::rules::{Rules, Stage, Strikes, confirm_time};
use crate::fans::FanPlan;
use crate::gpu::{Cap, GpuError, Settings, driver_settings};
use crate::os::{
    calm::Saver, events::DriverResetWatch, pawn, pipe, power_plan, process::Process, window,
};
use crate::tune::heat::HeatGuard;
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// How often we look for messages and the countdown.
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How often we check the app and the GPU.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// The window has this long to answer each check.
const ANSWER_MS: u32 = 500;
/// The app counts as frozen after this many missed answers, about 8 seconds.
const HANG_STRIKES: u32 = 5;
const LOST_STRIKES: u32 = 2;
const CHANGED_STRIKES: u32 = 3;
/// With a fixed fan speed nobody else looks after the temperature, so we do.
const TOO_HOT_C: u32 = 90;
const HOT_STRIKES: u32 = 3;
/// A resetting driver can need a while before it takes values again.
const RESTORE_TRIES: u32 = 60;
const REFUSED_TRIES: u32 = 5;
/// How often we look for a game and for new programs.
const CALM_EVERY: Duration = Duration::from_secs(3);
const ALIVE_EVERY: Duration = Duration::from_secs(45);
/// At most this long we look at the fans after the app is gone.
const FANS_AFTER: Duration = Duration::from_secs(20);

struct Dog {
    app: Process,
    link: pipe::Link,
    rig: Rig,
    rules: Rules,
    reset_watch: Option<DriverResetWatch>,
    hang: Strikes,
    lost: Strikes,
    changed: Strikes,
    hot: Strikes,
    /// Only there while a temperature limit is on.
    heat: Option<HeatGuard>,
    heat_wait: bool,
    last_ping: Instant,
    frames: Option<FrameHelper>,
    /// Both are only extras. They end by themselves when the watchdog goes.
    saver: Option<Saver>,
    calmed: usize,
    next_calm: Instant,
    next_alive: Instant,
    fans: FanDriver,
    help: Help,
    /// The download of PawnIO tells us here how it went.
    pawn: Option<Receiver<Result<bool, String>>>,
}

/// Runs until the app is gone. Returns the exit code.
pub fn run(pipe_name: &str, app_pid: u32) -> i32 {
    match start(pipe_name, app_pid) {
        Ok(mut dog) => {
            dog.watch();
            dog.let_go_of_the_fans();
            0
        }
        Err(_) => 1,
    }
}

fn start(pipe_name: &str, app_pid: u32) -> Result<Dog, String> {
    let app = Process::open(app_pid)?;
    let mut link = pipe::connect(pipe_name, app_pid)?;

    // The first message says which GPU this is about.
    let (source, notes) = loop {
        let messages = link.receive::<ToDog>().map_err(|_| "the app went away")?;
        if let Some(first) = messages.into_iter().next() {
            match first {
                ToDog::Start { source, notes } => break (source, notes),
                _ => return Err("the app did not say hello".into()),
            }
        }
        if app.has_ended() {
            return Err("the app went away".into());
        }
        sleep(LOOK_EVERY);
    };
    let mut rig = match Rig::open(source) {
        Ok(rig) => rig,
        Err(e) => {
            let _ = link.send(&FromDog::Failed(format!("The watchdog can not reach the GPU: {e}")));
            return Err(e.to_string());
        }
    };
    rig.note(notes);
    if crate::os::is_admin() {
        rig.open_lab();
    }
    rig.test_writes();
    let fans = FanDriver::open(&rig);
    let _ = link.send(&FromDog::Ready(rig.controls(), rig.notes()));
    Ok(Dog {
        app,
        link,
        rig,
        rules: Rules::default(),
        reset_watch: DriverResetWatch::start(),
        hang: Strikes::new(HANG_STRIKES),
        lost: Strikes::new(LOST_STRIKES),
        changed: Strikes::new(CHANGED_STRIKES),
        hot: Strikes::new(HOT_STRIKES),
        heat: None,
        heat_wait: false,
        last_ping: Instant::now(),
        frames: None,
        saver: None,
        calmed: 0,
        next_calm: Instant::now(),
        next_alive: Instant::now() + ALIVE_EVERY,
        fans,
        help: Help::default(),
        pawn: None,
    })
}

impl Dog {
    fn watch(&mut self) {
        let mut next_check = Instant::now();
        loop {
            match self.link.receive::<ToDog>() {
                Ok(messages) => {
                    for m in messages {
                        if self.handle(m) {
                            return;
                        }
                    }
                }
                // No goodbye means the app did not close the normal way.
                Err(pipe::Closed) => return self.restore_all(Why::AppCrashed),
            }
            if self.app.has_ended() {
                return self.restore_all(Why::AppCrashed);
            }
            if self.rules.is_too_late(Instant::now()) {
                self.restore_last(Why::NotConfirmed);
            }
            if Instant::now() >= next_check {
                self.check();
                next_check = Instant::now() + CHECK_EVERY;
            }
            self.extras();
            self.steer_fans();
            if Instant::now() >= self.next_alive {
                self.next_alive = Instant::now() + ALIVE_EVERY;
                self.rig.keep_alive(&self.rules.live().clone());
                if crate::os::on_battery() {
                    self.end_full_watts();
                }
            }
            sleep(LOOK_EVERY);
        }
    }

    fn steer_fans(&mut self) {
        if let Some((state, warning)) = self.fans.step(&mut self.rig) {
            let _ = self.link.send(&FromDog::Fans(state));
            if let Some(w) = warning {
                let _ = self.link.send(&FromDog::Warning(w));
            }
        }
    }

    fn end_full_watts(&mut self) {
        if self.rig.end_full_watts() {
            self.fans.full_watts_ended(&mut self.rig);
        }
    }

    /// Gives the fans back and makes sure they really go on. The app may be gone by then.
    fn let_go_of_the_fans(&mut self) {
        self.end_full_watts();
        self.fans.set_plan(FanPlan::Auto, &mut self.rig);
        self.fans.watch(false);
        let end = Instant::now() + FANS_AFTER;
        let mut turning = 0;
        // As soon as they turn a while without us, all is good.
        while self.fans.is_busy() && Instant::now() < end && turning < 3 {
            if let Some((state, _)) = self.fans.step(&mut self.rig) {
                let on = state.percent.is_none() && state.rpm.is_some_and(|r| r != [0, 0]);
                turning = if on { turning + 1 } else { 0 };
            }
            sleep(Duration::from_millis(200));
        }
    }

    /// Counting frames and the background saver.
    fn extras(&mut self) {
        match self.frames.as_mut().map(|f| f.poll()) {
            Some(Ok(Some(f))) => {
                let _ = self.link.send(&FromDog::Frames(f));
            }
            Some(Err(e)) => {
                self.frames = None;
                let _ = self.link.send(&FromDog::NoFrames(e));
            }
            _ => {}
        }
        if let Some(r) = self.pawn.as_ref().and_then(|p| p.try_recv().ok()) {
            self.pawn = None;
            if r == Ok(false) {
                self.rig.open_cpu();
                let _ = self.link.send(&FromDog::Notes(self.rig.notes()));
                let _ = self.link.send(&FromDog::Learned(self.rig.controls()));
            }
            let _ = self.link.send(&FromDog::PawnIo(r));
        }
        if let Some(s) = &mut self.saver
            && Instant::now() >= self.next_calm
        {
            self.next_calm = Instant::now() + CALM_EVERY;
            let n = s.step(&[std::process::id(), self.app.id()]);
            self.say_calmed(n);
        }
    }

    fn say_calmed(&mut self, n: usize) {
        if n != self.calmed {
            self.calmed = n;
            let _ = self.link.send(&FromDog::Calmed(n));
        }
    }

    /// Does what the app asks. True means we are done.
    fn handle(&mut self, m: ToDog) -> bool {
        match m {
            ToDog::Start { .. } => {}
            ToDog::Ping => self.last_ping = Instant::now(),
            ToDog::Apply { change, confirm_secs, trusted } => {
                self.apply(change, confirm_secs, trusted)
            }
            ToDog::Adopt(old) => {
                // Old values may come from a file, so do not trust them blindly.
                let m = match (self.rig.controls().check(&old), self.rig.read()) {
                    (Err(e), _) => FromDog::Failed(format!("Nothing was changed. {e}")),
                    (_, Err(e)) => FromDog::Failed(format!("Nothing was changed: {e}")),
                    (Ok(()), Ok(now)) => {
                        self.rules.adopt(&now, &old);
                        self.values_changed();
                        FromDog::Confirmed
                    }
                };
                let _ = self.link.send(&m);
            }
            ToDog::AskAgain { confirm_secs } => {
                let wait = confirm_time(confirm_secs);
                self.rules.wait_until(Instant::now() + wait);
                let _ = self.link.send(&FromDog::Applied { confirm_secs: wait.as_secs() });
            }
            ToDog::Confirm => {
                // Too late is fine, the countdown check cleans up.
                if self.rules.confirm(Instant::now()) {
                    let _ = self.link.send(&FromDog::Confirmed);
                }
            }
            ToDog::CountFrames(false) => {
                self.frames = None;
                let _ = self.link.send(&FromDog::Frames(None));
            }
            ToDog::CountFrames(true) => {
                if self.frames.is_none() {
                    match FrameHelper::start(self.rig.source()) {
                        Ok(f) => self.frames = Some(f),
                        Err(e) => {
                            let _ = self.link.send(&FromDog::NoFrames(e));
                        }
                    }
                }
            }
            ToDog::Help(help) => {
                self.fans.set_plan(help.fans, &mut self.rig);
                let old = std::mem::replace(&mut self.help, help);
                if (old.calm_others, old.fast_cores) != (help.calm_others, help.fast_cores) {
                    // A new helper starts clean. Dropping the old one undoes what it did.
                    self.saver = None;
                    self.saver = (help.calm_others || help.fast_cores).then(|| Saver::new(help));
                    self.next_calm = Instant::now();
                    self.say_calmed(0);
                }
            }
            ToDog::WatchFans(on) => self.fans.watch(on),
            ToDog::WakeWatts => {
                if let Err(e) = self.rig.wake_watts() {
                    self.end_full_watts();
                    let _ = self.link.send(&FromDog::Warning(format!("{e}.")));
                }
                // Another mode can also mean other fans.
                self.fans.say_again();
            }
            ToDog::GetPawnIo => {
                // The internet can be slow, and the GPU needs us in the meantime.
                let (tx, rx) = channel();
                let real = matches!(self.rig.source(), Source::Nvidia(_)) && crate::os::is_admin();
                std::thread::spawn(move || {
                    let no = || Err("Only the real watchdog can do that".into());
                    let _ = tx.send(if real { pawn::install() } else { no() });
                });
                self.pawn = Some(rx);
            }
            ToDog::PlansChanged => self.rig.learn_turbo(),
            ToDog::MakePower(level) => {
                let _ = power_plan::make_level(level);
                self.rig.learn_turbo();
            }
            ToDog::UsePower(level) => {
                let r = power_plan::use_level(level).map_err(|e| e.text);
                self.rig.learn_turbo();
                let _ = self.link.send(&FromDog::Power(r));
            }
            ToDog::DriverSetting { program, knob, value } => {
                // The pretend GPU must never touch the real driver of this PC.
                let r = match self.rig.source() {
                    Source::Nvidia(_) => driver_settings::write(&program, knob, value),
                    _ => Err("there is no NVIDIA driver here".into()),
                };
                let _ = self.link.send(&FromDog::DriverSettingDone(r));
            }
            ToDog::Undo => self.restore_last(Why::YouAsked),
            ToDog::PutBack(mut old) => {
                // These come from a file, so do not trust them blindly.
                if let Err(e) = self.rig.controls().check(&old) {
                    let _ = self.link.send(&FromDog::Failed(format!("Nothing was changed. {e}")));
                    return false;
                }
                // Undo this session too, but the saved values are older, so they win.
                old.fill_from(&self.rules.undo_all());
                self.write_back(old, Why::YouAsked, true);
            }
            ToDog::Defaults { plan } => {
                let _ = self.rig.read().is_err() && self.rig.reopen().is_ok();
                let mut values = self.rig.controls().defaults();
                // The power plan has no factory value, so use the one from before.
                values.plan = plan.or_else(|| self.old_plan());
                self.rules.forget();
                self.write_back(values, Why::Defaults, true);
            }
            ToDog::Bye { keep } => {
                if !keep {
                    self.restore_all(Why::AppClosed);
                } else {
                    if matches!(self.rules.stage(), Stage::Waiting { .. }) {
                        // Never keep something you did not confirm.
                        self.restore_last(Why::AppClosed);
                    }
                    // These touch the whole PC, so they never stay without us.
                    let old = self.rules.clone().undo_all().whole_pc();
                    if !old.is_empty() {
                        let _ = self.rig.apply(&old);
                    }
                }
                let _ = self.link.send(&FromDog::Done);
                // Stay a moment so the app can read that.
                self.app.ended_within(2000);
                return true;
            }
        }
        false
    }

    fn apply(&mut self, change: Settings, confirm_secs: u64, trusted: bool) {
        // One fresh start if the driver was gone for a while.
        let now = self.rig.read().or_else(|_| {
            self.rig.reopen()?;
            self.rig.read()
        });
        let now = match now {
            Ok(now) => now,
            Err(e) => {
                let _ = self.link.send(&FromDog::Failed(format!("Nothing was changed: {e}")));
                return;
            }
        };
        if let Err(e) = self.rig.controls().check(&change) {
            let _ = self.link.send(&FromDog::Failed(format!("Nothing was changed. {e}")));
            return;
        }
        let missing = change.only_where(&now) != change;
        if change.is_empty() || missing {
            // If we can not read the old value we could never put it back.
            let _ = self.link.send(&FromDog::Failed(
                "Nothing was changed, because the old value could not be saved.".into(),
            ));
            return;
        }
        let wait = confirm_time(confirm_secs);
        self.rules.before_change(&now, &change, Instant::now() + wait);
        match self.rig.apply(&change) {
            Ok(()) => {
                self.values_changed();
                self.rules.wait_until(Instant::now() + wait);
                if trusted && self.rules.confirm(Instant::now()) {
                    let _ = self.link.send(&FromDog::Confirmed);
                    return;
                }
                let _ = self.link.send(&FromDog::Applied { confirm_secs: wait.as_secs() });
            }
            Err(e) => self.apply_failed(e, change, wait, trusted),
        }
    }

    /// Some controls did not move. Switch those off and keep the rest, if there is any.
    fn apply_failed(&mut self, e: GpuError, change: Settings, wait: Duration, trusted: bool) {
        let mut rest = change.clone();
        if let GpuError::Refused(_) = e {
            for c in self.rig.block_stuck(&change) {
                rest.remove(c);
                self.rules.leave_out(c);
            }
            let _ = self.link.send(&FromDog::Learned(self.rig.controls()));
        }
        let rest_is_on = self.rig.read().is_ok_and(|now| rest.changes_from(&now).is_empty());
        if rest == change || rest.is_empty() || !rest_is_on {
            return self.restore_last(Why::ApplyFailed(format!("{e}.")));
        }
        self.values_changed();
        self.rules.wait_until(Instant::now() + wait);
        let done = if trusted && self.rules.confirm(Instant::now()) {
            FromDog::Confirmed
        } else {
            FromDog::Applied { confirm_secs: wait.as_secs() }
        };
        let _ = self.link.send(&done);
    }

    /// Looks after the app and the GPU.
    fn check(&mut self) {
        let reset_logged = self.reset_watch.as_ref().is_some_and(|w| w.happened());
        if self.rules.stage() == Stage::Idle {
            return;
        }

        let mut answers = window::answers(self.app.id(), crate::TITLE, ANSWER_MS);
        if cfg!(unix) {
            answers &= self.last_ping.elapsed() < Duration::from_secs(3);
        }
        if self.hang.add(!answers) {
            // We stay around. If the app wakes up again it can tell you what happened.
            return self.restore_all(Why::AppHung);
        }
        if reset_logged {
            return self.restore_all(Why::DriverReset);
        }

        let now = self.rig.read();
        if self.lost.add(now.is_err()) {
            return self.restore_all(Why::DriverReset);
        }
        let Ok(now) = now else { return };

        // A reset can also just wipe our values. Fans, power plan and turbo are left out,
        // because it is fine if you change those somewhere else.
        let live = self.rules.live();
        let ours = Settings { fans: None, ..live.gpu_part() };
        let fixed_fan = live.has_fixed_fan();
        if self.changed.add(!ours.changes_from(&now).is_empty()) {
            return self.restore_all(Why::ValuesChanged);
        }
        let too_hot = fixed_fan && self.rig.stats().temp_c.is_some_and(|t| t >= TOO_HOT_C);
        if self.hot.add(too_hot) {
            return self.restore_all(Why::TooHot);
        }
        self.hold_heat();
    }

    /// Moves the clock limit a bit when a temperature limit is on. Every second check is enough.
    fn hold_heat(&mut self) {
        self.heat_wait = !self.heat_wait;
        if self.heat_wait {
            return;
        }
        let Some(guard) = &mut self.heat else { return };
        let stats = self.rig.stats();
        if let (Some(temp), Some(core)) = (stats.temp_c, stats.core_mhz)
            && let Some(limit) = guard.step(temp, core)
        {
            let _ = self.rig.limit_clock(limit);
        }
    }

    /// Call this after every write. Tells the app and starts or stops the temperature limit.
    fn values_changed(&mut self) {
        self.fans.say_again();
        let cap = self.rig.cap();
        self.heat = match (cap, self.rig.controls().cap.yes()) {
            (Cap::Heat(t), Some(r)) => Some(HeatGuard::new(t, *r)),
            _ => None,
        };
        let _ = self.link.send(&FromDog::Notes(self.rig.notes()));
    }

    /// The power plan from before, but only if ours is still active.
    fn old_plan(&self) -> Option<String> {
        self.rules.clone().undo_all().plan.filter(|_| self.our_plan_is_active(self.rules.live()))
    }

    /// If you picked another power plan in the meantime, we leave that alone.
    fn our_plan_is_active(&self, live: &Settings) -> bool {
        match (&live.plan, self.rig.read().ok().and_then(|n| n.plan)) {
            (Some(ours), Some(now)) => ours.eq_ignore_ascii_case(&now),
            _ => true,
        }
    }

    fn restore_last(&mut self, why: Why) {
        self.restore(why, Rules::undo_last);
    }

    fn restore_all(&mut self, why: Why) {
        self.restore(why, Rules::undo_all);
    }

    fn restore(&mut self, why: Why, undo: fn(&mut Rules) -> Settings) {
        if self.rules.stage() == Stage::Idle {
            return;
        }
        let keep_plan = !self.our_plan_is_active(self.rules.live());
        let mut old = undo(&mut self.rules);
        if keep_plan {
            old.plan = None;
        }
        let all = self.rules.stage() == Stage::Idle;
        self.write_back(old, why, all);
    }

    /// Writes old values. Keeps trying while the driver is coming back.
    fn write_back(&mut self, old: Settings, why: Why, all: bool) {
        let mut error = None;
        let mut refused = 0;
        for _ in 0..RESTORE_TRIES {
            error = match self.rig.apply(&old) {
                Ok(()) => None,
                Err(GpuError::Lost(e)) => Some(e),
                Err(GpuError::Refused(e)) => {
                    refused += 1;
                    Some(e)
                }
            };
            // A driver in the middle of a reset can say no to everything.
            // So even a clear no gets a few more tries with a fresh connection.
            if error.is_none() || refused >= REFUSED_TRIES {
                break;
            }
            sleep(Duration::from_secs(1));
            let _ = self.rig.reopen();
        }
        self.values_changed();
        let _ = self.link.send(&FromDog::Restored { why, all, error });
    }
}
