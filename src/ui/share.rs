//! After you played: the story of the last game, the picture with your result,
//! and what other people with the same laptop got.

use super::App;
use super::theme::{
    accent, bold, dim, look, main_button, panel, round, small, solid, split_row, title,
};
use crate::community::{Shared, State, for_me};
use crate::engine::View;
use crate::frames::{Proof, proof};
use crate::gpu::Volt;
use crate::os;
use crate::sessions::Next;
use eframe::egui::{
    Align2, ColorImage, Context, FontId, Frame, Id, Modal, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, vec2,
};
use std::sync::Arc;

const CARD: eframe::egui::Vec2 = vec2(640.0, 340.0);

impl App {
    /// What happened in the game you left, and the one thing to do next.
    pub(super) fn last_game(&mut self, ui: &mut Ui, view: &View) {
        let Some(s) = &view.last_game else { return };
        panel(ui, |ui| {
            title(ui, "Your last game");
            ui.label(s.played());
            ui.label(RichText::new(s.why()).font(bold(16.0)).color(look().strong));
            let (text, tab) = match s.next() {
                Next::Vram => (
                    "Lower the textures in the game by one step. That frees the most and you see it the least.",
                    None,
                ),
                Next::Processor => (
                    "Overclocking the GPU does nothing here. The Games page shows what helps.",
                    Some(("Open Games", super::Tab::Games)),
                ),
                Next::Heat => (
                    "Let Throttle look for the balance between both chips, or pick stronger fans.",
                    Some(("Find the balance", super::Tab::Games)),
                ),
                Next::Power => (
                    "That is normal for a laptop. Less voltage or a slower processor leaves more watts for the GPU.",
                    Some(("Find the balance", super::Tab::Games)),
                ),
                Next::Cap | Next::Nothing => ("Nothing to do. Have fun.", None),
            };
            ui.label(dim(text));
            let program = s.program.clone();
            if let Some((name, tab)) = tab
                && ui.add(main_button(name)).clicked()
            {
                self.game = program;
                self.open_page(tab);
            }
        });
    }

    /// The number from your own game, and two ways to show it to others.
    pub(super) fn show_proof(&mut self, ui: &mut Ui, view: &View) {
        let Some(p) = proof(&view.played) else {
            ui.label(small("Want proof? Turn on \"Count the frames of my games\" below. Then play the same place for a few minutes with Off, and again with Gaming. The difference shows up here, and after each game Throttle tells you what held it back."));
            return;
        };
        let color = if p.percent() >= 1.0 { look().good } else { look().muted };
        let text = format!("{:+.0} % in {}", p.percent(), p.program);
        ui.label(RichText::new(text).font(bold(20.0)).color(color));
        ui.label(small(format!(
            "{} against no mode, from the frames you really got. Play the same place both times, or the number says little.",
            p.mode
        )));
        if ui.button("Show it as a picture").clicked() {
            self.card = true;
        }
    }

