//! Colors, fonts and a few small building blocks.
//! The accent color belongs to the mode that is on, so you see it from across the room.

use crate::look::{Corners, Design, Look, Theme, Tint};
use crate::profiles::Kind;
use eframe::egui::{
    self, Align, Button, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout,
    Margin, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle,
    Ui, epaint::RectShape, pos2, vec2,
};
use std::cell::Cell;
use std::sync::{Arc, LazyLock};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// All colors that change with the theme.
pub struct Palette {
    pub back: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub rule: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub muted: Color32,
    pub good: Color32,
    pub warm: Color32,
    pub hot: Color32,
    pub bad: Color32,
    pub light: bool,
}

const fn dark(c: [u32; 7]) -> Palette {
    Palette {
        back: rgb(c[0]),
        panel: rgb(c[1]),
        raised: rgb(c[2]),
        rule: rgb(c[3]),
        text: rgb(c[4]),
        strong: rgb(c[5]),
        muted: rgb(c[6]),
        good: rgb(0x5FBF8A),
        warm: rgb(0xE0B95E),
        hot: rgb(0xF0A04B),
        bad: rgb(0xE5606A),
        light: false,
    }
}

// The signal colors are darker here, or nobody could read them on white.
const fn light(c: [u32; 7]) -> Palette {
    Palette {
        good: rgb(0x1F8A52),
        warm: rgb(0x9A7000),
        hot: rgb(0xB65C00),
        bad: rgb(0xC22F3C),
        light: true,
        ..dark(c)
    }
}

static COCKPIT: Palette =
    dark([0x090B0F, 0x12151C, 0x1B1F28, 0x2A303B, 0xBBC2CD, 0xF1F3F6, 0x8790A0]);
static BLACK: Palette =
    dark([0x000000, 0x08090B, 0x15171B, 0x24272D, 0xB4B8BF, 0xFFFFFF, 0x828790]);
static MIDNIGHT: Palette =
    dark([0x0A1022, 0x111A30, 0x1A2643, 0x2B3A5E, 0xB6C3DD, 0xF0F5FF, 0x8193B8]);
static GRAPHITE: Palette =
    dark([0x1B1B1D, 0x252528, 0x313135, 0x424247, 0xCACACE, 0xFFFFFF, 0x9C9CA3]);
static NEON: Palette = dark([0x0C0716, 0x160E29, 0x241840, 0x3D2B69, 0xCFC0EE, 0xFFFFFF, 0x9A86C8]);
static EMBER: Palette =
    dark([0x140C0A, 0x1F1412, 0x2E1E1A, 0x4A312A, 0xD8C4BC, 0xFFF6F1, 0xA58A80]);
static FOREST: Palette =
    dark([0x0A110D, 0x111B15, 0x1A2921, 0x2C4236, 0xB9CCC0, 0xF1F8F3, 0x819A8B]);
static OCEAN: Palette =
    dark([0x06131A, 0x0C1E28, 0x142D3A, 0x234657, 0xB3CBD6, 0xEEF8FC, 0x7A9BAA]);
static LIGHT: Palette =
    light([0xECEFF3, 0xFFFFFF, 0xE3E7ED, 0xCBD2DB, 0x3B4452, 0x0F141B, 0x64707F]);
static SAND: Palette =
    light([0xEFEAE1, 0xFBF8F2, 0xE6DFD2, 0xD2C8B6, 0x4A4335, 0x1D1810, 0x756B58]);

pub fn palette(t: Theme) -> &'static Palette {
    match t {
        Theme::Cockpit => &COCKPIT,
        Theme::Black => &BLACK,
        Theme::Midnight => &MIDNIGHT,
        Theme::Graphite => &GRAPHITE,
        Theme::Neon => &NEON,
        Theme::Ember => &EMBER,
        Theme::Forest => &FOREST,
        Theme::Ocean => &OCEAN,
        Theme::Light => &LIGHT,
        Theme::Sand => &SAND,
    }
}

