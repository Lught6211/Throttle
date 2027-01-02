//! The first page. One button that finds out why the PC is slow, fixes what it can
//! and proves it. After that it shows the one thing that is worth doing next.

use super::speed::{frames_work, pretend};
use super::theme::{
    accent, bold, dim, look, main_button, panel, round, small, split_row, switch, title,
};
use super::{App, Tab};
use crate::check::{self, Finding, Level, Place};
use crate::engine::Part;
use crate::engine::{Cmd, Mood, Phase, View};
use crate::frames::{NO_MODE, proof};
use crate::gpu::Volt;
use crate::os::{self, autostart};
use crate::profiles::Kind;
use crate::store::Faster;
use eframe::egui::{
    Align2, Button, Color32, Label, ProgressBar, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use std::time::{Duration, Instant};

/// Playing for this long is enough to know something about a game.
const PLAYED_SECS: u32 = 5 * 60;

/// What is worth doing next. Always only one thing.
#[derive(Debug, Clone, PartialEq)]
enum Todo {
    /// Something only you can fix.
    Fix(Finding),
    /// Count frames, so Throttle can see your games.
    Watch,
    /// It is counting and waits for a game.
    Play,
    /// Look for the best setup in this game.
    Tune(String),
    Nothing,
}

/// The name in the list of skipped things.
fn skip_name(t: &Todo) -> String {
    match t {
        Todo::Fix(f) => f.title.into(),
        Todo::Tune(game) => format!("tune {}", game.to_lowercase()),
        Todo::Watch | Todo::Play => "frames".into(),
        Todo::Nothing => String::new(),
    }
}

/// `watching` is None if frames can not be counted here. `game` is the one you played enough.
fn todo(
    findings: &[Finding],
    skipped: &[String],
    watching: Option<bool>,
    game: Option<&str>,
) -> Todo {
    let wanted = |t: &Todo| !skipped.contains(&skip_name(t));
    let fix = findings.iter().filter(|f| f.level != Level::Good);
    // Without steps there is nothing you could do about a tip.
    let fix = fix.filter(|f| f.level == Level::Bad || !check::steps(f.title).0.is_empty());
    // Nothing was wrong with the heat there, it just was not measured yet.
    let fix = fix.filter(|f| f.title != "Heat" || f.level == Level::Bad);
    let game = match (watching, game) {
        (None, _) => Todo::Nothing,
        (_, Some(g)) => Todo::Tune(g.into()),
        (Some(true), None) => Todo::Play,
        (Some(false), None) => Todo::Watch,
    };
    fix.map(|f| Todo::Fix(f.clone())).chain([game]).find(wanted).unwrap_or(Todo::Nothing)
}

/// How far one line of the scan is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    Later,
    Now(f32),
    Done,
}

impl App {
    pub(super) fn fix_page(&mut self, ui: &mut Ui, view: &View) {
        ui.add_space(18.0);
        let findings = self.findings(view);
        let clocks = view.controls.core.yes().is_some() || view.controls.mem.yes().is_some();
        let waiting = matches!(view.phase, Phase::Waiting { .. });
        let driver = view.info.as_ref().map_or("", |i| i.driver.as_str());
        let gpu = view.info.as_ref().map_or("", |i| i.uuid.as_str());
        let result = self.config.faster.clone().filter(|f| f.gpu == gpu);
        if let Some(t) = &view.tuning {
            head(
                ui,
                "Working on it",
                "Leave the PC alone until it is done. You can stop any time, and then everything is like before.",
            );
            self.timeline(ui, view, &findings, Some((t.part, t.done, t.stage)));
            if ui.button("Stop").clicked() {
                self.engine.send(Cmd::StopOptimize);
            }
            return;
        }
        if waiting && self.pending.is_some() {
            head(
                ui,
                "Does everything look right?",
                "Look around for a moment. If the screen is fine, press Keep. If you do nothing, the old settings come back.",
            );
            return;
        }
        match result {
            Some(r) => self.result(ui, view, &r, driver),
            None => self.first_time(ui, view, &findings, clocks),
        }
        // First the scan, then the rest. But a driver without clocks can not be scanned.
        if self.config.faster.is_some() || !clocks {
            self.next_thing(ui, view, &findings);
        }
    }

