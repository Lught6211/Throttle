//! The Fans page: how fast they turn now, and what they should do.

use super::App;
use super::cockpit::{Dial, scale};
use super::theme::{
    GAP, Track, accent, bold, choices, dim, look, main_button, mode_color, panel, round, small,
    switch, title, two_parts, well,
};
use super::tune::value_row;
use crate::engine::{Cmd, Phase, View};
use crate::fans::{COOL, Can, FanPlan, FanState, NORMAL, SILENT, SLOWEST, TEMPS, move_point};
use crate::profiles::Kind;
use eframe::egui::{
    self, Align2, FontId, Key, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

/// The curve goes from here to there.
const COLDEST: f32 = 30.0;
const HOTTEST: f32 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Auto,
    Curve,
    Fixed,
    Full,
}

impl App {
    pub(super) fn fans_page(&mut self, ui: &mut Ui, view: &View) {
        title(ui, "Fans");
        ui.label(dim("Works all the time while Throttle runs, also without a mode and as an icon next to the clock. When you exit it, the laptop takes over again."));
        let Some(state) = &view.fans else {
            ui.horizontal(|ui| {
                let ready = view.phase == Phase::Ready && view.watchdog_pid.is_none();
                if ui.add_enabled(ready, main_button("Look at my fans")).clicked() {
                    self.engine.send(Cmd::GetReady);
                }
                ui.label(small("Needs administrator rights and changes nothing."));
            });
            return;
        };
        if let Can::No(why) = &state.can {
            panel(ui, |ui| {
                ui.label(format!("Throttle can not steer the fans of this PC: {why}."));
                ui.label(small("It works with graphics cards that let the NVIDIA driver steer the fan, and with gaming laptops from HP."));
            });
            return;
        }
        let me = std::cell::RefCell::new(self);
        two_parts(
            ui,
            940.0,
            0.44,
            |ui| now(ui, state),
            |ui| me.borrow_mut().fan_settings(ui, view, state),
        );
    }

    /// What the fans do for the thing you picked: always, or in one mode.
    fn fan_plan(&self) -> FanPlan {
        match self.fan_for {
            None => self.config.fans,
            Some(k) => self.config.profiles.get(k).fan_plan.unwrap_or(self.config.fans),
        }
    }

    fn set_fan_plan(&mut self, plan: FanPlan) {
        if let FanPlan::Curve(c) = plan {
            self.config.curve = c;
        }
        match self.fan_for {
            None => self.config.fans = plan,
            Some(k) => self.config.profiles.get_mut(k).fan_plan = Some(plan),
        }
        self.save_config();
    }

    fn fan_settings(&mut self, ui: &mut Ui, view: &View, state: &FanState) {
        panel(ui, |ui| {
            let mut list = vec![(None, "Always", accent())];
            list.extend(Kind::ALL.map(|k| (Some(k), k.name(), mode_color(k))));
            if choices(ui, "fans for", &mut self.fan_for, &list) {
                self.curve_drag = None;
            }
            if let Some(k) = self.fan_for {
                let mut own = self.config.profiles.get(k).fan_plan.is_some();
                let text = format!("Own fan setting while {} is on", k.name());
                if switch(ui, &mut own, &text).changed() {
                    let plan = own.then_some(self.config.fans);
                    self.config.profiles.get_mut(k).fan_plan = plan;
                    self.save_config();
                }
                if !own {
                    ui.label(small("It does the same as always."));
                    return;
                }
            }
            ui.add_space(4.0);
            let plan = self.fan_plan();
            let mut way = match plan {
                FanPlan::Auto => Way::Auto,
                FanPlan::Curve(_) => Way::Curve,
                FanPlan::Fixed(_) => Way::Fixed,
                FanPlan::Full => Way::Full,
            };
            let c = accent();
            let mut ways = vec![(Way::Auto, "Automatic", c)];
            if state.can == Can::Everything {
                ways.extend([(Way::Curve, "Curve", c), (Way::Fixed, "Fixed", c)]);
            }
            ways.push((Way::Full, "Full speed", c));
            if choices(ui, "fan way", &mut way, &ways) {
                self.set_fan_plan(match way {
                    Way::Auto => FanPlan::Auto,
                    Way::Curve => FanPlan::Curve(self.config.curve),
                    Way::Fixed => FanPlan::Fixed(60),
                    Way::Full => FanPlan::Full,
                });
            }
            match self.fan_plan() {
                FanPlan::Auto => {
                    ui.label(small("Your laptop or the driver decides, like without Throttle."));
                }
                FanPlan::Full => {
                    ui.label(small("As fast and as loud as they can."));
                }
                FanPlan::Fixed(p) => self.fixed_speed(ui, p),
                FanPlan::Curve(c) => self.curve(ui, state, c),
            }
            if !matches!(self.fan_plan(), FanPlan::Auto | FanPlan::Full) {
                ui.label(small("From 88 °C on the fans always go to 80 % or more, and from 95 °C on to full speed. So a quiet setting can not cook anything."));
            }
            if state.answers == Some(false) {
                ui.label(RichText::new("The laptop took the speed, but the numbers do not follow. Listen: if the fans do not change either, your model ignores it. Details, Copy report tells me more about it.").color(look().hot));
            }
            if view.watchdog_pid.is_none() {
                ui.label(small("Starts with your next mode, or when you open this page again."));
            }
        });
    }

