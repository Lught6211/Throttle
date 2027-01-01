//! Graphs like the telemetry of a race car: one lane per number, all on the same time line.
//! Point anywhere and every lane shows its value from that moment.

use super::theme::{accent, bold, heat_color, look};
use crate::engine::{HISTORY, Sample, View};
use crate::gpu::Brake;
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Painter, Rect, Sense, Shape, Stroke, Ui, pos2, vec2,
};
use std::time::{Duration, Instant};

/// Room on the left for the name and the value, and on the right for highest and lowest.
const NAMES: f32 = 130.0;
const EDGES: f32 = 42.0;
const FOOT: f32 = 20.0;
const BAND: f32 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metric {
    Load,
    Temp,
    Power,
    Core,
    Mem,
    Vram,
    Fan,
    Fps,
    Cpu,
    CpuClock,
    Ram,
}

const GPU: [Metric; 8] = [
    Metric::Fps,
    Metric::Load,
    Metric::Temp,
    Metric::Power,
    Metric::Core,
    Metric::Mem,
    Metric::Vram,
    Metric::Fan,
];
const CPU: [Metric; 3] = [Metric::Cpu, Metric::CpuClock, Metric::Ram];

impl Metric {
    fn name(self) -> &'static str {
        match self {
            Metric::Load | Metric::Cpu => "Load",
            Metric::Temp => "Temperature",
            Metric::Power => "Power",
            Metric::Core => "Core clock",
            Metric::Mem => "Memory clock",
            Metric::Vram => "VRAM",
            Metric::Fan => "Fan",
            Metric::Fps => "Frames",
            Metric::CpuClock => "Clock",
            Metric::Ram => "RAM",
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Metric::Temp => "°C",
            Metric::Power => "W",
            Metric::Core | Metric::Mem => "MHz",
            Metric::Load | Metric::Fan | Metric::Cpu => "%",
            Metric::Vram | Metric::Ram => "GB",
            Metric::CpuClock => "GHz",
            Metric::Fps => "fps",
        }
    }

    fn value(self, sample: &Sample) -> Option<f32> {
        let s = &sample.stats;
        match self {
            Metric::Load => s.load_pct.map(|v| v as f32),
            Metric::Temp => s.temp_c.map(|v| v as f32),
            Metric::Power => s.power_mw.map(|v| v as f32 / 1000.0),
            Metric::Core => s.core_mhz.map(|v| v as f32),
            Metric::Mem => s.mem_mhz.map(|v| v as f32),
            Metric::Vram => s.vram_used.map(gigabytes),
            Metric::Fan => s.fan_pct.map(|v| v as f32),
            Metric::Cpu => sample.cpu_load,
            Metric::Fps => sample.fps,
            Metric::CpuClock => sample.cpu_mhz.map(|v| v as f32 / 1000.0),
            Metric::Ram => Some(gigabytes(sample.ram_used)),
        }
    }

    fn show(self, v: f32) -> String {
        match self {
            Metric::Vram | Metric::Ram | Metric::CpuClock => format!("{v:.1}"),
            _ => format!("{v:.0}"),
        }
    }

    /// Bottom and top of the lane.
    fn range(self, view: &View, highest: f32) -> (f32, f32) {
        let round = |v: f32, step: f32| (v / step).ceil().max(1.0) * step;
        match self {
            Metric::Temp => (20.0, 100.0),
            Metric::Load | Metric::Fan | Metric::Cpu => (0.0, 100.0),
            Metric::Power => (0.0, round(highest * 1.1, 20.0)),
            Metric::Fps => (0.0, round(highest * 1.1, 30.0)),
            Metric::Core | Metric::Mem => (0.0, round(highest * 1.05, 500.0)),
            Metric::CpuClock => (0.0, round(highest * 1.05, 1.0)),
            Metric::Vram => (0.0, view.stats.vram_total.map_or(1.0, gigabytes).max(0.1)),
            Metric::Ram => (0.0, gigabytes(view.cpu.ram_total).max(0.1)),
        }
    }
}

fn gigabytes(b: u64) -> f32 {
    b as f32 / (1u64 << 30) as f32
}

/// Everything about the GPU, plus what held it back.
pub fn gpu(ui: &mut Ui, view: &View, height: f32) {
    lanes(ui, view, &GPU, height, accent(), true);
}

/// The processor is gray, because Throttle can not change it.
pub fn cpu(ui: &mut Ui, view: &View, height: f32) {
    lanes(ui, view, &CPU, height, look().muted, false);
}

