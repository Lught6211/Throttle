//! The window. It only draws and sends commands, the engine does the work.

mod cockpit;
mod details;
mod fans;
mod fix;
mod games;
mod home;
mod lab;
mod programs;
mod settings;
mod share;
mod speed;
mod switches;
mod theme;
mod trace;
mod tray;
mod tune;
mod update;
mod why;

use crate::auto::{Action, Auto};
use crate::community::Community;
use crate::contest::Report;
use crate::engine::{Cmd, Engine, Leftover, LeftoverWhy, Mood, Phase, View};
use crate::fans::FanPlan;
use crate::gpu::{Cap, Controls, Fan, Settings, Volt, cpu_limit, turbo_is_off};
use crate::look::Design;
use crate::os::power_plan;
use crate::os::process::{give_back_memory, own_memory};
use crate::os::tray::Tray;
use crate::os::window;
use crate::profiles::{Kind, Limit, Profile};
use crate::ram::Program;
use crate::sessions::Session;
use crate::shared::Level;
use crate::store::{Config, Faster, Store, Tuned};
use crate::tune::logic::Best;
use crate::update::{RESTARTED, Updater};
use crate::watchdog::messages::Help;
use crate::{TITLE, drivers, uninstall};
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, FontId, Frame, Key, Layout, Margin, Modifiers,
    Panel, RichText, ScrollArea, Sense, Shape, Stroke, Ui, ViewportCommand, pos2, vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use theme::{
    BLUE, GAP, accent, bold, dim, dot, line, look, main_button, mode_color, note, set_accent,
    small, split_row,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Fix,
    Home,
    Tune,
    Speed,
    Games,
    Fans,
    Lab,
    Switches,
    Programs,
    Details,
    Settings,
    Help,
}

impl Tab {
    /// Always in the bar. This is all most people need.
    const MAIN: [Tab; 4] = [Tab::Fix, Tab::Home, Tab::Games, Tab::Settings];
    /// Behind More.
    const MORE: [Tab; 8] = [
        Tab::Speed,
        Tab::Fans,
        Tab::Tune,
        Tab::Lab,
        Tab::Switches,
        Tab::Programs,
        Tab::Details,
        Tab::Help,
    ];

    fn name(self) -> &'static str {
        match self {
            Tab::Fix => "Speed up",
            Tab::Home => "Drive",
            Tab::Speed => "Boost",
            Tab::Tune => "Tune",
            Tab::Games => "Games",
            Tab::Fans => "Fans",
            Tab::Lab => "Lab",
            Tab::Switches => "Auto switch",
            Tab::Programs => "Programs",
            Tab::Details => "Details",
            Tab::Settings => "Settings",
            Tab::Help => "Help",
        }
    }

    /// The simple view hides these.
    fn is_advanced(self) -> bool {
        matches!(self, Tab::Tune | Tab::Lab | Tab::Switches | Tab::Programs | Tab::Details)
    }
}

/// Pages with text never get wider than this. Long lines are hard to read.
const TEXT_WIDTH: f32 = 1120.0;
/// On Windows we draw our own title bar, so the whole window looks like one piece.
/// Linux desktops have their own ideas about that.
fn own_title_bar(c: &Config) -> bool {
    cfg!(windows) && !c.system_title_bar
}

/// Good news goes away by itself after this time. Bad news waits for you.
const NOTICE_TIME: Duration = Duration::from_secs(8);
/// Without a click or key for this long, RAM we do not need goes back to Windows.
const QUIET_TIME: Duration = Duration::from_secs(15);

pub struct App {
    engine: Engine,
    store: Store,
    config: Config,
    /// The profile you are looking at.
    kind: Kind,
    /// Values on the sliders. Not active until you press Apply.
    draft: Settings,
    /// Which GPU and controls the sliders were made for.
    made_for: (String, Controls),
    tab: Tab,
    /// The driver warning is unfolded.
    show_driver: bool,
    /// The program you may want to close.
    /// And which memory it is about.
    closing: Option<(Program, &'static str)>,
    /// You clicked an uninstall button. True means settings too.
    asks_uninstall: Option<bool>,
    /// You said yes to it, so it happens once the window is closed.
    uninstall: Option<bool>,
    /// The change that waits for your Keep: which mode and which values.
    pending: Option<(Kind, Settings)>,
    /// Same for the result of auto optimize.
    seen_best: Option<Best>,
    trouble: u32,
    auto: Auto,
    /// You said this mode feels good.
    thanked: Option<Kind>,
    new_program: String,
    new_mode: Kind,
    autostart: Option<bool>,
    /// Start as a small icon in the task bar.
    start_hidden: u8,
    hidden: bool,
    /// Last click or key, and if we already gave RAM back since then.
    quiet: (Instant, bool),
    memory: (Instant, u64),
    /// When the report was copied, for the little "Copied" text.
    copied: Option<Instant>,
    /// What we last told the watchdog about other programs.
    help: Help,
    windows: Option<String>,
    /// Own values of the game that runs now. They replace the mode.
    own: Option<Profile>,
    seen_report: Option<Report>,
    /// The game on the Games page, and the last one we asked the driver about.
    game: String,
    asked_game: String,
    duel: (Kind, Kind),
    /// Frame limit on the slider.
    fps: u32,
    /// The Fans page shows this mode, or what the fans always do.
    fan_for: Option<Kind>,
    /// While you drag, before the fans hear about it.
    curve_drag: Option<[u32; 6]>,
    fixed_drag: Option<u32>,
    size_drag: Option<u32>,
    /// The power level we set last: with the charger, on battery, and was a mode on.
    power_set: Option<(Option<Level>, bool)>,
    /// A file window is open and will tell us what you picked.
    picking: Option<Receiver<Option<PathBuf>>>,
    updater: Updater,
    /// When we last looked for a new version.
    looked_at: Option<Instant>,
    show_update: bool,
    tray: Option<Tray>,
    /// When the menu of the icon was made.
    tray_at: Instant,
    /// The window is hidden, only the icon is there.
    in_tray: bool,
    /// The window was never on the screen so far, so it needs a place first.
    aside: bool,
    /// This click on the X was handled already.
    old_close: bool,
    /// The app really has to end now, not just hide. `restart` starts the new exe after that.
    leaving: bool,
    restart: bool,
    /// The last second of the Resizable BAR test.
    bar_tick: Instant,
    /// You clicked the BIOS button once.
    ask_bios: bool,
    /// The picture with your result is open, and when it was copied.
    card: bool,
    card_copied: Option<std::time::Instant>,
    community: Community,
    /// The last game you were told about while the window was hidden.
    told_game: Option<Session>,
    /// What you said you fixed, and when.
    did: Option<(String, Instant)>,
    /// Sliders of the Lab page.
    lab_volt: Option<(u32, u32)>,
    lab_cpu: Option<i32>,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        engine: Engine,
        store: Store,
        tab: Tab,
        start_hidden: bool,
    ) -> Self {
        let config = store.config();
        theme::set_look(ctx, config.look);
        let mut app = Self {
            kind: config.last_profile,
            draft: Settings::default(),
            made_for: (String::new(), Controls::none("")),
            tab,
            show_driver: false,
            closing: None,
            asks_uninstall: None,
            uninstall: None,
            pending: None,
            seen_best: None,
            trouble: 0,
            auto: Auto::default(),
            thanked: None,
            new_program: String::new(),
            new_mode: Kind::Gaming,
            autostart: None,
            start_hidden: if start_hidden { 4 } else { 0 },
            hidden: false,
            quiet: (Instant::now(), false),
            memory: (Instant::now(), memory_now()),
            copied: None,
            help: Help::default(),
            windows: None,
            own: None,
            seen_report: None,
            game: String::new(),
            asked_game: String::new(),
            duel: (Kind::Gaming, Kind::Quiet),
            fps: 60,
            fan_for: None,
            curve_drag: None,
            fixed_drag: None,
            size_drag: None,
            power_set: None,
            picking: None,
            bar_tick: Instant::now(),
            updater: {
                let ctx = ctx.clone();
                Updater::new(store.dir().into(), move || ctx.request_repaint())
            },
            tray: {
                let ctx = ctx.clone();
                Tray::new(move || ctx.request_repaint())
            },
            tray_at: Instant::now(),
            in_tray: false,
            aside: start_hidden,
            old_close: false,
            looked_at: None,
            show_update: false,
            leaving: false,
            restart: false,
            ask_bios: false,
            card: false,
            card_copied: None,
            community: Community::default(),
            told_game: engine.view().last_game,
            did: None,
            lab_volt: None,
            lab_cpu: None,
            engine,
            store,
            config,
        };
        let view = app.engine.view();
        if view.went_down {
            app.after_a_crash();
        }
        app.load_profile(app.mode_on(&view).unwrap_or(app.kind), &view);
        app.open_page(tab);
        app.watch_programs();
        app.engine.send(Cmd::CountFrames(app.config.count_frames));
        app.engine.send(Cmd::AutoRam(app.config.auto_ram));
        let clean = view.leftover.as_ref().is_none_or(|l| l.why.is_harmless());
        let needs_dog = !app.config.switches.is_empty()
            || app.config.fans != FanPlan::Auto
            || app.config.bar_test.is_some()
            // Windows only tells an administrator about frames.
            || app.config.count_frames;
        // A mode from last time goes on, if you get asked for permission anyway.
        let old = app.last_mode_on(&view).map(|(k, _)| k).filter(|_| needs_dog);
        let start = old.or(app.config.on_start.then_some(app.kind));
        match start.filter(|k| clean && app.is_tested(*k, &view)) {
            Some(kind) => app.turn_on(kind, &view),
            None if needs_dog => app.engine.send(Cmd::GetReady),
            None => {}
        }
        app.after_update();
        app
    }

