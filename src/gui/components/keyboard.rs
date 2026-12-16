//! Keyboard backlight regulation row component.

use std::sync::mpsc::Sender;
use eframe::egui::{self, RichText};

use crate::gui::components::render_pill_button;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

pub fn render_keyboard_row(
    ui: &mut egui::Ui,
    current_br: u32,
    custom_br: &mut u32,
    action_tx: &Sender<IpcAction>,
) {
    let p = theme::of(ui);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("键盘背光亮度")
                .color(p.text_primary)
                .strong()
                .size(12.5),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("当前 {current_br}%"))
                    .color(p.text_secondary)
                    .monospace()
                    .size(11.5),
            );
        });
    });
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let slider = ui
                .scope(|ui| {
                    ui.spacing_mut().slider_width = 148.0;
                    ui.add(egui::Slider::new(custom_br, 0..=100).suffix("%"))
                })
                .inner;
            if slider.drag_stopped() || (slider.changed() && !slider.has_focus()) {
                let _ = action_tx.send(IpcAction::SetKeyboard(*custom_br));
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let levels: [(u32, &str); 5] = [
                    (0, "关闭"),
                    (25, "弱 25%"),
                    (50, "中 50%"),
                    (75, "亮 75%"),
                    (100, "最亮 100%"),
                ];
                for (val, label) in levels {
                    let is_active = match val {
                        0 => current_br == 0,
                        25 => current_br > 0 && current_br <= 35,
                        50 => current_br > 35 && current_br <= 65,
                        75 => current_br > 65 && current_br <= 85,
                        100 => current_br > 85,
                        _ => false,
                    };
                    if render_pill_button(ui, label, is_active, p.accent_cyan) {
                        *custom_br = val;
                        let _ = action_tx.send(IpcAction::SetKeyboard(val));
                    }
                }
            });
        });
    });
}
