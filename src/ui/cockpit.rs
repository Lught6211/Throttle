//! The round gauges. Everything is drawn with plain triangles, so no images are needed.

use super::theme::{accent, bold, design, look, solid};
use crate::look::Design;
use eframe::egui::{Align2, Color32, Mesh, Painter, Pos2, Rect, Stroke, pos2, vec2};
use std::f32::consts::TAU;

/// Where a gauge starts and ends, in degrees from the top.
const START: f32 = -128.0;
const END: f32 = 128.0;
/// Edges fade out over this many points, or they would look jagged.
const SOFT: f32 = 0.8;

fn at(c: Pos2, r: f32, degrees: f32) -> Pos2 {
    let a = degrees.to_radians();
    c + vec2(a.sin(), -a.cos()) * r
}

/// A part of a ring. `rows` are distances from the middle with how solid they are there.
fn band(
    p: &Painter,
    c: Pos2,
    rows: &[(f32, f32)],
    from: f32,
    to: f32,
    color: impl Fn(f32) -> Color32,
) {
    if to - from < 0.1 {
        return;
    }
    let n = ((to - from) / 3.0).ceil() as u32;
    let mut m = Mesh::default();
    for i in 0..=n {
        let part = i as f32 / n as f32;
        let degrees = from + (to - from) * part;
        for (r, solid) in rows {
            m.colored_vertex(at(c, *r, degrees), color(part).gamma_multiply(*solid));
        }
    }
    let row = rows.len() as u32;
    for i in 0..n {
        for k in 0..row - 1 {
            let a = i * row + k;
            m.add_triangle(a, a + 1, a + row);
            m.add_triangle(a + 1, a + row, a + row + 1);
        }
    }
    p.add(m);
}

fn ring(p: &Painter, c: Pos2, r: (f32, f32), from: f32, to: f32, color: impl Fn(f32) -> Color32) {
    let rows = [(r.0 - SOFT, 0.0), (r.0, 1.0), (r.1, 1.0), (r.1 + SOFT, 0.0)];
    band(p, c, &rows, from, to, color);
}

/// A round area with colors that change from the middle to the edge.
pub fn radial(p: &Painter, c: Pos2, r: f32, stops: &[(f32, Color32)]) {
    const N: u32 = 72;
    let mut m = Mesh::default();
    for (part, color) in stops {
        for i in 0..N {
            let a = TAU * i as f32 / N as f32;
            m.colored_vertex(c + vec2(a.cos(), a.sin()) * r * *part, *color);
        }
    }
    for k in 0..stops.len() as u32 - 1 {
        for i in 0..N {
            let (a, b) = (k * N + i, k * N + (i + 1) % N);
            m.add_triangle(a, b, a + N);
            m.add_triangle(b, a + N, b + N);
        }
    }
    p.add(m);
}

pub struct Dial<'a> {
    pub center: Pos2,
    pub radius: f32,
    pub value: f32,
    pub max: f32,
    /// A long mark with a number at each of these.
    pub step: f32,
    pub label: &'a dyn Fn(f32) -> String,
    /// From here on it is marked red.
    pub red_from: Option<f32>,
    pub color: Color32,
}

