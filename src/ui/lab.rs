//! The Lab page: things that go further than the rest of the app. Everything is off until you
//! turn it on, and all of it only counts while the Gaming mode is on.

use super::App;
use super::theme::{
    Track, accent, bold, dim, look, main_button, note, panel, small, split_row, switch, title,
    two_parts,
};
use super::tune::value_row;
use crate::engine::{Cmd, Pawn, Phase, View};
use crate::gpu::{CPU_MV_MIN, Control, MIN_VOLT_MHZ, NOT_CHECKED, Volt};
use crate::os::{hp, launch};
use crate::profiles::Kind;
use eframe::egui::{RichText, Ui};

/// The page of Windows where you can turn memory integrity on and off.
const INTEGRITY_PAGE: &str = "windowsdefender://coreisolation";

impl App {
    pub(super) fn lab_page(&mut self, ui: &mut Ui, view: &View) {
        title(ui, "Lab");
        ui.label(dim("Stronger tools for the Gaming mode. Turn on one at a time, then play for a while before you take the next one."));
        if !self.config.lab {
            note(ui, look().hot, |ui| {
                ui.label(RichText::new("Read this once").font(bold(15.0)).color(look().strong));
                for text in [
                    "Too little voltage can crash a game or freeze the PC, and you lose what was not saved. It should not harm the hardware, because Throttle only ever goes below the factory voltage.",
                    "The voltage of the GPU and the switches for HP laptops are not documented by NVIDIA and HP. They may do nothing on your model, and an update can break them.",
                    "If the PC crashes while an undervolt is on, Throttle turns it off at the next start.",
                    "Some online games do not like tools like these. Look at the rules of your game first.",
                ] {
                    ui.label(text);
                }
                if ui.add(main_button("I understand")).clicked() {
                    self.config.lab = true;
                    self.save_config();
                }
            });
            return;
        }
        let checked = view.controls.reason(Control::Boost) != Some(NOT_CHECKED);
        if !checked {
            ui.horizontal(|ui| {
                let ready = view.phase == Phase::Ready && view.info.is_some();
                if ui.add_enabled(ready, main_button("Check what this PC can do")).clicked() {
                    self.engine.send(Cmd::GetReady);
                }
                ui.label(small("Needs administrator rights and changes nothing."));
            });
        }
        let me = std::cell::RefCell::new(self);
        two_parts(
            ui,
            940.0,
            0.5,
            |ui| {
                me.borrow_mut().gpu_voltage(ui, view);
                me.borrow_mut().processor_voltage(ui, view);
            },
            |ui| {
                me.borrow_mut().hp_laptop(ui, view, checked);
                memory_integrity(ui, view);
            },
        );
    }

    /// Something on this page changed. `risky` values need the countdown again.
    fn lab_changed(&mut self, view: &View, risky: bool) {
        if risky {
            self.config.profiles.gaming.tested_with = None;
        }
        self.save_config();
        if self.kind == Kind::Gaming {
            self.load_profile(Kind::Gaming, view);
        }
        if risky || (view.on && view.mode == Some(Kind::Gaming)) {
            self.turn_on(Kind::Gaming, view);
        }
    }

