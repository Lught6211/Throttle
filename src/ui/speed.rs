//! The Boost page: what costs speed, RAM, power, frames per second, and help while you play.

use super::theme::{
    accent, bold, choices, dim, dot, look, main_button, panel, small, split_row, switch, title,
    two_parts,
};
use super::why::meter;
use super::{App, Tab};
use crate::check;
use crate::engine::{Cmd, Mood, Phase, View};
use crate::frames::Played;
use crate::os;
use crate::profiles::Kind;
use crate::ram::is_tight;
use crate::shared::Level;
use eframe::egui::{Button, Grid, Label, RichText, Ui};

/// Less than this is too short to compare.
const ENOUGH_SECS: u32 = 20;

impl App {
    pub(super) fn speed_page(&mut self, ui: &mut Ui, view: &View) {
        let mut again = false;
        let me = std::cell::RefCell::new(&mut *self);
        two_parts(
            ui,
            900.0,
            0.5,
            |ui| {
                let mut me = me.borrow_mut();
                again = me.speed_check(ui, view);
                me.others(ui, view);
            },
            |ui| {
                let mut me = me.borrow_mut();
                me.last_game(ui, view);
                me.ram(ui, view);
                me.power(ui, view);
                me.while_you_play(ui, view);
                if frames_work(view) {
                    me.frames(ui, view);
                }
            },
        );
        if again {
            self.engine.send(Cmd::Check);
        }
    }

    /// How much power the PC may use, with the charger and without it.
    fn power(&mut self, ui: &mut Ui, view: &View) {
        if view.plans.is_empty() {
            return;
        }
        panel(ui, |ui| {
            title(ui, "Battery and power");
            let c = accent();
            let list = [
                (None, "Leave it", c),
                (Some(Level::Saver), "Saver", c),
                (Some(Level::Balanced), "Balanced", c),
                (Some(Level::Highest), "Highest", c),
            ];
            let mut changed = false;
            let (plugged, battery) = &mut self.config.power;
            let on_battery = view.on_battery;
            for (name, now, level) in
                [("With the charger", !on_battery, plugged), ("On battery", on_battery, battery)]
            {
                ui.horizontal(|ui| {
                    ui.label(name);
                    if now {
                        ui.label(RichText::new("now").small().color(look().good));
                    }
                });
                changed |= choices(ui, name, level, &list);
            }
            if changed {
                self.save_config();
            }
            let plan = view.now.plan.as_deref().map_or("unknown", |id| view.plan_name(id));
            ui.label(small(format!("Power plan now: {plan}.")));
            ui.label(small(if cfg!(windows) {
                "Highest is a plan made by Throttle: full turbo, no sleeping cores, fans first. It empties a battery fast. Balanced is the plan of Windows. Saver turns turbo off and lets everything rest."
            } else {
                "These are the power profiles of your system."
            }));
            ui.label(small("Throttle switches when you plug the charger in or out, as long as it is open. A mode with its own power plan wins while it is on."));
        });
    }

    /// How full the RAM is, who uses it, and ways to get some back.
    fn ram(&mut self, ui: &mut Ui, view: &View) {
        let (used, total) = (view.cpu.ram_used, view.cpu.ram_total);
        if total == 0 {
            return;
        }
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        panel(ui, |ui| {
            title(ui, "RAM");
            let tight = is_tight((used, total));
            let text = format!("{:.1} of {:.1} GB in use", gb(used), gb(total));
            let color = if tight { look().hot } else { look().good };
            meter(ui, &text, (used * 100 / total) as u32, color);
            ui.label(dim(if tight {
                "Almost full. Games stutter when it runs out, so close what you do not need."
            } else {
                "There is enough free. More free RAM would not make a game faster."
            }));
            for p in view.ram.iter().filter(|p| p.bytes >= 50 << 20).take(6) {
                split_row(
                    ui,
                    |ui| {
                        ui.label(&p.name);
                    },
                    |ui| {
                        let b = ui.add_enabled(p.closable(), Button::new("Close"));
                        let b = b.on_disabled_hover_text("The system or Throttle needs this one.");
                        if b.on_hover_text("Asks first").clicked() {
                            self.closing = Some((p.clone(), "RAM"));
                        }
                        ui.label(dim(format!("{:.1} GB", gb(p.bytes))));
                    },
                );
            }
            if !os::ram::can_free() {
                return;
            }
            if ui.button("Free RAM").clicked() {
                self.engine.send(Cmd::FreeRam);
            }
            if switch(ui, &mut self.config.auto_ram, "Do it by itself while I play").changed() {
                self.save_config();
                self.engine.send(Cmd::AutoRam(self.config.auto_ram));
            }
            ui.label(small("Takes back RAM that programs in the background do not use right now. Nothing closes, and games, voice chat and recording keep theirs. Those programs can be slow for a moment when you go back to them. By itself it only happens when the RAM is almost full and a game runs full screen, at most every 10 minutes."));
        });
    }