/// A quick look at the last two minutes: power as an area, temperature and frames as lines.
pub fn strip(ui: &mut Ui, view: &View, height: f32) {
    let (full, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let Some(last) = view.history.last() else { return };
    let p = ui.painter_at(full.expand(2.0));
    let font = FontId::proportional(12.5);
    let area = full.with_max_y(full.bottom() - 22.0);
    let to_x = time_line(view, last, area);
    let pointed = r.hover_pos().and_then(|m| nearest(view, &to_x, m.x));
    let moment = pointed.unwrap_or(last);
    p.line_segment([area.left_bottom(), area.right_bottom()], Stroke::new(1.0, look().rule));

    let mut x = area.center().x - 150.0;
    let y = full.bottom() - 9.0;
    for (m, color, fill) in [
        (Metric::Power, accent(), true),
        (Metric::Temp, look().strong.gamma_multiply(0.75), false),
        (Metric::Fps, look().warm, false),
    ] {
        let points: Vec<(Instant, f32)> =
            view.history.iter().filter_map(|s| Some((s.at, m.value(s)?))).collect();
        let Some(highest) = points.iter().map(|p| p.1).reduce(f32::max) else { continue };
        let (low, high) = m.range(view, highest);
        let to_y = |v: f32| {
            area.bottom() - ((v - low) / (high - low)).clamp(0.0, 1.0) * (area.height() - 6.0)
        };
        curve(&p, &points, &to_x, to_y, area.bottom(), color, fill);
        // The legend also shows the value of the moment you point at.
        let value = m.value(moment).map_or("n/a".into(), |v| m.show(v));
        let text = format!("{} {value} {}", m.name(), m.unit());
        let end = p.text(pos2(x, y), Align2::LEFT_CENTER, text, font.clone(), color);
        x = end.right() + 18.0;
    }
    let ago = pointed.map_or(time_span(view, last), |s| (last.at - s.at).as_secs_f32());
    let first = format!("{ago:.0} s ago");
    p.text(pos2(full.left(), y), Align2::LEFT_CENTER, first, font.clone(), look().muted);
    if let Some(s) = pointed {
        let x = to_x(s.at);
        p.line_segment(
            [pos2(x, area.top()), pos2(x, area.bottom())],
            Stroke::new(1.0, look().text),
        );
    } else {
        p.text(pos2(full.right(), y), Align2::RIGHT_CENTER, "now", font, look().muted);
    }
    r.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, "Power and temperature over time")
    });
}

/// Where a moment sits in the graph. Starts with a short time and grows,
/// so a fresh window is not half empty.
fn time_line(view: &View, last: &Sample, area: Rect) -> impl Fn(Instant) -> f32 + use<> {
    let end = last.at;
    let age = move |at: Instant| end.saturating_duration_since(at).as_secs_f32();
    let span = time_span(view, last);
    move |at| area.right() - age(at) / span * area.width()
}

fn time_span(view: &View, last: &Sample) -> f32 {
    let oldest = last.at.saturating_duration_since(view.history[0].at).as_secs_f32();
    ((oldest / 20.0).ceil() * 20.0).clamp(20.0, HISTORY.as_secs_f32())
}

fn nearest<'a>(view: &'a View, to_x: &impl Fn(Instant) -> f32, x: f32) -> Option<&'a Sample> {
    let far = |s: &&Sample| (to_x(s.at) - x).abs();
    view.history.iter().min_by(|a, b| far(a).total_cmp(&far(b)))
}

