//! Does the slow work on its own thread, so the window never freezes.
//! The window sends a `Cmd` and draws whatever is in `View`.

mod compare;
mod job;

pub use job::{Part, Progress};

use crate::check::Facts;
use crate::contest::{self, Idea};
use crate::cooling;
use crate::fans::{FanPlan, FanState};
use crate::frames::{Frames, Played, add_second};
use crate::gpu::driver_settings::{self, Knob, Values};
use crate::gpu::{
    Control, Controls, GpuError, GpuInfo, NOT_CHECKED, Notes, Settings, Stats, Support, cpu_limit,
    name_list, turbo_is_off,
};
use crate::limit::{self, Why as WhyNot};
use crate::os::cpu::Cpu;
use crate::os::launch::StartError;
use crate::os::power_plan::{self, Plan};
use crate::os::threads::Busiest;
use crate::os::vram::{self, MemUser};
use crate::os::{self, events, process};
use crate::profiles::{Kind, Profile};
use crate::ram::{self, Program};
use crate::sessions::{self, Live, Session};
use crate::shared::{CpuStats, Level};
use crate::store::{Learned, Saved, Store};
use crate::tune::logic::Best;
use crate::tune::prove::Gain;
use crate::watchdog::client::Client;
use crate::watchdog::messages::{FromDog, Help, ToDog, Why};
use crate::watchdog::rig::{Rig, Source};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const LISTEN_EVERY: Duration = Duration::from_millis(100);
const REFRESH_EVERY: Duration = Duration::from_secs(1);
const REFRESH_HIDDEN: Duration = Duration::from_secs(5);
const CLOSE_TIME: Duration = Duration::from_secs(8);

