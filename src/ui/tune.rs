//! The Tune page: pick a profile and move sliders. Apply sits in the bar at the bottom.

use super::home::processor;
use super::theme::{
    PAD, Track, accent, choices, panel, small, split_row, switch, title, track, two_parts,
};
use super::{App, trace};
use crate::engine::{Phase, View};
use crate::gpu::{
    Cap, Control, Fan, HEAT_RANGE, OffsetRange, Support, cpu_limit, name_list, no_turbo,
    turbo_is_off, with_cpu_limit,
};
use crate::profiles::{Kind, Profile};
use eframe::egui::{self, Align, ComboBox, DragValue, Layout, Response, Ui, vec2};

impl App {
    pub(super) fn tune_page(&mut self, ui: &mut Ui, view: &View, bottom: f32) {
        let height = (bottom - ui.cursor().top()).max(360.0);
        let graphs = |ui: &mut Ui| panel(ui, |ui| trace::gpu(ui, view, height - 2.0 * PAD));
        let wide = ui.available_width() >= 940.0;
        let left = |ui: &mut Ui| {
            self.controls(ui, view);
            let rest = bottom - ui.cursor().top();
            if wide && rest > 180.0 {
                processor(ui, view, rest);
            }
        };
        two_parts(ui, 940.0, 0.55, left, graphs);
    }

    fn controls(&mut self, ui: &mut Ui, view: &View) {
        // No fiddling while a change is waiting for your OK.
        ui.add_enabled_ui(view.phase == Phase::Ready, |ui| {
            self.profile_header(ui, view);
            let on = self.mode_on(view);
            let whole = self.last_mode_on(view).is_none_or(|(_, whole)| whole);
            let names = Kind::ALL.map(|k| match on == Some(k) {
                true if whole => format!("{} (on)", k.name()),
                true => format!("{} (partly on)", k.name()),
                false => k.name().to_owned(),
            });
            let list = [0, 1, 2, 3].map(|i| (Kind::ALL[i], names[i].as_str(), accent()));
            let mut kind = self.kind;
            if choices(ui, "profile", &mut kind, &list) {
                self.pick_profile(kind, view);
            }
            panel(ui, |ui| {
                self.sliders(ui, view);
                self.clock_limit(ui, view);
                self.power_plan(ui, view);
                self.helpers(ui, view);
            });
        });
    }

    /// Off, a top speed, or a temperature the watchdog holds.
    fn clock_limit(&mut self, ui: &mut Ui, view: &View) {
        let (Some(r), Some(cap)) = (view.controls.cap.yes().copied(), &mut self.draft.cap) else {
            return;
        };
        row(ui, "Clock limit", |ui| {
            let mut kind = match cap {
                Cap::Off => 0,
                Cap::Mhz(_) => 1,
                Cap::Heat(_) => 2,
            };
            let c = accent();
            let list = [(0, "Off", c), (1, "Top speed", c), (2, "Temperature", c)];
            ui.scope(|ui| {
                ui.set_max_width(360.0);
                if choices(ui, "cap", &mut kind, &list) {
                    *cap = match kind {
                        1 => Cap::Mhz((r.max * 7 / 10 / 15 * 15).clamp(r.min, r.max)),
                        2 => Cap::Heat(78),
                        _ => Cap::Off,
                    };
                }
            });
        });
        match cap {
            Cap::Off => {}
            Cap::Mhz(v) => row(ui, "", |ui| {
                let mut n = *v as f64;
                let t = Track {
                    min: r.min as f64,
                    max: r.max as f64,
                    step: 15.0,
                    home: r.max as f64,
                    now: None,
                };
                if value_row(ui, "Top speed", &mut n, t, " MHz", false) {
                    *v = n as u32;
                }
            }),
            Cap::Heat(v) => {
                row(ui, "", |ui| {
                    let mut n = *v as f64;
                    let t = Track {
                        min: *HEAT_RANGE.start() as f64,
                        max: *HEAT_RANGE.end() as f64,
                        step: 1.0,
                        home: 78.0,
                        now: None,
                    };
                    if value_row(ui, "Temperature", &mut n, t, " °C", false) {
                        *v = n as u32;
                    }
                });
                ui.label(small(
                    "The watchdog slows the GPU down just enough to stay near this temperature.",
                ));
            }
        }
    }