    pub(super) fn others(&mut self, ui: &mut Ui, view: &View) {
        let Some(info) = &view.info else { return };
        panel(ui, |ui| {
            title(ui, "Other people with your laptop");
            let pc = pc_name();
            let state = self.community.state();
            match &state {
                State::Nothing => {
                    ui.label(dim("See what others got out of the same laptop. Throttle only asks GitHub when you click."));
                }
                State::Looking => {
                    ui.spinner();
                }
                State::Failed(e) => {
                    ui.label(RichText::new(format!("{e}.")).color(look().hot));
                }
                State::Found(all) => {
                    let (same, list) = for_me(all, &pc, &info.name);
                    ui.label(dim(match (list.is_empty(), same) {
                        (true, _) => {
                            "Nobody shared a result for your GPU yet. You could be the first."
                                .to_owned()
                        }
                        (_, true) => format!("{} from a {pc}:", list.len()),
                        _ => format!("Nobody with a {pc} yet. {} with the same GPU:", list.len()),
                    }));
                    for s in list.iter().take(6) {
                        let volt = match s.volt {
                            Volt::At { mv, .. } => format!(", {mv} mV"),
                            Volt::Off => String::new(),
                        };
                        split_row(
                            ui,
                            |ui| {
                                ui.label(format!("{:+.0} % in {}", s.percent(), s.game));
                            },
                            |ui| {
                                ui.label(small(format!(
                                    "core +{}, memory +{}{volt}",
                                    s.core_mhz, s.mem_mhz
                                )));
                            },
                        );
                    }
                    if !list.is_empty() {
                        ui.label(small("Only to look at. Every chip is different, so your own scan decides what your GPU gets."));
                    }
                }
            }
            let mine = proof(&view.played).map(|p| self.shared(&p, view, pc));
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(state != State::Looking, main_button("Look")).clicked() {
                    let ctx = ui.ctx().clone();
                    self.community.look(move || ctx.request_repaint());
                }
                let b =
                    ui.add_enabled(mine.is_some(), eframe::egui::Button::new("Share my result"));
                let b = b.on_disabled_hover_text(
                    "First play one game with Off and with Gaming while frames are counted.",
                );
                if let Some(s) = mine.as_ref().filter(|_| b.clicked()) {
                    os::net::open_page(&s.page());
                }
            });
            ui.label(small("Sharing opens GitHub with your laptop model, GPU, driver, clocks, game and frames filled in. Everybody can see that together with your GitHub name. Nothing is sent before you press the button there."));
        });
    }

    fn shared(&self, p: &Proof, view: &View, pc: String) -> Shared {
        let g = &self.config.profiles.gaming;
        let info = view.info.clone().unwrap_or_default();
        Shared {
            pc,
            gpu: info.name,
            driver: info.driver,
            core_mhz: g.core_mhz.max(0),
            mem_mhz: g.mem_mhz.max(0),
            volt: g.volt,
            game: p.program.clone(),
            before: p.before.round(),
            after: p.after.round(),
        }
    }

    /// The picture, on top of everything. Copying takes a photo of just this part of the window.
    pub(super) fn proof_card(&mut self, ctx: &Context, view: &View) {
        let game = proof(&view.played).map(|p| (p, "fps"));
        // Without a game it is our own test, where factory speed has 100 points.
        let test = || {
            let after = 100.0 + self.config.faster.as_ref()?.gain.percent();
            let program = "Built in GPU test".into();
            Some((Proof { program, mode: "Gaming".into(), before: 100.0, after }, "points"))
        };
        let Some((p, unit)) = game.or_else(test).filter(|_| self.card) else {
            self.card = false;
            return;
        };
        let photo_id = Id::unique("card_photo");
        let width = CARD.x.min(ctx.content_rect().width() - 60.0);
        let frame = Frame::popup(&ctx.global_style()).inner_margin(14).corner_radius(8);
        let modal = Modal::new(Id::unique("card")).frame(frame).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(width, CARD.y), Sense::hover());
            draw(ui, rect, &p, unit, view);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(main_button("Copy picture")).clicked() {
                    let (to, me) = (ctx.clone(), photo_id);
                    ctx.request_screenshot(move |image| {
                        to.data_mut(|d| d.insert_temp(me, image));
                        to.request_repaint();
                    });
                }
                if ui.button("Close").clicked() {
                    self.card = false;
                }
                let done = self.card_copied.is_some_and(|t| t.elapsed().as_secs() < 5);
                let text = if done {
                    "Copied. Paste it with Ctrl+V."
                } else {
                    "Then paste it into any chat or post."
                };
                ui.label(RichText::new(text).color(if done { look().good } else { look().muted }));
            });
            rect
        });
        if let Some(image) = ctx.data_mut(|d| d.remove_temp::<Arc<ColorImage>>(photo_id)) {
            ctx.copy_image(cut(&image, modal.inner, ctx.pixels_per_point()));
            self.card_copied = Some(std::time::Instant::now());
        }
        if modal.should_close() {
            self.card = false;
        }
    }
}

/// The laptop without the number of its mainboard.
fn pc_name() -> String {
    os::pc_model().split(", board").next().unwrap_or_default().to_owned()
}

