//! The first page: one click modes, auto optimize and live graphs.

use super::cockpit::{Dial, scale};
use super::theme::{
    GAP, ON_ACCENT, PAD, accent, bold, look, main_button, panel, round, small, surface, title,
};
use super::tune::signed;
use super::{App, is_odd, short_name, trace};
use crate::engine::{Cmd, Mood, Phase, View};
use crate::gpu::{Brake, Cap, Settings};
use crate::look::Drive;
use crate::profiles::{Feedback, Kind};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Layout, Painter, Pos2, ProgressBar, Rect,
    RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

/// With less width than this, things go below each other.
const WIDE: f32 = 1040.0;
const GATE: f32 = 74.0;
/// Room for the numbers on each side of the gauges, before they get bigger.
const SIDE: f32 = 190.0;

/// Heights on the Drive page, from top to bottom.
struct Shares {
    /// Free space above the gauges.
    top: f32,
    middle: f32,
    gate: f32,
    /// Free space between the modes and the graph.
    gap: f32,
    foot: f32,
}

/// Everything is a share of the window, so it looks the same on every screen and UI size.
/// A big window gets some air as well, not only bigger parts. What is left stays free below.
fn shares(width: f32, height: f32, drive: Drive) -> Shares {
    let gate = (height * 0.063).clamp(GATE, 2.0 * GATE);
    let rest = height - gate - 24.0;
    if drive == Drive::Graph {
        let foot = (rest * 0.27).clamp(190.0, 300.0);
        return Shares { top: 0.0, middle: rest - foot, gate, gap: 0.0, foot };
    }
    let part = egui::remap_clamp(height, 700.0..=1300.0, 0.66..=0.55);
    let mut middle = (rest * part).min(rest - 190.0);
    if drive == Drive::Gauges {
        // In a narrow window the gauges can not get that high.
        middle = middle.min(2.0 * (width - 2.0 * SIDE) / 4.35 + 12.0);
    }
    let left = rest - middle;
    let air = (left - (height * 0.23).max(190.0)).clamp(0.0, height * 0.2);
    Shares { top: air * 0.35, middle, gate, gap: air * 0.15, foot: left - air }
}