/// The same themes, but you can look through the surfaces.
static GLASS: LazyLock<[Palette; Theme::ALL.len()]> = LazyLock::new(|| {
    Theme::ALL.map(|t| {
        let p = palette(t);
        let haze = |solid: f32| match p.light {
            true => Color32::WHITE.gamma_multiply(solid * 4.5),
            false => Color32::WHITE.gamma_multiply(solid),
        };
        Palette {
            panel: haze(0.055),
            raised: if p.light { Color32::from_black_alpha(18) } else { haze(0.09) },
            rule: if p.light { Color32::from_black_alpha(34) } else { haze(0.17) },
            ..*p
        }
    })
});

/// The colors of the theme that is on.
pub fn look() -> &'static Palette {
    let l = LOOK.get();
    match l.design {
        Design::Glass => &GLASS[Theme::ALL.iter().position(|t| *t == l.theme).unwrap_or_default()],
        _ => palette(l.theme),
    }
}

/// The same without looking through. For windows on top of other things.
pub fn solid() -> &'static Palette {
    palette(LOOK.get().theme)
}

pub fn design() -> Design {
    LOOK.get().design
}

/// A surface that holds things. Every design paints it in its own way.
pub fn surface(rect: Rect, corner: u8) -> Vec<Shape> {
    let k = look();
    let shape = |r: Rect, corner: u8, fill: Color32, line: Stroke| -> Shape {
        RectShape::new(r, corner, fill, line, StrokeKind::Inside).into()
    };
    let rule = Stroke::new(1.0, k.rule);
    match design() {
        Design::Cockpit => vec![shape(rect, corner, k.panel, rule)],
        Design::Studio => vec![shape(rect, corner, k.panel, Stroke::NONE)],
        Design::Terminal => {
            let line = Stroke::new(1.0, k.rule.lerp_to_gamma(accent(), 0.35));
            vec![shape(rect, 0, k.back, line)]
        }
        Design::Glass => {
            let dark = Color32::from_black_alpha(if k.light { 14 } else { 46 });
            let mut all: Vec<Shape> = [(7.0, 0.25), (4.0, 0.4), (2.0, 0.6)]
                .into_iter()
                .map(|(grow, solid)| {
                    let r = rect.translate(vec2(0.0, 5.0)).expand(grow);
                    let line = Stroke::new(3.0, dark.gamma_multiply(solid));
                    let corner = corner.saturating_add(grow as u8);
                    shape(r, corner, Color32::TRANSPARENT, line)
                })
                .collect();
            all.push(shape(rect, corner, k.panel, rule));
            // Light falls on the upper edge.
            let shine = Color32::WHITE.gamma_multiply(if k.light { 0.9 } else { 0.30 });
            let edge = f32::from(corner);
            let y = rect.top() + 0.5;
            let line = [pos2(rect.left() + edge, y), pos2(rect.right() - edge, y)];
            all.push(Shape::line_segment(line, Stroke::new(1.0, shine)));
            all
        }
    }
}

/// Something you put things into, like a text box or a row of choices.
pub fn well() -> Color32 {
    match design() {
        Design::Glass if look().light => Color32::from_black_alpha(14),
        Design::Glass => Color32::from_black_alpha(96),
        _ => look().back,
    }
}

/// Text on top of the accent color. Dark is easy to read on all of them.
pub const ON_ACCENT: Color32 = rgb(0x0B0D11);

/// How round corners are. `r` is for the roundest look.
pub fn round(r: u8) -> u8 {
    if design() == Design::Terminal {
        return 0;
    }
    match LOOK.get().corners {
        Corners::Round => r,
        Corners::Soft => (r / 2).min(8),
        Corners::Sharp => (r / 8).min(2),
    }
}

pub fn tint_color(t: Tint) -> Option<Color32> {
    Some(match t {
        Tint::Mode => return None,
        Tint::Blue => BLUE,
        Tint::Violet => VIOLET,
        Tint::Teal => TEAL,
        Tint::Orange => CORAL,
        Tint::Green => rgb(0x6CC04A),
        Tint::Gold => rgb(0xE3B341),
        Tint::Pink => rgb(0xE86FB0),
        Tint::Red => rgb(0xE5484D),
    })
}

pub const BLUE: Color32 = rgb(0x5C9BEA);
pub const VIOLET: Color32 = rgb(0x9A88EC);
pub const TEAL: Color32 = rgb(0x4DBD9F);
pub const CORAL: Color32 = rgb(0xE8744F);