    /// Too little voltage is the first suspect. Turning it on again could end in a circle.
    fn after_a_crash(&mut self) {
        let mut had = false;
        for k in Kind::ALL {
            had |= self.config.profiles.get_mut(k).no_undervolt();
        }
        for own in self.config.switches.iter_mut().filter_map(|s| s.own.as_mut()) {
            had |= own.no_undervolt();
        }
        if had {
            self.save_config();
            self.engine.say(
                Mood::Bad,
                "The PC went down while an undervolt was on, so it is off now. Try a bit more voltage on the Lab page.",
            );
        }
    }

    fn is_tested(&self, kind: Kind, view: &View) -> bool {
        let driver = view.info.as_ref().map(|i| i.driver.as_str());
        self.config.profiles.get(kind).is_tested(driver)
    }

    /// The mode that is on. Also one from last time that nobody looks after yet.
    fn mode_on(&self, view: &View) -> Option<Kind> {
        if view.on || view.phase != Phase::Ready {
            return view.mode.filter(|_| view.on);
        }
        self.last_mode_on(view).map(|(kind, _)| kind)
    }

    /// A mode without a watchdog, and if all of it is on.
    fn last_mode_on(&self, view: &View) -> Option<(Kind, bool)> {
        if view.on || view.phase != Phase::Ready {
            return None;
        }
        let last = self.config.last_profile;
        self.config.profiles.recognize(last, &view.now, &view.controls, &view.plans)
    }

    /// Turns a mode on. Values you kept before with this driver need no countdown.
    fn turn_on(&mut self, kind: Kind, view: &View) {
        self.own = None;
        self.load_profile(kind, view);
        self.config.last_profile = kind;
        self.save_config();
        self.thanked = None;
        self.apply_draft(self.is_tested(kind, view));
    }

    /// Turns on the values a game found for itself. They come from a mode you kept.
    fn turn_on_own(&mut self, kind: Kind, own: Profile, view: &View) {
        let want = own.to_settings(&view.controls, &view.plans);
        self.load_profile(kind, view);
        self.own = Some(own);
        // Right after a test in the game they are on already.
        if view.on && want.changes_from(&view.now).is_empty() {
            return;
        }
        let confirm_secs = self.config.confirm_secs;
        self.engine.send(Cmd::Apply { want, mode: Some(kind), trusted: true, confirm_secs });
    }

    fn apply_draft(&mut self, trusted: bool) {
        self.own = None;
        self.pending = Some((self.kind, self.draft.clone()));
        self.engine.send(Cmd::Apply {
            want: self.draft.clone(),
            mode: Some(self.kind),
            trusted,
            confirm_secs: self.config.confirm_secs,
        });
    }

    /// You pressed Keep. Save it right away, so nothing you liked ever gets lost.
    fn keep(&mut self, view: &View) {
        self.engine.send(Cmd::Confirm);
        let Some(info) = view.info.clone() else { return };
        if let Some((kind, values)) = self.pending.take() {
            let p = self.config.profiles.get_mut(kind);
            p.update_from(&values);
            p.tested_with = Some(info.driver);
        }
        self.save_config();
    }

    fn remember_best(&mut self, best: Best, info: &crate::gpu::GpuInfo) {
        self.config.tuned =
            Some(Tuned { gpu: info.uuid.clone(), driver: info.driver.clone(), best });
        self.save_config();
    }

    fn watch_programs(&self) {
        let switches = self.config.switches.iter().map(|s| &s.program);
        let test = self.config.bar_test.iter().map(|t| &t.program);
        let games = self.config.games.iter().map(|p| games::file_name(p));
        let names = switches.chain(test).cloned().chain(games).map(|n| n.to_lowercase()).collect();
        self.engine.send(Cmd::WatchPrograms(names));
    }

