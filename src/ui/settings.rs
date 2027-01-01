//! The Settings page.

use super::theme::{
    accent, bold, choices, dim, line, look, palette, panel, round, set_look, small, solid, switch,
    tint_color, title, track,
};
use super::tune::value_row;
use super::{App, theme::Track};
use crate::engine::{Mood, View};
use crate::look::{Corners, Design, Drive, Theme, Tint};
use crate::os::{autostart, remove};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Modal, RichText, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

impl App {
    pub(super) fn settings_page(&mut self, ui: &mut Ui, _view: &View) {
        panel(ui, |ui| {
            title(ui, "View");
            let c = accent();
            let list = [(false, "Simple", c), (true, "Advanced", c)];
            if choices(ui, "view", &mut self.config.advanced, &list) {
                self.save_config();
            }
            ui.label(dim(if self.config.advanced {
                "Every page: Tune, Auto switch, Programs and Details."
            } else {
                "Just the modes, Auto optimize, the gauges and the speed check."
            }));
            title(ui, "Size of text and buttons");
            const SIZES: [u32; 7] = [0, 60, 75, 90, 100, 125, 150];
            const CUSTOM: u32 = 1;
            let own = self.size_drag.is_some() || !SIZES.contains(&self.config.size);
            let mut size = if own { CUSTOM } else { self.config.size };
            let list = [
                (0, "Automatic", c),
                (60, "60 %", c),
                (75, "75 %", c),
                (90, "90 %", c),
                (100, "100 %", c),
                (125, "125 %", c),
                (150, "150 %", c),
                (CUSTOM, "Custom", c),
            ];
            if choices(ui, "size", &mut size, &list) {
                self.size_drag = None;
                // Start close to what you see, but on a number that has no button.
                let near = (ui.ctx().zoom_factor() * 100.0).round() as u32;
                self.config.size = match size {
                    CUSTOM if SIZES.contains(&near) => near + 1,
                    CUSTOM => near,
                    v => v,
                };
                self.save_config();
            }
            if size == CUSTOM {
                let mut v = f64::from(self.size_drag.unwrap_or(self.config.size));
                let t = Track { min: 50.0, max: 200.0, step: 1.0, home: 100.0, now: None };
                ui.horizontal(|ui| {
                    if value_row(ui, "Size", &mut v, t, " %", false) {
                        self.size_drag = Some(v as u32);
                    }
                });
                // Not while you drag, or the slider would run away under the mouse.
                let busy = ui.input(|i| i.pointer.any_down()) || ui.ctx().text_edit_focused();
                if let Some(v) = self.size_drag.filter(|_| !busy) {
                    self.config.size = v;
                    if !SIZES.contains(&v) {
                        self.size_drag = None;
                    }
                    self.save_config();
                }
                ui.label(small("From 50 to 200 %. It changes when you let go."));
            }
            if cfg!(windows) {
                let on = &mut self.config.system_title_bar;
                if switch(ui, on, "Use the title bar of Windows").changed() {
                    let on = *on;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Decorations(on));
                    self.save_config();
                }
            }
        });
        self.look_settings(ui);
        panel(ui, |ui| {
            title(ui, "Start and close");
            ui.label(dim(
                "Your modes and the Auto optimize result are always saved, also when you install a new version. The GPU itself forgets its clocks when the PC restarts, so these switches decide when Throttle sets them again.",
            ));
            let mut auto = *self.autostart.get_or_insert_with(autostart::is_on);
            if switch(ui, &mut auto, "Start Throttle when I sign in").changed() {
                let done = std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|exe| autostart::set(auto, &exe));
                if let Err(e) = done {
                    self.engine.say(Mood::Bad, format!("{e}."));
                }
                self.autostart = None;
            }
            ui.label(small(match self.tray.is_some() && self.config.stay_in_tray {
                true => "It starts as an icon next to the clock.",
                false => "It starts minimized.",
            }));
            let text = "Turn my last mode back on when Throttle starts";
            if switch(ui, &mut self.config.on_start, text).changed() {
                self.save_config();
            }
            ui.label(small(
                "Only for modes you kept before. You will be asked for permission each time.",
            ));
            line(ui);
            if self.tray.is_some() {
                let text = "Keep running when I close the window";
                if switch(ui, &mut self.config.stay_in_tray, text).changed() {
                    self.save_config();
                }
                ui.label(small("Then the X only hides the window. Modes, fans and the watchdog go on. Click the icon next to the clock to open Throttle, right click it for quick options and Exit."));
                line(ui);
            }
            let text = "Keep my settings when I exit Throttle";
            if switch(ui, &mut self.config.keep_on_close, text).changed() {
                self.save_config();
            }
            ui.label(small(if self.config.keep_on_close {
                "They stay until you restart the PC. The watchdog closes too, so nothing protects you after that."
            } else {
                "The old settings come back when Throttle ends."
            }));
        });
        panel(ui, |ui| {
            title(ui, "Countdown");
            ui.horizontal(|ui| {
                let mut secs = self.config.confirm_secs as f64;
                let t = Track { min: 10.0, max: 60.0, step: 5.0, home: 20.0, now: None };
                if track(ui, "Countdown", &mut secs, t).changed() {
                    self.config.confirm_secs = secs as u64;
                    self.save_config();
                }
                ui.label(format!("{} seconds", self.config.confirm_secs));
            });
            ui.label(small(
                "How long you have to keep a new setting before the old one comes back.",
            ));
        });
        self.update_settings(ui);
        panel(ui, |ui| {
            title(ui, "Uninstall");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Uninstall, keep my settings").clicked() {
                    self.asks_uninstall = Some(false);
                }
                let all = RichText::new("Uninstall and delete everything").color(look().bad);
                if ui.button(all).clicked() {
                    self.asks_uninstall = Some(true);
                }
            });
            ui.label(small(
                "Kept settings are used again if you ever install Throttle later. Your GPU goes back to its old settings in both cases.",
            ));
        });
    }

    fn look_settings(&mut self, ui: &mut Ui) {
        panel(ui, |ui| {
            let before = self.config.look;
            let l = &mut self.config.look;
            title(ui, "Design");
            ui.horizontal_wrapped(|ui| {
                for d in Design::ALL {
                    if design_tile(ui, d, l.design == d) {
                        l.design = d;
                    }
                }
            });
            title(ui, "Theme");
            ui.horizontal_wrapped(|ui| {
                for t in Theme::ALL {
                    if theme_tile(ui, t, l.theme == t) {
                        l.theme = t;
                    }
                }
            });
            title(ui, "Color");
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(l.tint == Tint::Mode, "Each mode its own").clicked() {
                    l.tint = Tint::Mode;
                }
                for t in Tint::FIXED {
                    if swatch(ui, t, l.tint == t) {
                        l.tint = t;
                    }
                }
            });
            let c = accent();
            // The Terminal design only knows sharp ones.
            if l.design != Design::Terminal {
                title(ui, "Corners");
                let list = [
                    (Corners::Round, "Round", c),
                    (Corners::Soft, "Soft", c),
                    (Corners::Sharp, "Sharp", c),
                ];
                choices(ui, "corners", &mut l.corners, &list);
            }
            title(ui, "Drive page");
            let list = [
                (Drive::Gauges, "Gauges", c),
                (Drive::Numbers, "Big numbers", c),
                (Drive::Graph, "Graphs", c),
            ];
            choices(ui, "drive", &mut l.drive, &list);
            if self.config.look != before {
                set_look(ui.ctx(), self.config.look);
                self.save_config();
            }
        });
    }

    /// Asks again before anything gets removed.
    pub(super) fn uninstall_question(&mut self, ctx: &egui::Context) {
        let Some(everything) = self.asks_uninstall else { return };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(8);
        let modal = Modal::new(egui::Id::unique("uninstall")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Uninstall Throttle?").font(bold(18.0)).color(look().strong));
            ui.label(if everything {
                "This removes the app, your modes, the Auto optimize result and all settings. You can not undo it."
            } else {
                "This removes the app. Your modes, the Auto optimize result and your settings stay on this PC."
            });
            if everything && cfg!(windows) {
                ui.label(dim("NVIDIA driver settings you made on the Games page stay in the driver. Turn them off there first if you do not want them."));
            }
            let by_hand = std::env::current_exe().is_ok_and(|exe| remove::by_hand(&exe));
            ui.label(dim(if by_hand {
                "This is the single exe without a setup. Throttle cleans up, closes and shows you the file, so you can delete it."
            } else {
                "The window closes and your system may ask for permission."
            }));
            ui.add_space(10.0);
            let mut answer = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(RichText::new("Uninstall").color(look().bad)).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
            answer
        });
        if modal.should_close() || modal.inner.is_some() {
            self.asks_uninstall = None;
        }
        if modal.inner == Some(true) {
            self.uninstall = Some(everything);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// A small picture of a design, in the colors you have now.
fn design_tile(ui: &mut Ui, d: Design, on: bool) -> bool {
    let k = solid();
    let (rect, r) = ui.allocate_exact_size(vec2(168.0, 112.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, d.name()));
    let p = ui.painter_at(rect);
    let corner = round(12);
    p.rect_filled(rect, corner, k.back);
    let c = pos2(rect.center().x, rect.top() + 44.0);
    let card = egui::Rect::from_center_size(c + vec2(0.0, 26.0), vec2(120.0, 20.0));
    let arc = |c: egui::Pos2, width: f32, color| {
        let points = (0..=24)
            .map(|i| {
                let a = (-128.0 + 180.0 * i as f32 / 24.0_f32).to_radians();
                c + vec2(a.sin(), -a.cos()) * 21.0
            })
            .collect();
        p.add(egui::Shape::line(points, Stroke::new(width, color)));
    };
    match d {
        Design::Cockpit => {
            p.circle(c, 27.0, k.raised, Stroke::new(1.0, k.rule));
            arc(c, 4.0, accent());
            p.rect(card, 10, k.panel, Stroke::new(1.0, k.rule), StrokeKind::Inside);
        }
        Design::Glass => {
            for (at, color) in [(vec2(-46.0, -14.0), accent()), (vec2(44.0, 18.0), k.good)] {
                super::cockpit::radial(
                    &p,
                    c + at,
                    52.0,
                    &[(0.0, color.gamma_multiply(0.55)), (1.0, color.gamma_multiply(0.0))],
                );
            }
            let haze = Color32::from_white_alpha(if k.light { 170 } else { 26 });
            let shine = Stroke::new(1.0, Color32::from_white_alpha(90));
            p.circle(c, 27.0, haze, shine);
            arc(c, 4.0, accent());
            p.rect(card, 10, haze, shine, StrokeKind::Inside);
        }
        Design::Studio => {
            let side = egui::Rect::from_min_size(rect.min, vec2(38.0, 90.0));
            p.rect_filled(side, corner, k.panel);
            for i in 0..4 {
                let at = side.min + vec2(9.0, 16.0 + 16.0 * i as f32);
                let color = if i == 1 { accent() } else { k.rule };
                p.rect_filled(egui::Rect::from_min_size(at, vec2(20.0, 4.0)), 2, color);
            }
            let c = c + vec2(18.0, 0.0);
            p.circle_filled(c, 27.0, k.panel);
            arc(c, 6.0, accent());
            p.rect_filled(card.translate(vec2(18.0, 0.0)).shrink2(vec2(12.0, 0.0)), 8, k.panel);
        }
        Design::Terminal => {
            let line = Stroke::new(1.0, k.rule.lerp_to_gamma(accent(), 0.4));
            p.circle(c, 27.0, k.back, line);
            arc(c, 2.0, accent());
            p.rect(card, 0, k.back, line, StrokeKind::Inside);
            let font = FontId::monospace(10.0);
            p.text(card.center(), Align2::CENTER_CENTER, "> 1785 MHz", font, accent());
        }
    }
    let font = if on { bold(13.0) } else { FontId::proportional(13.0) };
    let spot = pos2(rect.center().x, rect.bottom() - 11.0);
    p.text(spot, Align2::CENTER_CENTER, d.name(), font, k.text);
    let edge = match (on, r.hovered() || r.has_focus()) {
        (true, _) => Stroke::new(2.0, accent()),
        (_, true) => Stroke::new(1.5, k.muted),
        _ => Stroke::new(1.0, k.rule),
    };
    p.rect_stroke(rect, corner, edge, StrokeKind::Inside);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A small picture of a theme. True if you clicked it.
fn theme_tile(ui: &mut Ui, t: Theme, on: bool) -> bool {
    let c = palette(t);
    let (rect, r) = ui.allocate_exact_size(vec2(132.0, 84.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, t.name()));
    let p = ui.painter();
    p.rect_filled(rect, round(12), c.back);
    let card = egui::Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(112.0, 40.0));
    p.rect(card, round(8), c.panel, Stroke::new(1.0, c.rule), StrokeKind::Inside);
    let bar = |y: f32, width: f32, color| {
        let min = card.min + vec2(10.0, y);
        p.rect_filled(egui::Rect::from_min_size(min, vec2(width, 5.0)), 2, color);
    };
    bar(9.0, 34.0, c.strong);
    bar(18.0, 62.0, c.muted);
    bar(27.0, 48.0, accent());
    let font = if on { bold(13.0) } else { FontId::proportional(13.0) };
    let spot = pos2(rect.center().x, rect.bottom() - 16.0);
    p.text(spot, Align2::CENTER_CENTER, t.name(), font, c.text);
    let edge = match (on, r.hovered() || r.has_focus()) {
        (true, _) => Stroke::new(2.0, accent()),
        (_, true) => Stroke::new(1.5, look().muted),
        _ => Stroke::new(1.0, look().rule),
    };
    p.rect_stroke(rect, round(12), edge, StrokeKind::Inside);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn swatch(ui: &mut Ui, t: Tint, on: bool) -> bool {
    let color = tint_color(t).unwrap_or(accent());
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let name = format!("{t:?}");
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
    let p = ui.painter();
    p.circle_filled(rect.center(), 10.0, color);
    if on || r.hovered() || r.has_focus() {
        let line = if on { look().strong } else { look().muted };
        p.circle_stroke(rect.center(), 13.5, Stroke::new(1.8, line));
    }
    r.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}