impl App {
    pub(super) fn home_page(&mut self, ui: &mut Ui, view: &View, bottom: f32) {
        ui.spacing_mut().item_spacing.y = 12.0;
        // The big graph already shows what the small one would.
        let graph = self.config.look.drive == Drive::Graph;
        let width = ui.available_width();
        if width < WIDE {
            self.middle(ui, view, (width * 0.47).clamp(230.0, 420.0), false);
            self.gate(ui, view, GATE);
            small_numbers(ui, view);
            if !graph {
                trace::strip(ui, view, 130.0);
            }
            self.optimize(ui, view);
            self.state(ui, view);
            return;
        }
        let height = (bottom - ui.cursor().top()).max(620.0);
        let Shares { top, middle, gate, gap, foot } = shares(width, height, self.config.look.drive);
        ui.add_space(top);
        self.middle(ui, view, middle, true);
        self.gate(ui, view, gate);
        ui.add_space(gap);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 40.0;
            // Texts here grow with the window as well, only a bit slower.
            let text = (height / 900.0).sqrt().clamp(1.0, 1.4);
            let side = 250.0 * text;
            let down = Layout::top_down(Align::Min);
            let mut part = |width: f32, add: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui_with_layout(vec2(width, foot), down, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for font in ui.style_mut().text_styles.values_mut() {
                        font.size *= text;
                    }
                    add(ui);
                });
            };
            part(side, &mut |ui| self.optimize(ui, view));
            part(width - 2.0 * side - 80.0, &mut |ui| match graph {
                true => small_numbers(ui, view),
                false => trace::strip(ui, view, foot - 4.0),
            });
            part(side, &mut |ui| self.state(ui, view));
        });
    }

    /// Gauges, numbers or graphs. You pick that in Settings.
    fn middle(&self, ui: &mut Ui, view: &View, height: f32, wide: bool) {
        match self.config.look.drive {
            Drive::Gauges => gauges(ui, view, height, wide),
            Drive::Numbers => numbers(ui, view, height, wide),
            Drive::Graph => panel(ui, |ui| trace::gpu(ui, view, height - 2.0 * PAD)),
        }
    }

    /// The four modes and Off, like the gears of a car. One click and the mode is on.
    /// One of them is always lit, so you can see at once what is going on.
    fn gate(&mut self, ui: &mut Ui, view: &View, height: f32) {
        let k = height / GATE;
        let ready = view.phase == Phase::Ready;
        let all = ui.available_width();
        let (row, _) = ui.allocate_exact_size(vec2(all, height), Sense::hover());
        let width = if all < WIDE { all } else { (all * 0.68).min(1180.0 * k) };
        let rect = Rect::from_center_size(row.center(), vec2(width, height));
        let edge = round((height / 2.0) as u8);
        let inner = edge.saturating_sub(6).max(edge.min(2));
        let p = ui.painter().clone();
        p.extend(surface(rect, edge));

        let trying = self.trying(view);
        let active = trying.or(self.mode_on(view));
        let is_off = active.is_none() && view.phase == Phase::Ready && !is_odd(view);
        let list = Kind::ALL.into_iter().map(Some).chain([None]);
        let part = (width - 12.0) / (Kind::ALL.len() + 1) as f32;
        let cell = |i: f32| {
            let min = rect.min + vec2(6.0 + part * i, 6.0);
            Rect::from_min_size(min, vec2(part, height - 12.0))
        };
        // The highlight slides from gear to gear. Off is calm and does not glow.
        let id = ui.scope_id().with("gate");
        let lit = ui.ctx().animate_bool(id.with("lit"), active.is_some());
        let shown = ui.ctx().animate_bool(id.with("shown"), active.is_some() || is_off);
        let place = match is_off {
            true => Some(Kind::ALL.len()),
            false => active.and_then(|k| Kind::ALL.iter().position(|o| *o == k)),
        };
        let last: usize = ui.data(|d| d.get_temp(id)).unwrap_or(0);
        let place = place.unwrap_or(last);
        ui.data_mut(|d| d.insert_temp(id, place));
        let slide = ui.ctx().animate_value_with_time(id.with("slide"), place as f32, 0.18);
        if shown > 0.0 {
            let r = cell(slide);
            p.rect_filled(r, inner, look().raised.gamma_multiply(shown));
            for (grow, solid) in [(9.0, 0.05), (6.0, 0.08), (3.0, 0.12)] {
                let glow = accent().gamma_multiply(solid * lit);
                p.rect_filled(r.expand(grow), inner + grow as u8, glow);
            }
            p.rect_filled(r, inner, accent().gamma_multiply(lit));
        }

        for (i, kind) in list.enumerate() {
            let rect = cell(i as f32);
            let sense = if ready { Sense::click() } else { Sense::hover() };
            let r = ui.interact(rect, id.with(i), sense);
            let on = if kind.is_some() { active == kind } else { is_off };
            let title = kind.map_or("Off", Kind::name);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ready, on, title));
            let over = ui.ctx().animate_bool(r.id.with("over"), ready && r.hovered() && !on);
            if over > 0.0 {
                p.rect_filled(rect, inner, look().raised.gamma_multiply(over));
            }
            if r.has_focus() {
                p.rect_stroke(rect, inner, Stroke::new(1.5, look().strong), StrokeKind::Inside);
            }
            let (name, below) = match (on && kind.is_some(), ready) {
                (true, _) => (ON_ACCENT, ON_ACCENT.lerp_to_gamma(accent(), 0.25)),
                (_, true) => (look().strong, look().muted),
                (_, false) => (look().muted, look().muted.gamma_multiply(0.7)),
            };
            let c = rect.center();
            let cp = p.with_clip_rect(rect);
            let size = if part < 150.0 { 16.0 } else { 19.0 * k };
            let up = vec2(0.0, 9.0 * k);
            cp.text(c - up, Align2::CENTER_CENTER, title, bold(size), name);
            let whole = self.last_mode_on(view).is_none_or(|(_, whole)| whole);
            let (text, what) = match kind {
                Some(kind) => {
                    let p = self.config.profiles.get(kind);
                    let s = p.to_settings(&view.controls, &view.plans);
                    let text = match on {
                        true if trying.is_some() => "Trying".into(),
                        true if !whole => "Partly on, click it once".into(),
                        _ => facts(&s, part / k),
                    };
                    (text, words(&s, view, kind.about()))
                }
                None => (
                    "NVIDIA decides".into(),
                    "No mode. The GPU runs like without Throttle.".to_owned(),
                ),
            };
            let font = FontId::proportional(12.5 * k);
            let down = vec2(0.0, 13.0 * k);
            cp.text(c + down, Align2::CENTER_CENTER, text, font, below);

            let r = r.on_hover_text(what);
            let r = if ready { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r };
            if r.clicked() {
                match kind {
                    // One from last time gets its watchdog back.
                    Some(kind) if !(on && view.on) => self.turn_on(kind, view),
                    None if !is_off => self.turn_off(view),
                    _ => {}
                }
            }
        }
    }

    /// What is on right now, and how it feels.
    fn state(&mut self, ui: &mut Ui, view: &View) {
        let on = view.mode.filter(|_| view.on && view.phase == Phase::Ready);
        match on {
            Some(kind) if self.thanked != Some(kind) => {
                title(ui, &format!("How does {} feel?", kind.name()));
                self.feedback(ui, view, kind);
            }
            Some(kind) => {
                title(ui, &format!("{} is on", kind.name()));
                ui.label(small("The watchdog looks after it."));
            }
            None if self.mode_on(view).is_some() => {
                let whole = self.last_mode_on(view).is_some_and(|(_, whole)| whole);
                title(ui, if whole { "Still on from last time" } else { "Partly on" });
                ui.label(small(if whole {
                    "Click the mode once, then the watchdog looks after it again."
                } else {
                    "Windows forgot a part of it. Click the mode once and all of it is back."
                }));
            }
            None if view.phase == Phase::Ready && is_odd(view) => {
                title(ui, "Changed clocks");
                let odd = view.controls.not_factory(&view.now);
                ui.label(small(super::words(&odd, view)));
                ui.label(small("That is no mode of yours. Click Off to go back to factory."));
            }
            None if view.phase == Phase::Ready => {
                title(ui, "No mode is on");
                ui.label(small(
                    "The GPU runs like without Throttle. Pick a mode, the watchdog puts everything back if something goes wrong.",
                ));
            }
            None => {}
        }
        if view.calmed > 0 {
            let text = format!("{} programs save power for your game", view.calmed);
            ui.label(RichText::new(text).small().color(look().good));
        }
    }

    /// The mode that waits for your Keep.
    pub(super) fn trying(&self, view: &View) -> Option<Kind> {
        if !matches!(view.phase, Phase::Waiting { .. }) {
            return None;
        }
        self.pending.as_ref().map(|p| p.0)
    }

    /// Learns from you: one click changes the mode a bit in the right direction.
    fn feedback(&mut self, ui: &mut Ui, view: &View, kind: Kind) {
        ui.horizontal_wrapped(|ui| {
            for (text, f, tip) in [
                ("Good", None, "Leave it as it is"),
                (
                    "Too hot",
                    Some(Feedback::TooHot),
                    "Lowers the temperature or the top speed a bit",
                ),
                ("Too slow", Some(Feedback::TooSlow), "Gives it more room"),
                ("It crashed", Some(Feedback::Crashed), "Takes a step back from the overclock"),
            ] {
                if !ui.button(text).on_hover_text(tip).clicked() {
                    continue;
                }
                let Some(f) = f else {
                    self.thanked = Some(kind);
                    continue;
                };
                let cap = view.controls.cap.yes().copied();
                let profile = self.config.profiles.get_mut(kind);
                let before = profile.clone();
                profile.listen_to(f, cap.as_ref());
                if *profile == before {
                    let text =
                        format!("{} is already as far as it goes in that direction.", kind.name());
                    self.engine.say(Mood::Info, text);
                    continue;
                }
                self.save_config();
                self.turn_on(kind, view);
            }
        });
    }

    fn optimize(&mut self, ui: &mut Ui, view: &View) {
        if let Some(t) = &view.tuning {
            title(ui, t.stage);
            let top = t.cap_mhz.map(|v| format!(", at most {v} MHz")).unwrap_or_default();
            ui.label(small(format!(
                "Core +{} MHz, memory +{} MHz{top}. Do not play or work on something important now.",
                t.core_mhz, t.mem_mhz
            )));
            ui.add(ProgressBar::new(t.done).desired_height(6.0).fill(accent()));
            if ui.button("Stop").clicked() {
                self.engine.send(Cmd::StopOptimize);
            }
            return;
        }
        let driver = view.info.as_ref().map(|i| i.driver.as_str()).unwrap_or_default();
        let tuned = self
            .config
            .tuned
            .clone()
            .filter(|t| view.info.as_ref().is_some_and(|i| i.uuid == t.gpu));
        title(ui, "Auto optimize");
        match &tuned {
            None => {
                ui.label(small("Finds out how fast your own GPU can safely go, then puts it into Gaming and Quiet. Takes about 9 minutes. Close games first and plug in the charger."));
            }
            Some(t) if t.best.core_mhz == 0 && t.best.mem_mhz == 0 => {
                ui.label(small(
                    "Your GPU has no safe room to go faster. Factory clocks are the best for it.",
                ));
            }
            Some(t) if !t.best.is_believable() => {
                let text = "The last result can not be true. Something slowed the GPU down while Throttle measured, like a build or another program. Run it again and leave the PC alone for 9 minutes.";
                ui.label(RichText::new(text).small().color(look().hot));
            }
            Some(t) => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 22.0;
                    for (what, v) in [("core", t.best.core_gain), ("memory", t.best.mem_gain)] {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let color = if v < 0.0 { look().hot } else { look().strong };
                            let text = RichText::new(format!("{v:+.1} %"));
                            ui.label(text.font(bold(23.0)).color(color));
                            ui.label(small(what));
                        })
                        .response
                        .on_hover_text("From our own test. Games gain less than that.");
                    }
                });
                if let Some(cap) = t.best.cap_mhz {
                    ui.label(small(format!(
                        "When hot, {:+.1} % more with at most {cap} MHz.",
                        t.best.cap_gain
                    )));
                }
                let ready = view.phase == Phase::Ready && !view.on;
                if ready && !self.is_tested(Kind::Gaming, view) {
                    ui.label(small("Saved in Gaming and Quiet. Click Gaming to turn it on."));
                }
                let warn = if t.best.is_slower() {
                    "One part came out slower than factory speed. Run it again.".into()
                } else if t.driver != driver {
                    format!("You had driver {} back then. Run it again to be safe.", t.driver)
                } else {
                    String::new()
                };
                if !warn.is_empty() {
                    ui.label(RichText::new(warn).small().color(look().hot));
                }
            }
        }
        let c = &view.controls;
        let can = view.phase == Phase::Ready && (c.core.yes().is_some() || c.mem.yes().is_some());
        let b = match tuned.is_some() {
            false => main_button("Start"),
            true => Button::new(RichText::new("Run again").font(bold(14.0)).color(accent()))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.5, accent()))
                .corner_radius(round(17))
                .min_size(vec2(104.0, 34.0)),
        };
        // In a row of its own, or the text would stick to the left side of the button.
        let b = ui.horizontal(|ui| ui.add_enabled(can, b)).inner;
        if b.on_disabled_hover_text("Your driver has to allow clock changes for this").clicked() {
            // The first page says what can happen, so the first time you read that.
            match c.volt.yes().is_some() && !self.config.lab {
                true => self.open_page(super::Tab::Fix),
                false => self.engine.send(Cmd::Optimize { volt: c.volt.yes().is_some() }),
            }
        }
    }
}

