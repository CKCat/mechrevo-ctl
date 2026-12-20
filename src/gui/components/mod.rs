//! Reusable UI component primitives for the Precision Hardware Instrument system.

pub mod battery;
pub mod cooling;
pub mod display_color;
pub mod general;
pub mod keyboard;
pub mod profile_cards;
pub mod status_bar;
pub mod sysinfo;
pub mod telemetry;

use eframe::egui::{self, Color32, Response, RichText, Rounding, Sense, Stroke, Vec2};

use super::icons;
use super::theme;

/// Renders a native-style accessible capsule toggle switch (`36x20px`) with keyboard focus ring.
pub fn render_toggle_switch(ui: &mut egui::Ui, checked: bool, enabled: bool) -> Response {
    let p = theme::of(ui);
    let desired_size = Vec2::new(36.0, 20.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired_size, sense);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool(response.id, checked);
        let painter = ui.painter();

        let (track_bg, track_stroke, knob_color) = if !enabled {
            (
                p.bg_card_subtle,
                Stroke::new(1.0_f32, p.border_subtle),
                p.text_muted,
            )
        } else if checked {
            let fill = if response.hovered() {
                p.accent_text
            } else {
                p.accent_cyan
            };
            (fill, Stroke::NONE, p.text_on_accent)
        } else {
            let fill = if response.hovered() {
                p.btn_hovered_bg
            } else {
                p.btn_inactive_bg
            };
            let border = if response.hovered() {
                p.accent_text
            } else {
                p.border_control
            };
            (fill, Stroke::new(1.0_f32, border), p.text_primary)
        };

        let track_rounding = Rounding::same(rect.height() * 0.5);
        painter.rect(rect, track_rounding, track_bg, track_stroke);

        if response.has_focus() {
            painter.rect_stroke(
                rect.expand(2.5),
                Rounding::same(rect.height() * 0.5 + 2.5),
                Stroke::new(1.5_f32, p.accent_text),
            );
        }

        let radius = 7.0_f32;
        let pad = 3.0_f32;
        let x_left = rect.left() + pad + radius;
        let x_right = rect.right() - pad - radius;
        let circle_x = egui::lerp(x_left..=x_right, how_on);
        painter.circle_filled(egui::pos2(circle_x, rect.center().y), radius, knob_color);
    }

    response
}

/// Renders a primary emphasis action button (teal fill, high-contrast text).
pub fn render_primary_button(ui: &mut egui::Ui, label: &str) -> Response {
    let p = theme::of(ui);
    let btn = egui::Button::new(
        RichText::new(label)
            .color(p.text_on_accent)
            .strong()
            .size(12.0),
    )
    .fill(p.accent_cyan)
    .stroke(Stroke::NONE)
    .rounding(theme::ROUNDING_CONTROL);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Renders a secondary neutral action button (`btn_inactive_bg` fill, `border_control` outline).
pub fn render_secondary_button(ui: &mut egui::Ui, label: &str) -> Response {
    let p = theme::of(ui);
    let btn = egui::Button::new(
        RichText::new(label)
            .color(p.text_primary)
            .size(12.0),
    )
    .fill(p.btn_inactive_bg)
    .stroke(Stroke::new(1.0_f32, p.border_control))
    .rounding(theme::ROUNDING_CONTROL);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Renders a native focusable selectable pill chip (replaces old non-focusable Frame clicks).
pub fn render_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    is_active: bool,
    accent_color: Color32,
) -> bool {
    let p = theme::of(ui);
    let text = RichText::new(label)
        .color(if is_active {
            p.text_primary
        } else {
            p.text_secondary
        })
        .strong()
        .size(11.5);

    let (fill, stroke) = if is_active {
        (
            p.accent_tint_bg,
            Stroke::new(1.5_f32, accent_color),
        )
    } else {
        (
            p.btn_inactive_bg,
            Stroke::new(1.0_f32, p.border_subtle),
        )
    };

    let resp = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(10.0, 4.0);
            let mut btn = if is_active {
                let image = egui::Image::from_bytes(
                    icons::canonical_svg_uri(icons::SVG_CHECK),
                    icons::SVG_CHECK.as_bytes(),
                )
                    .fit_to_exact_size(Vec2::splat(11.0))
                    .tint(accent_color);
                egui::Button::image_and_text(image, text)
            } else {
                egui::Button::new(text)
            }
            .fill(fill)
            .stroke(stroke)
            .rounding(theme::ROUNDING_CONTROL);

            if is_active {
                btn = btn.selected(true);
            }
            ui.add(btn)
        })
        .inner;

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Renders a consistent full-width grouped section surface with an optional header action slot.
pub fn render_section_surface(
    ui: &mut egui::Ui,
    title: &str,
    right_slot: impl FnOnce(&mut egui::Ui),
    body: impl FnOnce(&mut egui::Ui),
) {
    let p = theme::of(ui);
    egui::Frame::none()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .color(p.text_primary)
                        .strong()
                        .size(13.5),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right_slot);
            });
            ui.add_space(10.0);
            body(ui);
        });
}

/// Renders a standard setting row with title, single-line description, optional hover tooltip,
/// and right-aligned control slot.
pub fn render_setting_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    tooltip: Option<&str>,
    trailing: impl FnOnce(&mut egui::Ui),
) {
    let p = theme::of(ui);
    let row_resp = ui
        .horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                trailing(ui);
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(title)
                                .color(p.text_primary)
                                .strong()
                                .size(12.5),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(description)
                                    .color(p.text_muted)
                                    .size(11.0),
                            )
                            .wrap(true),
                        );
                    });
                });
            });
        })
        .response;

    if let Some(tip) = tooltip {
        row_resp.on_hover_text(tip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_toggle_switch_exact_size() {
        let ctx = egui::Context::default();
        let mut rect_size = Vec2::ZERO;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = render_toggle_switch(ui, true, true);
                rect_size = resp.rect.size();
            });
        });
        assert_eq!(rect_size, Vec2::new(36.0, 20.0));
    }
}