    /// Everything we know about this PC right now, the worst first.
    pub(super) fn findings(&self, view: &View) -> Vec<Finding> {
        let Some(facts) = &view.facts else { return vec![] };
        let brakes: Vec<_> = view.history.iter().filter_map(|s| s.stats.brake).collect();
        let facts = check::Facts { low_watts: view.low_watts, ..facts.clone() };
        check::look(&facts, &view.stats, (view.cpu.ram_used, view.cpu.ram_total), &brakes)
    }

    fn first_time(&mut self, ui: &mut Ui, view: &View, findings: &[Finding], clocks: bool) {
        let laptop = is_laptop(view);
        let (big, button) = match laptop {
            true => ("How fast can your laptop get?", "Make my laptop faster"),
            false => ("How fast can your PC get?", "Make my PC faster"),
        };
        head(
            ui,
            big,
            "Throttle finds out what slows it down, fixes what it can and proves the difference.",
        );
        self.timeline(ui, view, findings, None);
        if !clocks {
            return;
        }
        let problem = match () {
            _ if view.on_battery && !pretend(view) => Some("Plug in the charger first."),
            _ if view.phase != Phase::Ready => Some("One moment."),
            _ => None,
        };
        ui.horizontal_wrapped(|ui| {
            let b =
                Button::new(RichText::new(button).font(bold(18.0)).color(super::theme::ON_ACCENT));
            let b = b.fill(accent()).corner_radius(round(24)).min_size(vec2(270.0, 48.0));
            if ui.add_enabled(problem.is_none(), b).clicked() {
                self.make_faster(view);
            }
            ui.label(dim(problem.unwrap_or(match view.controls.volt.yes() {
                Some(_) => "About 16 minutes. Close games first.",
                None => "About 11 minutes. Close games first.",
            })));
        });
        ui.add(Label::new(small("Save your work first. Throttle goes up until your GPU makes a mistake, so the screen can go black for a moment or the PC can restart. It never goes above the factory voltage, and the old settings come back by themselves. It also counts the frames of your games, lets other programs save power while you play and frees RAM if it gets full. You can turn all of that off on the Boost page.")).wrap());
    }

    /// Starts the scan, and turns on the helpers that have no downside worth talking about.
    fn make_faster(&mut self, view: &View) {
        let volt = view.controls.volt.yes().is_some();
        // The text below the button said what can go wrong.
        self.config.lab |= volt;
        self.config.profiles.gaming.calm_others |= os::calm::supported();
        self.config.auto_ram |= os::ram::can_free();
        self.config.count_frames |= frames_work(view);
        if view.facts.as_ref().is_some_and(|f| f.power_saver && !f.on_battery) {
            self.config.power.0 = Some(crate::shared::Level::Balanced);
        }
        self.save_config();
        self.engine.send(Cmd::AutoRam(self.config.auto_ram));
        self.engine.send(Cmd::CountFrames(self.config.count_frames));
        self.engine.send(Cmd::Optimize { volt });
    }

    /// What happens, one line for each part. `now` is the part that runs.
    fn timeline(
        &self,
        ui: &mut Ui,
        view: &View,
        findings: &[Finding],
        now: Option<(Part, f32, &str)>,
    ) {
        let line = |part: Part| match now {
            Some((p, done, _)) if p == part => Line::Now(done),
            Some((p, ..)) if p > part => Line::Done,
            _ => Line::Later,
        };
        let worst = findings.iter().find(|f| f.level == Level::Bad);
        let checked = if view.facts.is_some() { Line::Done } else { Line::Now(0.0) };
        let text = match (worst, view.facts.is_some()) {
            (Some(f), _) => format!("{}. {}", f.title, f.text),
            (_, true) => {
                "Nothing is wrong with the PC itself. Now it depends on your own chip.".into()
            }
            _ => "Checking power, RAM, screen and Windows.".into(),
        };
        let stage = now.map(|n| n.2);
        let mut all = vec![("Look for problems", text, checked)];
        all.push((
            "Find the best clocks",
            "Every chip is different. This finds the limit of yours and stays a step below.".into(),
            line(Part::Clocks),
        ));
        if view.controls.volt.yes().is_some() {
            all.push((
                "Find the lowest voltage",
                "Less voltage means less heat, so it stays fast for longer.".into(),
                line(Part::Voltage),
            ));
        }
        all.push((
            "Prove it",
            "Measures with and without Throttle in turns, on a hot GPU.".into(),
            line(Part::Proof),
        ));
        all.push((
            "Show you the rest",
            "Some things only you can fix. You get them one by one, with every step.".into(),
            Line::Later,
        ));
        panel(ui, |ui| {
            let last = all.len() - 1;
            for (i, (name, text, state)) in all.iter().enumerate() {
                let text = match (state, stage) {
                    (Line::Now(_), Some(s)) if i > 0 => s,
                    _ => text,
                };
                step(ui, i + 1, name, text, *state, i == last);
            }
        });
    }