/// One short line under a gear. Only what this mode really changes.
fn facts(s: &Settings, width: f32) -> String {
    let mut parts = vec![];
    let long = width >= 165.0;
    let mut offset = |name: &str, v: Option<i32>| {
        if let Some(v) = v.filter(|v| *v != 0) {
            parts.push(if long { format!("{name} {}", signed(v)) } else { signed(v) });
        }
    };
    offset("Core", s.core_mhz);
    offset("Memory", s.mem_mhz);
    match s.cap {
        Some(Cap::Mhz(v)) => parts.push(format!("{v} MHz")),
        Some(Cap::Heat(t)) => parts.push(format!("Holds {t} °C")),
        _ => {}
    }
    if parts.is_empty() {
        "Factory clocks".into()
    } else {
        parts.join(if long { ", " } else { "  " })
    }
}

/// Everything a mode sets, for the hint.
fn words(s: &Settings, view: &View, first: &str) -> String {
    format!("{first}\n{}", super::words(s, view))
}

/// The same values as big numbers, each with a bar.
fn numbers(ui: &mut Ui, view: &View, height: f32, wide: bool) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let s = &view.stats;
    let shown = |v: Option<u32>| v.map_or("n/a".into(), |v| v.to_string());
    let gb = |b: u64| b as f32 / (1u64 << 30) as f32;
    let part = |v: Option<u32>, max: u32| v.map(|v| v as f32 / max.max(1) as f32);
    let peak = |f: fn(&crate::gpu::Stats) -> Option<u32>| {
        view.history.iter().filter_map(|h| f(&h.stats)).max().unwrap_or(1)
    };
    let watts = s.power_mw.map(|v| (v + 500) / 1000);
    let top = view.controls.cap.yes().map_or(peak(|s| s.core_mhz), |r| r.max);
    let last = match &view.frames {
        Some(f) => ("Frames", format!("{:.0}", f.fps), "fps".to_owned(), None),
        None => {
            let load = view.cpu.load_pct;
            let text = load.map_or("n/a".into(), |v| format!("{v:.0}"));
            ("Processor", text, "%".to_owned(), load.map(|v| v / 100.0))
        }
    };
    let vram = s.vram_used.zip(s.vram_total);
    let list = [
        ("Core clock", shown(s.core_mhz), "MHz".into(), part(s.core_mhz, top)),
        ("Temperature", shown(s.temp_c), "°C".into(), part(s.temp_c, 100)),
        ("Power", shown(watts), "W".into(), part(s.power_mw, peak(|s| s.power_mw))),
        ("GPU load", shown(s.load_pct), "%".into(), part(s.load_pct, 100)),
        (
            "VRAM",
            vram.map_or("n/a".into(), |v| format!("{:.1}", gb(v.0))),
            vram.map_or(String::new(), |v| format!("of {:.0} GB", gb(v.1))),
            vram.map(|v| v.0 as f32 / v.1.max(1) as f32),
        ),
        last,
    ];
    let columns = if wide { 3 } else { 2 };
    let rows = list.len().div_ceil(columns);
    let cell = vec2(
        (area.width() - GAP * (columns - 1) as f32) / columns as f32,
        (height - GAP * (rows - 1) as f32) / rows as f32,
    );
    let p = ui.painter().clone();
    for (i, (name, value, unit, share)) in list.into_iter().enumerate() {
        let step = vec2((i % columns) as f32, (i / columns) as f32) * (cell + vec2(GAP, GAP));
        let r = Rect::from_min_size(area.min + step, cell);
        p.extend(surface(r, round(16)));
        let inner = r.shrink(PAD);
        let font = FontId::proportional(14.0);
        p.text(inner.left_top(), Align2::LEFT_TOP, name, font.clone(), look().muted);
        let size = (cell.y * 0.42).clamp(20.0, 84.0);
        let hot = name == "Temperature" && s.temp_c.is_some_and(|t| t >= 85);
        let color = if hot { look().hot } else { look().strong };
        let at = pos2(inner.left(), r.center().y + 4.0);
        let n = p.text(at, Align2::LEFT_CENTER, value, bold(size), color);
        let spot = pos2(n.right() + 8.0, n.bottom() - size * 0.2);
        p.text(spot, Align2::LEFT_BOTTOM, unit, font, look().muted);
        if let Some(share) = share {
            let bar = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 5.0), inner.max);
            p.rect_filled(bar, round(3), look().raised);
            let lit = bar.with_max_x(bar.left() + bar.width() * share.clamp(0.0, 1.0));
            p.rect_filled(lit, round(3), if hot { look().hot } else { accent() });
        }
    }
}

