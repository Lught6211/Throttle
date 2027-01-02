//! "Why is my GPU not full?" on the Games page, and the Resizable BAR test.

use super::App;
use super::speed::frames_work;
use super::theme::{
    accent, bold, choices, dim, dot, look, main_button, panel, round, small, split_row, title,
};
use crate::bar::{self, Order};
use crate::engine::{Cmd, Mood, Phase, View};
use crate::gpu::driver_settings::{Knob, Values};
use crate::limit::{Answer, ENOUGH, Limit};
use eframe::egui::{Color32, Label, ProgressBar, RichText, Sense, Ui, vec2};

impl App {
    /// The answer for the game on this page, if we have one.
    pub(super) fn answer<'a>(&self, view: &'a View) -> Option<&'a Answer> {
        let why = view.why.as_ref().filter(|w| w.program.eq_ignore_ascii_case(&self.game))?;
        why.answer.as_ref()
    }

    pub(super) fn why_not_full(&mut self, ui: &mut Ui, view: &View) {
        if !frames_work(view) {
            return;
        }
        panel(ui, |ui| {
            title(ui, "Why is my GPU not full?");
            if let Some(a) = self.answer(view) {
                answer(ui, a, view);
                return;
            }
            ui.label(dim("Overclocking only helps if the GPU is the slowest part. Often it waits for something else. Throttle watches your game and tells you for what."));
            if !self.config.count_frames || view.watchdog_pid.is_none() {
                ui.horizontal(|ui| {
                    let ready = view.phase == Phase::Ready;
                    if ui.add_enabled(ready, main_button("Watch my games")).clicked() {
                        self.watch_games();
                    }
                    ui.label(small("Needs administrator rights and changes nothing."));
                });
                return;
            }
            let secs = view.why.as_ref().filter(|w| w.program.eq_ignore_ascii_case(&self.game));
            match secs {
                Some(w) => {
                    let part = w.secs as f32 / ENOUGH as f32;
                    ui.add(ProgressBar::new(part).desired_height(8.0).fill(accent()));
                    ui.label(dim("Go back to the game and play a bit more."));
                }
                None => {
                    ui.label("Now play for about a minute, then look here again.");
                }
            }
        });
    }

    /// Counts frames from now on.
    pub(super) fn watch_games(&mut self) {
        self.config.count_frames = true;
        self.save_config();
        self.engine.send(Cmd::CountFrames(true));
        self.engine.send(Cmd::GetReady);
    }

    /// Resizable BAR: pick it by hand or let a test decide.
    pub(super) fn bar_setting(&mut self, ui: &mut Ui, view: &View, now: Values) {
        let driver = view.info.as_ref().map_or("", |i| i.driver.as_str());
        ui.label(RichText::new("Resizable BAR").color(look().strong));
        let why_not = match () {
            _ if !view.big_window => Some(
                "It is off on this PC, or your card does not have it. If the BIOS has a switch for it, turn it on there. The 20 series can not do it.",
            ),
            _ if !bar::supported(driver) && !super::speed::pretend(view) => {
                Some("This needs NVIDIA driver 616.56 or newer.")
            }
            _ => None,
        };
        if let Some(text) = why_not {
            ui.label(small(text));
            return;
        }
        if let Some(t) = &self.config.bar_test {
            let t = t.clone();
            return self.bar_test(ui, view, &t);
        }
        let mut pick = now.bar.filter(|v| *v != 1);
        let c = accent();
        let list =
            [(None, "NVIDIA decides", c), (Some(bar::OFF), "Off", c), (Some(bar::ON), "On", c)];
        if choices(ui, "bar", &mut pick, &list) {
            self.set_bar(pick);
        }
        ui.label(small("The processor sees all of the VRAM at once. Some games get up to 10 % faster, some slower. NVIDIA only uses it in games it checked."));
        ui.horizontal(|ui| {
            let ready = view.phase == Phase::Ready && !self.game.trim().is_empty();
            if ui.add_enabled(ready, main_button("Test it in this game")).clicked() {
                self.config.bar_test = Some(bar::Test::new(self.game.clone(), now.bar));
                self.watch_games();
                self.watch_programs();
                self.set_bar(Some(bar::OFF));
            }
            ui.label(small("Two runs of 4 minutes."));
        });
    }

    fn set_bar(&self, value: Option<u32>) {
        let program = match &self.config.bar_test {
            Some(t) => t.program.clone(),
            None => self.game.clone(),
        };
        self.engine.send(Cmd::SetDriver { program, knob: Knob::Bar, value });
    }

    fn bar_test(&mut self, ui: &mut Ui, view: &View, t: &bar::Test) {
        let running = view.running.contains(&t.program.to_lowercase());
        if t.is_done() {
            let (fps, low) = t.gain();
            ui.label(format!(
                "{}: {fps:+.1} % on average and {low:+.1} % for the slowest frames with Resizable BAR.",
                t.program
            ));
            ui.label(match t.winner() {
                w if w == t.old => "Too close to tell, so everything is like before.",
                Some(bar::ON) => "It is faster, so it stays on for this game.",
                _ => "It is slower, so it is off for this game now.",
            });
        } else {
            let which = if t.run == 0 { "without" } else { "with" };
            ui.label(dim(format!("Test in {}, run {} of 2, {which} it.", t.program, t.run + 1)));
            let what = match (t.closed, running) {
                (false, true) => "Close the game now, so it can pick up the change.",
                (false, false) => "One moment.",
                (true, false) => "Start the game and go to the same place in both runs.",
                (true, true) => "Just play. Throttle counts the frames.",
            };
            ui.label(RichText::new(what).font(bold(15.0)).color(look().strong));
            ui.add(ProgressBar::new(t.progress()).desired_height(8.0).fill(accent()));
        }
        let text = if t.is_done() { "OK" } else { "Stop the test" };
        if ui.button(text).clicked() {
            if !t.is_done() {
                self.set_bar(t.old);
            }
            self.config.bar_test = None;
            self.save_config();
            self.watch_programs();
        }
    }

    /// Once per second, also while the window is minimized.
    pub(super) fn bar_second(&mut self, view: &View) {
        let Some(t) = &mut self.config.bar_test else { return };
        if t.is_done() || self.bar_tick.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        self.bar_tick = std::time::Instant::now();
        // Without the watchdog we see no frames, and that is not the fault of the game.
        if view.watchdog_pid.is_none() {
            return;
        }
        let running = view.running.contains(&t.program.to_lowercase());
        let run = (t.run, t.closed);
        let order = t.second(running, view.frames.as_ref());
        let changed = run != (t.run, t.closed);
        let done = t.is_done();
        // The game starts now. Did the driver really take our value?
        let want = Some(if t.run == 0 { bar::OFF } else { bar::ON });
        let refused = view
            .game
            .as_ref()
            .is_some_and(|(p, v)| *p == t.program && v.as_ref().is_ok_and(|v| v.bar != want));
        if changed && t.closed && refused && !super::speed::pretend(view) {
            let old = t.old;
            self.set_bar(old);
            self.config.bar_test = None;
            self.save_config();
            self.engine.say(Mood::Bad, "The driver did not take the setting, so the test stopped.");
            return;
        }
        if let Order::Set(value) = order {
            self.set_bar(value);
            self.engine.say(
                Mood::Info,
                match done {
                    true => "The Resizable BAR test is done. Look at the Games page.",
                    false => "Half of the test is done. Close the game and start it again.",
                },
            );
        }
        if changed {
            self.save_config();
        }
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 30) as f64
}