    fn result(&mut self, ui: &mut Ui, view: &View, r: &Faster, driver: &str) {
        // A real game says more than our own test.
        let game = proof(&view.played);
        let (percent, text) = match &game {
            Some(p) => (p.percent(), format!("more frames in {} than without Throttle", p.program)),
            None => {
                (r.gain.percent(), "faster than without Throttle, in the built in GPU test".into())
            }
        };
        let small_gain = percent < 1.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let color = if small_gain { look().strong } else { accent() };
            ui.label(RichText::new(format!("{percent:+.0} %")).font(bold(72.0)).color(color));
            ui.vertical(|ui| {
                ui.add_space(20.0);
                ui.add(Label::new(RichText::new(text).font(bold(18.0)).color(look().strong)).wrap());
                ui.add(Label::new(dim(match (&game, small_gain) {
                    (_, true) => "Your GPU was close to its best already. What you see below can bring more.".into(),
                    (Some(p), _) => format!("{:.0} fps before, {:.0} fps now.", p.before, p.after),
                    _ => format!("Core {:+.1} %, memory {:+.1} %. Most games gain a bit less.", r.gain.core, r.gain.mem),
                })).wrap());
            });
        });
        panel(ui, |ui| {
            let on = self.mode_on(view) == Some(Kind::Gaming);
            let mut want = on;
            let ready = view.phase == Phase::Ready;
            split_row(
                ui,
                |ui| {
                    let text =
                        if on { "The faster setup is on" } else { "The faster setup is off" };
                    ui.add_enabled_ui(ready, |ui| switch(ui, &mut want, text));
                },
                |ui| {
                    if ui.add_enabled(ready, Button::new("Run it again")).clicked() {
                        self.make_faster(view);
                    }
                    if ui.button("Show it as a picture").clicked() {
                        self.card = true;
                    }
                },
            );
            match (want, on) {
                (true, false) => self.turn_on(Kind::Gaming, view),
                (false, true) => self.turn_off(view),
                _ => {}
            }
            ui.add(Label::new(dim(self.what_it_does())).wrap());
            if r.driver != driver {
                let text = "You have a new NVIDIA driver since then. Run it again to be safe.";
                ui.label(RichText::new(text).color(look().hot));
            }
            let mut stay =
                self.config.on_start && *self.autostart.get_or_insert_with(autostart::is_on);
            if switch(ui, &mut stay, "Turn it on by itself when I sign in").changed() {
                self.stay(stay);
            }
            ui.label(small("The GPU forgets everything when the PC restarts. Windows asks for permission each time."));
        });
    }

    fn stay(&mut self, on: bool) {
        self.config.on_start = on;
        if on {
            self.config.last_profile = Kind::Gaming;
        }
        self.save_config();
        self.autostart = None;
        let done = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| autostart::set(on, &exe));
        if let Err(e) = done {
            self.engine.say(Mood::Bad, format!("{e}."));
        }
    }

    /// The Gaming mode in one sentence.
    fn what_it_does(&self) -> String {
        let p = &self.config.profiles.gaming;
        let mut all = vec![];
        let mut add = |yes: bool, text: String| {
            if yes {
                all.push(text);
            }
        };
        add(p.core_mhz != 0, format!("core {:+} MHz", p.core_mhz));
        add(p.mem_mhz != 0, format!("memory {:+} MHz", p.mem_mhz));
        if let Volt::At { mv, .. } = p.volt {
            add(true, format!("{mv} mV"));
        }
        add(p.calm_cpu, "processor turbo off".into());
        add(p.calm_others, "other programs save power".into());
        match all.is_empty() {
            true => "Full power for the GPU, with factory clocks.".into(),
            false => format!("It does this: {}.", all.join(", ")),
        }
    }

    /// Only one thing at a time, so nobody has to read a list.
    fn next_thing(&mut self, ui: &mut Ui, view: &View, findings: &[Finding]) {
        if view.facts.is_none() {
            return;
        }
        let watching = self.config.count_frames && view.watchdog_pid.is_some();
        let own = |g: &str| self.config.switches.iter().any(|s| s.is_for(g) && s.own.is_some());
        let played = view.played.iter().find(|p| p.secs >= PLAYED_SECS && p.mode != NO_MODE);
        // A game with its own setup is done. Then the next one you play gets its turn.
        let game = played.map(|p| p.program.as_str()).filter(|g| !own(g));
        let done = played.is_some() && game.is_none();
        let watching = frames_work(view).then_some(watching).filter(|_| !done);
        let t = todo(findings, &self.config.skipped, watching, game);
        self.say_if_fixed(findings);
        panel(ui, |ui| {
            match &t {
                Todo::Fix(f) => {
                    title(ui, "Next, something only you can do");
                    ui.label(RichText::new(f.title).font(bold(20.0)).color(look().strong));
                    ui.add(Label::new(&f.text).wrap());
                    self.how_to(ui, f.title);
                }
                Todo::Watch => {
                    title(ui, "Next, let Throttle see your games");
                    ui.add(Label::new("It counts the frames from outside and never touches the game. Then it can tell you what holds each game back.").wrap());
                }
                Todo::Play => {
                    title(ui, "Next, play");
                    ui.add(Label::new("Turn the faster setup on, start any game and play for five minutes. Then come back here.").wrap());
                    match &view.frames {
                        Some(f) => ui.label(RichText::new(format!("It sees {} with {:.0} fps.", f.program, f.fps)).color(look().good)),
                        None => ui.label(dim("No game in front right now. If it does not see yours, add it on the Games page.")),
                    };
                }
                Todo::Tune(game) => {
                    title(ui, "Next, the best setup for your game");
                    ui.add(Label::new(format!("You played {game}. Throttle can try different setups in it while you play, and keep what really brings more frames. In a laptop that includes the balance between both chips.")).wrap());
                }
                Todo::Nothing => {
                    title(ui, "That is everything");
                    ui.add(Label::new("There is nothing left to fix. Throttle keeps watching and speaks up if the PC gets slower.").wrap());
                }
            }
            if self.still_there(&t) {
                ui.label(
                    RichText::new(
                        "It still looks the same. Some changes need a restart of the PC first.",
                    )
                    .color(look().hot),
                );
            }
            ui.horizontal(|ui| {
                match &t {
                    Todo::Fix(f) => {
                        if ui.add(main_button("I did it, check again")).clicked() {
                            self.did = Some((f.title.into(), Instant::now()));
                            self.engine.send(Cmd::Check);
                        }
                    }
                    Todo::Watch => {
                        let ready = view.phase == Phase::Ready;
                        if ui.add_enabled(ready, main_button("Watch my games")).clicked() {
                            self.watch_games();
                        }
                    }
                    Todo::Play => {
                        if ui.button("Open Games").clicked() {
                            self.open_page(Tab::Games);
                        }
                    }
                    Todo::Tune(game) => {
                        if ui.add(main_button("Show me")).clicked() {
                            self.game = game.clone();
                            self.open_page(Tab::Games);
                        }
                    }
                    Todo::Nothing => {
                        if !self.config.skipped.is_empty()
                            && ui.button("Show what I skipped").clicked()
                        {
                            self.config.skipped.clear();
                            self.save_config();
                        }
                    }
                }
                if t != Todo::Nothing && ui.button("Skip this").clicked() {
                    self.config.skipped.push(skip_name(&t));
                    self.save_config();
                }
            });
        });
    }

    /// You said you did it. Is the problem gone?
    fn say_if_fixed(&mut self, findings: &[Finding]) {
        let Some((name, at)) = &self.did else { return };
        let gone = !findings.iter().any(|f| f.title == name && f.level != Level::Good);
        if at.elapsed() > Duration::from_secs(1) && gone {
            self.engine.say(Mood::Good, format!("{name} is fine now. Well done."));
            self.did = None;
        }
    }

    fn still_there(&self, t: &Todo) -> bool {
        let same = |(name, at): &(String, Instant)| {
            matches!(t, Todo::Fix(f) if f.title == name) && at.elapsed() > Duration::from_secs(2)
        };
        self.did.as_ref().is_some_and(same)
    }

    /// The steps to fix something, with a button to the right place.
    pub(super) fn how_to(&mut self, ui: &mut Ui, what: &str) {
        let (steps, place) = check::steps(what);
        for (i, step) in steps.iter().enumerate() {
            ui.add(Label::new(format!("{}. {step}", i + 1)).wrap());
        }
        match place {
            Some(Place::Windows(text, page)) if cfg!(windows) => {
                if ui.button(text).clicked() {
                    os::launch::open(page);
                }
            }
            Some(Place::Bios) => self.bios_button(ui),
            _ => {}
        }
    }
}