    fn gpu_voltage(&mut self, ui: &mut Ui, view: &View) {
        panel(ui, |ui| {
            split_row(
                ui,
                |ui| title(ui, "GPU undervolt"),
                |ui| {
                    if let Some(mv) = view.stats.core_mv {
                        ui.label(
                            RichText::new(format!("{mv} mV")).font(bold(17.0)).color(look().strong),
                        );
                        ui.label(small("now"));
                    }
                },
            );
            ui.label(dim("The same speed with less voltage makes less heat and needs fewer watts. A laptop that is held back by one of those gets faster."));
            let Some(range) = view.controls.volt.yes().copied() else {
                let why = view.controls.reason(Control::Volt).unwrap_or_default();
                ui.label(format!("Not available here: {why}."));
                return;
            };
            if let Some(t) = &view.tuning {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let at = match t.volt {
                        Volt::At { mv, mhz } => format!("{}: {mhz} MHz at {mv} mV", t.stage),
                        Volt::Off => t.stage.to_owned(),
                    };
                    ui.label(at);
                });
                ui.add(eframe::egui::ProgressBar::new(t.done).desired_height(8.0).fill(accent()));
                if ui.button("Stop").clicked() {
                    self.engine.send(Cmd::StopOptimize);
                }
                return;
            }
            let found = self
                .config
                .undervolt
                .clone()
                .filter(|t| view.info.as_ref().is_some_and(|i| i.uuid == t.gpu));
            if let Some(t) = &found
                && let Volt::At { mv, mhz } = t.best.volt
            {
                ui.label(
                    RichText::new(format!("{mhz} MHz at {mv} mV"))
                        .font(bold(20.0))
                        .color(look().good),
                );
                ui.label(format!(
                    "It took {} mV before. Core {:+.1} %, memory {:+.1} % in the test on a hot GPU.",
                    t.best.mv_before, t.best.core_gain, t.best.mem_gain
                ));
            }
            let g = self.config.profiles.gaming.clone();
            let ready = view.phase == Phase::Ready;
            ui.horizontal(|ui| {
                let text = if found.is_some() { "Search again" } else { "Find the lowest voltage" };
                if ui.add_enabled(ready, main_button(text)).clicked() {
                    self.engine.send(Cmd::FindVoltage {
                        core_mhz: g.core_mhz,
                        mem_mhz: g.mem_mhz,
                        cap_mhz: None,
                    });
                }
                ui.label(small("About 4 minutes. Close your games and plug in the charger."));
            });
            ui.add_enabled_ui(ready, |ui| {
                let mut on = g.volt != Volt::Off;
                let best = found.map_or(Volt::Off, |t| t.best.volt);
                // A guess would only be a lower top speed, so your chip has to be searched first.
                if !on && best == Volt::Off {
                    ui.label(small("You can turn it on here after the search."));
                    return;
                }
                if on && best == Volt::Off {
                    ui.label(RichText::new("These values are not from a search, so they can make the GPU slower. Search now, or turn it off.").color(look().hot));
                }
                if switch(ui, &mut on, "Use it in Gaming").changed() {
                    self.config.profiles.gaming.volt = if on { best } else { Volt::Off };
                    self.lab_volt = None;
                    self.lab_changed(view, on);
                }
                let Volt::At { mv, mhz } = g.volt else { return };
                let (mut v, mut c) = self.lab_volt.unwrap_or((mv, mhz));
                let t = Track {
                    min: f64::from(range.min),
                    max: f64::from(range.max),
                    step: 5.0,
                    home: f64::from(mv),
                    now: None,
                };
                let mut n = f64::from(v);
                ui.horizontal(|ui| {
                    if value_row(ui, "Voltage", &mut n, t, " mV", false) {
                        v = n as u32;
                    }
                });
                let top = view.controls.cap.yes().map_or(3000, |r| r.max);
                let t = Track {
                    min: f64::from(MIN_VOLT_MHZ),
                    max: f64::from(top),
                    step: 15.0,
                    home: f64::from(mhz),
                    now: None,
                };
                let mut n = f64::from(c);
                ui.horizontal(|ui| {
                    if value_row(ui, "Clock", &mut n, t, " MHz", false) {
                        c = n as u32 / 15 * 15;
                    }
                });
                self.lab_volt = Some((v, c));
                if try_it(ui, (v, c) != (mv, mhz)) {
                    self.config.profiles.gaming.volt = Volt::At { mv: v, mhz: c };
                    self.lab_changed(view, true);
                }
            });
            ui.label(small("A new run of Auto optimize turns this off, because the clocks change. Search again after it."));
        });
    }

    fn processor_voltage(&mut self, ui: &mut Ui, view: &View) {
        panel(ui, |ui| {
            title(ui, "Processor undervolt");
            ui.label(dim("A cooler processor leaves more cooling and watts for the GPU. This one can freeze the whole PC, so save your work and go down in steps of 20."));
            if view.controls.cpu_volt.yes().is_none() {
                let why = view.controls.reason(Control::CpuVolt).unwrap_or_default();
                ui.label(format!("Not available here: {why}."));
                if cfg!(windows) && why.contains("PawnIO") {
                    self.pawn_io(ui, view);
                }
                return;
            }
            let saved = self.config.profiles.gaming.cpu_mv;
            let mut mv = self.lab_cpu.unwrap_or(saved);
            ui.add_enabled_ui(view.phase == Phase::Ready, |ui| {
                let t =
                    Track { min: f64::from(CPU_MV_MIN), max: 0.0, step: 5.0, home: 0.0, now: None };
                let mut n = f64::from(mv);
                ui.horizontal(|ui| {
                    if value_row(ui, "Processor voltage", &mut n, t, " mV", false) {
                        mv = n as i32;
                        self.lab_cpu = Some(mv);
                    }
                });
                if mv == saved {
                    ui.label(small("Move the slider to the left first."));
                }
                if try_it(ui, mv != saved) {
                    self.config.profiles.gaming.cpu_mv = mv;
                    self.lab_cpu = None;
                    self.lab_changed(view, mv != 0);
                }
            });
        });
    }

    /// Gets the driver for the processor undervolt, or shows where it is.
    fn pawn_io(&mut self, ui: &mut Ui, view: &View) {
        ui.label(small("Windows only lets a driver do this. PawnIO is a free and signed one that other tools use too. The button gets it and its Intel part straight from their maker on GitHub, checks both files and puts them in place."));
        let working = view.pawn == Pawn::Working;
        match &view.pawn {
            Pawn::Failed(why) => {
                ui.label(RichText::new(format!("{why}.")).color(look().hot));
                ui.label(small("You can also do it by hand. Run the setup from the PawnIO page. Then get the zip from the other page and put IntelMSR.bin out of it into C:\\Program Files\\PawnIO and start Throttle again."));
            }
            Pawn::Restart => {
                let text = "It is installed. Restart the PC once, then it is ready.";
                ui.label(RichText::new(text).color(look().good));
            }
            _ => {}
        }
        ui.horizontal_wrapped(|ui| {
            let ready = !working && view.pawn != Pawn::Restart && view.phase == Phase::Ready;
            if ui.add_enabled(ready, main_button("Install it for me")).clicked() {
                self.engine.send(Cmd::GetPawnIo);
            }
            for (text, page) in [
                ("PawnIO page", "https://github.com/namazso/PawnIO.Setup/releases/latest"),
                ("IntelMSR.bin page", "https://github.com/namazso/PawnIO.Modules/releases/latest"),
            ] {
                if ui.button(text).on_hover_text(page).clicked() {
                    crate::os::net::open_page(page);
                }
            }
            if working {
                ui.spinner();
                ui.label("Installing");
            }
        });
        ui.label(small("Many laptops lock the voltage in the BIOS. Then it does nothing, and you can remove PawnIO in the apps list of Windows."));
    }

    fn hp_laptop(&mut self, ui: &mut Ui, view: &View, checked: bool) {
        let c = &view.controls;
        let boost = c.boost.yes().copied();
        // Other PCs do not need to read about HP.
        if !hp::is_hp() && boost.is_none() {
            return;
        }
        panel(ui, |ui| {
            title(ui, "HP laptop");
            if !checked {
                ui.label(dim("Press the check button first."));
                return;
            }
            if view.phase != Phase::Ready {
                ui.disable();
            }
            let g = &mut self.config.profiles.gaming;
            let mut changed = false;
            match boost {
                Some([true, true]) => {
                    ui.label("HP already gives the GPU all the watts it can.");
                }
                Some(_) => {
                    changed |= switch(ui, &mut g.boost, "All watts for the GPU").changed();
                    ui.label(small("Turns on the higher base power and the share the processor does not need, like the performance mode of the OMEN Gaming Hub. The heat limit stays as it is. Close that tool, or the two fight about it."));
                }
                None => {
                    let why = c.reason(Control::Boost).unwrap_or_default();
                    ui.label(format!("GPU power is not available: {why}."));
                }
            }
            ui.label(small("The fans have their own page now."));
            if changed {
                self.lab_changed(view, false);
            }
        });
    }
}

fn try_it(ui: &mut Ui, ready: bool) -> bool {
    ui.horizontal(|ui| ui.add_enabled(ready, main_button("Try it")).clicked()).inner
}

fn memory_integrity(ui: &mut Ui, view: &View) {
    let Some(on) = view.facts.as_ref().and_then(|f| f.memory_integrity) else { return };
    panel(ui, |ui| {
        title(ui, "Memory integrity");
        ui.label(match on {
            true => RichText::new("On. Windows checks every driver."),
            false => RichText::new("Off. Games run a bit faster, but a bad driver has it easier.")
                .color(look().bad),
        });
        ui.label(small("In one big test, games ran about 5 % faster without it. The price is real: it protects you against bad drivers, and some games with strong anti cheat only start when it is on. Throttle does not change it. The button opens the page of Windows with the switch, and it needs a restart."));
        if ui.button("Open the Windows page").clicked() {
            launch::open(INTEGRITY_PAGE);
        }
    });
}
