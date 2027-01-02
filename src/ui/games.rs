//! The Games page: find the best setup for one game, compare two modes in it,
//! and change the NVIDIA driver settings that belong to it.

use super::App;
use super::speed::pretend;
use super::theme::{
    Track, accent, bold, dim, dot, look, main_button, panel, small, split_row, switch, title,
    two_parts,
};
use super::tune::value_row;
use crate::contest::{Can, Contest, Idea, Report, Round, Verdict, ideas};
use crate::engine::{Cmd, Mood, Phase, View};
use crate::fans;
use crate::gpu::can_limit_cpu;
use crate::gpu::driver_settings::{self, Knob, Values};
use crate::os::power_plan::id_of;
use crate::os::{calm, launch, window};
use crate::profiles::{Kind, Profile};
use crate::shared::Level;
use crate::store::Switch;
use eframe::egui::{Button, ComboBox, Context, Grid, Label, ProgressBar, RichText, TextEdit, Ui};
use std::sync::mpsc::TryRecvError;

impl App {
    pub(super) fn games_page(&mut self, ui: &mut Ui, view: &View) {
        self.pick_game(ui, view);
        // Only one side draws at a time, but the compiler can not know that.
        let me = std::cell::RefCell::new(self);
        two_parts(
            ui,
            940.0,
            0.55,
            |ui| {
                let me = &mut *me.borrow_mut();
                // The report and the progress come first, that is what you look for then.
                if let Some(p) = &view.comparing {
                    running(ui, p, &me.engine);
                } else {
                    if let Some(r) = &view.report {
                        me.report(ui, r);
                    }
                    me.why_not_full(ui, view);
                    me.best_setup(ui, view);
                    me.two_modes(ui, view);
                }
            },
            |ui| me.borrow_mut().driver_settings(ui, view),
        );
    }

    fn pick_game(&mut self, ui: &mut Ui, view: &View) {
        self.picked_file();
        let mut names: Vec<String> = self.config.games.iter().map(|p| file_name(p)).collect();
        names.extend(view.frames.iter().map(|f| f.program.clone()));
        names.extend(view.played.iter().map(|p| p.program.clone()));
        names.extend(self.config.switches.iter().map(|s| s.program.clone()));
        let users = view.vram.iter().flatten();
        // A game needs a lot of VRAM. Browsers and chat programs would only fill the list.
        names.extend(users.filter(|u| u.closable && u.bytes >= 700 << 20).map(|u| u.name.clone()));
        let mut seen = std::collections::HashSet::new();
        names.retain(|n| seen.insert(n.to_lowercase()));
        // Only a real game may be picked for you. The rest of the list can be anything.
        let known =
            view.frames.is_some() || !view.played.is_empty() || !self.config.games.is_empty();
        if self.game.is_empty()
            && let Some(first) = names.first().filter(|_| known)
        {
            self.game = first.clone();
        }
        title(ui, "Games");
        ui.label(dim("Pick a game or add your own. Everything on this page is only about that one. Games you count frames for show up by themselves."));
        ui.horizontal_wrapped(|ui| {
            for n in names.iter().take(10) {
                let on = n.eq_ignore_ascii_case(&self.game);
                let text = RichText::new(n).color(if on { look().strong } else { look().muted });
                if ui.selectable_label(on, text).clicked() {
                    self.game = n.clone();
                }
            }
            let hint = if cfg!(windows) { "game.exe" } else { "game" };
            ui.add(TextEdit::singleline(&mut self.game).hint_text(hint).desired_width(200.0));
            let free = self.picking.is_none();
            if ui.add_enabled(free, main_button("Add a game")).clicked() {
                self.pick_file(ui.ctx());
            }
        });
        let own =
            self.config.games.iter().position(|p| file_name(p).eq_ignore_ascii_case(&self.game));
        if let Some(i) = own {
            let path = self.config.games[i].clone();
            ui.horizontal(|ui| {
                if ui.button("Start it").clicked()
                    && let Err(e) = launch::program(std::path::Path::new(&path))
                {
                    self.engine.say(Mood::Bad, format!("{e}."));
                }
                if ui.button("Remove").on_hover_text("Only from this list").clicked() {
                    self.config.games.remove(i);
                    self.game.clear();
                    self.save_config();
                    self.watch_programs();
                }
                ui.add(Label::new(small(path)).truncate());
            });
        }
        // Reading the driver settings takes a moment, so only when the name is complete.
        let done = self.game.len() > 4 && !ui.ctx().text_edit_focused();
        let works = driver_settings::supported() || pretend(view);
        if done && self.asked_game != self.game && works {
            self.asked_game = self.game.clone();
            self.engine.send(Cmd::LookAtGame(self.game.clone()));
        }
    }