pub fn mode_color(k: Kind) -> Color32 {
    if let Some(c) = tint_color(LOOK.get().tint) {
        return c;
    }
    match k {
        Kind::Gaming => CORAL,
        Kind::Dev => VIOLET,
        Kind::Quiet => TEAL,
        Kind::Balanced => BLUE,
    }
}

thread_local! {
    static ACCENT: Cell<Color32> = const { Cell::new(BLUE) };
    static LOOK: Cell<Look> = Cell::new(Look::default());
    /// The design our letters were loaded for.
    static FONTS: Cell<Option<Design>> = const { Cell::new(None) };
}

/// The color for everything you can click or that is on.
pub fn accent() -> Color32 {
    ACCENT.get()
}

/// Fades over to the new color instead of jumping.
pub fn set_accent(ctx: &egui::Context, c: Color32) {
    let part = |name: &str, to: u8| {
        ctx.animate_value_with_time(egui::Id::unique(("accent", name)), to as f32, 0.25) as u8
    };
    ACCENT.set(Color32::from_rgb(part("r", c.r()), part("g", c.g()), part("b", c.b())));
}

/// Only shows a color once it gets warm. Red means close to the limit.
pub fn heat_color(temp: f32, cool: Color32) -> Color32 {
    match temp {
        t if t >= 87.0 => look().bad,
        t if t >= 80.0 => look().hot,
        t if t >= 70.0 => look().warm,
        _ => cool,
    }
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// The bolder cut of the window font.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

/// Saira comes with the app, so it looks the same everywhere. Its digits all have the same width,
/// so numbers do not wiggle. The system font helps out with letters that Saira does not have.
fn fonts(d: Design) -> FontDefinitions {
    let mut f = FontDefinitions::default();
    if d == Design::Terminal {
        // The console letters come with the window library.
        let list = f.families[&FontFamily::Monospace].clone();
        f.families.insert(FontFamily::Proportional, list.clone());
        f.families.insert(bold_family(), list);
        return f;
    }
    let mut backup = f.families[&FontFamily::Proportional].clone();
    if let Some(bytes) = crate::os::font().and_then(|p| std::fs::read(p).ok()) {
        f.font_data.insert("system".into(), Arc::new(FontData::from_owned(bytes)));
        backup.insert(0, "system".into());
    }
    let medium = include_bytes!("../../assets/fonts/Saira-Medium.ttf").as_slice();
    let semi = include_bytes!("../../assets/fonts/Saira-SemiBold.ttf").as_slice();
    for (name, family, bytes) in
        [("medium", FontFamily::Proportional, medium), ("semi", bold_family(), semi)]
    {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let list = std::iter::once(name.to_owned()).chain(backup.iter().cloned()).collect();
        f.families.insert(family, list);
    }
    f
}

/// Uses this look from now on.
pub fn set_look(ctx: &egui::Context, l: Look) {
    if FONTS.replace(Some(l.design)) != Some(l.design) {
        ctx.set_fonts(fonts(l.design));
    }
    LOOK.set(l);
    ctx.set_theme(if look().light { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
        s.text_styles.insert(TextStyle::Heading, bold(21.0));
        s.spacing.item_spacing = vec2(10.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 5.0);
        s.spacing.interact_size.y = 30.0;

        let v = &mut s.visuals;
        v.panel_fill = look().back;
        v.window_fill = solid().panel;
        v.window_stroke = Stroke::new(1.0, solid().rule);
        v.extreme_bg_color = well();
        v.override_text_color = None;
        v.selection.bg_fill = look().raised;
        v.selection.stroke = Stroke::new(1.0, look().strong);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, look().rule);
        v.widgets.noninteractive.fg_stroke.color = look().text;
        for (w, fill, line, text) in [
            (&mut v.widgets.inactive, look().raised, look().rule, look().text),
            (&mut v.widgets.open, look().rule, look().rule, look().strong),
            (&mut v.widgets.hovered, look().rule, look().muted, look().strong),
            // The ring also shows where you are when you use the keyboard.
            (&mut v.widgets.active, look().raised, look().strong, look().strong),
        ] {
            w.corner_radius = round(15).into();
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, line);
            w.fg_stroke = Stroke::new(1.0, text);
            w.expansion = 0.0;
        }
    });
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(look().muted)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).color(look().muted).small()
}