/// One part of a photo. Never outside of it, also in a tiny window.
fn cut(image: &ColorImage, part: Rect, zoom: f32) -> ColorImage {
    let [w, h] = image.resolution();
    let at = |v: f32, most: usize| ((v * zoom).round().max(0.0) as usize).min(most);
    let (x0, x1) = (at(part.left(), w), at(part.right(), w));
    let (y0, y1) = (at(part.top(), h), at(part.bottom(), h));
    let pixels = (y0..y1).flat_map(|y| image.pixels()[y * w + x0..y * w + x1].iter().copied());
    ColorImage::new([x1 - x0, y1 - y0], pixels.collect())
}

fn draw(ui: &Ui, r: Rect, p: &Proof, unit: &str, view: &View) {
    let c = solid();
    let paint = ui.painter();
    paint.rect_filled(r, 0, c.panel);
    paint.rect_stroke(r, 0, Stroke::new(1.0, c.rule), StrokeKind::Inside);
    let left = r.left() + 32.0;
    let put = |x: f32, y: f32, side: Align2, text: String, font: FontId, color| {
        paint.text(Pos2::new(x, r.top() + y), side, text, font, color)
    };
    let plain = FontId::proportional;
    let top = Align2::LEFT_TOP;
    put(left, 26.0, top, p.program.clone(), bold(22.0), c.strong);
    let gpu = view.info.as_ref().map_or(String::new(), |i| i.name.replace("NVIDIA GeForce ", ""));
    let pc = format!("{}, {gpu}", pc_name());
    put(left, 56.0, top, pc, plain(15.0), c.muted);
    put(
        r.right() - 32.0,
        20.0,
        Align2::RIGHT_TOP,
        format!("{:+.0} %", p.percent()),
        bold(58.0),
        accent(),
    );

    // Two bars with the same scale, so nobody gets a wrong picture.
    let most = p.before.max(p.after).max(1.0) as f32;
    let width = r.width() - 64.0 - 130.0;
    for (i, (name, fps)) in
        [("Without Throttle", p.before), ("With Throttle", p.after)].iter().enumerate()
    {
        let y = 116.0 + i as f32 * 84.0;
        let on = i == 1;
        put(left, y, top, (*name).into(), plain(15.0), if on { c.strong } else { c.muted });
        let full = Rect::from_min_size(Pos2::new(left, r.top() + y + 24.0), vec2(width, 34.0));
        paint.rect_filled(full, round(6), c.raised);
        let bar = full.with_max_x(full.left() + width * *fps as f32 / most);
        paint.rect_filled(bar, round(6), if on { accent() } else { c.muted });
        let at = full.right() + 14.0;
        put(
            at,
            y + 24.0,
            top,
            format!("{fps:.0} {unit}"),
            bold(24.0),
            if on { c.strong } else { c.muted },
        );
    }
    let foot = r.height() - 30.0;
    put(
        left,
        foot,
        Align2::LEFT_CENTER,
        (if unit == "fps" {
            "Measured in the game with Throttle"
        } else {
            "Measured with Throttle"
        })
        .into(),
        plain(13.0),
        c.muted,
    );
    let link = "github.com/DaniDoneOne/Throttle".into();
    put(r.right() - 32.0, foot, Align2::RIGHT_CENTER, link, plain(13.0), c.muted);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, pos2};

    #[test]
    fn the_photo_gets_cut_right() {
        let pixels = (0..100).map(|i| Color32::from_gray(i as u8)).collect();
        let image = ColorImage::new([10, 10], pixels);
        let part = cut(&image, Rect::from_min_max(pos2(1.0, 1.0), pos2(2.0, 2.0)), 2.0);
        assert_eq!(part.resolution(), [2, 2]);
        assert_eq!(part.pixels()[0], Color32::from_gray(22));
        let all = cut(&image, Rect::from_min_max(pos2(-5.0, -5.0), pos2(50.0, 50.0)), 1.0);
        assert_eq!(all.resolution(), [10, 10], "a window that is too small");
    }
}