    /// Opens the file window of the system. It runs on its own thread, so nothing freezes.
    fn pick_file(&mut self, ctx: &Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.picking = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(window::pick_program());
            ctx.request_repaint();
        });
    }

    fn picked_file(&mut self) {
        let Some(rx) = &self.picking else { return };
        let path = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Some(path)) => path.to_string_lossy().into_owned(),
            _ => {
                self.picking = None;
                return;
            }
        };
        self.picking = None;
        self.game = file_name(&path);
        if !self.config.games.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
            self.config.games.push(path);
            self.save_config();
            self.watch_programs();
        }
    }

    /// Why a test can not start now. None if it can.
    fn no_test(&self, view: &View, kinds: &[Kind]) -> Option<String> {
        if self.game.trim().is_empty() {
            return Some("Pick a game first.".into());
        }
        if !super::speed::frames_work(view) {
            return Some("Counting frames only works on Windows, so there is no test here.".into());
        }
        if let Some(k) = kinds.iter().find(|k| !self.is_tested(**k, view)) {
            return Some(format!("Turn {} on once and press Keep. The test needs that.", k.name()));
        }
        (view.phase != Phase::Ready).then(|| "One moment, something else is running.".into())
    }

    fn best_setup(&mut self, ui: &mut Ui, view: &View) {
        let own = self.config.switches.iter().find(|s| s.is_for(&self.game));
        let own = own.and_then(|s| s.own.clone());
        panel(ui, |ui| {
            title(ui, "Best setup for this game");
            ui.label(dim("Play, and Throttle tries one idea after the other. It switches back and forth and keeps only what is really faster in this game."));
            let start = own.clone().unwrap_or_else(|| self.config.profiles.gaming.clone());
            let mut can = can(view);
            let no_clock = can.cpu_mhz.is_none() && shares_cooling(view);
            // They are loud, so only for people who know the Lab page.
            can.full_fans &= self.config.lab;
            let list = ideas(&start, &can, self.answer(view).map(|a| a.limit));
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 20.0;
                for i in &list {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        dot(ui, look().muted);
                        ui.label(i.name());
                    });
                }
            });
            let balance =
                |i: &Idea| matches!(i, Idea::CpuLimit(_) | Idea::TurboOff | Idea::TurboOn);
            if list.iter().any(|i| matches!(i, Idea::CpuLimit(v) if *v != 0)) {
                ui.label(small("In a laptop the processor and the GPU share the same heat and watts. So Throttle also tries a slower processor, because that can make the game faster."));
            } else if no_clock {
                ui.label(small("Play for a minute and come back. Then Throttle knows the normal speed of your processor and also looks for the best balance between both chips."));
            }
            let on = already_on(&start);
            if !on.is_empty() {
                ui.label(small(format!("On already: {}.", on.join(", "))));
            }
            let problem = match list.is_empty() {
                true => Some("There is nothing left to try. This setup has it all.".into()),
                false => self.no_test(view, &[Kind::Gaming]),
            };
            let minutes = Contest::minutes(list.len());
            ui.horizontal_wrapped(|ui| {
                let ok = problem.is_none();
                let only: Vec<Idea> = list.iter().filter(|i| balance(i)).cloned().collect();
                let mut go =
                    ui.add_enabled(ok, main_button("Start the test")).clicked().then_some(list);
                let time = format!("About {} minutes", Contest::minutes(only.len()));
                if only.len() > 1
                    && ui
                        .add_enabled(ok, Button::new("Only the balance"))
                        .on_hover_text(time)
                        .clicked()
                {
                    go = Some(only);
                }
                if let Some(ideas) = go {
                    self.engine.send(Cmd::Compare {
                        program: self.game.clone(),
                        kind: Kind::Gaming,
                        profile: Box::new(start),
                        ideas,
                        fans: self.config.fans,
                    });
                }
                ui.label(small(match problem {
                    Some(p) => p,
                    None => format!("About {minutes} minutes of playing. Pauses are fine."),
                }));
            });
            ui.label(small("Turn off VSync and frame limits in the game for the test, or every setup looks the same. No clock goes higher than you allowed before."));
            if own.is_some() {
                let game = self.game.clone();
                split_row(
                    ui,
                    |ui| {
                        dot(ui, look().good);
                        ui.label(format!("{game} has its own setup now."));
                    },
                    |ui| {
                        if ui.button("Forget it").clicked() {
                            self.config.switches.retain(|s| !s.is_for(&game));
                            self.save_config();
                            self.watch_programs();
                        }
                    },
                );
            }
        });
    }

    fn two_modes(&mut self, ui: &mut Ui, view: &View) {
        panel(ui, |ui| {
            title(ui, "Compare two modes");
            let (mut a, mut b) = self.duel;
            let hint = ui.horizontal(|ui| {
                for (id, k) in [("a", &mut a), ("b", &mut b)] {
                    ComboBox::from_id_salt(("duel", id))
                        .width(150.0)
                        .selected_text(k.name())
                        .show_ui(ui, |ui| {
                            for each in Kind::ALL {
                                ui.selectable_value(k, each, each.name());
                            }
                        });
                    if id == "a" {
                        ui.label(dim("against"));
                    }
                }
                self.duel = (a, b);
                let problem = match a == b {
                    true => Some("Pick two different ones.".into()),
                    false => self.no_test(view, &[a, b]),
                };
                if ui.add_enabled(problem.is_none(), main_button("Start")).clicked() {
                    let other = Box::new(self.config.profiles.get(b).clone());
                    self.engine.send(Cmd::Compare {
                        program: self.game.clone(),
                        kind: a,
                        profile: Box::new(self.config.profiles.get(a).clone()),
                        ideas: vec![Idea::Mode(b.name(), other)],
                        fans: self.config.fans,
                    });
                }
                problem.unwrap_or_else(|| format!("About {} minutes.", Contest::minutes(1)))
            });
            ui.label(small(hint.inner));
        });
    }

    fn report(&self, ui: &mut Ui, r: &Report) {
        panel(ui, |ui| {
            split_row(
                ui,
                |ui| title(ui, &format!("Result for {}", r.program)),
                |ui| {
                    if ui.button("OK").clicked() {
                        self.engine.send(Cmd::ForgetReport);
                    }
                },
            );
            ui.label(dim(format!("{} runs at {:.0} fps on average here.", r.start, r.fps)));
            rounds(ui, &r.rounds);
            ui.label(match (r.saves, r.found_something()) {
                (true, true) => "Saved. Throttle uses this setup by itself whenever the game runs.",
                (true, false) => "Your setup stays as it is.",
                (false, _) => "Nothing was changed. Now you know which mode to pick.",
            });
        });
    }

    fn driver_settings(&mut self, ui: &mut Ui, view: &View) {
        panel(ui, |ui| {
            title(ui, "NVIDIA driver settings");
            if !driver_settings::supported() && !pretend(view) {
                ui.label(dim("The Linux driver has no settings for single games."));
                return;
            }
            let values = match &view.game {
                Some((p, Ok(v))) if p.eq_ignore_ascii_case(&self.game) => *v,
                Some((p, Err(e))) if p.eq_ignore_ascii_case(&self.game) => {
                    ui.label(RichText::new(format!("Can not read them: {e}.")).color(look().hot));
                    return;
                }
                _ => {
                    ui.label(dim("Pick a game to see them."));
                    return;
                }
            };
            ui.label(dim("The same ones as in the NVIDIA control panel. The driver saves them, so they also work without Throttle. Start the game again to see a change."));
            ui.add_enabled_ui(view.phase == Phase::Ready, |ui| {
                self.knobs(ui, values);
                self.bar_setting(ui, view, values);
            });
        });
    }

    fn knobs(&mut self, ui: &mut Ui, now: Values) {
        let send = |knob, value| {
            self.engine.send(Cmd::SetDriver { program: self.game.clone(), knob, value });
        };
        let mut limited = now.fps.is_some_and(|v| v > 0);
        if switch(ui, &mut limited, "Limit the frame rate").changed() {
            send(Knob::Fps, limited.then_some(self.fps));
        }
        if limited {
            let mut v = f64::from(self.fps);
            ui.horizontal(|ui| {
                let t = Track { min: 30.0, max: 360.0, step: 1.0, home: 60.0, now: None };
                if value_row(ui, "Frame limit", &mut v, t, " fps", false) {
                    self.fps = v as u32;
                }
                let new = now.fps != Some(self.fps);
                if ui.add_enabled(new, eframe::egui::Button::new("Use")).clicked() {
                    send(Knob::Fps, Some(self.fps));
                }
            });
        }
        ui.label(small("A bit below the refresh rate of your screen feels smoothest with G SYNC. It also saves heat."));

        let mut short = now.queue == Some(1);
        if switch(ui, &mut short, "Low latency").changed() {
            send(Knob::Queue, short.then_some(1));
        }
        ui.label(small("Only one frame waits in line, so the mouse feels quicker. Can cost a few frames per second."));

        let mut high = now.power == Some(1);
        if switch(ui, &mut high, "Keep the clocks up").changed() {
            send(Knob::Power, high.then_some(1));
        }
        ui.label(small("Helps old or light games that stutter because the GPU keeps slowing down. Uses more power in this game."));

        let mut big = now.shader_cache == Some(u32::MAX);
        if switch(ui, &mut big, "Shader cache without a limit, for all games").changed() {
            send(Knob::ShaderCache, big.then_some(u32::MAX));
        }
        ui.label(small(
            "Less stutter after the first run of a game. Takes more space on your disk.",
        ));
    }

    /// A finished test in a game: use the new setup from now on.
    pub(super) fn use_report(&mut self, r: &Report) {
        // This game had its turn, whatever came out.
        let tried = format!("tune {}", r.program.to_lowercase());
        if !self.config.skipped.contains(&tried) {
            self.config.skipped.push(tried);
            self.save_config();
        }
        if !r.saves || !r.found_something() {
            return;
        }
        self.config.switches.retain(|s| !s.is_for(&r.program));
        let own = Some(r.winner.clone());
        let switch = Switch { program: r.program.clone(), mode: Kind::Gaming, own: own.clone() };
        self.config.switches.insert(0, switch);
        self.own = own;
        self.save_config();
        self.watch_programs();
    }
}