/// A headline, a bar, and what you can do about it.
fn answer(ui: &mut Ui, a: &Answer, view: &View) {
    let good = matches!(a.limit, Limit::Gpu | Limit::Cap(_));
    let (head, text) = words(a);
    split_row(
        ui,
        |ui| {
            dot(ui, if good { look().good } else { look().hot });
            ui.label(RichText::new(head).font(bold(16.0)).color(look().strong));
        },
        |ui| {
            ui.label(small(format!("{:.0} fps", a.fps)));
        },
    );
    let thread = a.thread.map(|t| t as u32);
    meter(ui, "GPU", a.load, accent());
    if let Some(t) = thread {
        meter(ui, "Busiest thread of the game", t, look().muted);
    }
    if let Some((used, total)) = a.vram {
        let color = if a.vram_full { look().hot } else { look().muted };
        meter(ui, "VRAM", (used * 100 / total.max(1)) as u32, color);
    }
    ui.add_space(4.0);
    ui.label(text);
    for tip in tips(a, view) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            dot(ui, look().muted);
            ui.add(Label::new(dim(tip)).wrap());
        });
    }
}

pub(super) fn meter(ui: &mut Ui, name: &str, percent: u32, color: Color32) {
    split_row(
        ui,
        |ui| {
            ui.label(small(name));
        },
        |ui| {
            ui.label(small(format!("{} %", percent.min(100))));
        },
    );
    ui.add_space(-6.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(r, round(3), look().raised);
    let lit = r.with_max_x(r.left() + r.width() * percent.min(100) as f32 / 100.0);
    ui.painter().rect_filled(lit, round(3), color);
}

fn words(a: &Answer) -> (&'static str, String) {
    match a.limit {
        Limit::Gpu if a.heat >= 20 => (
            "The GPU is full, but heat slows it down",
            "It works all the time, just not as fast as it could. Better cooling or an undervolt helps here.".into(),
        ),
        Limit::Gpu if a.power >= 20 => (
            "The GPU is full and uses all its watts",
            "That is how it should be. An undervolt gets more speed out of the same watts.".into(),
        ),
        Limit::Gpu => (
            "The GPU is full",
            "That is how it should be. Now overclocking and lower graphics settings help.".into(),
        ),
        Limit::Processor => (
            "The GPU waits for the processor",
            format!("It has nothing to do for about {} % of the time. The driver of NVIDIA needs a lot of processor time for each frame, so this happens with fast cards a lot. Overclocking the GPU does nothing here.", 100 - a.load.min(100)),
        ),
        Limit::Cap(fps) => (
            "Something holds your frames on purpose",
            format!("They stay at {fps}. That is VSync, G SYNC or a frame limit in the game or the driver. If the game feels good, all is fine. It saves heat."),
        ),
        Limit::Vram => (
            "Your VRAM is full",
            "What does not fit moves to the normal RAM, and that is many times slower. This costs more frames than any overclock can bring back.".into(),
        ),
        Limit::Stuck(mhz) => (
            "The GPU is stuck at a very low clock",
            format!("It works hard at only {mhz} MHz. That is not normal. Some gaming laptops have a fault that makes the driver believe the GPU uses far too much power."),
        ),
        Limit::Game => (
            "Nobody is really busy",
            "Neither the GPU nor the processor is full. Maybe this was a menu or a loading screen, or the game has a limit of its own.".into(),
        ),
    }
}

/// What you can do yourself. The test below does the rest.
fn tips(a: &Answer, view: &View) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    let mut add = |t: &str| all.push(t.into());
    match a.limit {
        Limit::Processor => {
            add(
                "Almost free, because only the GPU has to work for them: a higher resolution, DLSS Quality or DLAA instead of Performance, better textures if VRAM is left.",
            );
            add(
                "These need the processor, so lower them for more frames: view distance, crowds, traffic, physics, shadows and ray tracing.",
            );
            let card = view.info.as_ref().map_or("", |i| i.name.as_str());
            if ["RTX 40", "RTX 50"].iter().any(|n| card.contains(n)) {
                add(
                    "DLSS frame generation makes extra frames without the processor. Your card can do it, if the game has it.",
                );
            }
            if view.facts.as_ref().is_some_and(|f| f.memory_integrity == Some(true)) {
                add(
                    "Memory integrity is on and costs the processor a few percent. The Lab page tells you more.",
                );
            }
        }
        Limit::Vram => {
            add(
                "Lower the textures by one step first. That frees the most and you see it the least.",
            );
            add(
                "Close browsers and other programs that use the GPU. The Programs page shows them.",
            );
        }
        Limit::Stuck(_) => {
            add(
                "Use the original charger, shut the laptop down, unplug it for a minute and start again.",
            );
            add(
                "If it stays like this, it is most likely a hardware fault. Ask for a repair while you have warranty.",
            );
        }
        _ => {}
    }
    if a.vram_full && a.limit != Limit::Vram {
        let used = a.vram.map_or(0.0, |v| gb(v.0));
        all.push(format!(
            "Your VRAM is full too, with {used:.1} GB in use. Lower the textures by one step if it stutters."
        ));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_answer_has_words() {
        let all = [
            Limit::Gpu,
            Limit::Processor,
            Limit::Cap(60),
            Limit::Vram,
            Limit::Stuck(210),
            Limit::Game,
        ];
        for limit in all {
            let a = Answer {
                limit,
                load: 60,
                fps: 60.0,
                thread: None,
                vram_full: false,
                vram: None,
                heat: 0,
                power: 0,
            };
            let (head, text) = words(&a);
            assert!(!head.is_empty() && text.ends_with('.'), "{limit:?}");
        }
    }
}