/// A title for one part of the page.
pub fn title(ui: &mut Ui, text: &str) {
    // A bit more than the normal text, also where that is bigger than usual.
    let size = TextStyle::Body.resolve(ui.style()).size + 1.0;
    ui.label(RichText::new(text).font(bold(size)).color(look().strong));
}

/// A thin line between two parts of the page.
pub fn line(ui: &mut Ui) {
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0, look().rule);
    ui.add_space(6.0);
}

/// A message in its own color.
pub fn note<R>(ui: &mut Ui, color: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(look().panel.lerp_to_gamma(color, 0.12))
        .stroke(Stroke::new(1.0, look().panel.lerp_to_gamma(color, 0.45)))
        .corner_radius(round(16))
        .inner_margin(Margin::symmetric(18, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Space between two panels.
pub const GAP: f32 = 10.0;
/// Space between the edge of a panel and what is in it.
pub const PAD: f32 = 18.0;

/// A surface for things that belong together.
pub fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    // The size is only known at the end, so the surface gets its place in line now.
    let below = ui.painter().add(Shape::Noop);
    let r = Frame::new().inner_margin(Margin::same(PAD as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    ui.painter().set(below, surface(r.response.rect, round(16)));
    r.inner
}

/// Two parts next to each other, or below each other when there is less room than `narrow`.
/// `left_share` is how much of the width the left part gets.
pub fn two_parts(
    ui: &mut Ui,
    narrow: f32,
    left_share: f32,
    left: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    let gap = GAP;
    let all = ui.available_width();
    if all < narrow {
        left(ui);
        right(ui);
        return;
    }
    let first = (all - gap) * left_share;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let down = Layout::top_down(Align::Min);
        ui.allocate_ui_with_layout(vec2(first, 0.0), down, |ui| {
            ui.set_width(first);
            ui.spacing_mut().item_spacing.x = 10.0;
            left(ui);
        });
        ui.allocate_ui_with_layout(vec2(all - gap - first, 0.0), down, |ui| {
            ui.set_width(all - gap - first);
            ui.spacing_mut().item_spacing.x = 10.0;
            right(ui);
        });
    });
}

/// Pick one of a few choices. The highlight slides to the one you pick.
pub fn choices<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    picked: &mut T,
    list: &[(T, &str, Color32)],
) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let part = rect.width() / list.len() as f32;
    let cell =
        |i: f32| Rect::from_min_size(rect.min + vec2(part * i, 0.0), vec2(part, rect.height()));
    let at = list.iter().position(|c| c.0 == *picked).unwrap_or(0);
    let color = list.get(at).map_or(accent(), |c| c.2);
    let base = ui.scope_id().with(id);
    let slide = ui.ctx().animate_value_with_time(base, at as f32, 0.12);
    let p = ui.painter().clone();
    p.rect_filled(rect, round(18), well());
    let live = ui.is_enabled();
    p.rect_filled(cell(slide).shrink(3.0), round(15), if live { color } else { look().raised });
    let mut changed = false;
    for (i, (value, name, _)) in list.iter().enumerate() {
        let cell = cell(i as f32);
        let r = ui.interact(cell, base.with(i), Sense::click());
        let on = *value == *picked;
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), on, *name)
        });
        if r.has_focus() {
            p.rect_stroke(cell.shrink(1.0), round(17), Stroke::new(1.5, color), StrokeKind::Inside);
        }
        let text = match () {
            _ if !ui.is_enabled() => look().muted,
            _ if on => ON_ACCENT,
            _ if r.hovered() => look().strong,
            _ => look().text,
        };
        let font = if on { bold(14.0) } else { FontId::proportional(14.0) };
        p.text(cell.center(), egui::Align2::CENTER_CENTER, *name, font, text);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
            *picked = *value;
            changed = true;
        }
    }
    p.rect_stroke(rect, round(18), Stroke::new(1.0, look().rule), StrokeKind::Inside);
    changed
}