pub(super) fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned()
}

/// Ideas this setup uses already, so you know why they are not in the list.
fn already_on(p: &Profile) -> Vec<String> {
    let all = [
        (p.calm_cpu, Idea::TurboOff),
        (p.fast_cores, Idea::FastCores),
        (p.calm_others, Idea::CalmOthers),
        (p.fan_plan == Some(fans::FanPlan::Full), Idea::FullFans),
    ];
    let limit = p.cpu_mhz.map(|v| (true, Idea::CpuLimit(v)));
    all.into_iter().chain(limit).filter(|i| i.0).map(|i| i.1.name().to_lowercase()).collect()
}

/// In a laptop both chips share their heat and watts. And can we slow the processor down?
fn shares_cooling(view: &View) -> bool {
    (super::fix::is_laptop(view) || pretend(view))
        && view.controls.turbo.yes().is_some_and(can_limit_cpu)
}

fn can(view: &View) -> Can {
    let playing = view.history.iter().filter(|s| s.stats.load_pct.is_some_and(|l| l >= 60));
    Can {
        turbo: view.controls.turbo.yes().is_some(),
        cpu_mhz: playing.clone().filter_map(|s| s.cpu_mhz).max().filter(|_| shares_cooling(view)),
        fast_cores: calm::has_two_kinds_of_cores(),
        calm_others: calm::supported(),
        highest_power: !pretend(view) && cfg!(windows)
            || view.plans.iter().any(|p| p.id == id_of(Level::Highest)),
        full_fans: view.fans.as_ref().is_some_and(|f| !matches!(f.can, fans::Can::No(_))),
        cap: view.controls.cap.yes().copied(),
        core_mhz: playing.filter_map(|s| s.stats.core_mhz).max(),
    }
}