fn lanes(
    ui: &mut Ui,
    view: &View,
    metrics: &[Metric],
    height: f32,
    color: Color32,
    with_brake: bool,
) {
    let (full, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let Some(last) = view.history.last() else { return };
    let mut shown: Vec<Metric> = metrics
        .iter()
        .copied()
        .filter(|m| view.history.iter().any(|s| m.value(s).is_some()))
        .collect();
    let with_brake = with_brake && last.stats.brake.is_some();
    let p = ui.painter_at(full);
    let font = FontId::proportional(12.0);

    // Our own marks need a line of text above the lanes.
    let marks: &[(Instant, &str)] = if with_brake { &view.marks } else { &[] };
    let head = if marks.is_empty() { 0.0 } else { 18.0 };
    let area = Rect::from_min_max(
        full.min + vec2(NAMES, head),
        full.max - vec2(EDGES, FOOT + if with_brake { BAND } else { 0.0 }),
    );
    // In a small window only the first ones fit. Texts on top of each other help nobody.
    shown.truncate(((area.height() / 44.0) as usize).max(1));
    let lane_height = area.height() / shown.len().max(1) as f32;
    let foot = full.bottom() - FOOT;
    let span = time_span(view, last);
    let to_x = time_line(view, last, area);

    // The same time lines go through all lanes.
    let step = if area.width() < 260.0 { span / 2.0 } else { span / 4.0 };
    for i in 0..=(span / step) as u32 {
        let secs = step * i as f32;
        let x = area.right() - secs / span * area.width();
        p.line_segment([pos2(x, area.top()), pos2(x, foot)], Stroke::new(1.0, look().rule));
        let text = if i == 0 { "now".into() } else { format!("{secs:.0} s") };
        p.text(pos2(x, foot + 5.0), Align2::CENTER_TOP, text, font.clone(), look().muted);
    }

    // The moment you point at, or now.
    let pointed =
        r.hover_pos().filter(|m| m.x >= area.left() - 4.0).and_then(|m| nearest(view, &to_x, m.x));
    let moment = pointed.unwrap_or(last);

    let mut spoken = vec![];
    for (i, m) in shown.iter().enumerate() {
        let top = area.top() + lane_height * i as f32;
        let lane = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), lane_height));
        if i > 0 {
            p.line_segment([lane.left_top(), lane.right_top()], Stroke::new(1.0, look().rule));
        }
        let value = m.value(moment);
        let text = value.map_or("n/a".into(), |v| m.show(v));
        spoken.push(format!("{} {text} {}", m.name(), m.unit()));
        let warm = |cool| match (m, value) {
            (Metric::Temp, Some(v)) => heat_color(v, cool),
            _ => cool,
        };
        readout(&p, lane, m.name(), &text, m.unit(), warm(look().strong));

        let points: Vec<(Instant, f32)> =
            view.history.iter().filter_map(|s| Some((s.at, m.value(s)?))).collect();
        let highest = points.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        let lowest = points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let (low, high) = m.range(view, highest);
        let (floor, room) = (lane.bottom() - 5.0, lane_height - 12.0);
        let to_y = |v: f32| floor - ((v - low) / (high - low)).clamp(0.0, 1.0) * room;
        curve(&p, &points, &to_x, to_y, floor, warm(color), true);

        // Highest and lowest of the two minutes.
        let right = full.right();
        let (up, down) = (m.show(highest), m.show(lowest));
        if up == down || lane_height < 34.0 {
            p.text(
                pos2(right, lane.center().y),
                Align2::RIGHT_CENTER,
                up,
                font.clone(),
                look().muted,
            );
        } else {
            p.text(pos2(right, top + 5.0), Align2::RIGHT_TOP, up, font.clone(), look().muted);
            p.text(pos2(right, floor), Align2::RIGHT_BOTTOM, down, font.clone(), look().muted);
        }
        if let Some((s, v)) = pointed.zip(value) {
            p.circle_filled(pos2(to_x(s.at), to_y(v)), 3.0, look().strong);
        }
    }

    if with_brake {
        let band = Rect::from_min_max(pos2(full.left(), area.bottom()), pos2(full.right(), foot));
        p.line_segment([band.left_top(), band.right_top()], Stroke::new(1.0, look().rule));
        for pair in view.history.windows(2).filter(|w| w[1].at - w[0].at <= GAP_IN_TIME) {
            let Some(b) = pair[1].stats.brake else { continue };
            let part = Rect::from_min_max(
                pos2(to_x(pair[0].at), band.top() + 10.0),
                pos2(to_x(pair[1].at) + 0.5, band.bottom() - 8.0),
            );
            let color = if b == Brake::Idle { look().raised } else { brake_text(b).0 };
            p.rect_filled(part, 0, look().panel.lerp_to_gamma(color, 0.7));
        }
        if let Some(b) = moment.stats.brake {
            let word = match b {
                Brake::Idle => "resting",
                Brake::Power => "power",
                Brake::Heat => "heat",
                Brake::Free => "nothing",
            };
            let y = band.center().y + 1.0;
            let left = p.text(
                pos2(band.left(), y),
                Align2::LEFT_CENTER,
                "Limit",
                font.clone(),
                look().muted,
            );
            let at = pos2(left.right() + 8.0, y);
            let color = if b == Brake::Idle { look().text } else { brake_text(b).0 };
            p.text(at, Align2::LEFT_CENTER, word, bold(13.0), color);
            spoken.push(format!("Limit {word}"));
        }
    }

    // Newest first. An older text that would run into a newer one is left out.
    let mut free = f32::MAX;
    for (at, what) in marks.iter().rev() {
        let x = to_x(*at).max(area.left());
        let line = [pos2(x, full.top() + 4.0), pos2(x, foot)];
        p.extend(Shape::dashed_line(&line, Stroke::new(1.0, look().muted), 3.0, 3.0));
        let left = x > area.center().x;
        let (side, gap) = if left { (Align2::RIGHT_TOP, -5.0) } else { (Align2::LEFT_TOP, 5.0) };
        let text = p.layout_no_wrap((*what).into(), font.clone(), look().text);
        let at = side.anchor_size(pos2(x + gap, full.top()), text.size());
        if at.right() + 6.0 < free {
            free = at.left();
            p.galley(at.min, text, look().text);
        }
    }
    if let Some(s) = pointed {
        let x = to_x(s.at);
        p.line_segment([pos2(x, area.top()), pos2(x, foot)], Stroke::new(1.0, look().text));
        let ago = last.at.saturating_duration_since(s.at).as_secs();
        let text = p.layout_no_wrap(format!("{ago} s ago"), font, look().strong);
        let half = text.size().x / 2.0 + 5.0;
        let x = x.clamp(area.left() + half, full.right() - half);
        let tag = Rect::from_center_size(pos2(x, foot + 11.0), vec2(half * 2.0, 18.0));
        p.rect_filled(tag, 3, look().raised);
        p.galley(tag.min + vec2(5.0, (18.0 - text.size().y) / 2.0), text, look().strong);
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, spoken.join(", ")));
}