    /// Things around the GPU that leave it more room.
    fn helpers(&mut self, ui: &mut Ui, view: &View) {
        if let (Some(normal), Some(t)) = (view.controls.turbo.yes(), &mut self.draft.turbo) {
            row(ui, "Processor turbo", |ui| {
                let mut off = turbo_is_off(t);
                if switch(ui, &mut off, "Turn it off, so the GPU stays cooler").changed() {
                    let limit = cpu_limit(t);
                    *t = if off { no_turbo(normal) } else { normal.clone() };
                    if let Some(mhz) = limit {
                        *t = with_cpu_limit(std::mem::take(t), mhz);
                    }
                }
            });
        }
        if crate::os::calm::supported() {
            row(ui, "Other programs", |ui| {
                let p = self.config.profiles.get_mut(self.kind);
                if switch(ui, &mut p.calm_others, "Save power while a game runs").changed() {
                    self.save_config();
                }
            });
        }
    }

    fn profile_header(&mut self, ui: &mut Ui, view: &View) {
        let saved = self.config.profiles.get(self.kind).clone();
        let edited = self.is_edited(view);
        let factory = Profile::built_in(self.kind);
        let name = format!("Values of {}", self.kind.name());
        split_row(
            ui,
            |ui| {
                title(ui, &name);
                if edited {
                    ui.label(small("Not saved yet"));
                }
            },
            |ui| {
                let b = ui.add_enabled(edited, egui::Button::new("Save"));
                if b.on_hover_text(
                    "Remember these values for this mode (Ctrl+S). Keep does this too.",
                )
                .clicked()
                {
                    self.save_profile();
                }
                let differs = edited || saved != factory;
                let b = ui.add_enabled(differs, egui::Button::new("Reset"));
                if b.on_hover_text("Go back to the values Throttle came with").clicked() {
                    *self.config.profiles.get_mut(self.kind) = factory;
                    self.save_config();
                    self.load_profile(self.kind, view);
                }
            },
        );
    }

    pub(super) fn save_profile(&mut self) {
        let p = self.config.profiles.get_mut(self.kind);
        p.update_from(&self.draft);
        // Other values than before, so they need a countdown again.
        p.tested_with = None;
        self.save_config();
    }

    pub(super) fn pick_profile(&mut self, kind: Kind, view: &View) {
        // Only looking. The mode you used last stays the same.
        self.load_profile(kind, view);
    }