fn running(ui: &mut Ui, p: &crate::contest::Progress, engine: &crate::engine::Engine) {
    panel(ui, |ui| {
        split_row(
            ui,
            |ui| title(ui, &format!("Testing in {}", p.program)),
            |ui| {
                if ui.button("Stop").clicked() {
                    engine.send(Cmd::StopCompare);
                }
            },
        );
        ui.label(
            RichText::new(match p.paused {
                true => "Waiting. Go back to the game and just play.".to_owned(),
                false => format!("Idea {} of {}: {}", p.round, p.rounds, p.idea),
            })
            .font(bold(16.0))
            .color(if p.paused { look().hot } else { look().strong }),
        );
        ui.label(dim(if p.idea_is_on {
            "The idea is on now."
        } else {
            "Your old setup is on now."
        }));
        ui.add(ProgressBar::new(p.done).desired_height(8.0).fill(accent()));
        rounds(ui, &p.report);
        ui.label(small(
            "Try to stay in the same kind of place. Menus and loading screens blur the result.",
        ));
    });
}

fn rounds(ui: &mut Ui, list: &[Round]) {
    if list.is_empty() {
        return;
    }
    Grid::new("rounds").num_columns(4).spacing([22.0, 8.0]).show(ui, |ui| {
        for head in ["Idea", "Average", "Slowest 1 %", "Result"] {
            ui.label(small(head));
        }
        ui.end_row();
        for r in list {
            let (color, text) = match r.verdict {
                Verdict::Faster => (look().good, "Faster, kept"),
                Verdict::Slower => (look().bad, "Slower"),
                Verdict::Same => (look().muted, "No clear difference"),
            };
            ui.label(&r.name);
            for v in [r.fps, r.low] {
                let sign = if v >= 0.05 { "+" } else { "" };
                ui.label(
                    RichText::new(format!("{sign}{v:.1} %")).font(bold(14.0)).color(look().strong),
                );
            }
            ui.label(RichText::new(text).color(color));
            ui.end_row();
        }
    });
}