    /// The two helpers, for the Gaming mode. Tune has them for every mode.
    fn while_you_play(&mut self, ui: &mut Ui, view: &View) {
        let turbo = view.controls.turbo.yes().is_some();
        let others = os::calm::supported();
        if !turbo && !others {
            return;
        }
        panel(ui, |ui| {
            title(ui, "While Gaming is on");
            let mut again = false;
            if turbo {
                let p = &mut self.config.profiles.gaming;
                again = switch(ui, &mut p.calm_cpu, "Processor turbo off").changed();
                ui.label(small("Both chips share the same cooling in a laptop, so the GPU can go faster for longer. Games that need a lot of processor can get slower. Try it and compare the frames below."));
                if ui.button("Find the best balance in a game").clicked() {
                    self.open_page(Tab::Games);
                }
            }
            if others {
                let p = &mut self.config.profiles.gaming;
                if switch(ui, &mut p.calm_others, "Other programs save power").changed() {
                    self.save_config();
                }
                ui.label(small("While a game runs full screen, everything else moves to the efficiency mode of Windows. Voice chat and recording stay as they are."));
                if view.calmed > 0 {
                    ui.label(
                        RichText::new(format!("{} programs save power now", view.calmed))
                            .color(look().good),
                    );
                }
            }
            if os::calm::has_two_kinds_of_cores() {
                let p = &mut self.config.profiles.gaming;
                if switch(ui, &mut p.fast_cores, "Game on the fast cores").changed() {
                    self.save_config();
                }
                ui.label(small("Keeps the game away from the small cores of your processor. Some games run smoother, big ones can get slower. The Games page can test it for you."));
            }
            if again {
                self.save_config();
                if self.kind == Kind::Gaming {
                    self.load_profile(Kind::Gaming, view);
                }
                if view.on && view.mode == Some(Kind::Gaming) && view.phase == Phase::Ready {
                    self.turn_on(Kind::Gaming, view);
                }
            }
        });
    }

    fn frames(&mut self, ui: &mut Ui, view: &View) {
        panel(ui, |ui| {
            title(ui, "Frames per second");
            self.show_proof(ui, view);
            if switch(ui, &mut self.config.count_frames, "Count the frames of my games").changed() {
                self.save_config();
                self.engine.send(Cmd::CountFrames(self.config.count_frames));
                if self.config.count_frames && view.watchdog_pid.is_none() {
                    self.engine.send(Cmd::GetReady);
                }
            }
            ui.label(small("Windows itself reports each frame, and nothing is put into the game. Turn it on, start any game and play. This line shows the frames live, the table below collects them for each mode."));
            if self.config.count_frames {
                self.live_frames(ui, view);
            }
            let rows: Vec<&Played> = view.played.iter().filter(|p| p.secs >= ENOUGH_SECS).collect();
            if rows.is_empty() {
                ui.label(dim("Play a bit in one mode, then in another. The results show up here."));
                return;
            }
            ui.add_space(6.0);
            table(ui, &rows);
            ui.horizontal(|ui| {
                if ui.button("Clear").clicked() {
                    self.engine.send(Cmd::ClearPlayed);
                }
                ui.label(small(
                    "Compare the same place in the game, or let the Games page do it for you.",
                ));
            });
        });
    }