    /// Things that happen by themselves. Also runs while the window is minimized.
    fn housekeeping(&mut self, view: &View) {
        if view.report != self.seen_report {
            self.seen_report = view.report.clone();
            if let Some(r) = &view.report {
                self.use_report(r);
            }
        }
        if view.found != self.seen_best && view.found.is_some_and(|b| b.volt != Volt::Off) {
            self.seen_best = view.found;
            if let (Some(best), Some(info)) = (view.found, &view.info) {
                self.config.undervolt =
                    Some(Tuned { gpu: info.uuid.clone(), driver: info.driver.clone(), best });
                let gaming = &mut self.config.profiles.gaming;
                gaming.volt = best.volt;
                gaming.tested_with = None;
                // The undervolt has its own top speed now.
                if matches!(gaming.limit, Limit::Mhz(_)) {
                    gaming.limit = Limit::Off;
                }
                self.lab_volt = None;
                self.config.last_profile = Kind::Gaming;
                self.save_config();
                self.load_profile(Kind::Gaming, view);
                self.pending = Some((Kind::Gaming, self.draft.clone()));
            }
        }
        if view.found != self.seen_best {
            self.seen_best = view.found;
            if let (Some(best), Some(info)) = (view.found, &view.info) {
                // Saved right away. Missing the countdown must not cost you the whole test.
                self.remember_best(best, info);
                if best.core_mhz != 0 || best.mem_mhz != 0 {
                    self.config.profiles.use_result(&best);
                    self.config.last_profile = Kind::Gaming;
                    self.save_config();
                    self.load_profile(Kind::Gaming, view);
                    self.pending = Some((Kind::Gaming, self.draft.clone()));
                }
            }
        }
        if let (Some(gain), Some(info)) = (view.gain, &view.info)
            && self.config.faster.as_ref().is_none_or(|f| f.gain != gain)
        {
            let (gpu, driver) = (info.uuid.clone(), info.driver.clone());
            self.config.faster = Some(Faster { gpu, driver, gain });
            self.save_config();
        }
        if view.last_game != self.told_game {
            self.told_game = view.last_game.clone();
            // With the window open you see it there.
            if let (Some(s), Some(t), true) = (&view.last_game, &self.tray, self.in_tray) {
                t.say(&format!("{} {}", s.played(), s.why()));
            }
        }
        let always = self.config.fans;
        let help = match view.mode.filter(|_| view.on && view.phase != Phase::Comparing) {
            Some(m) => self.own.as_ref().unwrap_or(self.config.profiles.get(m)).help(always),
            None => Help { fans: always, ..Default::default() },
        };
        if help != self.help {
            self.help = help;
            self.engine.send(Cmd::Help(help));
        }
        self.follow_charger(view);
        self.bar_second(view);
        if view.trouble != self.trouble {
            self.trouble = view.trouble;
            // The driver did not like these values, so ask again next time.
            self.config.profiles.get_mut(self.kind).tested_with = None;
            self.save_config();
        }
        let trouble = view.leftover.as_ref().is_some_and(|l| !l.why.is_harmless());
        if view.phase != Phase::Ready || trouble || self.config.switches.is_empty() {
            return;
        }
        match self.auto.check(&self.config.switches, &view.running, view.mode) {
            None => {}
            Some(Action::Use { mode, program }) if self.is_tested(mode, view) => {
                let own = self.config.switches.iter().find(|s| s.is_for(&program));
                match own.and_then(|s| s.own.clone()) {
                    Some(own) => self.turn_on_own(mode, own, view),
                    None => self.turn_on(mode, view),
                }
                self.engine.say(Mood::Info, format!("{program} started, so {} is on.", mode.name()));
            }
            Some(Action::Use { mode, program }) => self.engine.say(
                Mood::Info,
                format!("{program} started, but you never kept {} with this driver. Turn it on once by hand.", mode.name()),
            ),
            Some(Action::Back(Some(mode))) => self.turn_on(mode, view),
            Some(Action::Back(None)) => self.engine.send(Cmd::TurnOff),
        }
    }

    /// The power level for the charger or for the battery. A mode with its own power plan wins.
    fn follow_charger(&mut self, view: &View) {
        let (plugged, battery) = self.config.power;
        let want = if view.on_battery { battery } else { plugged };
        let mode = view.mode.filter(|_| view.on);
        let mode_plan = mode.is_some_and(|m| self.config.profiles.get(m).plan.is_some());
        let state = (want, mode_plan);
        if view.phase != Phase::Ready || self.power_set == Some(state) {
            return;
        }
        let first = self.power_set.is_none();
        self.power_set = Some(state);
        if mode_plan {
            return;
        }
        match want {
            Some(level) => {
                let id = power_plan::id_of(level);
                let now = view.now.plan.clone().unwrap_or_default();
                if now.eq_ignore_ascii_case(id) {
                    return;
                }
                // Remember your own plan, but never one of ours.
                let ours = [Level::Highest, Level::Saver].map(power_plan::id_of);
                if self.config.plan_before.is_none() && !ours.contains(&now.as_str()) {
                    self.config.plan_before = view.now.plan.clone();
                    self.save_config();
                }
                self.engine.send(Cmd::UsePower(level));
            }
            None => {
                let Some(id) = self.config.plan_before.clone().filter(|_| !first) else { return };
                if self.config.power == (None, None) {
                    self.config.plan_before = None;
                    self.save_config();
                }
                self.engine.send(Cmd::UsePlan(id));
            }
        }
    }

    /// The sliders have values that are not saved yet.
    fn is_edited(&self, view: &View) -> bool {
        self.config.profiles.get(self.kind).to_settings(&view.controls, &view.plans) != self.draft
    }

    /// Puts the values of a profile on the sliders.
    fn load_profile(&mut self, kind: Kind, view: &View) {
        self.kind = kind;
        self.draft = self.config.profiles.get(kind).to_settings(&view.controls, &view.plans);
        self.made_for = (gpu_id(view), view.controls.clone());
    }

    /// Keeps the sliders in step when the GPU changes or a control turns out not to work.
    fn follow_gpu(&mut self, view: &View) {
        if self.made_for.1 == view.controls && self.made_for.0 == gpu_id(view) {
            return;
        }
        let gained = !view.controls.lost_in(&self.made_for.1).is_empty();
        // New power plans bring new turbo values.
        let plans = view.controls.turbo != self.made_for.1.turbo;
        if gained || plans || self.made_for.0 != gpu_id(view) {
            self.load_profile(self.kind, view);
        } else {
            // Only drop what is gone, so your other slider values stay.
            self.draft = self.draft.clone().without_unsupported(&view.controls);
            self.made_for.1 = view.controls.clone();
        }
    }

    fn save_config(&self) {
        let _ = self.store.save_config(&self.config);
    }

    fn open_page(&mut self, tab: Tab) {
        self.tab = tab;
        // Tune starts with the mode that is on, so both pages say the same.
        let view = self.engine.view();
        if tab == Tab::Tune
            && !self.is_edited(&view)
            && let Some(kind) = self.mode_on(&view)
        {
            self.load_profile(kind, &view);
        }
        self.engine.send(Cmd::WatchVram(matches!(tab, Tab::Programs | Tab::Switches | Tab::Games)));
        self.engine.send(Cmd::WatchRam(tab == Tab::Speed));
        self.did = None;
        self.engine.send(Cmd::WatchFans(tab == Tab::Fans));
        if matches!(tab, Tab::Fix | Tab::Speed | Tab::Lab | Tab::Games) {
            self.engine.send(Cmd::Check);
        }
    }