pub enum Cmd {
    /// The full set of wanted values. The engine works out what is different.
    /// `trusted` skips the countdown, for values you kept before with this driver.
    Apply {
        want: Settings,
        mode: Option<Kind>,
        trusted: bool,
        confirm_secs: u64,
    },
    /// Undo everything we changed.
    TurnOff,
    /// Ask for permission now, so nothing pops up later in the middle of a game.
    GetReady,
    /// Find the best offsets for this GPU. With `volt` also the lowest voltage for them.
    Optimize {
        volt: bool,
    },
    /// Find the lowest voltage for these clocks.
    FindVoltage {
        core_mhz: i32,
        mem_mhz: i32,
        cap_mhz: Option<u32>,
    },
    StopOptimize,
    /// Try these ideas while you play this game. `profile` is what you start with.
    Compare {
        program: String,
        kind: Kind,
        profile: Box<Profile>,
        ideas: Vec<Idea>,
        /// What the fans do if a setup has no wish of its own.
        fans: FanPlan,
    },
    StopCompare,
    ForgetReport,
    /// Install PawnIO for the processor undervolt.
    GetPawnIo,
    /// Read the NVIDIA driver settings of a game.
    LookAtGame(String),
    SetDriver {
        program: String,
        knob: Knob,
        value: Option<u32>,
    },
    /// Keep an eye on these programs, for switching modes. Names in small letters.
    WatchPrograms(HashSet<String>),
    Confirm,
    Undo,
    Defaults,
    /// Put back values that an earlier session left behind.
    PutBackLeftover,
    /// Keep things as they are and stop asking.
    ForgetLeftover,
    UseGpu(String),
    /// The VRAM list only updates while you look at it.
    WatchVram(bool),
    /// Same for the RAM.
    WatchRam(bool),
    /// Get RAM back from programs in the background.
    FreeRam,
    /// Do that by itself when the RAM is almost full and a game runs full screen.
    AutoRam(bool),
    CloseProgram {
        program: Program,
        force: bool,
    },
    /// Count frames while the watchdog runs.
    CountFrames(bool),
    /// What the watchdog does besides the values of a mode.
    Help(Help),
    /// Read the fans while you look at them.
    WatchFans(bool),
    UsePower(Level),
    /// Switch to this power plan. Used to go back to your own one.
    UsePlan(String),
    /// Look for things that cost speed.
    Check,
    /// Forget all measured frames.
    ClearPlayed,
    /// The window is minimized, so slow down.
    Hidden(bool),
    Quit {
        keep: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Ready,
    Busy(&'static str),
    /// Auto optimize is running, see `View::tuning`.
    Tuning,
    /// Two setups take turns while you play, see `View::comparing`.
    Comparing,
    /// A change is on and waits for your OK.
    Waiting {
        until: Instant,
        total: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Good,
    Info,
    Bad,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub mood: Mood,
    pub text: String,
    pub at: Instant,
}

/// Live numbers at one moment, for the graph.
#[derive(Debug, Clone)]
pub struct Sample {
    pub at: Instant,
    pub stats: Stats,
    pub cpu_load: Option<f32>,
    pub cpu_mhz: Option<u32>,
    pub ram_used: u64,
    pub fps: Option<f32>,
}

/// How far back the graph goes.
pub const HISTORY: Duration = Duration::from_secs(120);

/// How far the button for the processor undervolt is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Pawn {
    #[default]
    Nothing,
    Working,
    /// Installed, but Windows wants a restart first.
    Restart,
    Failed(String),
}

/// Old values from an earlier session that are not active any more.
#[derive(Debug, Clone, PartialEq)]
pub struct Leftover {
    pub old: Settings,
    pub why: LeftoverWhy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftoverWhy {
    /// You closed the app and chose to keep the values.
    Kept,
    /// The app or the PC went down.
    Crash,
    /// The watchdog itself is gone.
    WatchdogGone,
    /// The GPU is not like from the factory, and we do not know who did it.
    Found,
}

impl LeftoverWhy {
    /// Nothing went wrong. The values are only not protected.
    pub fn is_harmless(self) -> bool {
        matches!(self, Self::Kept | Self::Found)
    }
}

/// Everything the window needs to draw.
#[derive(Debug, Clone)]
pub struct View {
    pub gpus: Vec<GpuInfo>,
    pub info: Option<GpuInfo>,
    /// Why there is no GPU, if there is none.
    pub gpu_problem: Option<String>,
    pub controls: Controls,
    pub plans: Vec<Plan>,
    pub now: Settings,
    pub stats: Stats,
    pub cpu: CpuStats,
    /// How often the driver restarted this week. None if the system does not tell.
    pub resets: Option<u32>,
    /// Counts up each time the driver restarted or lost our values.
    pub trouble: u32,
    pub tuning: Option<Progress>,
    /// Result of auto optimize.
    pub found: Option<Best>,
    /// How much faster that is than from the factory. Only after the whole scan.
    pub gain: Option<Gain>,
    /// Which of the watched programs run now.
    pub running: HashSet<String>,
    pub history: Vec<Sample>,
    /// When our changes went on or off, so you can see what they did.
    pub marks: Vec<(Instant, &'static str)>,
    pub phase: Phase,
    pub notice: Option<Notice>,
    /// A confirmed change of ours is active.
    pub on: bool,
    /// Which mode that was.
    pub mode: Option<Kind>,
    pub leftover: Option<Leftover>,
    pub vram: Result<Vec<MemUser>, String>,
    /// Who uses the RAM, the biggest first.
    pub ram: Vec<Program>,
    pub watchdog_pid: Option<u32>,
    /// The game in front.
    pub frames: Option<Frames>,
    /// Why frames can not be counted.
    pub no_frames: Option<String>,
    pub played: Vec<Played>,
    /// How many programs save power for your game.
    pub calmed: usize,
    /// For the speed check. None until you ask for it.
    pub facts: Option<Facts>,
    pub comparing: Option<contest::Progress>,
    /// Result of the last test in a game.
    pub report: Option<contest::Report>,
    /// Driver settings of the game you are looking at.
    pub game: Option<(String, Result<Values, String>)>,
    /// The PC crashed or froze while our values were on.
    pub went_down: bool,
    /// None until the watchdog looked at the fans.
    pub fans: Option<FanState>,
    pub on_battery: bool,
    /// The laptop holds the GPU at the first number of milliwatts. The second one is normal.
    pub low_watts: Option<(u32, u32)>,
    /// What holds the game back that you play or played last.
    pub why: Option<WhyNot>,
    pub pawn: Pawn,
    /// The game you played last, once you left it.
    pub last_game: Option<Session>,
    /// Resizable BAR is on in the BIOS, so games could use it.
    pub big_window: bool,
}

impl View {
    pub fn plan_name(&self, id: &str) -> &str {
        self.plans
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(id))
            .map_or("Unknown plan", |p| p.name.as_str())
    }
}

pub struct Setup {
    pub source: Source,
    pub gpus: Vec<GpuInfo>,
    pub gpu_problem: Option<String>,
    pub store: Store,
    /// Which exe to start as the watchdog.
    pub exe: PathBuf,
}

/// The window's handle to the engine.
pub struct Engine {
    view: Arc<Mutex<View>>,
    tx: Sender<Cmd>,
    done: Receiver<()>,
}

fn lock(v: &Mutex<View>) -> MutexGuard<'_, View> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    /// `wake` is called when there is something new to draw.
    pub fn start(setup: Setup, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let (done_tx, done) = channel();
        let mut worker = Worker::new(setup, Box::new(wake));
        let view = worker.view.clone();
        std::thread::spawn(move || {
            worker.run(rx);
            let _ = done_tx.send(());
        });
        Self { view, tx, done }
    }

    pub fn view(&self) -> View {
        lock(&self.view).clone()
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// Shows a message from the window itself.
    pub fn say(&self, mood: Mood, text: impl Into<String>) {
        lock(&self.view).notice = Some(Notice { mood, text: text.into(), at: Instant::now() });
    }

    pub fn clear_notice(&self) {
        lock(&self.view).notice = None;
    }

    /// Closes everything and waits until the old values are back.
    pub fn quit(&self, keep: bool) {
        self.send(Cmd::Quit { keep });
        let _ = self.done.recv_timeout(CLOSE_TIME + Duration::from_secs(1));
    }
}

/// Power plans on this PC. The pretend GPU also gets pretend plans.
fn plans(source: &Source) -> Vec<Plan> {
    #[cfg(debug_assertions)]
    if matches!(source, Source::Sim(_)) {
        let plan = |id: &str, name: &str| Plan { id: id.into(), name: name.into() };
        return vec![
            plan(power_plan::BALANCED, "Balanced"),
            plan(power_plan::HIGH_PERFORMANCE, "High performance"),
        ];
    }
    let _ = source;
    power_plan::list()
}

struct Worker {
    source: Source,
    rig: Option<Rig>,
    store: Store,
    exe: PathBuf,
    view: Arc<Mutex<View>>,
    wake: Box<dyn Fn() + Send>,
    dog: Option<Client>,
    /// Old values of this session.
    session: Settings,
    /// Old values of an earlier session. These are older, so they win.
    leftover: Settings,
    /// They are only old because you wanted to keep the new ones.
    leftover_kept: bool,
    /// The next "all is back" message also covers the leftover values.
    clears_leftover: bool,
    watch_vram: bool,
    watch_ram: bool,
    auto_ram: bool,
    /// Runs while we get RAM back. Gives the number of programs and bytes.
    freeing: Option<JoinHandle<(usize, u64)>>,
    freed_at: Option<Instant>,
    /// How many seconds in a row the GPU got too few watts, and how often we asked for more.
    starved: u32,
    woken: u32,
    woken_at: Option<Instant>,
    watch_programs: HashSet<String>,
    hidden: bool,
    cpu: Cpu,
    job: Option<job::Job>,
    /// The mode that belongs to the change we just sent.
    mode_next: Option<Kind>,
    /// Say this once the old values are back, instead of the normal text.
    after_restore: Option<(Mood, String)>,
    last_ping: Instant,
    count_frames: bool,
    help: Help,
    watch_fans: bool,
    compare: Option<compare::Compare>,
    /// Say this instead of "Gaming is on", if it comes right after.
    after_confirm: Option<(Mood, String, Instant)>,
    cooling_at: Instant,
    /// When the measured frames went to disk.
    played_saved: Instant,
    watch: limit::Watch,
    busiest: Busiest,
    playing: Live,
}

impl Worker {
    fn new(setup: Setup, wake: Box<dyn Fn() + Send>) -> Self {
        let view = View {
            gpus: setup.gpus,
            info: None,
            gpu_problem: setup.gpu_problem,
            controls: Controls::none("no NVIDIA GPU"),
            plans: plans(&setup.source),
            now: Settings::default(),
            stats: Stats::default(),
            cpu: CpuStats::default(),
            resets: None,
            trouble: 0,
            tuning: None,
            found: None,
            gain: None,
            running: HashSet::new(),
            history: vec![],
            marks: vec![],
            phase: Phase::Ready,
            notice: None,
            on: false,
            mode: None,
            leftover: None,
            vram: Ok(vec![]),
            ram: vec![],
            watchdog_pid: None,
            frames: None,
            no_frames: None,
            played: setup.store.played(),
            calmed: 0,
            facts: None,
            comparing: None,
            report: None,
            game: None,
            went_down: false,
            fans: None,
            on_battery: os::on_battery(),
            low_watts: None,
            why: None,
            pawn: Pawn::Nothing,
            last_game: setup.store.sessions().pop(),
            big_window: false,
        };
        let mut w = Self {
            source: setup.source,
            rig: None,
            store: setup.store,
            exe: setup.exe,
            view: Arc::new(Mutex::new(view)),
            wake,
            dog: None,
            session: Settings::default(),
            leftover: Settings::default(),
            leftover_kept: false,
            clears_leftover: false,
            watch_vram: false,
            watch_ram: false,
            auto_ram: false,
            freeing: None,
            freed_at: None,
            starved: 0,
            woken: 0,
            woken_at: None,
            watch_programs: HashSet::new(),
            hidden: false,
            cpu: Cpu::open(),
            job: None,
            mode_next: None,
            after_restore: None,
            last_ping: Instant::now(),
            count_frames: false,
            help: Help::default(),
            watch_fans: false,
            compare: None,
            after_confirm: None,
            cooling_at: Instant::now(),
            played_saved: Instant::now(),
            watch: limit::Watch::default(),
            busiest: Busiest::default(),
            playing: Live::default(),
        };
        w.open_gpu();
        w.look_for_leftover();
        w.look_for_crash();
        w
    }

    fn set(&self, f: impl FnOnce(&mut View)) {
        f(&mut lock(&self.view));
        (self.wake)();
    }

    fn say(&self, mood: Mood, text: impl Into<String>) {
        let notice = Notice { mood, text: text.into(), at: Instant::now() };
        self.set(|v| v.notice = Some(notice));
    }

    fn open_gpu(&mut self) {
        match Rig::open(self.source.clone()) {
            Ok(mut rig) => {
                let info = rig.info();
                // Use what we learned last time, unless the driver changed.
                if let (Some(i), Some(l)) = (&info, self.store.learned())
                    && l.gpu == i.uuid
                    && l.driver == i.driver
                {
                    rig.learn_lab(&l.controls);
                    // Files from older versions do not know every control.
                    let old_turbo = l.controls.turbo == Controls::none("").turbo;
                    for c in rig.controls().lost_in(&l.controls) {
                        let why = l.controls.reason(c).unwrap_or_default();
                        if why != NOT_CHECKED && !(c == Control::Turbo && old_turbo) {
                            rig.block(c, why);
                        }
                    }
                }
                let controls = rig.controls();
                // Without Resizable BAR the processor sees 256 MB of the card.
                let vram = rig.stats().vram_total.unwrap_or(u64::MAX);
                let big_window = rig.link().window.is_some_and(|w| w >= vram / 10 * 9);
                self.rig = Some(rig);
                self.set(|v| {
                    v.big_window = big_window;
                    v.info = info;
                    v.controls = controls;
                });
                self.refresh();
            }
            Err(e) => self.set(|v| v.gpu_problem = Some(e.to_string())),
        }
    }

    /// Remembers which controls really work. Gives back the ones that just turned out not to.
    fn learn(&mut self, mut controls: Controls) -> Vec<Control> {
        // We looked before the first change, so our normal turbo value is the right one.
        if controls.has(Control::Turbo)
            && let Some(rig) = &self.rig
        {
            controls.turbo = rig.controls().turbo;
        }
        // Same here: an earlier session may have left the higher power on.
        if let Some(normal) = self.leftover.boost
            && controls.has(Control::Boost)
        {
            controls.boost = Support::Yes(normal);
        }
        if let Some(rig) = &mut self.rig {
            rig.learn_lab(&controls);
        }
        let mut lost = vec![];
        self.set(|v| {
            lost = v.controls.lost_in(&controls);
            v.controls = controls.clone();
        });
        let info = lock(&self.view).info.clone();
        if let Some(i) = info {
            let _ = self.store.set_learned(&Learned { gpu: i.uuid, driver: i.driver, controls });
        }
        lost
    }

    fn say_skipped(&self, lost: &[Control]) {
        if !lost.is_empty() {
            let names = name_list(lost);
            let text =
                format!("Your driver does not allow changes to the {names}. That part is skipped.");
            self.say(Mood::Info, text);
        }
    }

    fn gpu_id(&self) -> String {
        lock(&self.view).info.as_ref().map(|i| i.uuid.clone()).unwrap_or_default()
    }

    /// Checks if the last session left something behind.
    fn look_for_leftover(&mut self) {
        let Some(saved) = self.store.saved() else { return self.look_for_strangers() };
        let mut old = saved.old;
        if saved.gpu != self.gpu_id() {
            // Those GPU values belong to another card. The rest is still good.
            old = Settings { plan: old.plan.clone(), ..old.whole_pc() };
        }
        let same_boot = saved.boot.abs_diff(crate::os::boot_time()) < 120;
        let notes = saved.notes.filter(|_| same_boot && saved.gpu == self.gpu_id());
        if saved.kept
            && let (Some(notes), Some(rig)) = (notes, &mut self.rig)
        {
            rig.note(notes);
            self.refresh();
        }
        // The PC restarted while our values were on. Was that you, or did it crash?
        if !same_boot && !saved.kept && events::last_run_crashed() != Some(false) {
            self.set(|v| v.went_down = true);
        }
        let Ok(now) = self.read() else { return };
        // Same values as now means there is nothing left to put back.
        self.leftover = old.changes_from(&now);
        if let (Some(t), Some(rig)) = (&self.leftover.turbo, &mut self.rig) {
            rig.set_normal_turbo(t.clone());
            let controls = rig.controls();
            self.set(|v| v.controls = controls);
        }
        self.show_leftover(if saved.kept { LeftoverWhy::Kept } else { LeftoverWhy::Crash });
        let _ = self.save_old(&self.leftover.clone(), saved.kept);
        if self.leftover.is_empty() {
            self.look_for_strangers();
        }
    }

    /// The GPU does not run like from the factory, but nobody saved why.
    /// Maybe another tool did it. Saying "nothing changed" would be wrong then.
    fn look_for_strangers(&mut self) {
        let Ok(now) = self.read() else { return };
        let Some(rig) = &self.rig else { return };
        let controls = rig.controls();
        let old = controls.defaults().only_where(&controls.not_factory(&now));
        if !old.is_empty() {
            self.leftover = old;
            self.show_leftover(LeftoverWhy::Found);
        }
    }

    fn show_leftover(&mut self, why: LeftoverWhy) {
        self.leftover_kept = why.is_harmless();
        let left =
            (!self.leftover.is_empty()).then(|| Leftover { old: self.leftover.clone(), why });
        self.set(|v| v.leftover = left);
    }

    fn save_old(&self, old: &Settings, kept: bool) -> Result<(), String> {
        self.store.set_saved(&Saved {
            gpu: self.gpu_id(),
            old: old.clone(),
            notes: self.rig.as_ref().map(|r| r.notes()),
            boot: crate::os::boot_time(),
            kept,
        })
    }

    /// Old values of both sessions together.
    fn all_old(&self) -> Settings {
        let mut all = self.leftover.clone();
        all.fill_from(&self.session);
        all
    }

    fn read(&self) -> Result<Settings, GpuError> {
        match &self.rig {
            Some(r) => r.read(),
            None => Err(GpuError::Lost("the GPU is not answering".into())),
        }
    }

    fn run(&mut self, rx: Receiver<Cmd>) {
        // Can take a moment, so it happens on this thread and not before the window opens.
        let resets = events::resets_this_week();
        self.set(|v| v.resets = resets);
        let mut next_refresh = Instant::now();
        loop {
            let nap = next_refresh.saturating_duration_since(Instant::now());
            let nap = if self.dog.is_some() { nap.min(LISTEN_EVERY) } else { nap };
            match rx.recv_timeout(nap) {
                Ok(Cmd::Quit { keep }) => return self.quit(keep),
                Ok(cmd) => {
                    self.handle(cmd);
                    // Show the result of a click right away.
                    next_refresh = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.quit(false),
            }
            self.listen();
            self.job_poll();
            self.compare_poll();
            self.ram_is_back();
            if self.last_ping.elapsed() > Duration::from_secs(1) {
                self.last_ping = Instant::now();
                if cfg!(unix) && self.dog.is_some() {
                    self.tell_dog(ToDog::Ping);
                }
            }
            if Instant::now() >= next_refresh {
                // Asking a laptop GPU for numbers keeps it awake and eats battery.
                // So we stop when you can not see them and nothing of ours is on.
                let asleep = self.hidden && {
                    let v = lock(&self.view);
                    !v.on && v.phase == Phase::Ready
                };
                self.look_for_programs();
                let battery = os::on_battery();
                if lock(&self.view).on_battery != battery {
                    self.set(|v| v.on_battery = battery);
                }
                if !asleep {
                    self.refresh();
                }
                self.watch_level();
                // While you play the window is mostly hidden, but the numbers matter.
                let slow = self.hidden && lock(&self.view).frames.is_none();
                next_refresh = Instant::now() + if slow { REFRESH_HIDDEN } else { REFRESH_EVERY };
            }
        }
    }

    fn look_for_programs(&self) {
        if self.watch_programs.is_empty() {
            return;
        }
        let all = process::running();
        let found: HashSet<String> = self.watch_programs.intersection(&all).cloned().collect();
        if lock(&self.view).running != found {
            self.set(|v| v.running = found);
        }
    }

    /// Reads the live numbers again.
    fn refresh(&mut self) {
        let Some(rig) = &mut self.rig else {
            // The driver was not ready when we started. Maybe it is now.
            return self.open_gpu();
        };
        let now = match rig.read() {
            Ok(n) => Ok(n),
            // Maybe the driver just restarted. Try a fresh connection.
            Err(GpuError::Lost(_)) => rig.reopen().and_then(|_| rig.read()),
            Err(e) => Err(e),
        };
        let stats = rig.stats();
        // The load is counted since the last look. Right after one it would jump to 100 %.
        let soon = {
            let v = lock(&self.view);
            let last = v.history.last().filter(|s| s.at.elapsed() < Duration::from_millis(400));
            last.map(|_| v.cpu.clone())
        };
        let cpu = soon.unwrap_or_else(|| self.cpu.stats());
        let vram = self.watch_vram.then(|| self.vram_users());
        let ram = self.watch_ram.then(|| ram::programs(os::ram::users()));
        self.set(|v| {
            match now {
                Ok(n) => {
                    v.now = n;
                    v.gpu_problem = v.gpu_problem.take().filter(|_| v.info.is_none());
                }
                Err(e) => v.gpu_problem = Some(e.to_string()),
            }
            let at = Instant::now();
            v.history.retain(|s| at - s.at < HISTORY);
            v.marks.retain(|m| at - m.0 < HISTORY);
            v.history.push(Sample {
                at,
                stats: stats.clone(),
                cpu_load: cpu.load_pct,
                cpu_mhz: cpu.mhz,
                ram_used: cpu.ram_used,
                fps: v.frames.as_ref().map(|f| f.fps),
            });
            v.cpu = cpu;
            v.stats = stats;
            if let Some(list) = vram {
                v.vram = list;
            }
            if let Some(list) = ram {
                v.ram = list;
            }
        });
        self.watch_cooling();
        let stats = lock(&self.view).stats.clone();
        self.watch_watts(&stats);
    }

    /// Does the laptop hold the GPU down? Some only give it all watts in their performance mode.
    fn watch_watts(&mut self, stats: &Stats) {
        // Only a busy GPU asks for its watts, and on battery fewer are normal.
        if stats.load_pct.is_none_or(|l| l < 50) || lock(&self.view).on_battery {
            return;
        }
        if !stats.is_starved() {
            self.starved = 0;
            // Not every second without the brake is good news, the limit has to be back.
            let back = stats.limit_mw.is_some() && !stats.has_low_limit();
            if back && lock(&self.view).low_watts.is_some() {
                self.woken = 0;
                self.set(|v| v.low_watts = None);
                self.say(Mood::Good, "Your GPU gets its normal watts again. The laptop gets warmer and louder now. Run the scan again, because it was measured with too few.");
            }
            return;
        }
        self.starved += 1;
        if self.starved < 5 {
            return;
        }
        self.starved = 0;
        self.set(|v| v.low_watts = stats.limit_mw);
        let can = {
            let v = lock(&self.view);
            v.phase == Phase::Ready && v.controls.boost.yes().is_some()
        };
        // It works at once or not at all. Not too often, if the laptop takes them away again and again.
        let waited = self.woken_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
        if can && self.dog.is_some() && self.woken < 3 && waited {
            self.woken += 1;
            self.woken_at = Some(Instant::now());
            self.tell_dog(ToDog::WakeWatts);
        }
    }

    /// Notes how hot the GPU gets for its watts, at most once per minute.
    fn watch_cooling(&mut self) {
        // Other fan speeds, other temperatures. So those days would not fit to the others.
        if self.cooling_at.elapsed() < Duration::from_secs(60) || self.help.fans != FanPlan::Auto {
            return;
        }
        self.cooling_at = Instant::now();
        let steady = {
            let v = lock(&self.view);
            cooling::steady(v.history.iter().map(|s| (s.at.elapsed(), &s.stats)))
        };
        if let Some((watts, temp)) = steady {
            let mut c = self.store.cooling();
            c.add(crate::shared::unix_time() / 86_400, watts, temp);
            let _ = self.store.save_cooling(&c);
        }
    }

    fn vram_users(&self) -> Result<Vec<MemUser>, String> {
        #[cfg(debug_assertions)]
        if matches!(self.source, Source::Sim(_)) {
            let fake = |pid, name: &str, mb: u64| MemUser {
                pid,
                name: name.into(),
                bytes: mb << 20,
                started: 0,
                closable: process::may_close(pid, name),
            };
            return Ok(vec![
                fake(8120, "python.exe", 3120),
                fake(5544, "blender.exe", 1210),
                fake(1304, "dwm.exe", 412),
                fake(9920, "Code.exe", 188),
            ]);
        }
        let info = lock(&self.view).info.clone();
        match info {
            Some(info) => vram::users(&info),
            None => Ok(vec![]),
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            // Auto optimize owns the GPU while it runs.
            Cmd::StopOptimize => self.stop_job(Some((
                Mood::Info,
                "Auto optimize stopped. The old settings are back.".into(),
            ))),
            Cmd::Apply { .. }
            | Cmd::Optimize { .. }
            | Cmd::FindVoltage { .. }
            | Cmd::Compare { .. }
            | Cmd::PutBackLeftover
            | Cmd::UseGpu(_)
                if self.job.is_some() || self.compare.is_some() => {}
            Cmd::Apply { want, mode, trusted, confirm_secs } => {
                self.mode_next = mode;
                self.apply(want, trusted, confirm_secs)
            }
            // Some of it may be from last time, and that has to go as well.
            Cmd::TurnOff if self.leftover_kept && !self.leftover.is_empty() => {
                self.put_back_leftover()
            }
            Cmd::TurnOff => self.tell_dog(ToDog::Undo),
            Cmd::GetReady => {
                self.need_dog(true);
            }
            Cmd::Optimize { volt } => self.start_optimize(volt),
            Cmd::FindVoltage { core_mhz, mem_mhz, cap_mhz } => {
                self.start_voltage(core_mhz, mem_mhz, cap_mhz)
            }
            Cmd::Compare { program, kind, profile, ideas, fans } => {
                self.start_compare(program, kind, *profile, ideas, fans)
            }
            Cmd::StopCompare => {
                self.stop_compare("The test stopped. Your setup from before is on.")
            }
            Cmd::ForgetReport => self.set(|v| v.report = None),
            Cmd::LookAtGame(program) => self.look_at_game(program),
            Cmd::SetDriver { program, knob, value } => {
                if self.need_dog(true) {
                    self.tell_dog(ToDog::DriverSetting { program, knob, value });
                }
            }
            Cmd::GetPawnIo => {
                if self.need_dog(true) {
                    self.set(|v| v.pawn = Pawn::Working);
                    self.tell_dog(ToDog::GetPawnIo);
                }
            }
            Cmd::WatchPrograms(list) => {
                self.watch_programs = list;
                self.set(|v| v.running.clear());
            }
            Cmd::Confirm => self.tell_dog(ToDog::Confirm),
            Cmd::Undo => self.tell_dog(ToDog::Undo),
            Cmd::Defaults => self.defaults(),
            Cmd::PutBackLeftover => self.put_back_leftover(),
            Cmd::ForgetLeftover => {
                // Only the message goes away. The old values are still good to know.
                self.leftover_kept = true;
                let on = lock(&self.view).on;
                let _ = self.save_old(&self.all_old(), !on);
                self.set(|v| v.leftover = None);
            }
            Cmd::UseGpu(uuid) => self.use_gpu(uuid),
            Cmd::WatchVram(on) => self.watch_vram = on,
            Cmd::WatchRam(on) => self.watch_ram = on,
            Cmd::FreeRam => self.free_ram(),
            Cmd::AutoRam(on) => self.auto_ram = on,
            Cmd::CloseProgram { program, force } => self.close_program(&program, force),
            Cmd::CountFrames(on) => {
                self.count_frames = on;
                // A running test needs the frames in any case.
                self.tell_dog(ToDog::CountFrames(on || self.compare.is_some()));
            }
            // A running test decides this alone.
            Cmd::Help(_) if self.compare.is_some() => {}
            Cmd::Help(help) => {
                self.help = help;
                self.tell_dog(ToDog::Help(help));
            }
            Cmd::WatchFans(on) => {
                self.watch_fans = on;
                self.tell_dog(ToDog::WatchFans(on));
            }
            Cmd::UsePower(level) => self.use_power(level),
            Cmd::UsePlan(id) => match self.rig.as_ref().map(|r| r.set_plan(&id)) {
                Some(Err(e)) => self.say(Mood::Bad, format!("{e}.")),
                _ => self.say(Mood::Info, "Your own power plan is back."),
            },
            Cmd::Check => {
                let link = self.rig.as_ref().map(|r| r.link()).unwrap_or_default();
                let hotter_by = self.store.cooling().hotter_by();
                let slower = sessions::slower(&self.store.sessions());
                let facts = Facts { link, hotter_by, slower, ..os::check::facts() };
                self.set(|v| v.facts = Some(facts));
            }
            Cmd::ClearPlayed => {
                self.set(|v| v.played.clear());
                self.save_played();
            }
            Cmd::Hidden(h) => self.hidden = h,
            Cmd::Quit { .. } => {}
        }
    }

    fn save_played(&mut self) {
        self.played_saved = Instant::now();
        let list = lock(&self.view).played.clone();
        let _ = self.store.save_played(&list);
    }

    fn use_power(&mut self, level: Level) {
        let Some(rig) = &self.rig else { return };
        let r = match self.is_pretend() {
            true => rig.set_plan(power_plan::id_of(level)),
            false => match power_plan::use_level(level) {
                Err(e) if e.denied => {
                    // Windows wants an administrator for a new plan, and only the first time.
                    if self.need_dog(true) {
                        self.tell_dog(ToDog::UsePower(level));
                    }
                    return;
                }
                r => r.map_err(|e| e.text),
            },
        };
        self.tell_dog(ToDog::PlansChanged);
        self.power_done(r);
    }

    /// Each power plan has its own turbo value, so new plans mean new values.
    fn new_plans(&mut self) {
        if let Some(rig) = self.rig.as_mut().filter(|_| self.leftover.turbo.is_none()) {
            rig.learn_turbo();
            let turbo = rig.controls().turbo;
            let plans = plans(&self.source);
            self.set(|v| {
                v.controls.turbo = turbo;
                v.plans = plans;
            });
        }
    }

    fn power_done(&mut self, r: Result<(), String>) {
        match r {
            Ok(()) => {
                self.new_plans();
                let on = self.read().ok().and_then(|n| n.plan);
                let name = on.map(|id| lock(&self.view).plan_name(&id).to_owned());
                self.say(Mood::Good, format!("Power: {}.", name.unwrap_or_else(|| "done".into())));
            }
            Err(e) => self.say(Mood::Bad, format!("{e}.")),
        }
    }

    fn look_at_game(&self, program: String) {
        let values = match self.is_pretend() {
            true => Ok(Values::default()),
            false => driver_settings::read(&program),
        };
        self.set(|v| v.game = Some((program, values)));
    }

    /// What holds this game back? A test changes the setup all the time, so not then.
    fn look_for_limit(&mut self, f: &Frames) {
        let thread = match self.is_pretend() {
            true => Some(91.0),
            false => self.busiest.step(&f.program),
        };
        let (phase, stats, cpu) = {
            let v = lock(&self.view);
            (v.phase, v.stats.clone(), v.cpu.load_pct)
        };
        if phase != Phase::Ready {
            return;
        }
        let pretend = self.is_pretend();
        let second = limit::Second { stats, fps: f.fps, thread, cpu };
        let why = self.watch.add(&f.program, second, || {
            let hertz = os::check::facts().hertz.map(|h| h.0);
            let limit = (!pretend).then(|| driver_settings::read(&f.program).ok()).flatten();
            limit::caps(hertz, limit.and_then(|l| l.fps))
        });
        self.set(|v| v.why = Some(why));
    }

    /// Writes the story of this game, one second at a time.
    fn note_second(&mut self, f: &Frames) {
        let (phase, stats, now, why, mode, driver) = {
            let v = lock(&self.view);
            let mode = v.mode.filter(|_| v.on).map_or(crate::frames::NO_MODE, |m| m.name());
            let driver = v.info.as_ref().map(|i| i.driver.clone()).unwrap_or_default();
            (v.phase, v.stats.clone(), v.now.clone(), v.why.clone(), mode, driver)
        };
        // Battery makes everything slower, and that is nobody's fault.
        if phase != Phase::Ready || (!self.is_pretend() && os::on_battery()) {
            return;
        }
        let limit = why.filter(|w| w.program == f.program).and_then(|w| w.answer).map(|a| a.limit);
        let setup = Settings { fans: None, ..now.gpu_part() };
        let limits = now.turbo.as_ref().map(|t| (turbo_is_off(t), cpu_limit(t)));
        let setup = format!("{} {limits:?}", setup.describe());
        let s = sessions::Second { frames: f, stats: &stats, limit, mode, setup, driver: &driver };
        let before = self.playing.add(Instant::now(), s);
        self.session_done(before);
    }

    /// You left a game. Tell the story of it.
    fn session_done(&mut self, s: Option<Session>) {
        let Some(s) = s else { return };
        let mut all = self.store.sessions();
        let enough = if self.is_pretend() { 5 } else { sessions::ENOUGH_SECS };
        if !sessions::remember(&mut all, s.clone(), enough) {
            return;
        }
        let _ = self.store.save_sessions(&all);
        let text = format!("{} {}", s.played(), s.why());
        self.set(|v| v.last_game = Some(s));
        self.say(Mood::Info, text);
    }

    /// One more second of playing.
    fn on_frames(&mut self, f: Option<Frames>) {
        self.compare_second(f.as_ref());
        // A desktop program also draws frames, but only games count.
        let load = lock(&self.view).stats.load_pct;
        let known = |f: &Frames| self.watch_programs.contains(&f.program.to_lowercase());
        let f = f.filter(|f| crate::frames::is_game(f, load, known(f)));
        if let Some(f) = &f {
            self.look_for_limit(f);
            self.note_second(f);
        }
        let done = self.playing.poll(Instant::now());
        self.session_done(done);
        self.set(|v| {
            if let Some(f) = &f
                && v.phase == Phase::Ready
            {
                let mode = v.mode.filter(|_| v.on).map_or(crate::frames::NO_MODE, |m| m.name());
                add_second(&mut v.played, f, mode);
            }
            v.frames = f;
        });
        if self.played_saved.elapsed() > Duration::from_secs(30) {
            self.save_played();
        }
    }

    fn tell_dog(&mut self, m: ToDog) {
        if let Some(dog) = &mut self.dog
            && dog.send(&m).is_err()
        {
            self.dog_is_gone();
        }
    }

    /// Makes sure a watchdog runs, with admin rights if the change needs them.
    fn need_dog(&mut self, admin: bool) -> bool {
        if self.dog.as_ref().is_some_and(|d| d.is_admin() || !admin) {
            return true;
        }
        if let Some(old) = self.dog.take() {
            // The one without rights puts its power plan back, then the new one takes over.
            old.close(false, CLOSE_TIME);
            self.session = Settings::default();
            self.set(|v| v.on = false);
        }
        let source = match (&self.source, admin) {
            (Source::Nvidia(_), false) => Source::PlanOnly,
            (s, _) => s.clone(),
        };
        let is_real = matches!(source, Source::Nvidia(_));
        self.set(|v| {
            v.phase = Phase::Busy(if is_real {
                "Waiting for your permission"
            } else {
                "Starting the watchdog"
            })
        });
        // The pretend GPU never needs rights.
        let notes = self.rig.as_ref().map_or(Notes::default(), |r| r.notes());
        let started = Client::start(&self.exe, source, notes, admin && is_real);
        self.set(|v| v.phase = Phase::Ready);
        match started {
            Ok(mut dog) => {
                if !is_real && admin {
                    dog.trust_as_admin();
                }
                let pid = dog.process_id();
                let controls = dog.controls().clone();
                if let Some(r) = self.rig.as_mut().filter(|_| admin) {
                    r.note(dog.notes());
                }
                self.dog = Some(dog);
                // A watchdog that only does the power plan knows nothing about controls.
                let lost = if admin { self.learn(controls) } else { vec![] };
                self.say_skipped(&lost);
                self.set(|v| v.watchdog_pid = Some(pid));
                if admin {
                    // A new watchdog does not know what you want yet.
                    self.tell_dog(ToDog::CountFrames(self.count_frames));
                    self.tell_dog(ToDog::Help(self.help));
                    self.tell_dog(ToDog::WatchFans(self.watch_fans));
                }
                true
            }
            Err(StartError::Declined) => {
                self.say(Mood::Info, "No administrator rights, so nothing was changed.");
                false
            }
            Err(StartError::Other(e)) => {
                self.say(Mood::Bad, format!("{e}. Nothing was changed."));
                false
            }
        }
    }

    /// What is different from now. Tells you if there is nothing to do.
    fn difference(&self, want: &Settings) -> Option<Settings> {
        match self.read() {
            Ok(now) => {
                let change = want.changes_from(&now);
                if change.is_empty() {
                    self.say(Mood::Info, "There is nothing to change.");
                    return None;
                }
                Some(change)
            }
            Err(e) => {
                self.say(Mood::Bad, format!("Nothing was changed: {e}."));
                None
            }
        }
    }

    /// The mode you want is on already, from an earlier session. So nothing has to change,
    /// but the watchdog has to know about it and what to go back to.
    fn adopt(&mut self, want: Option<&Settings>) {
        let Ok(now) = self.read() else { return };
        let mut old = self.leftover.clone();
        // Without old values, factory is the best we can go back to.
        if let (Some(rig), Some(want)) = (&self.rig, want) {
            old.fill_from(&rig.controls().defaults().only_where(want));
        }
        let old = old.changes_from(&now);
        self.session = old.clone();
        self.leftover = Settings::default();
        if let Err(e) = self.save_old(&old, false) {
            return self.say(Mood::Bad, format!("{e}."));
        }
        self.show_leftover(LeftoverWhy::Kept);
        self.tell_dog(ToDog::Adopt(old));
    }

    fn apply(&mut self, want: Settings, trusted: bool, confirm_secs: u64) {
        let is_on = lock(&self.view).on;
        let kept = self.leftover_kept && !self.leftover.is_empty();
        if !is_on && self.mode_next.is_some() {
            let same = self.read().is_ok_and(|now| want.changes_from(&now).is_empty());
            if (same || kept && trusted) && !self.need_dog(true) {
                return;
            }
            if same {
                return self.adopt(Some(&want));
            }
            // Most of it is on from last time, and the rest comes on top now.
            if kept && trusted {
                self.adopt(None);
            }
        }
        // Two modes can have the same values. Then only the name changes.
        if is_on
            && let Some(mode) = self.mode_next
            && self.read().is_ok_and(|now| want.changes_from(&now).is_empty())
        {
            self.set(|v| v.mode = Some(mode));
            return self.say(Mood::Good, format!("{} is on and saved.", mode.name()));
        }
        let Some(change) = self.difference(&want) else { return };
        if !self.need_dog(change.needs_admin()) {
            return;
        }
        // Look again. The prompt may have been open for a while, and by now
        // we know which controls really work.
        let controls = lock(&self.view).controls.clone();
        let want = want.without_unsupported(&controls);
        let Some(change) = self.difference(&want) else { return };
        self.set(|v| {
            // A hint about skipped controls should stay visible.
            v.notice = v.notice.take().filter(|n| n.text.contains("skipped"));
            v.phase = Phase::Busy("Applying");
        });
        if let Err(e) = self.send_change(change, confirm_secs, trusted) {
            self.set(|v| v.phase = Phase::Ready);
            self.say(Mood::Bad, e);
        }
    }

    /// Saves the old values to disk, then tells the watchdog. No save, no change.
    fn send_change(
        &mut self,
        change: Settings,
        confirm_secs: u64,
        trusted: bool,
    ) -> Result<(), String> {
        let now = self.read().map_err(|e| format!("Nothing was changed: {e}."))?;
        let before = self.session.clone();
        self.session.fill_from(&now.only_where(&change));
        if let Err(e) = self.save_old(&self.all_old(), false) {
            self.session = before;
            return Err(format!("{e}. Nothing was changed."));
        }
        self.tell_dog(ToDog::Apply { change, confirm_secs, trusted });
        Ok(())
    }

    fn defaults(&mut self) {
        // This button works at any moment, also in the middle of auto optimize.
        self.job = None;
        self.compare = None;
        let _ = self.store.set_trying(None);
        self.set(|v| {
            v.tuning = None;
            v.comparing = None;
        });
        if !self.need_dog(true) {
            return;
        }
        self.set(|v| v.phase = Phase::Busy("Restoring default settings"));
        self.clears_leftover = true;
        self.tell_dog(ToDog::Defaults { plan: self.leftover.plan.clone() });
    }

    fn put_back_leftover(&mut self) {
        let old = match self.read() {
            Ok(now) => self.leftover.changes_from(&now),
            Err(e) => return self.say(Mood::Bad, format!("Nothing was changed: {e}.")),
        };
        if !self.need_dog(old.needs_admin()) {
            return;
        }
        self.set(|v| v.phase = Phase::Busy("Putting the old settings back"));
        self.clears_leftover = true;
        self.tell_dog(ToDog::PutBack(old));
    }

    fn use_gpu(&mut self, uuid: String) {
        // Only when nothing of ours is active on the other card.
        let busy = {
            let v = lock(&self.view);
            v.on || v.phase != Phase::Ready || v.leftover.is_some()
        };
        if busy {
            return self.say(Mood::Info, "Restore the current GPU first, then switch.");
        }
        if let Some(dog) = self.dog.take() {
            dog.close(false, CLOSE_TIME);
        }
        self.source = Source::Nvidia(uuid);
        self.set(|v| v.watchdog_pid = None);
        self.open_gpu();
    }

    fn close_program(&mut self, program: &Program, force: bool) {
        let close = if force { process::force_close } else { process::ask_to_close };
        let results: Vec<_> =
            program.parts.iter().map(|p| close(p.pid, &p.name, p.started)).collect();
        // Most processes have no window to ask, and some end together with the first one.
        let worked = results.iter().any(Result::is_ok);
        let name = &program.name;
        match results.into_iter().find_map(Result::err).filter(|_| !worked) {
            Some(e) => self.say(Mood::Bad, format!("{e}.")),
            None if force => self.say(Mood::Good, format!("{name} was closed.")),
            None => self
                .say(Mood::Good, format!("Asked {name} to close. It may want you to save first.")),
        }
    }

    fn free_ram(&mut self) {
        if self.freeing.is_some() {
            return;
        }
        let mut games = self.watch_programs.clone();
        // A real game needs a lot of VRAM, also one that we do not know yet.
        let big = self.vram_users().unwrap_or_default();
        games.extend(big.iter().filter(|u| u.bytes >= 700 << 20).map(|u| u.name.to_lowercase()));
        let us = {
            let v = lock(&self.view);
            games.extend(v.played.iter().map(|p| p.program.to_lowercase()));
            [Some(std::process::id()), v.watchdog_pid].into_iter().flatten().collect::<Vec<_>>()
        };
        // Big programs take a moment, and the watchdog waits for a sign of life from here.
        self.freeing = Some(std::thread::spawn(move || {
            let before = os::ram::level().0;
            let count = os::ram::free(&games, &us);
            std::thread::sleep(Duration::from_secs(1));
            (count, before.saturating_sub(os::ram::level().0))
        }));
    }

    fn ram_is_back(&mut self) {
        let Some(t) = self.freeing.take_if(|t| t.is_finished()) else { return };
        let Ok((count, bytes)) = t.join() else { return };
        self.freed_at = Some(Instant::now());
        match bytes >> 20 {
            0..100 => self.say(Mood::Info, "There was nothing worth getting back."),
            mb => self.say(
                Mood::Good,
                format!("Got {:.1} GB of RAM back from {count} processes.", mb as f64 / 1024.0),
            ),
        }
    }

    /// Helps a game by itself, if you want that.
    fn watch_level(&mut self) {
        let rested = self.freed_at.is_none_or(|t| t.elapsed() >= ram::PAUSE);
        if self.auto_ram
            && rested
            && ram::is_tight(os::ram::level())
            && os::window::front_is_full_screen()
        {
            self.free_ram();
        }
    }

    /// Reads messages from the watchdog.
    fn listen(&mut self) {
        let Some(dog) = &mut self.dog else { return };
        match dog.receive() {
            Ok(messages) => {
                for m in messages {
                    self.on_message(m);
                }
            }
            Err(_) => self.dog_is_gone(),
        }
    }

    fn on_message(&mut self, m: FromDog) {
        match m {
            FromDog::Ready(..) => {}
            FromDog::Warning(text) => self.say(Mood::Bad, text),
            FromDog::Fans(f) => self.set(|v| v.fans = Some(f)),
            FromDog::Power(r) => self.power_done(r),
            FromDog::PawnIo(r) => {
                let ready = lock(&self.view).controls.has(Control::CpuVolt);
                self.set(|v| {
                    v.pawn = match &r {
                        Ok(false) => Pawn::Nothing,
                        Ok(true) => Pawn::Restart,
                        Err(e) => Pawn::Failed(e.clone()),
                    }
                });
                match r {
                    Ok(false) if ready => {
                        self.say(Mood::Good, "The processor undervolt is ready.")
                    }
                    Ok(false) => self.say(
                        Mood::Info,
                        "PawnIO is installed, but this processor does not let us. The Lab page says why.",
                    ),
                    Ok(true) => self.say(Mood::Info, "PawnIO is installed. Restart the PC once."),
                    Err(e) => self.say(Mood::Bad, format!("{e}.")),
                }
            }
            FromDog::DriverSettingDone(r) => {
                match r {
                    Ok(()) => self.say(Mood::Good, "Saved in the NVIDIA driver."),
                    Err(e) => self.say(Mood::Bad, format!("Nothing was changed: {e}.")),
                }
                let program = lock(&self.view).game.as_ref().map(|g| g.0.clone());
                if let Some(p) = program {
                    self.look_at_game(p);
                }
            }
            FromDog::Frames(f) => self.on_frames(f),
            FromDog::NoFrames(why) => self.set(|v| v.no_frames = Some(why)),
            FromDog::Calmed(n) => self.set(|v| v.calmed = n),
            FromDog::Learned(controls) => {
                let lost = self.learn(controls);
                self.say_skipped(&lost);
            }
            FromDog::Notes(notes) => {
                if let Some(r) = &mut self.rig {
                    r.note(notes);
                }
            }
            FromDog::Applied { .. } if self.job.is_some() => self.job_applied(),
            FromDog::Applied { confirm_secs } => {
                let total = Duration::from_secs(confirm_secs);
                self.set(|v| {
                    v.phase = Phase::Waiting { until: Instant::now() + total, total };
                    v.marks.push((Instant::now(), "New settings"));
                });
            }
            FromDog::Confirmed => {
                let mode = self.mode_next;
                // The clock limit may have changed since we saved.
                let _ = self.save_old(&self.all_old(), false);
                self.watch.forget();
                self.set(|v| {
                    // Values you kept before come without a countdown, so there is no mark yet.
                    if !matches!(v.phase, Phase::Waiting { .. }) {
                        v.marks.push((Instant::now(), "New settings"));
                    }
                    if v.phase != Phase::Comparing {
                        v.phase = Phase::Ready;
                    }
                    v.on = true;
                    v.mode = mode;
                });
                if self.compare.is_some() {
                    return;
                }
                if let Some((mood, text, at)) = self.after_confirm.take()
                    && at.elapsed() < Duration::from_secs(3)
                {
                    return self.say(mood, text);
                }
                let name = mode.map_or("Your settings", |m| m.name());
                self.say(Mood::Good, format!("{name} is on and saved."));
            }
            FromDog::Restored { why, all, error } => {
                let clears_leftover = std::mem::take(&mut self.clears_leftover);
                if let Some(e) = error {
                    // Keep the saved values, so you can try again.
                    self.leftover = self.all_old();
                    self.session = Settings::default();
                    self.set(|v| {
                        v.phase = Phase::Ready;
                        v.on = false;
                    });
                    self.show_leftover(LeftoverWhy::Crash);
                    return self.say(
                        Mood::Bad,
                        format!("Could not put everything back: {e}. A PC restart resets the GPU."),
                    );
                }
                if matches!(why, Why::DriverReset | Why::ValuesChanged | Why::TooHot) {
                    self.set(|v| v.trouble += 1);
                }
                if all {
                    self.session = Settings::default();
                }
                if clears_leftover {
                    self.leftover = Settings::default();
                    self.show_leftover(LeftoverWhy::Kept);
                }
                let _ = self.save_old(&self.all_old(), false);
                self.end_compare(Mood::Bad, why.text());
                self.set(|v| {
                    v.phase = Phase::Ready;
                    v.on = !all;
                    v.mode = v.mode.filter(|_| !all);
                    v.marks.push((Instant::now(), "Old settings"));
                });
                if self.job.is_some() && why != Why::Defaults {
                    return self.job_restored(&why);
                }
                if let Some((mood, text)) = self.after_restore.take() {
                    return self.say(mood, text);
                }
                let mood = match why {
                    Why::YouAsked | Why::Defaults => Mood::Good,
                    Why::NotConfirmed | Why::AppClosed => Mood::Info,
                    _ => Mood::Bad,
                };
                self.say(mood, why.text());
            }
            FromDog::Failed(e) => {
                self.clears_leftover = false;
                self.after_restore = None;
                if self.job.take().is_some() {
                    let _ = self.store.set_trying(None);
                    self.set(|v| v.tuning = None);
                }
                self.end_compare(Mood::Bad, e.clone());
                if !lock(&self.view).on {
                    self.session = Settings::default();
                    let _ = self.save_old(&self.all_old(), false);
                }
                self.set(|v| v.phase = Phase::Ready);
                self.say(Mood::Bad, e);
            }
            FromDog::Done => {}
        }
    }

    /// The watchdog ended without a goodbye. Say so and offer to clean up.
    fn dog_is_gone(&mut self) {
        self.dog = None;
        self.job = None;
        self.compare = None;
        let _ = self.store.set_trying(None);
        self.clears_leftover = false;
        let had_changes = !self.session.is_empty();
        self.leftover = self.all_old();
        if let Ok(now) = self.read() {
            self.leftover = self.leftover.changes_from(&now);
        }
        self.session = Settings::default();
        self.set(|v| {
            v.phase = Phase::Ready;
            v.on = false;
            v.mode = None;
            v.tuning = None;
            v.comparing = None;
            v.watchdog_pid = None;
            v.frames = None;
            v.fans = None;
            v.pawn = Pawn::Nothing;
            v.calmed = 0;
        });
        if had_changes {
            self.show_leftover(LeftoverWhy::WatchdogGone);
        }
        self.say(Mood::Bad, "The watchdog stopped by itself.");
    }

    fn quit(&mut self, keep: bool) {
        self.job = None;
        self.compare = None;
        self.save_played();
        let last = self.playing.end();
        self.session_done(last);
        let _ = self.store.set_trying(None);
        let on = lock(&self.view).on;
        let mut session_over = true;
        if let Some(dog) = self.dog.take() {
            let last = dog.close(keep, CLOSE_TIME);
            let failed = last.iter().any(|m| matches!(m, FromDog::Restored { error: Some(_), .. }));
            // Only drop the saved values when we know the old ones are back.
            session_over = last.last() == Some(&FromDog::Done) && !failed && !(keep && on);
        }
        if session_over {
            self.session = Settings::default();
        }
        if keep && on {
            // The watchdog always turns these back.
            for c in [Control::Turbo, Control::Boost, Control::CpuVolt] {
                self.session.remove(c);
            }
        }
        let was_kept = self.leftover_kept && !self.leftover.is_empty();
        let _ = self.save_old(&self.all_old(), (keep && on) || was_kept);
    }
}
