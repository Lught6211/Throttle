//! The icon next to the clock: what its menu shows, and what a click does.
//! With the icon, the X only hides the window. So fans, modes and the watchdog go on.

use super::theme::{accent, solid};
use super::{App, is_odd};
use crate::engine::{Cmd, Mood, Phase, View};
use crate::fans::{Can, FanPlan};
use crate::profiles::Kind;
use crate::shared::{Click, EXIT, Item, Level, MenuColors, OPEN_WINDOW};
use eframe::egui::{self, ViewportCommand};
use std::time::{Duration, Instant};

const MODE: u32 = 10;
const MODE_OFF: u32 = 19;
const FANS: u32 = 20;
const POWER: u32 = 30;
const FRAMES: u32 = 40;
const DEFAULTS: u32 = 41;
const UPDATE: u32 = 42;

const POWERS: [(Option<Level>, &str); 4] = [
    (None, "Leave it"),
    (Some(Level::Saver), "Saver"),
    (Some(Level::Balanced), "Balanced"),
    (Some(Level::Highest), "Highest"),
];

fn entry(id: u32, text: impl Into<String>, on: bool, enabled: bool) -> Item {
    Item::Entry { id, text: text.into(), on, enabled }
}

impl App {
    fn fan_choices(&self) -> [(FanPlan, &'static str); 3] {
        [
            (FanPlan::Auto, "Automatic"),
            (FanPlan::Curve(self.config.curve), "My curve"),
            (FanPlan::Full, "Full speed"),
        ]
    }

    fn tray_menu(&self, view: &View) -> Vec<Item> {
        let ready = view.phase == Phase::Ready;
        let on = self.mode_on(view);
        let is_off = on.is_none() && !is_odd(view);
        let mut all = vec![entry(1, tip(view, on), false, false), Item::Line];
        all.push(entry(OPEN_WINDOW, "Open Throttle", false, true));
        if let Some(n) = self.updater.state().new_one() {
            all.push(entry(UPDATE, format!("Update to {}", n.version), false, true));
        }
        all.push(Item::Line);
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            all.push(entry(MODE + i as u32, k.name(), on == Some(k), ready));
        }
        all.push(entry(MODE_OFF, "Off", is_off, ready && !is_off));
        all.push(Item::Line);
        let can = view.fans.as_ref().map(|f| &f.can);
        let fans = self.fan_choices().into_iter().enumerate().map(|(i, (plan, name))| {
            let is = std::mem::discriminant(&plan) == std::mem::discriminant(&self.config.fans);
            let works = match can {
                Some(Can::No(_)) => false,
                Some(Can::FullOnly) => !matches!(plan, FanPlan::Curve(_)),
                _ => true,
            };
            entry(FANS + i as u32, name, is, works)
        });
        all.push(Item::Sub { text: "Fans".into(), items: fans.collect() });
        let now = if view.on_battery { self.config.power.1 } else { self.config.power.0 };
        let power = POWERS.into_iter().enumerate();
        let power = power.map(|(i, (l, name))| entry(POWER + i as u32, name, l == now, true));
        let text = if view.on_battery { "Power on battery" } else { "Power with the charger" };
        all.push(Item::Sub { text: text.into(), items: power.collect() });
        all.push(entry(FRAMES, "Count frames", self.config.count_frames, true));
        all.push(entry(DEFAULTS, "Restore defaults", false, view.controls.any() && ready));
        all.push(Item::Line);
        all.push(entry(EXIT, "Exit", false, true));
        all
    }

    /// Runs all the time, also while the window is hidden.
    pub(super) fn follow_tray(&mut self, ctx: &egui::Context, view: &View) {
        let Some(tray) = &self.tray else { return };
        for Click::Pick(id) in tray.clicks() {
            self.tray_click(ctx, view, id);
        }
        // Once per second is enough for a menu.
        if self.tray_at.elapsed() > Duration::from_secs(1) {
            self.tray_at = Instant::now();
            let menu = self.tray_menu(view);
            if let Some(tray) = &self.tray {
                tray.set(tip(view, self.mode_on(view)), menu, menu_colors());
            }
        }
    }