    fn keys(&mut self, ctx: &egui::Context, view: &View) {
        // Do not steal keys while you type a number or answer a question.
        if ctx.text_edit_focused()
            || self.closing.is_some()
            || self.asks_uninstall.is_some()
            || self.show_update
        {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::NONE, Key::F1) {
            self.open_page(Tab::Help);
        }
        match view.phase {
            Phase::Waiting { .. } => {
                if hit(Modifiers::COMMAND, Key::K) {
                    self.keep(view);
                } else if hit(Modifiers::NONE, Key::Escape) {
                    self.engine.send(Cmd::Undo);
                }
            }
            Phase::Ready if matches!(self.tab, Tab::Tune | Tab::Home) => {
                let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4];
                for (key, kind) in keys.into_iter().zip(Kind::ALL) {
                    if hit(Modifiers::NONE, key) {
                        match self.tab {
                            Tab::Tune => self.pick_profile(kind, view),
                            _ => self.turn_on(kind, view),
                        }
                    }
                }
                if self.tab == Tab::Home {
                    return;
                }
                if hit(Modifiers::COMMAND, Key::S) {
                    self.save_profile();
                }
                if hit(Modifiers::COMMAND, Key::Enter) && self.can_apply(view) {
                    self.apply_tune(view);
                }
            }
            _ => {}
        }
    }

    /// Nothing to do if the mode is on already with exactly these values.
    fn can_apply(&self, view: &View) -> bool {
        self.mode_on(view) != Some(self.kind)
            || !view.on
            || !self.draft.changes_from(&view.now).is_empty()
    }

    /// The button on the Tune page. Values you kept before need no countdown.
    fn apply_tune(&mut self, view: &View) {
        let known = !self.is_edited(view) && self.is_tested(self.kind, view);
        self.config.last_profile = self.kind;
        self.save_config();
        self.thanked = None;
        self.apply_draft(known);
    }

    /// The pages, in one line. The ones that few people need are behind More.
    fn nav(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 2.0;
        for tab in Tab::MAIN {
            if nav_item(ui, tab.name(), self.tab == tab, false).clicked() {
                self.open_page(tab);
            }
        }
        let inside = self.more_tabs().contains(&self.tab);
        let r = nav_item(ui, self.more_name(), inside, true);
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(150.0);
            for tab in self.more_tabs() {
                if ui.selectable_label(self.tab == tab, tab.name()).clicked() {
                    self.open_page(tab);
                }
            }
        });
    }

    /// Shows where you are, also if that page is behind More.
    fn more_name(&self) -> &'static str {
        if self.more_tabs().contains(&self.tab) { self.tab.name() } else { "More" }
    }

    /// The Studio design has the pages on the left, if there is room.
    fn has_side(&self, ctx: &egui::Context) -> bool {
        self.config.look.design == Design::Studio && ctx.content_rect().width() >= 980.0
    }

    /// The pages, below each other.
    fn side_nav(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for tab in self.tabs() {
            let on = self.tab == tab;
            let (rect, r) =
                ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, tab.name()));
            let lit = ui.ctx().animate_bool(r.id, on);
            let p = ui.painter();
            if lit > 0.0 {
                p.rect_filled(rect, theme::round(10), accent().gamma_multiply(0.18 * lit));
            } else if r.hovered() {
                p.rect_filled(rect, theme::round(10), look().raised);
            }
            if r.has_focus() {
                let line = Stroke::new(1.0, look().strong);
                p.rect_stroke(rect, theme::round(10), line, egui::StrokeKind::Inside);
            }
            let font = if on { bold(NAV) } else { FontId::proportional(NAV) };
            let color = if on || r.hovered() { look().strong } else { look().muted };
            let at = pos2(rect.left() + 16.0, rect.center().y);
            p.text(at, Align2::LEFT_CENTER, tab.name(), font, color);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.open_page(tab);
            }
        }
    }

    fn tabs(&self) -> Vec<Tab> {
        Tab::MAIN.into_iter().chain(self.more_tabs()).collect()
    }

    fn more_tabs(&self) -> Vec<Tab> {
        let advanced = self.config.advanced;
        Tab::MORE.into_iter().filter(|t| advanced || !t.is_advanced()).collect()
    }

    /// Title, pages and buttons. One line if there is room, or two.
    fn top_bar(&mut self, ui: &mut Ui, view: &View) {
        // The left side has them already.
        if self.has_side(ui.ctx()) {
            self.header(ui, view);
            return self.driver_note(ui, view);
        }
        let names = Tab::MAIN.iter().map(|t| t.name()).chain([self.more_name()]);
        let wide = |n: &str| {
            ui.painter().layout_no_wrap(n.into(), bold(NAV), look().strong).size().x + 24.0
        };
        let nav = names.map(wide).sum::<f32>() + ARROW;
        let all = ui.available_width();
        // The left and the right part need about this much.
        let one_line = all >= nav + 2.0 * 440.0;
        let bar = egui::Rect::from_min_size(ui.cursor().min, vec2(all, 34.0));
        if own_title_bar(&self.config) {
            self.drag_window(ui, bar.expand2(vec2(0.0, 8.0)));
        }
        self.header(ui, view);
        let spot = if one_line {
            egui::Rect::from_center_size(bar.center(), vec2(nav, 34.0))
        } else {
            ui.allocate_exact_size(vec2(all, 34.0), Sense::hover()).0
        };
        let row = Layout::left_to_right(Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(spot).layout(row), |ui| self.nav(ui));
        self.driver_note(ui, view);
    }

    /// Drag the top to move the window, double click to make it big. Like any other title bar.
    fn drag_window(&self, ui: &mut Ui, bar: egui::Rect) {
        let r = ui.interact(bar, ui.scope_id().with("title bar"), Sense::click_and_drag());
        if r.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if r.double_clicked() {
            let big = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!big));
        }
    }

    fn header(&mut self, ui: &mut Ui, view: &View) {
        let mut picked = None;
        let on = self.mode_on(view);
        let whole = self.last_mode_on(view).is_some_and(|(_, whole)| whole);
        let version = driver_of(view);
        let problems = drivers::problems_with(version);
        split_row(
            ui,
            |ui| {
                let name = view.info.as_ref().map_or("No NVIDIA GPU", |i| short_name(&i.name));
                let name_text = RichText::new(name).heading().color(look().strong);
                if view.gpus.len() > 1 {
                    egui::ComboBox::from_id_salt("gpu").selected_text(name_text).show_ui(
                        ui,
                        |ui| {
                            for g in &view.gpus {
                                let is_this = view.info.as_ref().is_some_and(|i| i.uuid == g.uuid);
                                if ui.selectable_label(is_this, short_name(&g.name)).clicked()
                                    && !is_this
                                {
                                    picked = Some(g.uuid.clone());
                                }
                            }
                        },
                    );
                } else {
                    ui.label(name_text);
                }
                let (color, text, more) = match (view.phase, on) {
                    (Phase::Tuning, _) => {
                        (accent(), "Optimizing".into(), "Auto optimize is running.")
                    }
                    (Phase::Comparing, _) => {
                        (accent(), "Testing setups".into(), "Look at the Games page.")
                    }
                    (Phase::Waiting { .. }, _) => {
                        (look().hot, "Waiting for you".into(), "Keep the change or go back.")
                    }
                    (_, Some(m)) if !view.on => {
                        let part = if whole { "still" } else { "partly" };
                        let tip = "From last time. Click the mode once and all of it is on, with the watchdog.";
                        (accent(), format!("{} is {part} on", m.name()), tip)
                    }
                    (_, Some(m)) => (
                        accent(),
                        format!("{} is on", m.name()),
                        "The watchdog puts the old settings back if something goes wrong.",
                    ),
                    _ if is_odd(view) => (
                        look().hot,
                        "No mode, but changed clocks".into(),
                        "The GPU does not run like from the factory. Click Off to change that.",
                    ),
                    _ => (
                        look().muted,
                        "Off".into(),
                        "No mode is on. NVIDIA decides the clocks, like without Throttle.",
                    ),
                };
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 7.0;
                dot(ui, color);
                ui.add(egui::Label::new(text).truncate()).on_hover_text(more);
            },
            |ui| {
                if own_title_bar(&self.config) {
                    window_buttons(ui);
                }
                let ready = view.controls.any() && !matches!(view.phase, Phase::Busy(_));
                let b = ui.add_enabled(ready, egui::Button::new("Restore defaults"));
                let tip = "Factory power limit, clocks and fan, and your old power plan";
                if b.on_hover_text(tip).clicked() {
                    self.engine.send(Cmd::Defaults);
                }
                self.update_button(ui);
                let resets = view.resets.unwrap_or(0);
                if problems.is_empty() && resets < 3 {
                    if !version.is_empty() {
                        ui.label(small(format!("Driver {version}")));
                    }
                    return;
                }
                let seen = self.config.seen_driver.as_deref() == Some(version);
                let color = if seen { look().muted } else { look().hot };
                let only_reports = problems.iter().all(|d| d.level == "user reports");
                let what = match () {
                    _ if problems.is_empty() => "restarted a lot",
                    _ if only_reports => "user reports",
                    _ => "known problems",
                };
                let text = RichText::new(format!("Driver {version}: {what}"));
                let b = ui.add(egui::Button::new(text.color(color)));
                if b.on_hover_text("Click to read or hide them").clicked() {
                    self.show_driver = !self.show_driver;
                }
            },
        );
        if let Some(uuid) = picked {
            self.config.gpu = Some(uuid.clone());
            self.save_config();
            self.engine.send(Cmd::UseGpu(uuid));
        }
    }

    fn driver_note(&mut self, ui: &mut Ui, view: &View) {
        let version = driver_of(view);
        if !self.show_driver || version.is_empty() {
            return;
        }
        let problems = drivers::problems_with(version);
        note(ui, look().hot, |ui| {
            if let Some(n) = view.resets.filter(|n| *n > 0) {
                ui.label(format!(
                    "On this PC the driver had to restart {n} times in the last week."
                ));
            }
            for d in &problems {
                ui.label(&d.problem);
                ui.label(dim(&d.advice));
            }
            ui.horizontal(|ui| {
                if let Some(d) = problems.first()
                    && ui.button("Copy source link").on_hover_text(&d.source).clicked()
                {
                    ui.ctx().copy_text(d.source.clone());
                }
                if ui.button("Got it").clicked() {
                    self.config.seen_driver = Some(version.into());
                    self.save_config();
                    self.show_driver = false;
                }
            });
        });
    }

    /// Longer messages that scroll with the page.
    fn messages(&mut self, ui: &mut Ui, view: &View) {
        // A mode from last time already shows up as on, so it needs no long text.
        let known = self.mode_on(view).is_some();
        if let Some(l) = leftover(view).filter(|l| !known || !l.why.is_harmless()) {
            let (color, text) = match l.why {
                LeftoverWhy::Kept => {
                    (BLUE, "Your settings from last time are still on, but nothing protects them.")
                }
                LeftoverWhy::Crash => (
                    look().bad,
                    "Throttle did not close properly last time. Some old settings are not back yet.",
                ),
                LeftoverWhy::WatchdogGone => {
                    (look().bad, "Your changes are still on, but nothing protects them now.")
                }
                LeftoverWhy::Found => (
                    BLUE,
                    "The clocks of your GPU are not like from the factory. An older Throttle or another tool changed them.",
                ),
            };
            note(ui, color, |ui| {
                ui.label(text);
                let odd = words(&view.controls.not_factory(&view.now), view);
                if l.why == LeftoverWhy::Found {
                    ui.label(dim(format!("On now: {odd}")));
                } else {
                    ui.label(dim(format!("Before: {}", l.old.describe())));
                }
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(view.phase == Phase::Ready, |ui| {
                        let back = match l.why {
                            LeftoverWhy::Found => "Back to factory",
                            _ => "Put the old settings back",
                        };
                        if ui.button(back).clicked() {
                            self.engine.send(Cmd::PutBackLeftover);
                        }
                        if ui.button("Leave it like this").clicked() {
                            self.engine.send(Cmd::ForgetLeftover);
                        }
                    });
                });
            });
        }
        if let Some(p) = &view.gpu_problem {
            note(ui, look().bad, |ui| {
                ui.label(format!("GPU tuning is off: {p}."));
                if view.info.is_none() {
                    ui.label(dim("The modes can still switch the power plan of your PC."));
                }
            });
        }
    }

    /// The last message, one line above the bottom bar.
    fn notice(&mut self, ui: &mut Ui, view: &View, more_below: bool) {
        let Some(n) = &view.notice else { return };
        let color = match n.mood {
            Mood::Good => look().good,
            Mood::Info => look().muted,
            Mood::Bad => look().bad,
        };
        if n.mood != Mood::Bad && view.phase == Phase::Ready && n.at.elapsed() > NOTICE_TIME {
            self.engine.clear_notice();
            return;
        }
        // With nothing to apply, the message fits into the bar itself and nothing jumps around.
        let idle = self.tab == Tab::Tune && view.phase == Phase::Ready;
        if n.mood != Mood::Bad && idle && self.draft.changes_from(&view.now).is_empty() {
            return;
        }
        split_row(
            ui,
            |ui| {
                dot(ui, color);
                ui.label(&n.text);
            },
            |ui| {
                if ui.button("OK").clicked() {
                    self.engine.clear_notice();
                }
            },
        );
        if more_below {
            line(ui);
        }
    }

    /// Says what Apply will do, and turns into the countdown after you pressed it.
    fn action_bar(&mut self, ui: &mut Ui, view: &View) {
        ui.set_min_height(40.0);
        match view.phase {
            Phase::Comparing => {
                ui.horizontal_centered(|ui| {
                    ui.spinner();
                    ui.label("A test runs in your game. The Games page shows more.");
                });
            }
            Phase::Tuning => {
                let t = view.tuning.as_ref().map_or("", |t| t.stage);
                ui.horizontal_centered(|ui| {
                    ui.spinner();
                    ui.label(t);
                });
            }
            Phase::Busy(what) => {
                ui.horizontal_centered(|ui| {
                    ui.spinner();
                    ui.label(what);
                });
            }
            Phase::Waiting { until, total } => {
                let left = until.saturating_duration_since(Instant::now()).as_secs_f32();
                split_row(
                    ui,
                    |ui| {
                        countdown(ui, left, total.as_secs_f32());
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new("Keep these settings?")
                                    .font(bold(15.0))
                                    .color(look().strong),
                            );
                            ui.label(small("Do nothing and the old ones come back."));
                        });
                    },
                    |ui| {
                        // Go back sits where Apply was. An extra click there can do no harm.
                        let size = vec2(104.0, 34.0);
                        let b = ui.add(egui::Button::new("Go back").min_size(size));
                        if b.on_hover_text("Esc").clicked() {
                            self.engine.send(Cmd::Undo);
                        }
                        if ui.add(main_button("Keep")).on_hover_text("Ctrl+K").clicked() {
                            self.keep(view);
                        }
                    },
                );
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            Phase::Ready => {
                let change = self.draft.changes_from(&view.now);
                let name = self.kind.name();
                let is_on = view.on && self.mode_on(view) == Some(self.kind);
                let known = !self.is_edited(view) && self.is_tested(self.kind, view);
                let state = match self.last_mode_on(view) {
                    Some((kind, true)) if kind == self.kind => {
                        "on from last time, without the watchdog"
                    }
                    Some((kind, _)) if kind == self.kind => "only partly on",
                    _ => "not on",
                };
                split_row(
                    ui,
                    |ui| {
                        if change.is_empty() {
                            if !is_on {
                                ui.label(dim(format!("{name} is {state}.")));
                                return;
                            }
                            if let Some(n) = view.notice.as_ref().filter(|n| n.mood != Mood::Bad) {
                                dot(
                                    ui,
                                    if n.mood == Mood::Good { look().good } else { look().muted },
                                );
                                ui.label(&n.text);
                                return;
                            }
                            ui.label(dim(format!("These are the {} values that are on now", name)));
                            return;
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            let what = words(&change, view);
                            let what =
                                if is_on { what } else { format!("{name} is {state}. {what}") };
                            ui.label(RichText::new(what).color(look().strong));
                            let asks = change.needs_admin()
                                && view.watchdog_pid.is_none()
                                && !crate::os::is_admin();
                            ui.label(small(if asks {
                                home::permission_text()
                            } else if known {
                                "You kept these values before, so there is no countdown."
                            } else {
                                "You get a countdown to undo it."
                            }));
                        });
                    },
                    |ui| {
                        let text = if is_on { "Apply".into() } else { format!("Turn on {name}") };
                        let b = ui.add_enabled(self.can_apply(view), main_button(&text));
                        if b.on_hover_text("Ctrl+Enter").clicked() {
                            self.apply_tune(view);
                        }
                    },
                );
            }
        }
    }

    /// Gives RAM back when you are not using the window.
    fn save_memory(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| !i.events.is_empty()) {
            self.quiet = (Instant::now(), false);
        } else if !self.quiet.1 && self.quiet.0.elapsed() > QUIET_TIME {
            self.quiet.1 = true;
            give_back_memory();
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (hidden, maximized) = ctx.input(|i| {
            let v = i.viewport();
            (v.minimized.unwrap_or(false), v.maximized.unwrap_or(false))
        });
        let s = real_size(ctx);
        if !hidden && s.x >= 200.0 && s.y >= 200.0 {
            if !maximized {
                self.config.window = Some([s.x, s.y]);
            }
            let zoom = match self.config.size {
                0 => zoom_for(s.x, s.y),
                percent => percent.clamp(50, 200) as f32 / 100.0,
            };
            if (zoom - ctx.zoom_factor()).abs() > 0.01 {
                ctx.set_zoom_factor(zoom);
            }
        }
        self.follow_close(ctx);
        let hidden = hidden || self.in_tray;
        if hidden != self.hidden {
            self.hidden = hidden;
            self.engine.send(Cmd::Hidden(hidden));
            if hidden {
                give_back_memory();
            }
        }
        self.save_memory(ctx);
        if self.start_hidden > 0 {
            // The window library shows the window after the first picture, so say it again.
            self.start_hidden -= 1;
            ctx.request_repaint();
            match self.tray.is_some() && self.config.stay_in_tray {
                true => self.hide_window(ctx),
                false => {
                    self.find_place(ctx);
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            }
        }
        let view = self.engine.view();
        self.housekeeping(&view);
        self.follow_updates(ctx);
        self.follow_tray(ctx, &view);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let view = self.engine.view();
        self.follow_gpu(&view);
        // The whole window takes on the color of the mode.
        let mode = self.trying(&view).or(view.mode).or(self.mode_on(&view));
        set_accent(ui.ctx(), mode_color(mode.unwrap_or(Kind::Balanced)));
        self.keys(&ui.ctx().clone(), &view);

        if own_title_bar(&self.config) {
            resize_edges(ui.ctx());
        }
        let edge =
            Frame::new().fill(look().back).inner_margin(Margin { bottom: 6, ..Margin::same(12) });
        let clear = edge.fill(Color32::TRANSPARENT);
        ui.painter().rect_filled(ui.max_rect(), 0, look().back);
        cockpit::backdrop(ui.painter(), ui.max_rect(), accent());
        Panel::top("top").frame(clear).show_separator_line(false).show(ui, |ui| {
            self.top_bar(ui, &view);
        });
        if self.has_side(ui.ctx()) {
            let side = Frame::new().fill(look().panel).inner_margin(Margin::symmetric(12, 16));
            Panel::left("pages")
                .exact_size(184.0)
                .resizable(false)
                .frame(side)
                .show_separator_line(false)
                .show(ui, |ui| self.side_nav(ui));
        }
        // Always there on Tune. On other pages it only comes up when it matters.
        let busy = !matches!(view.phase, Phase::Ready | Phase::Tuning | Phase::Comparing);
        if self.tab == Tab::Tune || busy || view.notice.is_some() {
            let frame = edge.fill(look().panel).inner_margin(Margin::symmetric(20, 10));
            Panel::bottom("bottom").frame(frame).show(ui, |ui| {
                self.notice(ui, &view, self.tab == Tab::Tune || busy);
                if self.tab == Tab::Tune || busy {
                    self.action_bar(ui, &view);
                }
            });
        }
        let page = clear.inner_margin(Margin { left: 20, right: 6, ..Default::default() });
        CentralPanel::default().frame(page).show(ui, |ui| {
            let room = ui.available_height();
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                // Leave room for the scroll bar.
                let all = ui.available_width() - 14.0;
                let width = match self.tab {
                    Tab::Fix => all.min(860.0),
                    Tab::Home | Tab::Tune => all,
                    Tab::Speed | Tab::Games | Tab::Fans | Tab::Lab => all.min(TEXT_WIDTH * 1.35),
                    _ => all.min(TEXT_WIDTH),
                };
                let bottom = ui.cursor().top() + room - 22.0;
                let mut spot = ui.available_rect_before_wrap();
                spot.min.x += ((all - width) / 2.0).round();
                spot.set_width(width);
                ui.scope_builder(egui::UiBuilder::new().max_rect(spot), |ui| {
                    ui.spacing_mut().item_spacing.y = GAP;
                    if self.tab != Tab::Home {
                        ui.add_space(6.0);
                    }
                    self.messages(ui, &view);
                    match self.tab {
                        Tab::Fix => self.fix_page(ui, &view),
                        Tab::Home => self.home_page(ui, &view, bottom),
                        Tab::Tune => self.tune_page(ui, &view, bottom),
                        Tab::Speed => self.speed_page(ui, &view),
                        Tab::Games => self.games_page(ui, &view),
                        Tab::Fans => self.fans_page(ui, &view),
                        Tab::Lab => self.lab_page(ui, &view),
                        Tab::Switches => self.switches_page(ui, &view),
                        Tab::Programs => self.programs_page(ui, &view),
                        Tab::Details => self.details_page(ui, &view),
                        Tab::Settings => self.settings_page(ui, &view),
                        Tab::Help => self.help_page(ui),
                    }
                    ui.add_space(8.0);
                });
            });
        });
        self.close_question(ui.ctx());
        self.uninstall_question(ui.ctx());
        self.update_question(ui.ctx());
        self.proof_card(ui.ctx(), &view);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_config();
        self.engine.quit(self.config.keep_on_close && self.uninstall.is_none());
        if let Some(everything) = self.uninstall
            && let Err(e) = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| uninstall::run(&exe, &self.store, everything))
        {
            window::error_box(&e);
        }
        if self.restart
            && let Ok(exe) = std::env::current_exe()
            && let Err(e) = std::process::Command::new(exe).arg(RESTARTED).spawn()
        {
            window::error_box(&format!("The new version is there but did not start: {e}"));
        }
    }
}