/// Three gauges like in a car, with the smaller numbers next to them.
fn gauges(ui: &mut Ui, view: &View, height: f32, wide: bool) {
    let (area, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(area.expand(8.0));
    let side = if wide { SIDE } else { 0.0 };
    let radius = (height / 2.0 - 6.0).min((area.width() - 2.0 * side) / 4.35);
    let u = radius / 256.0;
    // Texts next to the gauges grow with them.
    let k = u.clamp(1.0, 1.8);
    let small_radius = radius * 0.69;
    let c = area.center();
    let s = &view.stats;
    let n = |v: Option<u32>| v.map_or(0.0, |v| v as f32);

    let glide = |name: &str, v: f32| glide(ui, r.id.with(name), v);
    let shown = |v: Option<u32>| v.map_or("n/a".into(), |v| v.to_string());

    let highest = |f: fn(&crate::gpu::Stats) -> Option<u32>| {
        view.history.iter().filter_map(|s| f(&s.stats)).max().unwrap_or(0) as f32
    };
    let whole = |v: f32| format!("{v:.0}");
    let watts = highest(|s| s.power_mw).max(view.now.power_mw.unwrap_or(0) as f32) / 1000.0;
    let max = scale(watts, 100.0, 50.0);
    let temp = Dial {
        center: c - vec2(radius * 1.4, 0.0),
        radius: small_radius,
        value: glide("temp", n(s.temp_c)),
        max: 100.0,
        step: 20.0,
        label: &whole,
        red_from: Some(85.0),
        color: accent(),
    };
    let power = Dial {
        center: c + vec2(radius * 1.4, 0.0),
        value: glide("power", n(s.power_mw) / 1000.0),
        max,
        step: max / 5.0,
        red_from: None,
        ..temp
    };
    let top = view.controls.cap.yes().map_or(0, |r| r.max) as f32;
    let core = Dial {
        center: c,
        radius,
        value: glide("core", n(s.core_mhz)),
        // The driver allows more than any real card reaches, so look at what we saw as well.
        max: scale(highest(|s| s.core_mhz).max(top - 250.0), 3000.0, 500.0),
        step: 500.0,
        label: &|v| format!("{:.1}", v / 1000.0),
        red_from: None,
        color: accent(),
    };
    temp.draw(&p);
    temp.number(&p, 92.0, &shown(s.temp_c), "°C");
    power.draw(&p);
    power.number(&p, 92.0, &shown(s.power_mw.map(|v| (v + 500) / 1000)), "watts");
    core.draw(&p);
    core.number(&p, 104.0, &shown(s.core_mhz), "MHz core clock");
    let font = FontId::proportional((22.0 * u).round().clamp(11.5, 17.0 * k));
    for (d, name) in [(&temp, "Temperature"), (&power, "Power")] {
        let at = d.center + vec2(0.0, small_radius * 0.72);
        p.text(at, Align2::CENTER_CENTER, name, font.clone(), look().muted);
    }

    // Two more numbers inside the big one. Frames matter more than the memory clock.
    let second = match &view.frames {
        Some(f) => (format!("{:.0}", f.fps), "Frames"),
        None => (shown(s.mem_mhz), "Memory"),
    };
    let load = (s.load_pct.map_or("n/a".into(), |v| format!("{v} %")), "Load");
    let y = c.y + radius * 0.46;
    let size = (27.0 * u).round().max(13.0);
    for (x, (value, name)) in [(-0.25, load), (0.25, second)] {
        let at = pos2(c.x + radius * x, y);
        p.text(at, Align2::CENTER_CENTER, value, bold(size), look().strong);
        let below = at + vec2(0.0, size * 0.55 + 7.0 * k);
        p.text(below, Align2::CENTER_CENTER, name, font.clone(), look().muted);
    }
    let line = [pos2(c.x, y - size * 0.5), pos2(c.x, y + size * 0.9)];
    p.line_segment(line, Stroke::new(1.0, look().rule));
    if let Some(b) = s.brake {
        let (color, text) = match bottleneck(view) {
            Some((color, _)) if color == look().hot => (color, "Processor is the limit"),
            _ => (trace::brake_text(b).0, trace::brake_text(b).1),
        };
        // The number says at once if that is normal.
        let text = match s.limit_mw {
            Some((mw, _)) if b == Brake::Power && text.starts_with("Held") => {
                format!("Held back at {} W", mw / 1000)
            }
            _ => text.to_owned(),
        };
        let font = bold((19.0 * u).round().clamp(12.0, 17.0 * k));
        p.text(c + vec2(0.0, radius * 0.74), Align2::CENTER_CENTER, text, font, color);
    }

    let gb = |b: u64| b as f32 / (1u64 << 30) as f32;
    let vram = s.vram_used.zip(s.vram_total);
    let ram = (view.cpu.ram_used, view.cpu.ram_total.max(1));
    if wide {
        // Close to the gauges, not at the edge of the screen.
        let bar = SIDE_BAR * k;
        let reach = radius * 2.1 + 40.0 * k + bar;
        let row = |x: f32, y: f32| pos2(x, c.y + (y - 112.0) * k);
        let left = (c.x - reach).max(area.left() + 4.0);
        let right = (c.x + reach).min(area.right() - 4.0) - bar;
        let chip = |x: f32, name: &str| {
            let mut size = 16.0 * k;
            let fit = |size: f32| p.layout_no_wrap(name.into(), bold(size), look().strong);
            let wide = fit(size).size().x;
            size *= (bar * 1.05 / wide.max(1.0)).clamp(0.7, 1.0);
            p.galley(row(x, 0.0), fit(size), look().strong);
        };

        chip(left, view.info.as_ref().map_or("No NVIDIA GPU", |i| short_name(&i.name)));
        if let Some((used, all)) = vram {
            let of = format!("of {:.0} GB", gb(all));
            let share = Some(used as f32 / all as f32);
            readout(&p, row(left, 34.0), k, "VRAM", &format!("{:.1}", gb(used)), &of, share);
        }
        let of = format!("of {:.0} GB", gb(ram.1));
        let share = Some(ram.0 as f32 / ram.1 as f32);
        readout(&p, row(left, 118.0), k, "RAM", &format!("{:.1}", gb(ram.0)), &of, share);

        let cpu = &view.cpu;
        chip(right, &chip_name(&cpu.name));
        let load = cpu.load_pct.map_or("n/a".into(), |v| format!("{v:.0}"));
        readout(&p, row(right, 34.0), k, "Processor", &load, "% load", None);
        threads(&p, row(right, 86.0), k, &cpu.threads);
        let clock = cpu.mhz.map_or("n/a".into(), |v| format!("{:.1}", v as f32 / 1000.0));
        readout(&p, row(right, 142.0), k, "Processor clock", &clock, "GHz", None);
        if let Some(name) = &cpu.graphics {
            let font = FontId::proportional(13.0 * k);
            p.text(row(right, 204.0), Align2::LEFT_TOP, chip_name(name), font, look().muted);
        }
        let spot = Rect::from_min_size(row(right, 0.0), vec2(bar, 222.0 * k));
        let mut tip = format!("{}\nOne bar per thread.", short_cpu(&cpu.name));
        if let Some(name) = &cpu.graphics {
            tip += &format!(
                "\n{} is the small graphics chip in the processor. It shows the desktop and saves power. Throttle leaves it alone.",
                short_cpu(name)
            );
        }
        ui.interact(spot, r.id.with("cpu"), Sense::hover()).on_hover_text(tip);
    }
    r.widget_info(|| {
        let text = format!(
            "Core clock {} MHz, temperature {} degrees, load {} percent",
            shown(s.core_mhz),
            shown(s.temp_c),
            shown(s.load_pct)
        );
        egui::WidgetInfo::labeled(egui::Role::Label, true, text)
    });
}

/// The numbers from the sides, for a window that has no room for sides.
fn small_numbers(ui: &mut Ui, view: &View) {
    let gb = |b: u64| format!("{:.1} GB", b as f32 / (1u64 << 30) as f32);
    let cpu = &view.cpu;
    let list = [
        ("VRAM", view.stats.vram_used.map(gb)),
        ("RAM", Some(gb(cpu.ram_used))),
        ("Processor", cpu.load_pct.map(|v| format!("{v:.0} %"))),
        ("Processor clock", cpu.mhz.map(|v| format!("{:.1} GHz", v as f32 / 1000.0))),
    ];
    ui.columns(list.len(), |cols| {
        for (ui, (name, value)) in cols.iter_mut().zip(list) {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let value = value.unwrap_or("n/a".into());
                ui.label(RichText::new(value).font(bold(17.0)).color(look().strong));
                ui.label(small(name));
            });
        }
    });
}