/// Both chips share the heat and the watts there.
pub(super) fn is_laptop(view: &View) -> bool {
    view.info.as_ref().is_some_and(|i| i.name.contains("Laptop"))
}

fn head(ui: &mut Ui, big: &str, text: &str) {
    ui.add(Label::new(RichText::new(big).font(bold(40.0)).color(look().strong)).wrap());
    ui.add(Label::new(RichText::new(text).size(16.0).color(look().text)).wrap());
    ui.add_space(6.0);
}

/// One line of the timeline: a circle with a number or a tick, and a line to the next one.
fn step(ui: &mut Ui, n: usize, name: &str, text: &str, state: Line, last: bool) {
    let color = match state {
        Line::Later => look().muted,
        Line::Now(_) => accent(),
        Line::Done => look().good,
    };
    let r = ui.horizontal_top(|ui| {
        let (spot, _) = ui.allocate_exact_size(vec2(34.0, 30.0), Sense::hover());
        let c = pos2(spot.left() + 13.0, spot.top() + 14.0);
        let p = ui.painter();
        match state {
            Line::Done => {
                p.circle_filled(c, 13.0, color);
                let s = Stroke::new(2.2, Color32::BLACK);
                p.line_segment([c + vec2(-5.0, 0.5), c + vec2(-1.5, 4.5)], s);
                p.line_segment([c + vec2(-1.5, 4.5), c + vec2(5.5, -4.0)], s);
            }
            _ => {
                p.circle_stroke(c, 12.0, Stroke::new(2.0, color));
                p.text(c, Align2::CENTER_CENTER, n.to_string(), bold(13.0), color);
            }
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add_space(3.0);
            let strong = if state == Line::Later { look().text } else { look().strong };
            ui.label(RichText::new(name).font(bold(16.0)).color(strong));
            ui.add(Label::new(dim(text)).wrap());
            if let Line::Now(done) = state
                && done > 0.0
            {
                ui.add(ProgressBar::new(done).desired_height(8.0).fill(accent()));
            }
            ui.add_space(if last { 0.0 } else { 8.0 });
        });
        c
    });
    if !last {
        let x = r.inner.x;
        let line = [pos2(x, r.inner.y + 17.0), pos2(x, r.response.rect.bottom() + 8.0)];
        ui.painter().line_segment(line, Stroke::new(2.0, look().rule));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(level: Level, title: &'static str) -> Finding {
        Finding { level, title, text: String::new() }
    }

    #[test]
    fn one_thing_at_a_time_and_the_worst_first() {
        let list = [
            f(Level::Bad, "RAM sticks"),
            f(Level::Tip, "Heat"),
            f(Level::Tip, "Screen connection"),
            f(Level::Good, "Power"),
        ];
        let mut skipped = vec![];
        let mut seen = vec![];
        loop {
            let t = todo(&list, &skipped, Some(false), None);
            if t == Todo::Nothing {
                break;
            }
            seen.push(skip_name(&t));
            skipped.push(skip_name(&t));
        }
        assert_eq!(seen, ["RAM sticks", "Screen connection", "frames"]);
    }

    #[test]
    fn after_the_pc_come_the_games() {
        assert_eq!(todo(&[], &[], Some(true), None), Todo::Play);
        assert_eq!(todo(&[], &[], Some(true), Some("a.exe")), Todo::Tune("a.exe".into()));
        let skipped = ["tune a.exe".to_owned()];
        assert_eq!(todo(&[], &skipped, Some(true), Some("A.exe")), Todo::Nothing);
        assert_eq!(todo(&[], &[], None, None), Todo::Nothing, "no frames on Linux");
    }
}