/// The one button that matters most.
pub fn main_button(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).font(bold(14.0)).color(ON_ACCENT))
        .fill(accent())
        .stroke(Stroke::NONE)
        .corner_radius(round(17))
        .min_size(vec2(104.0, 34.0))
}

/// Text on the left, buttons on the right.
pub fn split_row(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), left);
        });
    });
}

/// A dot, like the ones Harvest puts next to each result.
pub fn dot(ui: &mut Ui, color: Color32) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, color);
    response
}

/// An on and off switch with its text.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.into(), FontId::proportional(14.0), look().text);
    let size = vec2(44.0 + galley.size().x, 28.0);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, text));
    let t = ui.ctx().animate_bool(r.id, *on);
    let body =
        egui::Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(34.0, 18.0));
    let p = ui.painter();
    p.rect_filled(body, round(9), look().raised.lerp_to_gamma(accent(), t));
    let edge = if r.has_focus() || r.hovered() { look().text } else { look().rule };
    p.rect_stroke(body, round(9), Stroke::new(1.0, edge), StrokeKind::Outside);
    let x = egui::lerp(body.left() + 9.0..=body.right() - 9.0, t);
    p.circle_filled(pos2(x, body.center().y), 6.0, look().muted.lerp_to_gamma(look().strong, t));
    p.galley(
        pos2(rect.left() + 44.0, rect.center().y - galley.size().y / 2.0),
        galley,
        look().text,
    );
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What a slider needs to draw its extra marks.
pub struct Track {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    /// Factory value. The filled part grows from here, and a double click goes back to it.
    pub home: f64,
    /// Value that is active right now, shown as a small mark.
    pub now: Option<f64>,
}

/// A slider that shows how far you are from the factory value.
pub fn track(ui: &mut Ui, name: &str, value: &mut f64, t: Track) -> Response {
    // The rest of the row is for the number next to it.
    let width = (ui.available_width() - 126.0).max(140.0);
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click_and_drag());
    let (left, right) = (rect.left(), rect.right() - 8.0);
    let span = (t.max - t.min).max(1.0);
    let to_x = |v: f64| left + ((v - t.min) / span) as f32 * (right - left);

    let mut new = *value;
    if r.double_clicked() {
        new = t.home;
    } else if (r.dragged() || r.clicked())
        && let Some(p) = r.interact_pointer_pos()
    {
        r.request_focus();
        new = t.min + ((p.x - left) / (right - left)) as f64 * span;
        new = (new / t.step).round() * t.step;
    }
    if r.has_focus() {
        ui.memory_mut(|m| {
            let keys = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            m.set_focus_lock_filter(r.id, keys);
        });
        ui.input(|i| {
            let up = i.num_presses(egui::Key::ArrowRight) as f64;
            let down = i.num_presses(egui::Key::ArrowLeft) as f64;
            new += (up - down) * t.step;
        });
    }
    let new = new.clamp(t.min, t.max);
    if new != *value {
        *value = new;
        r.mark_changed();
    }
    r.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), *value, name));

    let p = ui.painter();
    let y = rect.center().y;
    let bar =
        |a: f32, b: f32| egui::Rect::from_min_max(pos2(a.min(b), y - 2.0), pos2(a.max(b), y + 2.0));
    let live = ui.is_enabled();
    let blue = if live { accent() } else { look().muted };
    p.rect_filled(bar(left, right), 2, look().raised);
    p.rect_filled(bar(to_x(t.home), to_x(*value)), 2, blue);
    mark(p, pos2(to_x(t.home), y), look().muted);
    if let Some(now) = t.now
        && (now - *value).abs() >= t.step
    {
        mark(p, pos2(to_x(now), y), look().good);
    }
    let big = r.hovered() || r.dragged() || r.has_focus();
    let radius = 6.0 + 2.0 * ui.ctx().animate_bool(r.id, big && live);
    p.circle_filled(pos2(to_x(*value), y), radius, if live { look().strong } else { look().muted });
    if r.has_focus() {
        p.circle_stroke(pos2(to_x(*value), y), radius + 3.0, Stroke::new(1.5, accent()));
    }
    r
}

fn mark(p: &Painter, at: Pos2, color: Color32) {
    p.line_segment([at - vec2(0.0, 7.0), at + vec2(0.0, 7.0)], Stroke::new(1.5, color));
}