    fn tray_click(&mut self, ctx: &egui::Context, view: &View, id: u32) {
        match id {
            OPEN_WINDOW => self.show_window(ctx),
            UPDATE => {
                self.show_window(ctx);
                self.show_update = true;
            }
            EXIT => {
                self.leaving = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            MODE_OFF => self.turn_off(view),
            FRAMES => {
                self.config.count_frames = !self.config.count_frames;
                self.engine.send(Cmd::CountFrames(self.config.count_frames));
                if self.config.count_frames && view.watchdog_pid.is_none() {
                    self.engine.send(Cmd::GetReady);
                }
            }
            DEFAULTS => self.engine.send(Cmd::Defaults),
            _ if (FANS..FANS + 3).contains(&id) => {
                self.config.fans = self.fan_choices()[(id - FANS) as usize].0;
                if view.watchdog_pid.is_none() {
                    self.engine.send(Cmd::GetReady);
                }
            }
            _ if (POWER..POWER + 4).contains(&id) => {
                let level = POWERS[(id - POWER) as usize].0;
                match view.on_battery {
                    true => self.config.power.1 = level,
                    false => self.config.power.0 = level,
                }
            }
            _ => {
                let kind = id.checked_sub(MODE).and_then(|i| Kind::ALL.get(i as usize));
                if let Some(kind) = kind.copied().filter(|_| view.phase == Phase::Ready) {
                    // A new mode needs your Keep, and for that you have to see the window.
                    if !self.is_tested(kind, view) {
                        self.show_window(ctx);
                    }
                    self.turn_on(kind, view);
                }
            }
        }
        self.save_config();
    }

    /// Brings a window that started far away to the middle of the main screen. Only once.
    pub(super) fn find_place(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.aside) {
            let (screen, size) =
                ctx.input(|i| (i.viewport().monitor_size, i.viewport_rect().size()));
            let middle = screen.map_or(egui::vec2(120.0, 80.0), |s| (s - size) / 2.0);
            let place = middle.max(egui::vec2(20.0, 20.0)).to_pos2();
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(place));
        }
    }

    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        self.in_tray = false;
        self.find_place(ctx);
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    pub(super) fn hide_window(&mut self, ctx: &egui::Context) {
        self.in_tray = true;
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
    }

    /// The X was clicked. Hides the window if there is an icon to bring it back.
    pub(super) fn follow_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            self.old_close = false;
            return;
        }
        let stay = self.config.stay_in_tray && self.tray.is_some();
        if !stay || self.leaving || self.uninstall.is_some() {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        // A hidden window keeps getting the same click until it is shown again.
        if self.in_tray || self.old_close {
            return;
        }
        self.old_close = true;
        self.hide_window(ctx);
        if !self.config.knows_tray {
            self.config.knows_tray = true;
            self.save_config();
            if let Some(t) = &self.tray {
                t.say("Throttle keeps running here. Right click the icon for the menu or to exit.");
            }
        }
    }

    /// Turns the mode off, also one that is still on from last time.
    /// After this the GPU runs like without Throttle.
    pub(super) fn turn_off(&mut self, view: &View) {
        if view.on {
            self.engine.send(Cmd::TurnOff);
        } else if view.leftover.is_some() {
            self.engine.send(Cmd::PutBackLeftover);
        } else if is_odd(view) {
            // Nobody knows the values from before, so factory it is.
            self.engine.send(Cmd::Defaults);
        } else {
            self.engine.say(Mood::Info, "No mode is on.");
        }
    }
}

fn menu_colors() -> MenuColors {
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    let p = solid();
    MenuColors {
        back: rgb(p.panel),
        raised: rgb(p.raised),
        rule: rgb(p.rule),
        text: rgb(p.text),
        strong: rgb(p.strong),
        muted: rgb(p.muted),
        accent: rgb(accent()),
        light: p.light,
    }
}

/// One line for the icon and the top of the menu.
fn tip(view: &View, on: Option<Kind>) -> String {
    let name = view.info.as_ref().map_or("Throttle", |i| super::short_name(&i.name));
    let mut text = name.to_owned();
    // While nothing is on we let the GPU sleep, so there are no new numbers.
    let fresh = view.history.last().is_some_and(|s| s.at.elapsed() < Duration::from_secs(12));
    if let Some(t) = view.stats.temp_c.filter(|_| fresh) {
        text += &format!("  {t} °C");
    }
    if let Some(f) = &view.frames {
        text += &format!("  {:.0} fps", f.fps);
    } else if let Some(l) = view.stats.load_pct.filter(|_| fresh) {
        text += &format!("  {l} %");
    }
    match on {
        Some(k) => format!("{text}  {}", k.name()),
        None => text,
    }
}