/// Makes everything bigger in a big window. Goes in steps, so it does not wobble while you resize.
fn zoom_for(width: f32, height: f32) -> f32 {
    let fit = (width / 1450.0).min(height / 850.0);
    ((fit * 10.0).floor() / 10.0).clamp(1.0, 1.3)
}

/// Settings that are still on from last time. Once you turn on a mode, that is what counts.
fn leftover(view: &View) -> Option<&Leftover> {
    let replaced = view.on || view.phase != Phase::Ready;
    view.leftover.as_ref().filter(|l| !l.why.is_harmless() || !replaced)
}

/// No mode is on, but the GPU does not run like from the factory either.
fn is_odd(view: &View) -> bool {
    !view.on && !view.controls.not_factory(&view.now).is_empty()
}

/// Window size without our own zoom. Both numbers have to come from the same picture.
/// Mixing old and new ones made the zoom jump back and forth forever.
fn real_size(ctx: &egui::Context) -> egui::Vec2 {
    ctx.input(|i| {
        let system = i.viewport().native_pixels_per_point.unwrap_or(1.0);
        i.viewport_rect().size() * i.pixels_per_point / system
    })
}

/// No screen is ever here.
const ASIDE: egui::Pos2 = pos2(-20_000.0, -20_000.0);

/// Size of the page names.
const NAV: f32 = 15.0;
/// Room for the small arrow next to More.
const ARROW: f32 = 14.0;