const SIDE_BAR: f32 = 160.0;

/// Needles glide to the new value while you look. In the background that would be a waste.
/// The one from egui redraws as fast as the screen can. For a GPU tool that is too much.
fn glide(ui: &Ui, id: egui::Id, target: f32) -> f32 {
    const TIME: f64 = 0.3;
    let (now, looking) = ui.input(|i| (i.time, i.focused));
    let (from, to, start) = ui.data(|d| d.get_temp(id)).unwrap_or((target, target, now));
    let at = |from: f32, to: f32, start: f64| {
        let part = ((now - start) / TIME).clamp(0.0, 1.0) as f32;
        egui::lerp(from..=to, 1.0 - (1.0 - part) * (1.0 - part))
    };
    let value = at(from, to, start);
    let (from, start) = if to == target { (from, start) } else { (value, now) };
    ui.data_mut(|d| d.insert_temp(id, (from, target, start)));
    if !looking || from == target || now - start >= TIME {
        return target;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    at(from, target, start)
}

/// A name, a number, and a bar if the number is a part of something. `k` makes all of it bigger.
fn readout(p: &Painter, at: Pos2, k: f32, name: &str, value: &str, unit: &str, share: Option<f32>) {
    let font = FontId::proportional(13.5 * k);
    p.text(at, Align2::LEFT_TOP, name, font.clone(), look().muted);
    let number = at + vec2(0.0, 14.0 * k);
    let r = p.text(number, Align2::LEFT_TOP, value, bold(29.0 * k), look().strong);
    let spot = pos2(r.right() + 6.0 * k, r.bottom() - 7.0 * k);
    p.text(spot, Align2::LEFT_BOTTOM, unit, font, look().muted);
    if let Some(share) = share {
        let bar = Rect::from_min_size(at + vec2(0.0, 56.0 * k), vec2(SIDE_BAR, 5.0) * k);
        p.rect_filled(bar, 3, look().raised);
        let lit = bar.with_max_x(bar.left() + bar.width() * share.clamp(0.0, 1.0));
        p.rect_filled(lit, 3, if share > 0.9 { look().hot } else { accent() });
    }
}

fn threads(p: &Painter, at: Pos2, k: f32, list: &[f32]) {
    let n = list.len().max(1) as f32;
    let gap = if n > 20.0 { 1.0 } else { 2.0 };
    let width = ((SIDE_BAR * k - gap * (n - 1.0)) / n).max(1.0);
    for (i, load) in list.iter().enumerate() {
        let min = at + vec2(i as f32 * (width + gap), 0.0);
        let bar = Rect::from_min_size(min, vec2(width, 44.0 * k));
        p.rect_filled(bar, 2, look().raised);
        let top = bar.bottom() - bar.height() * (load / 100.0).clamp(0.04, 1.0);
        p.rect_filled(bar.with_min_y(top), 2, if *load > 90.0 { look().hot } else { look().muted });
    }
}

/// The processor. Only for looking at.
pub(super) fn processor(ui: &mut Ui, view: &View, height: f32) {
    let c = &view.cpu;
    panel(ui, |ui| {
        let r = ui.horizontal(|ui| {
            title(ui, "Processor");
            ui.add(egui::Label::new(small(short_cpu(&c.name))).truncate());
        });
        let mut tip = "One bar per thread. Throttle only shows the processor, it never changes it."
            .to_owned();
        if cfg!(windows) {
            tip += "\nWindows has no official way to read its temperature, so it is not shown.";
        }
        r.response.on_hover_text(&tip);

        let (area, r) = ui.allocate_exact_size(
            vec2(ui.available_width(), (height * 0.18).clamp(70.0, 170.0)),
            Sense::hover(),
        );
        r.on_hover_text(tip);
        let p = ui.painter();
        let n = c.threads.len().max(1) as f32;
        let gap = if n > 20.0 { 2.0 } else { 3.0 };
        let width = ((area.width() - gap * (n - 1.0)) / n).max(1.0);
        for (i, load) in c.threads.iter().enumerate() {
            let x = area.left() + i as f32 * (width + gap);
            let bar = Rect::from_min_max(pos2(x, area.top()), pos2(x + width, area.bottom()));
            p.rect_filled(bar, 2, look().raised);
            let top = area.bottom() - area.height() * (load / 100.0).clamp(0.03, 1.0);
            let color = if *load > 90.0 { look().hot } else { look().muted };
            p.rect_filled(bar.with_min_y(top), 2, color);
        }
        if let Some(t) = c.temp_c {
            ui.label(small(format!("Temperature {t} °C")));
        }
        let used = 2.0 * PAD + ui.min_rect().height() + GAP;
        trace::cpu(ui, view, height - used);
    });
}

/// "12th Gen Intel(R) Core(TM) i7 12700H" without the noise.
fn short_cpu(name: &str) -> String {
    let mut s = name.replace("(R)", "").replace("(TM)", "").replace("CPU", "");
    if let Some(at) = s.find(" @ ") {
        s.truncate(at);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only the part you would say out loud, like "Core i7 12700H" or "Ryzen 7 7840HS".
pub(super) fn chip_name(name: &str) -> String {
    let short = short_cpu(name);
    let short = short.split(" with ").flat_map(|s| s.split(" w/ ")).next().unwrap_or_default();
    let number = |w: &str| w.starts_with(|c: char| c.is_ascii_digit()) && w.ends_with("th");
    let noise = |w: &&str| {
        ["Intel", "AMD", "Processor", "Gen"].contains(w) || w.ends_with("-Core") || number(w)
    };
    // "Intel graphics" without its maker would say nothing.
    let words: Vec<_> = short.split_whitespace().collect();
    let left: Vec<_> = words.iter().copied().filter(|w| !noise(w)).collect();
    if left.iter().any(|w| w.contains(|c: char| c.is_ascii_digit())) { left } else { words }
        .join(" ")
}

/// A one line hint about what slows the PC down, for people who wonder.
pub fn bottleneck(view: &View) -> Option<(Color32, &'static str)> {
    let gpu = view.stats.load_pct?;
    let busiest = view.cpu.threads.iter().copied().fold(0.0, f32::max);
    if gpu >= 95 {
        Some((look().good, "The GPU is the limit right now. That is how games should be."))
    } else if busiest > 95.0 && (30..85).contains(&gpu) {
        Some((
            look().hot,
            "The processor is the limit right now. A faster GPU setting will not help.",
        ))
    } else {
        None
    }
}

/// Little reminder of what the system calls its rights.
pub fn permission_text() -> &'static str {
    if cfg!(windows) {
        "Windows will ask for permission."
    } else {
        "You will be asked for your password."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_have_short_names() {
        assert_eq!(chip_name("13th Gen Intel(R) Core(TM) i5-13500HX"), "Core i5-13500HX");
        assert_eq!(chip_name("AMD Ryzen 7 7840HS w/ Radeon 780M Graphics"), "Ryzen 7 7840HS");
        assert_eq!(chip_name("AMD Ryzen 9 5950X 16-Core Processor"), "Ryzen 9 5950X");
        assert_eq!(chip_name("Intel(R) UHD Graphics"), "Intel UHD Graphics");
        assert_eq!(chip_name("AMD Radeon(TM) Graphics"), "AMD Radeon Graphics");
    }

    #[test]
    fn the_page_always_fits() {
        for height in [620.0, 700.0, 850.0, 1100.0, 1600.0, 2400.0] {
            for width in [1040.0, 1450.0, 2000.0, 3200.0, 5000.0] {
                for drive in [Drive::Gauges, Drive::Numbers, Drive::Graph] {
                    let Shares { top, middle, gate, gap, foot } = shares(width, height, drive);
                    let free = height - 24.0 - top - middle - gate - gap - foot;
                    assert!((-0.1..height * 0.11).contains(&free), "{width} x {height}: {free}");
                    assert!(foot >= 189.9 && middle > 0.0, "{width} x {height}: {middle} {foot}");
                    assert!(drive == Drive::Graph || middle < height * 0.6, "never massive");
                }
            }
        }
    }

    #[test]
    fn processor_names_get_shorter() {
        assert_eq!(
            short_cpu("12th Gen Intel(R) Core(TM) i7-12700H"),
            "12th Gen Intel Core i7-12700H"
        );
        assert_eq!(short_cpu("Intel(R) Xeon(R) CPU @ 2.20GHz"), "Intel Xeon");
    }
}