    fn live_frames(&mut self, ui: &mut Ui, view: &View) {
        if let Some(why) = &view.no_frames {
            ui.label(RichText::new(format!("{why}.")).color(look().hot));
        } else if view.watchdog_pid.is_none() {
            ui.horizontal(|ui| {
                let ready = view.phase == Phase::Ready;
                if ui.add_enabled(ready, main_button("Start now")).clicked() {
                    self.engine.send(Cmd::GetReady);
                }
                ui.label(small("Or it starts by itself with your next mode."));
            });
        } else if let Some(f) = &view.frames {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:.0}", f.fps)).font(bold(30.0)).color(look().strong),
                );
                ui.label(dim(format!("fps in {}, slowest {:.0}", f.program, f.low)));
            });
        } else {
            ui.label(dim("Waiting for a game."));
        }
    }
}

impl App {
    /// What holds this PC back, the worst first. True if you want to look again.
    fn speed_check(&mut self, ui: &mut Ui, view: &View) -> bool {
        let mut again = false;
        panel(ui, |ui| {
            split_row(
                ui,
                |ui| title(ui, "What holds this PC back"),
                |ui| {
                    again = ui.button("Check again").clicked();
                },
            );
            ui.label(dim(
                "The worst comes first. Fixing one of these often brings more than any overclock.",
            ));
            if view.facts.is_none() {
                ui.spinner();
                return;
            }
            let all = self.findings(view);
            let (good, todo): (Vec<_>, Vec<_>) =
                all.into_iter().partition(|f| f.level == check::Level::Good);
            if todo.is_empty() {
                ui.label(RichText::new("Nothing. Your PC is in good shape.").color(look().good));
            }
            for f in &todo {
                self.finding(ui, f);
            }
            if !good.is_empty() {
                ui.add_space(8.0);
                ui.collapsing(format!("{} things are fine", good.len()), |ui| {
                    for f in &good {
                        self.finding(ui, f);
                    }
                });
            }
        });
        again
    }

    fn finding(&mut self, ui: &mut Ui, f: &check::Finding) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            dot(
                ui,
                match f.level {
                    check::Level::Bad => look().bad,
                    check::Level::Tip => look().hot,
                    check::Level::Good => look().good,
                },
            );
            ui.label(RichText::new(f.title).font(bold(14.0)).color(look().strong));
        });
        ui.add(Label::new(dim(&f.text)).wrap());
        if f.level == check::Level::Good || check::steps(f.title).0.is_empty() {
            return;
        }
        ui.push_id(f.title, |ui| {
            ui.collapsing("Show me how", |ui| self.how_to(ui, f.title));
        });
    }

    /// Asks twice, because a restart closes everything.
    pub(super) fn bios_button(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if !self.ask_bios {
                self.ask_bios = ui.button("Restart into the BIOS").clicked();
                return;
            }
            ui.label("This closes everything. Did you save your work?");
            if ui.add(main_button("Restart now")).clicked() {
                self.ask_bios = false;
                match os::launch::restart_into_bios() {
                    Err(os::launch::StartError::Other(e)) => self.engine.say(Mood::Bad, e),
                    _ => self.engine.say(
                        Mood::Info,
                        "The PC restarts in a moment. If it does not open the BIOS, press F10 on HP, F2 on most others, right when it starts.",
                    ),
                }
            }
            if ui.button("No").clicked() {
                self.ask_bios = false;
            }
        });
    }
}

/// Windows only. The pretend GPU has pretend frames.
pub(super) fn frames_work(view: &View) -> bool {
    os::frames::supported() || pretend(view)
}

pub(super) fn pretend(view: &View) -> bool {
    cfg!(debug_assertions) && view.info.as_ref().is_some_and(|i| i.uuid == "sim")
}

fn table(ui: &mut Ui, rows: &[&Played]) {
    Grid::new("played").num_columns(5).spacing([22.0, 8.0]).show(ui, |ui| {
        for head in ["Game", "Mode", "Average", "Slowest 1 %", "Played"] {
            ui.label(small(head));
        }
        ui.end_row();
        for p in rows.iter().take(12) {
            // The fastest mode of each game stands out.
            let best = rows.iter().filter(|o| o.program == p.program).all(|o| o.fps() <= p.fps());
            let color = if best { look().strong } else { look().muted };
            ui.label(&p.program);
            ui.label(dim(&p.mode));
            for v in [p.fps(), p.low()] {
                ui.label(RichText::new(format!("{v:.0} fps")).font(bold(14.0)).color(color));
            }
            ui.label(small(match p.secs / 60 {
                0 => format!("{} s", p.secs),
                m => format!("{m} min"),
            }));
            ui.end_row();
        }
    });
}
