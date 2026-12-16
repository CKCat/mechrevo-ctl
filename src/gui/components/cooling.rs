//! Cooling and Fan Boost control row component.

use std::sync::mpsc::Sender;
use eframe::egui::{self, RichText};

use crate::gui::components::{render_setting_row, render_toggle_switch};
use crate::gui::theme;
use crate::gui::worker::IpcAction;

pub fn render_cooling_row(
    ui: &mut egui::Ui,
    is_boost: bool,
    action_tx: &Sender<IpcAction>,
) {
    render_setting_row(
        ui,
        "双风扇极限强冷 (快捷键 B)",
        "拉满双风扇至最大转速以增强散热，适用于高负载游戏或压力测试。",
        Some("通过 EC 强冷开关 (0x0751) 控制；关闭后恢复固件智能调速曲线。"),
        |ui| {
            let p = theme::of(ui);
            let resp = render_toggle_switch(ui, is_boost, true);
            if resp.clicked() {
                let _ = action_tx.send(IpcAction::SetFanBoost(!is_boost));
            }
            ui.add_space(6.0);
            let (status_txt, status_col) = if is_boost {
                ("满速运行", p.accent_orange)
            } else {
                ("智能调速", p.text_muted)
            };
            ui.label(RichText::new(status_txt).color(status_col).size(11.5));
        },
    );
}