    fn fixed_speed(&mut self, ui: &mut Ui, percent: u32) {
        let mut v = f64::from(self.fixed_drag.unwrap_or(percent));
        let t = Track { min: f64::from(SLOWEST), max: 100.0, step: 1.0, home: 60.0, now: None };
        ui.horizontal(|ui| {
            if value_row(ui, "Fan speed", &mut v, t, " %", false) {
                self.fixed_drag = Some(v as u32);
            }
        });
        // Only when you let go, so the fans do not get twenty orders per second.
        if let Some(p) = self.fixed_drag.filter(|_| !ui.input(|i| i.pointer.any_down())) {
            self.fixed_drag = None;
            self.set_fan_plan(FanPlan::Fixed(p));
        }
    }

    fn curve(&mut self, ui: &mut Ui, state: &FanState, saved: [u32; 6]) {
        ui.horizontal(|ui| {
            for (name, c) in [("Silent", SILENT), ("Normal", NORMAL), ("Cool", COOL)] {
                if ui.selectable_label(saved == c, name).clicked() {
                    self.set_fan_plan(FanPlan::Curve(c));
                }
            }
            ui.label(small("Or drag the points."));
        });
        let mut c = self.curve_drag.unwrap_or(saved);
        let before = c;
        editor(ui, &mut c, state);
        if c != before {
            self.curve_drag = Some(c);
        }
        if let Some(new) = self.curve_drag.filter(|_| !ui.input(|i| i.pointer.any_down())) {
            self.curve_drag = None;
            self.set_fan_plan(FanPlan::Curve(new));
        }
    }
}

/// Two gauges and what is going on.
fn now(ui: &mut Ui, state: &FanState) {
    panel(ui, |ui| {
        let width = ui.available_width();
        let radius = (width / 4.0 - 10.0).clamp(70.0, 130.0);
        let size = vec2(width, radius * 2.0 + 14.0);
        let (area, r) = ui.allocate_exact_size(size, Sense::hover());
        let p = ui.painter_at(area.expand(8.0));
        let side = vec2(radius + 8.0, 0.0);
        let (left, right) = (area.center() - side, area.center() + side);
        let whole = |v: f32| format!("{v:.0}");
        let short = |v: f32| format!("{:.0}", v / 1000.0);
        let temp = state.temp.unwrap_or(0) as f32;
        let first = |center: Pos2, value: f32, max: f32| Dial {
            center,
            radius,
            value,
            max,
            step: 1000.0,
            label: &short,
            red_from: None,
            color: accent(),
        };
        match state.rpm {
            Some([cpu, gpu]) => {
                let max = scale(cpu.max(gpu) as f32, 6000.0, 1000.0);
                for (at, v, name) in [(left, cpu, "Processor fan"), (right, gpu, "GPU fan")] {
                    let d = first(at, v as f32, max);
                    d.draw(&p);
                    d.number(&p, 82.0, &v.to_string(), name);
                }
            }
            None => {
                let v = state.percent.unwrap_or(0) as f32;
                let d = Dial { max: 100.0, step: 20.0, label: &whole, ..first(left, v, 100.0) };
                d.draw(&p);
                let text = state.percent.map_or("Auto".into(), |v| format!("{v} %"));
                d.number(&p, 82.0, &text, "Fan speed");
                let d = Dial {
                    max: 100.0,
                    step: 20.0,
                    label: &whole,
                    red_from: Some(88.0),
                    ..first(right, temp, 100.0)
                };
                d.draw(&p);
                let text = state.temp.map_or("n/a".into(), |t| t.to_string());
                d.number(&p, 82.0, &text, "°C hottest chip");
            }
        }
        r.widget_info(|| {
            let text = format!("Fans {:?}, {:?} degrees", state.rpm, state.temp);
            egui::WidgetInfo::labeled(egui::Role::Label, true, text)
        });
        let row = |ui: &mut Ui, name: &str, value: String| {
            ui.horizontal(|ui| {
                ui.label(dim(name));
                ui.label(RichText::new(value).font(bold(15.0)).color(look().strong));
            });
        };
        if let (Some(t), Some(_)) = (state.temp, state.rpm) {
            row(ui, "Hottest chip", format!("{t} °C"));
        }
        let who = match state.percent {
            Some(p) => format!("Throttle, {p} %"),
            None => "The laptop or the driver".into(),
        };
        row(ui, "Decides right now", who);
        match (state.goal, state.rpm, state.arrived) {
            (Some(goal), Some([cpu, gpu]), None) if state.answers.is_none() => {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                let text = format!("On the way: {} of about {goal} turns.", cpu.max(gpu));
                ui.label(RichText::new(text).color(accent()));
                ui.label(small("The order is out already. The laptop speeds its fans up slowly by itself, so some seconds are normal."));
            }
            (.., Some(secs)) => {
                ui.label(small(format!("The fans needed {} s for the last change.", secs.max(1))));
            }
            _ => {}
        }
    });
}