impl Dial<'_> {
    fn degrees(&self, v: f32) -> f32 {
        START + (END - START) * (v / self.max).clamp(0.0, 1.0)
    }

    pub fn draw(&self, p: &Painter) {
        let (c, r) = (self.center, self.radius);
        let u = r / 256.0;
        // The housing. The gauges overlap, so all of them hide what is behind them.
        let k = solid();
        let rim = k.rule.lerp_to_gamma(k.muted, 0.15);
        match design() {
            Design::Cockpit => {
                let shadow = Color32::from_black_alpha(if k.light { 28 } else { 150 });
                p.circle_filled(c, r + 5.0 * u, shadow);
                let face = [
                    (0.0, if k.light { k.panel } else { k.raised }),
                    (0.76, k.back.lerp_to_gamma(k.panel, 0.4)),
                    (0.95, k.panel.lerp_to_gamma(k.raised, 0.3)),
                    (1.0, k.rule),
                ];
                radial(p, c, r, &face);
                p.circle_stroke(c, r, Stroke::new(1.4, rim));
            }
            Design::Glass => {
                let tint = k.back.lerp_to_gamma(self.color, if k.light { 0.10 } else { 0.14 });
                let edge = tint.lerp_to_gamma(Color32::WHITE, if k.light { 0.7 } else { 0.12 });
                radial(p, c, r, &[(0.0, tint), (0.8, tint), (1.0, edge)]);
                let shine = Color32::WHITE.gamma_multiply(if k.light { 0.95 } else { 0.28 });
                p.circle_stroke(c, r, Stroke::new(1.0, rim.gamma_multiply(0.7)));
                ring(p, c, (r - 2.2, r - 0.8), -70.0, 70.0, |t| {
                    shine.gamma_multiply(1.0 - (t * 2.0 - 1.0).abs())
                });
            }
            Design::Studio => {
                p.circle_filled(c, r + 6.0 * u, k.back);
                p.circle_filled(c, r, k.panel);
            }
            Design::Terminal => {
                p.circle_filled(c, r, k.back);
                p.circle_stroke(c, r, Stroke::new(1.0, k.rule.lerp_to_gamma(accent(), 0.35)));
            }
        }

        let outer = r - 17.0 * u.max(0.7);
        let thick = match design() {
            Design::Terminal => 4.0,
            Design::Studio => (20.0 * u).max(8.0),
            _ => (13.0 * u).max(6.0),
        };
        let track = (outer - thick, outer);
        ring(p, c, track, START, END, |_| k.raised.lerp_to_gamma(k.rule, 0.35));
        if let Some(red) = self.red_from {
            let line = (outer + 4.0 * u, outer + 7.0 * u);
            ring(p, c, line, self.degrees(red), END, |_| k.bad);
        }

        // The lit part gets brighter towards the needle.
        let now = self.degrees(self.value);
        let dark = self.color.lerp_to_gamma(Color32::BLACK, 0.45);
        let bright =
            self.color.lerp_to_gamma(if k.light { Color32::BLACK } else { Color32::WHITE }, 0.32);
        let lit = |t: f32| match t {
            t if t < 0.6 => dark.lerp_to_gamma(self.color, t / 0.6),
            t => self.color.lerp_to_gamma(bright, (t - 0.6) / 0.4),
        };
        let mid = (track.0 + track.1) / 2.0;
        let glow = 26.0 * u;
        let rows = [
            (mid - glow, 0.0),
            (mid - glow * 0.4, 0.22),
            (mid + glow * 0.4, 0.22),
            (mid + glow, 0.0),
        ];
        match design() {
            // No glow and no fading here, just the color.
            Design::Studio | Design::Terminal => ring(p, c, track, START, now, |_| self.color),
            _ => {
                band(p, c, &rows, START, now, lit);
                ring(p, c, track, START, now, lit);
            }
        }

        let small_steps = 5;
        let n = (self.max / self.step * small_steps as f32).round() as i32;
        for i in 0..=n {
            let v = self.step * i as f32 / small_steps as f32;
            let d = self.degrees(v);
            let on = v <= self.value;
            let long = i % small_steps == 0;
            let color = if on { bright } else { k.rule.lerp_to_gamma(k.muted, 0.35) };
            let from = track.0 - 7.0 * u;
            let len = if long { 14.0 } else { 7.0 } * u;
            let width = if long { 2.2 } else { 1.2 };
            p.line_segment([at(c, from, d), at(c, from - len, d)], Stroke::new(width, color));
            if long {
                let size = (19.0 * u).round().clamp(10.0, 24.0);
                let spot = at(c, from - len - size * 1.05, d);
                let color = if on { look().strong } else { look().muted };
                p.text(spot, Align2::CENTER_CENTER, (self.label)(v), bold(size), color);
            }
        }
        // The needle.
        let line = [at(c, track.0 - 24.0 * u, now), at(c, track.1 + 6.0 * u, now)];
        p.line_segment(line, Stroke::new((4.0 * u).max(2.4), k.strong));
    }

    /// The big number in the middle and what it means.
    pub fn number(&self, p: &Painter, size: f32, text: &str, below: &str) {
        let u = self.radius / 256.0;
        let c = self.center;
        let size = (size * u).round().max(18.0);
        let warm = self.red_from.is_some_and(|r| self.value >= r);
        let color = if warm { look().hot } else { look().strong };
        p.text(c - vec2(0.0, size * 0.04), Align2::CENTER_CENTER, text, bold(size), color);
        let small = eframe::egui::FontId::proportional(
            (size * 0.18).round().clamp(12.0, 20.0 * u.max(1.0)),
        );
        p.text(c + vec2(0.0, size * 0.55), Align2::CENTER_CENTER, below, small, look().muted);
    }
}

