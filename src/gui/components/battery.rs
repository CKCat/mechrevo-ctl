//! Battery health and charge conservation threshold row component.

use std::sync::mpsc::Sender;
use eframe::egui::{self, RichText};

use crate::gui::components::{render_pill_button, render_secondary_button};
use crate::gui::theme;
use crate::gui::worker::IpcAction;

pub fn render_battery_row(
    ui: &mut egui::Ui,
    percent: u32,
    status: &str,
    current_th: u32,
    custom_th: &mut u32,
    action_tx: &Sender<IpcAction>,
) {
    let p = theme::of(ui);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("电池充电上限")
                .color(p.text_primary)
                .strong()
                .size(12.5),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("当前电量 {percent}% ({status}) · 上限 {current_th}%"))
                    .color(p.text_secondary)
                    .monospace()
                    .size(11.5),
            );
        });
    });
    ui.add_space(6.0);

    let frac = (percent as f32 / 100.0).clamp(0.0, 1.0);
    ui.add(
        egui::ProgressBar::new(frac)
            .fill(p.accent_cyan)
            .desired_height(6.0)
            .animate(false),
    );
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if render_secondary_button(ui, "应用").clicked() {
                let _ = action_tx.send(IpcAction::SetBattery(*custom_th));
            }
            ui.scope(|ui| {
                ui.spacing_mut().slider_width = 136.0;
                ui.add(egui::Slider::new(custom_th, 50..=100).suffix("%"));
            });

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (val, label, accent) in [
                    (60, "60% 深度养护", p.accent_orange),
                    (80, "80% 常年插电", p.accent_cyan),
                    (100, "100% 满电备战", p.accent_green),
                ] {
                    if render_pill_button(ui, label, current_th == val, accent) {
                        *custom_th = val;
                        let _ = action_tx.send(IpcAction::SetBattery(val));
                    }
                }
            });
        });
    });
}