fn nav_item(ui: &mut Ui, name: &str, on: bool, arrow: bool) -> egui::Response {
    let font = if on { bold(NAV) } else { FontId::proportional(NAV) };
    let text = ui.painter().layout_no_wrap(name.into(), font.clone(), look().strong).size().x;
    let more = if arrow { ARROW } else { 0.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(text + 22.0 + more, 34.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    let color = if on || r.hovered() { look().strong } else { look().muted };
    let c = rect.center() - vec2(more / 2.0, 0.0);
    p.text(c, Align2::CENTER_CENTER, name, font, color);
    if arrow {
        let at = pos2(rect.right() - 15.0, c.y + 1.0);
        let points = [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)].map(|v| at + v);
        p.add(egui::Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
    }
    let half = text / 2.0 * ui.ctx().animate_bool(r.id, on);
    let line = egui::Rect::from_center_size(pos2(c.x, rect.bottom() - 1.5), vec2(half * 2.0, 3.0));
    p.rect_filled(line, 2, accent());
    if r.has_focus() {
        p.rect_stroke(rect, 8, Stroke::new(1.0, look().strong), egui::StrokeKind::Inside);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn driver_of(view: &View) -> &str {
    view.info.as_ref().map_or("", |i| i.driver.as_str())
}

/// Minimize, maximize and close. Goes from right to left.
fn window_buttons(ui: &mut Ui) {
    let big = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    ui.spacing_mut().item_spacing.x = 4.0;
    type Draw<'a> = &'a dyn Fn(&egui::Painter, egui::Pos2, Stroke);
    let button = |ui: &mut Ui, name: &str, draw: Draw| {
        let (rect, r) = ui.allocate_exact_size(vec2(38.0, 30.0), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let p = ui.painter();
        if r.hovered() || r.has_focus() {
            p.rect_filled(rect, 8, if name == "Close" { look().bad } else { look().rule });
        }
        draw(
            p,
            rect.center(),
            Stroke::new(1.3, if r.hovered() { look().strong } else { look().text }),
        );
        r.on_hover_text(name).clicked()
    };
    let close = button(ui, "Close", &|p, c, s| {
        p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
        p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], s);
    });
    let resize = button(ui, if big { "Make it smaller" } else { "Fill the screen" }, &|p, c, s| {
        let r = egui::Rect::from_center_size(c, vec2(10.0, 10.0));
        p.rect_stroke(r, 2, s, egui::StrokeKind::Middle);
    });
    let hide = button(ui, "Minimize", &|p, c, s| {
        p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
    });
    ui.spacing_mut().item_spacing.x = 10.0;
    let ctx = ui.ctx();
    if close {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    if resize {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!big));
    }
    if hide {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Without a frame from Windows, we have to handle dragging the edges as well.
fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon as C, ResizeDirection as D};
    let (at, pressed, fixed, area) = ctx.input(|i| {
        let v = i.viewport();
        let fixed = v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false);
        (i.pointer.latest_pos(), i.pointer.primary_pressed(), fixed, i.viewport_rect())
    });
    let Some(at) = at.filter(|_| !fixed) else { return };
    let near = 6.0;
    let (left, right) = (at.x < area.left() + near, at.x > area.right() - near);
    let (top, bottom) = (at.y < area.top() + near, at.y > area.bottom() - near);
    let (cursor, direction) = match (left, right, top, bottom) {
        (true, _, true, _) => (C::ResizeNorthWest, D::NorthWest),
        (_, true, true, _) => (C::ResizeNorthEast, D::NorthEast),
        (true, _, _, true) => (C::ResizeSouthWest, D::SouthWest),
        (_, true, _, true) => (C::ResizeSouthEast, D::SouthEast),
        (true, ..) => (C::ResizeWest, D::West),
        (_, true, ..) => (C::ResizeEast, D::East),
        (_, _, true, _) => (C::ResizeNorth, D::North),
        (.., true) => (C::ResizeSouth, D::South),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

/// A ring that empties while the time runs out.
fn countdown(ui: &mut Ui, left: f32, total: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
    let (c, r) = (rect.center(), 16.0);
    let p = ui.painter();
    p.circle_stroke(c, r, Stroke::new(3.0, look().rule));
    let part = (left / total.max(1.0)).clamp(0.0, 1.0);
    let points = (0..=48)
        .map(|i| {
            let a = std::f32::consts::TAU * (part * i as f32 / 48.0 - 0.25);
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    let color = if left <= 5.0 { look().hot } else { accent() };
    p.add(Shape::line(points, Stroke::new(3.0, color)));
    p.text(c, Align2::CENTER_CENTER, format!("{:.0}", left.ceil()), bold(13.0), look().strong);
}

/// What a change does, like "Core clock +50 MHz, power plan High performance".
fn words(s: &Settings, view: &View) -> String {
    let mut parts = vec![];
    if let Some(p) = s.power_mw {
        parts.push(format!("power limit {} W", (p + 500) / 1000));
    }
    if let Some(v) = s.core_mhz {
        parts.push(format!("core clock {} MHz", tune::signed(v)));
    }
    if let Some(v) = s.mem_mhz {
        parts.push(format!("memory clock {} MHz", tune::signed(v)));
    }
    match s.fans.as_ref().and_then(|f| f.first()) {
        Some(Fan::Auto) => parts.push("automatic fan".into()),
        Some(Fan::Fixed(p)) => parts.push(format!("fan {p} %")),
        None => {}
    }
    match s.cap {
        Some(Cap::Off) => parts.push("no clock limit".into()),
        Some(Cap::Mhz(v)) => parts.push(format!("at most {v} MHz")),
        Some(Cap::Heat(t)) => parts.push(format!("hold {t} °C")),
        None => {}
    }
    if let Some(t) = &s.turbo {
        parts.push(format!("processor turbo {}", if turbo_is_off(t) { "off" } else { "on" }));
        if let Some(mhz) = cpu_limit(t) {
            parts.push(format!("processor at most {:.1} GHz", f64::from(mhz) / 1000.0));
        }
    }
    match s.volt {
        Some(Volt::At { mv, mhz }) => parts.push(format!("{mhz} MHz at {mv} mV")),
        Some(Volt::Off) => parts.push("normal GPU voltage".into()),
        None => {}
    }
    if let Some(b) = s.boost {
        parts
            .push(if b == [true; 2] { "all watts for the GPU" } else { "normal GPU power" }.into());
    }
    if let Some(mv) = s.cpu_mv {
        parts.push(format!("processor voltage {mv} mV"));
    }
    if let Some(id) = &s.plan {
        parts.push(format!("power plan {}", view.plan_name(id)));
    }
    let text = parts.join(", ");
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// "NVIDIA GeForce RTX 4050 Laptop GPU" is a lot to read in a title.
fn short_name(name: &str) -> &str {
    name.trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").trim_end_matches(" GPU")
}

fn gpu_id(view: &View) -> String {
    view.info.as_ref().map(|i| i.uuid.clone()).unwrap_or_default()
}

/// The same number Task Manager shows, if Windows can tell us.
fn memory_now() -> u64 {
    let m = own_memory();
    m.task_manager.unwrap_or(m.in_ram)
}

/// Opens the window and runs until you close it.
pub fn run(
    make_engine: impl FnOnce(egui::Context) -> Engine + 'static,
    store: Store,
    tab: Tab,
    start_hidden: bool,
) -> eframe::Result {
    let config = store.config();
    let size = config.window.unwrap_or([1240.0, 800.0]);
    // The window library always shows the first picture. So for a start as an icon
    // that happens far away from every screen, and nothing flashes when you sign in.
    let aside = start_hidden && cfg!(windows) && config.stay_in_tray;
    let mut viewport = egui::ViewportBuilder::default();
    if aside {
        viewport = viewport.with_position(ASIDE);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title(TITLE)
            .with_inner_size(size)
            .with_min_inner_size([640.0, 480.0])
            .with_decorations(!own_title_bar(&config))
            .with_icon(icon()),
        centered: !aside,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| {
            let engine = make_engine(cc.egui_ctx.clone());
            Ok(Box::new(App::new(&cc.egui_ctx, engine, store, tab, start_hidden)))
        }),
    )
}

/// The window icon, stored as raw pixels so we need no image decoder.
fn icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_windows_get_bigger_text() {
        assert_eq!(zoom_for(1080.0, 760.0), 1.0);
        assert_eq!(zoom_for(1920.0, 1010.0), 1.1);
        assert_eq!(zoom_for(2560.0, 1410.0), 1.3);
        assert_eq!(zoom_for(2560.0, 700.0), 1.0, "a flat window needs the height");
        assert_eq!(zoom_for(7680.0, 4320.0), 1.3);
    }

    #[test]
    fn the_zoom_settles() {
        let ctx = egui::Context::default();
        let mut sizes = vec![];
        for _ in 0..6 {
            let mut input = egui::RawInput::default();
            // What the window reports: its size in points of the zoom that is on.
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(2560.0, 1410.0) / ctx.zoom_factor() / 1.5,
            );
            input.screen_rect = Some(rect);
            let v = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            v.native_pixels_per_point = Some(1.5);
            let mut out = ctx.run_ui(input, |ui| {
                let s = real_size(ui.ctx());
                sizes.push(s.x.round());
                ui.ctx().set_zoom_factor(zoom_for(s.x, s.y));
            });
            out.textures_delta.clear();
        }
        assert_eq!(sizes, [1707.0; 6]);
    }

    #[test]
    fn long_gpu_names_get_shorter() {
        assert_eq!(short_name("NVIDIA GeForce RTX 4050 Laptop GPU"), "RTX 4050 Laptop");
        assert_eq!(short_name("NVIDIA RTX A2000"), "RTX A2000");
    }
}