/// What is behind everything, in the color of the mode.
pub fn backdrop(p: &Painter, area: Rect, color: Color32) {
    let light = look().light;
    match design() {
        Design::Cockpit => glow(p, area, color),
        Design::Studio => {}
        // Big soft lights, so there is something to see through the glass.
        Design::Glass => {
            let part = |x: f32, y: f32| area.min + area.size() * vec2(x, y);
            let shift = |to: Color32| color.lerp_to_gamma(to, 0.55);
            let strong = if light { 0.34 } else { 0.42 };
            let lights = [
                (part(0.10, 0.12), 0.46, color),
                (part(0.92, 0.30), 0.42, shift(Color32::from_rgb(120, 90, 255))),
                (part(0.42, 1.02), 0.50, shift(Color32::from_rgb(0, 190, 220))),
            ];
            for (at, size, c) in lights {
                let soft = |a: f32| c.gamma_multiply(a * strong);
                let r = area.width().max(area.height()) * size;
                let stops = [
                    (0.0, soft(1.0)),
                    (0.3, soft(0.72)),
                    (0.6, soft(0.30)),
                    (0.85, soft(0.06)),
                    (1.0, soft(0.0)),
                ];
                radial(p, at, r, &stops);
            }
        }
        // A quiet grid, like on old plotting paper.
        Design::Terminal => {
            let line = Stroke::new(1.0, color.gamma_multiply(if light { 0.10 } else { 0.055 }));
            let step = 40.0;
            for i in 1..(area.width() / step) as i32 + 1 {
                p.vline(area.left() + i as f32 * step, area.y_range(), line);
            }
            for i in 1..(area.height() / step) as i32 + 1 {
                p.hline(area.x_range(), area.top() + i as f32 * step, line);
            }
        }
    }
}

/// The page is a bit brighter behind the gauges.
fn glow(p: &Painter, area: Rect, color: Color32) {
    let c = pos2(area.center().x, area.top() + area.height() * 0.4);
    let r = area.width() * 0.62;
    let soft = |a: f32| color.gamma_multiply(a);
    let stops = [(0.0, soft(0.10)), (0.35, soft(0.06)), (0.7, soft(0.018)), (1.0, soft(0.0))];
    radial(p, c, r, &stops);
}

/// The end of a scale: round, and always a bit above the highest value.
pub fn scale(highest: f32, at_least: f32, step: f32) -> f32 {
    ((highest / step).ceil() * step).max(at_least)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_are_round_numbers() {
        assert_eq!(scale(72.0, 100.0, 50.0), 100.0);
        assert_eq!(scale(141.0, 100.0, 50.0), 150.0);
        assert_eq!(scale(3105.0, 3000.0, 500.0), 3500.0);
    }

    #[test]
    fn the_needle_stays_on_the_scale() {
        let d = |value| Dial {
            center: pos2(0.0, 0.0),
            radius: 100.0,
            value,
            max: 100.0,
            step: 20.0,
            label: &|v| v.to_string(),
            red_from: None,
            color: look().strong,
        };
        assert_eq!(d(0.0).degrees(0.0), START);
        assert_eq!(d(0.0).degrees(500.0), END);
        assert_eq!(d(0.0).degrees(50.0), 0.0, "half way is at the top");
    }
}