/// Name and value on the left of a lane.
fn readout(p: &Painter, lane: Rect, name: &str, value: &str, unit: &str, color: Color32) {
    let (left, y) = (lane.left(), lane.center().y);
    let font = FontId::proportional(12.0);
    // Tall lanes get bigger numbers.
    let size = (lane.height() * 0.26).clamp(17.0, 27.0);
    let y = y - (size - 17.0) * 0.4;
    p.text(pos2(left, y - 3.0), Align2::LEFT_BOTTOM, name, font.clone(), look().muted);
    let r = p.text(pos2(left, y - 4.0), Align2::LEFT_TOP, value, bold(size), color);
    p.text(
        pos2(r.right() + 4.0, r.bottom() - size * 0.22),
        Align2::LEFT_BOTTOM,
        unit,
        font,
        look().muted,
    );
}

/// A longer pause than this means we were not looking. No line goes through it.
const GAP_IN_TIME: Duration = Duration::from_secs(7);

fn curve(
    p: &Painter,
    points: &[(Instant, f32)],
    to_x: impl Fn(Instant) -> f32,
    to_y: impl Fn(f32) -> f32,
    floor: f32,
    color: Color32,
    fill: bool,
) {
    for part in points.chunk_by(|a, b| b.0 - a.0 <= GAP_IN_TIME) {
        let line: Vec<_> = part.iter().map(|(at, v)| pos2(to_x(*at), to_y(*v))).collect();
        // The soft area under the line.
        let mut m = Mesh::default();
        for (i, at) in line.iter().enumerate().filter(|_| fill) {
            m.colored_vertex(*at, color.gamma_multiply(0.26));
            m.colored_vertex(pos2(at.x, floor), color.gamma_multiply(0.03));
            if i > 0 {
                let n = i as u32 * 2;
                m.add_triangle(n - 2, n - 1, n);
                m.add_triangle(n - 1, n, n + 1);
            }
        }
        p.add(m);
        p.add(Shape::line(line, Stroke::new(1.5, color)));
    }
}

/// What holds the GPU back, in plain words.
pub fn brake_text(b: Brake) -> (Color32, &'static str, &'static str) {
    match b {
        Brake::Idle => {
            (look().muted, "GPU is resting", "Nothing needs the GPU, so it slows down by itself.")
        }
        Brake::Power => (
            look().hot,
            "Held back by power",
            "The GPU reached its power limit. On laptops this is normal under load.",
        ),
        Brake::Heat => (
            look().bad,
            "Held back by heat",
            "The GPU is hot and slows down to cool off. Better airflow helps more than any setting.",
        ),
        Brake::Free => (look().good, "Running free", "Nothing is holding the GPU back right now."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::Stats;

    #[test]
    fn numbers_come_out_in_the_right_unit() {
        let stats =
            Stats { power_mw: Some(19_400), vram_used: Some(3 << 29), ..Default::default() };
        let s = Sample {
            at: Instant::now(),
            stats,
            cpu_load: Some(12.4),
            cpu_mhz: Some(4020),
            ram_used: 5 << 29,
            fps: None,
        };
        let show = |m: Metric| m.show(m.value(&s).unwrap());
        assert_eq!(show(Metric::Power), "19");
        assert_eq!(show(Metric::Vram), "1.5");
        assert_eq!(show(Metric::Cpu), "12");
        assert_eq!(show(Metric::CpuClock), "4.0");
        assert_eq!(show(Metric::Ram), "2.5");
        assert_eq!(Metric::Fan.value(&s), None, "a laptop without a fan reading");
    }
}
