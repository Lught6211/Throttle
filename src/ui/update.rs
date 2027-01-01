//! Tells you about a new version: a button at the top, a question once, and a part in Settings.

use super::App;
use super::theme::{accent, bold, dim, look, main_button, panel, small, switch, title};
use crate::engine::Mood;
use crate::os::net;
use crate::update::{self, New, PAGE, State};
use eframe::egui::{
    self, Align, Layout, Modal, ProgressBar, RichText, ScrollArea, Ui, ViewportCommand,
};
use std::time::Duration;

/// Open windows look again after this time.
const AGAIN: Duration = Duration::from_secs(6 * 60 * 60);

impl App {
    /// Did the last update work? Runs once at the start.
    pub(super) fn after_update(&mut self) {
        let Some(want) = self.config.updating.take() else { return };
        if want == update::here() {
            self.engine.say(Mood::Good, format!("Throttle {want} is installed."));
        } else {
            self.engine.say(
                Mood::Bad,
                format!("Throttle {want} was not installed. Use the release page and install it by hand."),
            );
            // Then the question comes up again, with the button for the page.
            self.config.seen_update = None;
        }
        self.save_config();
    }

    /// Looks now and then, and asks you once for each new version.
    pub(super) fn follow_updates(&mut self, ctx: &egui::Context) {
        let due = self.looked_at.is_none_or(|t| t.elapsed() > AGAIN);
        if self.config.look_for_updates && due {
            self.looked_at = Some(std::time::Instant::now());
            self.updater.look();
        }
        match self.updater.state() {
            State::New(n) if self.config.seen_update.as_ref() != Some(&n.version) => {
                self.config.seen_update = Some(n.version);
                self.save_config();
                self.show_update = true;
            }
            State::Leave { version, restart } if !self.leaving => {
                self.leaving = true;
                self.restart = restart;
                self.config.updating = Some(version);
                self.save_config();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            _ => {}
        }
    }

    /// The button in the top bar. Only there if there is something new.
    pub(super) fn update_button(&mut self, ui: &mut Ui) {
        if let Some(n) = self.updater.state().new_one() {
            let text = RichText::new(format!("Update to {}", n.version)).color(accent());
            if ui.button(text).on_hover_text("A new version of Throttle is out").clicked() {
                self.show_update = true;
            }
        }
    }

    pub(super) fn update_question(&mut self, ctx: &egui::Context) {
        let state = self.updater.state();
        let Some(new) = state.new_one().filter(|_| self.show_update) else { return };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(8);
        let modal = Modal::new(egui::Id::unique("update")).frame(frame).show(ctx, |ui| {
            ui.set_width(460.0);
            let head = format!("Throttle {} is here", new.version);
            ui.label(RichText::new(head).font(bold(18.0)).color(look().strong));
            ui.label(dim(format!("You have {}. Your settings stay.", update::here())));
            if !new.notes.is_empty() {
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(&new.notes);
                });
            }
            ui.add_space(4.0);
            self.update_state(ui, &state, new);
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can = update::supported() && !state.is_busy();
                if update::supported() {
                    let text =
                        if matches!(state, State::Failed(..)) { "Try again" } else { "Update now" };
                    if ui.add_enabled(can, main_button(text)).clicked()
                        && let Ok(exe) = std::env::current_exe()
                    {
                        self.updater.install(exe);
                    }
                }
                if ui.button("Open the release page").clicked() {
                    net::open_page(PAGE);
                }
                !state.is_busy() && ui.button("Later").clicked()
            })
            .inner
        });
        if modal.inner || (modal.should_close() && !state.is_busy()) {
            self.show_update = false;
        }
    }

    fn update_state(&self, ui: &mut Ui, state: &State, _new: &New) {
        match state {
            State::Loading(_, percent) => {
                let part = *percent as f32 / 100.0;
                ui.add(ProgressBar::new(part).desired_height(8.0).fill(accent()));
                ui.label(small(format!("Downloading, {percent} %")));
            }
            State::Starting(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Installing. Windows may ask for permission.");
                });
            }
            State::Failed(_, why) => {
                ui.label(RichText::new(format!("{why}.")).color(look().bad));
                ui.label("You can always get it from the release page: download the setup, close Throttle and run it.");
            }
            _ if update::supported() => {
                ui.label(small("Update now downloads it from GitHub, checks the file, closes Throttle, installs it over this one and opens it again. If that does not work, use the release page."));
            }
            _ => {
                ui.label(small("On Linux you get the new file from the release page."));
            }
        }
    }

    pub(super) fn update_settings(&mut self, ui: &mut Ui) {
        panel(ui, |ui| {
            title(ui, "Updates");
            let text = "Tell me about new versions";
            if switch(ui, &mut self.config.look_for_updates, text).changed() {
                self.save_config();
            }
            ui.label(small("Throttle asks GitHub for the newest version when it starts and every 6 hours. It sends nothing about you or your PC. This is the only time it uses the internet."));
            ui.horizontal(|ui| {
                let state = self.updater.state();
                if ui.add_enabled(!state.is_busy(), egui::Button::new("Look now")).clicked() {
                    self.updater.look();
                }
                if ui.button("Open the release page").clicked() {
                    net::open_page(PAGE);
                }
                match &state {
                    State::Looking => {
                        ui.spinner();
                    }
                    State::Newest => {
                        ui.label(dim(format!("{} is the newest version.", update::here())));
                    }
                    State::Offline(why) => {
                        ui.label(RichText::new(format!("{why}.")).color(look().hot));
                    }
                    s => {
                        if let Some(n) = s.new_one()
                            && ui.add(main_button(&format!("Update to {}", n.version))).clicked()
                        {
                            self.show_update = true;
                        }
                    }
                }
            });
        });
    }
}