    fn sliders(&mut self, ui: &mut Ui, view: &View) {
        let c = &view.controls;
        if let (Some(r), Some(mw)) = (c.power.yes(), &mut self.draft.power_mw) {
            row(ui, "Power limit", |ui| {
                let watts = |mw: u32| ((mw + 500) / 1000) as f64;
                let mut w = watts(*mw);
                let t = Track {
                    // Round inwards, so whole watts never leave the allowed range.
                    min: r.min_mw.div_ceil(1000) as f64,
                    max: (r.max_mw / 1000) as f64,
                    step: 1.0,
                    home: watts(r.default_mw),
                    now: view.now.power_mw.map(watts),
                };
                if value_row(ui, "Power limit", &mut w, t, " W", false) {
                    *mw = w as u32 * 1000;
                }
            });
        }
        offset(ui, "Core clock", &c.core, &mut self.draft.core_mhz, view.now.core_mhz);
        offset(ui, "Memory clock", &c.mem, &mut self.draft.mem_mhz, view.now.mem_mhz);
        if let (Some(r), Some(fans)) = (c.fan.yes(), &mut self.draft.fans) {
            row(ui, "Fan", |ui| {
                let was = fans.first().copied().unwrap_or(Fan::Auto);
                let mut auto = was == Fan::Auto;
                let mut speed = match was {
                    Fan::Fixed(p) => p as f64,
                    Fan::Auto => 60.clamp(r.min, r.max) as f64,
                };
                let mut changed = switch(ui, &mut auto, "Automatic").changed();
                if !auto {
                    let t = Track {
                        min: r.min as f64,
                        max: r.max as f64,
                        step: 1.0,
                        home: r.min as f64,
                        now: None,
                    };
                    changed |= value_row(ui, "Fan speed", &mut speed, t, " %", false);
                }
                if changed {
                    fans.fill(if auto { Fan::Auto } else { Fan::Fixed(speed as u32) });
                }
            });
            if self.draft.has_fixed_fan() {
                ui.label(small(
                    "A fixed speed ignores the temperature. At 90 °C the watchdog puts the old settings back.",
                ));
            }
        }
        let missing: Vec<Control> = Control::ALL
            .into_iter()
            .filter(|x| !c.has(*x) && *x != Control::Turbo && !x.is_lab())
            .collect();
        if !missing.is_empty() && view.info.is_some() {
            let text = format!("Your GPU does not offer: {}.", name_list(&missing));
            ui.label(small(text)).on_hover_text("The Details page shows the reason for each one.");
        }
    }

    fn power_plan(&mut self, ui: &mut Ui, view: &View) {
        row(ui, "Power plan", |ui| {
            let shown =
                self.draft.plan.as_deref().map_or("Leave it alone", |id| view.plan_name(id));
            ComboBox::from_id_salt("plan").width(240.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.draft.plan, None, "Leave it alone");
                for p in &view.plans {
                    ui.selectable_value(&mut self.draft.plan, Some(p.id.clone()), &p.name);
                }
            });
            if let Some(id) = &view.now.plan {
                ui.label(small(format!("{} is on now", view.plan_name(id))));
            }
        });
    }
}

/// Shows a plus for values above zero, so +50 looks like an offset.
pub(super) fn signed(n: i32) -> String {
    if n > 0 { format!("+{n}") } else { n.to_string() }
}

/// Slider plus a number you can type into. True if the value changed.
pub(super) fn value_row(
    ui: &mut Ui,
    name: &str,
    v: &mut f64,
    t: Track,
    unit: &str,
    plus: bool,
) -> bool {
    let (min, max, step) = (t.min, t.max, t.step);
    let r: Response = track(ui, name, v, t);
    let dragged = r.changed();
    r.on_hover_text(
        "Drag it, or click it and use the arrow keys. Double click for the factory value.",
    );
    let show = move |n: f64, _: std::ops::RangeInclusive<usize>| match plus {
        true => signed(n as i32),
        false => format!("{n:.0}"),
    };
    let number = DragValue::new(v)
        .range(min..=max)
        .speed(step)
        .suffix(unit)
        .max_decimals(0)
        .custom_formatter(show);
    let typed = ui.add_sized([112.0, 28.0], number).changed();
    dragged || typed
}

fn offset(
    ui: &mut Ui,
    name: &str,
    control: &Support<OffsetRange>,
    value: &mut Option<i32>,
    now: Option<i32>,
) {
    if let (Some(r), Some(v)) = (control.yes(), value) {
        row(ui, name, |ui| {
            let mut n = *v as f64;
            let t = Track {
                min: r.min as f64,
                max: r.max as f64,
                step: 5.0,
                home: 0.0,
                now: now.map(f64::from),
            };
            if value_row(ui, name, &mut n, t, " MHz", true) {
                *v = n.round() as i32;
            }
        });
    }
}

/// A name on the left and the control next to it.
fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(140.0, 32.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(140.0);
            ui.label(name);
        });
        add(ui);
    });
}