/// Six points you can drag up and down. The dot shows where you are now.
fn editor(ui: &mut Ui, c: &mut [u32; 6], state: &FanState) {
    let size = vec2(ui.available_width(), 270.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, round(12), well());
    p.rect_stroke(rect, round(12), Stroke::new(1.0, look().rule), StrokeKind::Inside);
    let plot = egui::Rect::from_min_max(rect.min + vec2(46.0, 16.0), rect.max - vec2(20.0, 30.0));
    let x = |t: f32| egui::remap(t, COLDEST..=HOTTEST, plot.left()..=plot.right());
    let y = |v: f32| egui::remap(v, 0.0..=100.0, plot.bottom()..=plot.top());
    let font = FontId::proportional(12.0);
    let k = look();
    for v in [0, 25, 50, 75, 100] {
        let at = y(v as f32);
        p.hline(plot.x_range(), at, Stroke::new(1.0, k.raised));
        let spot = pos2(plot.left() - 8.0, at);
        p.text(spot, Align2::RIGHT_CENTER, format!("{v} %"), font.clone(), k.muted);
    }
    for t in TEMPS {
        let at = x(t as f32);
        p.vline(at, plot.y_range(), Stroke::new(1.0, k.raised));
        let spot = pos2(at, plot.bottom() + 8.0);
        p.text(spot, Align2::CENTER_TOP, format!("{t} °C"), font.clone(), k.muted);
    }

    let id = ui.scope_id().with("curve");
    for i in 0..TEMPS.len() {
        let at = pos2(x(TEMPS[i] as f32), y(c[i] as f32));
        let spot = egui::Rect::from_center_size(at, vec2(30.0, 30.0));
        let r = ui.interact(spot, id.with(i), Sense::click_and_drag());
        let mut v = c[i] as i32;
        if let Some(to) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            r.request_focus();
            v = egui::remap(to.y, plot.bottom()..=plot.top(), 0.0..=100.0).round() as i32;
        }
        if r.has_focus() {
            ui.memory_mut(|m| {
                let keys = egui::EventFilter { vertical_arrows: true, ..Default::default() };
                m.set_focus_lock_filter(r.id, keys);
            });
            ui.input(|i| {
                v += i.num_presses(Key::ArrowUp) as i32 - i.num_presses(Key::ArrowDown) as i32;
            });
        }
        if v != c[i] as i32 {
            move_point(c, i, v.max(0) as u32);
        }
        let name = format!("Fan speed at {} degrees", TEMPS[i]);
        r.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(c[i]), &name));
        r.on_hover_cursor(egui::CursorIcon::ResizeVertical);
    }

    let color = accent();
    let mut line = vec![pos2(plot.left(), y(c[0] as f32))];
    line.extend(TEMPS.iter().zip(*c).map(|(t, v)| pos2(x(*t as f32), y(v as f32))));
    line.push(pos2(plot.right(), y(c[5] as f32)));
    // Slices, because a filled shape has to be a simple one.
    for w in line.windows(2) {
        let floor = plot.bottom();
        let shape = vec![w[0], w[1], pos2(w[1].x, floor), pos2(w[0].x, floor)];
        p.add(Shape::convex_polygon(shape, color.gamma_multiply(0.13), Stroke::NONE));
    }
    p.add(Shape::line(line, Stroke::new(2.0, color)));
    for (i, (t, v)) in TEMPS.iter().zip(*c).enumerate() {
        let at = pos2(x(*t as f32), y(v as f32));
        let focus = ui.memory(|m| m.has_focus(id.with(i)));
        p.circle_filled(at, if focus { 8.0 } else { 6.5 }, k.strong);
        p.circle_stroke(at, if focus { 8.0 } else { 6.5 }, Stroke::new(2.0, color));
        let up = if v > 88 { 18.0 } else { -16.0 };
        p.text(at + vec2(0.0, up), Align2::CENTER_CENTER, format!("{v}"), bold(12.5), k.text);
    }
    if let Some(t) = state.temp.map(|t| (t as f32).clamp(COLDEST, HOTTEST)) {
        let here = x(t);
        p.vline(here, plot.y_range(), Stroke::new(1.0, k.hot));
        if let Some(v) = state.percent {
            p.circle_filled(pos2(here, y(v as f32)), 4.5, k.hot);
        }
    }
    ui.add_space(GAP / 2.0);
}
