//! The Auto switch page: this program runs, so use that mode.

use super::App;
use super::theme::{bold, dim, dot, look, main_button, mode_color, panel, small, split_row, title};
use crate::engine::View;
use crate::profiles::Kind;
use crate::store::Switch;
use eframe::egui::{ComboBox, RichText, TextEdit, Ui};

impl App {
    pub(super) fn switches_page(&mut self, ui: &mut Ui, view: &View) {
        title(ui, "Auto switch");
        ui.label(dim("Turns a mode on while a program runs, and goes back when you close it."));
        ui.add_space(4.0);
        let mut changed = false;
        let mut remove = None;
        if !self.config.switches.is_empty() {
            panel(ui, |ui| {
                for (i, s) in self.config.switches.iter_mut().enumerate() {
                    let mode = s.mode;
                    let runs = view.running.contains(&s.program.to_lowercase());
                    let tested = self
                        .config
                        .profiles
                        .get(s.mode)
                        .is_tested(view.info.as_ref().map(|g| g.driver.as_str()));
                    split_row(
                        ui,
                        |ui| {
                            dot(ui, if runs { mode_color(mode) } else { look().muted });
                            ui.label(
                                RichText::new(&s.program).font(bold(14.0)).color(look().strong),
                            );
                            if runs {
                                ui.label(small("runs now"));
                            }
                            if s.own.is_some() {
                                ui.label(small("with its own setup from the Games page"));
                            }
                            if !tested {
                                ui.label(small(format!(
                                    "Turn {} on once by hand first",
                                    mode.name()
                                )));
                            }
                        },
                        |ui| {
                            if ui.button("Remove").clicked() {
                                remove = Some(i);
                            }
                            ComboBox::from_id_salt(("mode", i))
                                .width(180.0)
                                .selected_text(s.mode.name())
                                .show_ui(ui, |ui| {
                                    for k in Kind::ALL {
                                        changed |=
                                            ui.selectable_value(&mut s.mode, k, k.name()).changed();
                                    }
                                });
                        },
                    );
                }
            });
        }
        if let Some(i) = remove {
            self.config.switches.remove(i);
            changed = true;
        }

        let mut add = None;
        panel(ui, |ui| {
            title(ui, "Add a program");
            ui.horizontal(|ui| {
                let hint = if cfg!(windows) { "game.exe" } else { "game" };
                ui.add(
                    TextEdit::singleline(&mut self.new_program)
                        .hint_text(hint)
                        .desired_width(260.0),
                );
                ComboBox::from_id_salt("new mode")
                    .width(180.0)
                    .selected_text(self.new_mode.name())
                    .show_ui(ui, |ui| {
                        for k in Kind::ALL {
                            ui.selectable_value(&mut self.new_mode, k, k.name());
                        }
                    });
                let name = self.new_program.trim().to_owned();
                if ui.add_enabled(!name.is_empty(), main_button("Add")).clicked() {
                    add = Some(name);
                }
            });
            if let Ok(list) = &view.vram
                && !list.is_empty()
            {
                ui.label(small("Or pick one that uses your GPU now:"));
                ui.horizontal_wrapped(|ui| {
                    let mut names: Vec<&str> =
                        list.iter().filter(|u| u.closable).map(|u| u.name.as_str()).collect();
                    names.sort_unstable();
                    names.dedup();
                    for n in names.into_iter().take(12) {
                        if ui.button(n).clicked() {
                            self.new_program = n.into();
                        }
                    }
                });
            }
        });
        if let Some(program) = add {
            self.config.switches.retain(|s| !s.program.eq_ignore_ascii_case(&program));
            self.config.switches.push(Switch { program, mode: self.new_mode, own: None });
            self.new_program.clear();
            changed = true;
        }
        if changed {
            self.save_config();
            self.watch_programs();
        }
        ui.label(small("The first program in the list that runs wins. Throttle has to stay open, minimized is fine."));
    }
}
