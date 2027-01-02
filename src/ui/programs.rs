//! The Programs page: who uses VRAM, and a way to close one program.

use super::App;
use super::theme::{accent, bold, dim, look, small, split_row, title};
use crate::engine::{Cmd, View};
use crate::ram::Program;
use eframe::egui::{
    self, Align, Align2, FontId, Layout, Modal, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2,
};

impl App {
    pub(super) fn programs_page(&mut self, ui: &mut Ui, view: &View) {
        let list = match &view.vram {
            Err(e) => {
                ui.label(format!("{e}."));
                return;
            }
            Ok(l) => l,
        };
        let total: u64 = list.iter().map(|u| u.bytes).sum();
        split_row(
            ui,
            |ui| title(ui, "Programs that use VRAM"),
            |ui| {
                ui.label(dim(format!("{} programs, {} MB", list.len(), total >> 20)));
            },
        );
        if list.is_empty() {
            ui.label(dim("No program uses VRAM on this GPU right now."));
            return;
        }
        let biggest = list.first().map_or(1, |u| u.bytes).max(1);
        for u in list {
            let size = vec2(ui.available_width(), 40.0);
            let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
            // The row is one widget, the button inside is another. Check the whole area.
            let hovered = r.contains_pointer();
            let p = ui.painter_at(rect);
            if hovered {
                p.rect_filled(rect, 8, look().panel);
            }
            let y = rect.center().y;
            let left = rect.left() + 10.0;
            let name = egui::WidgetText::from(u.name.as_str()).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                200.0,
                FontId::proportional(14.0),
            );
            p.galley(pos2(left, y - name.size().y / 2.0), name, look().strong);
            let id = format!("id {}", u.pid);
            let small_font = FontId::proportional(12.5);
            p.text(pos2(left + 215.0, y), Align2::LEFT_CENTER, id, small_font, look().muted);

            let bar_left = left + 300.0;
            let bar_right = (rect.right() - 210.0).max(bar_left + 20.0);
            let bar = Rect::from_min_max(pos2(bar_left, y - 3.0), pos2(bar_right, y + 3.0));
            p.rect_filled(bar, 3, look().raised);
            let part = u.bytes as f32 / biggest as f32;
            p.rect_filled(bar.with_max_x(bar.left() + bar.width() * part), 3, accent());
            let mb = format!("{} MB", u.bytes >> 20);
            p.text(
                pos2(rect.right() - 110.0, y),
                Align2::RIGHT_CENTER,
                mb,
                bold(13.5),
                look().strong,
            );

            let spot = Rect::from_min_max(pos2(rect.right() - 100.0, rect.top()), rect.max);
            ui.scope_builder(
                UiBuilder::new()
                    .id_salt(u.pid)
                    .max_rect(spot)
                    .layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    if u.closable {
                        let b = ui.button("Close");
                        if b.on_hover_text(format!("Asks first before it closes {}", u.name))
                            .clicked()
                        {
                            self.closing = Some((Program::new(vec![u.clone()]), "VRAM"));
                        }
                    } else {
                        ui.label(small("Protected")).on_hover_text("Windows needs this one.");
                    }
                },
            );
        }
        ui.add_space(6.0);
        ui.label(small("Same numbers as dedicated GPU memory in Task Manager."));
    }

    /// Nothing gets closed before you answer this.
    pub(super) fn close_question(&mut self, ctx: &egui::Context) {
        let Some((program, what)) = self.closing.clone() else { return };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(8);
        let modal = Modal::new(egui::Id::unique("close program")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0);
            let head = format!("Close {}?", program.name);
            ui.label(RichText::new(head).font(bold(18.0)).color(look().strong));
            ui.label(format!("It uses {} MB of {what}.", program.bytes >> 20));
            ui.label(dim(
                "Ask it to close works like clicking the X, so it can still save your work. Force close ends it right now and unsaved work is lost.",
            ));
            ui.add_space(10.0);
            let mut answer = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Ask it to close").clicked() {
                    answer = Some(Some(false));
                }
                if ui.button(RichText::new("Force close").color(look().bad)).clicked() {
                    answer = Some(Some(true));
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(None);
                }
            });
            answer
        });
        if modal.should_close() {
            self.closing = None;
        }
        if let Some(answer) = modal.inner {
            self.closing = None;
            if let Some(force) = answer {
                self.engine.send(Cmd::CloseProgram { program, force });
            }
        }
    }
}
