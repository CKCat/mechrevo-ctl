//! On-demand System Hardware Info tab (CPU, GPU clocks, RAM usage, NVMe/SSD SMART).

use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, Margin, RichText, Stroke, Vec2};

use crate::backend::windows::sysinfo::format_power_on_hours;
use crate::backend::SystemHardwareInfo;
use crate::gui::icons;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

fn bytes_to_gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

pub fn render_sysinfo_tab(
    ui: &mut egui::Ui,
    info: Option<&SystemHardwareInfo>,
    is_loading: &mut bool,
    action_tx: &Sender<IpcAction>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("硬件清单与健康信息（仅按需采样，零后台轮询占用）")
                .color(theme::TEXT_SECONDARY)
                .size(12.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let btn = ui.button(if *is_loading {
                "正在采集..."
            } else {
                "重新检测硬件"
            });
            if btn.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if btn.clicked() && !*is_loading {
                *is_loading = true;
                let _ = action_tx.send(IpcAction::FetchDetailedSysInfo);
            }
        });
    });
    ui.add_space(theme::SPACING_SECTION);

    let Some(hw) = info else {
        egui::Frame::none()
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .rounding(theme::ROUNDING_CONTAINER)
            .inner_margin(theme::MARGIN_CARD)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(if *is_loading {
                        "正在按需采集 CPU / GPU / 内存 / SSD SMART 信息..."
                    } else {
                        "点击右上角「重新检测硬件」按需读取完整硬件规格。"
                    })
                    .color(theme::TEXT_PRIMARY)
                    .size(13.0),
                );
            });
        return;
    };

    // Card 1: CPU Info
    render_info_card(ui, "CPU 信息", icons::SVG_CPU, "sys_cpu", |ui| {
        let mhz_str = hw
            .cpu
            .base_mhz
            .map(|m| format!(", {m} MHz"))
            .unwrap_or_default();
        ui.label(
            RichText::new(format!("{}{}", hw.cpu.name, mhz_str))
                .color(Color32::WHITE)
                .strong()
                .size(13.5),
        );
        ui.add_space(3.0);
        ui.label(
            RichText::new(format!(
                "{} Core(s), {} Logical Processor(s)",
                hw.cpu.physical_cores, hw.cpu.logical_processors
            ))
            .color(theme::TEXT_SECONDARY)
            .size(12.0),
        );
    });
    ui.add_space(theme::SPACING_SECTION);

    // Card 2: GPU Info
    render_info_card(ui, "GPU 信息", icons::SVG_GPU, "sys_gpu", |ui| {
        if hw.gpus.is_empty() {
            ui.label(
                RichText::new("未检测到显示适配器")
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
            );
        } else {
            for gpu in &hw.gpus {
                ui.label(
                    RichText::new(gpu)
                        .color(Color32::WHITE)
                        .size(12.5),
                );
            }
        }
        if let (Some(core), Some(mem)) = (hw.gpu_core_clock_mhz, hw.gpu_mem_clock_mhz) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("GPU 核心频率:").color(theme::TEXT_SECONDARY).size(12.0));
                ui.label(
                    RichText::new(format!("{core} MHz"))
                        .color(theme::ACCENT_CYAN)
                        .monospace()
                        .strong()
                        .size(12.0),
                );
                ui.add_space(16.0);
                ui.label(RichText::new("显存频率:").color(theme::TEXT_SECONDARY).size(12.0));
                ui.label(
                    RichText::new(format!("{mem} MHz"))
                        .color(theme::ACCENT_CYAN)
                        .monospace()
                        .strong()
                        .size(12.0),
                );
            });
        }
    });
    ui.add_space(theme::SPACING_SECTION);

    // Card 3: RAM Info
    render_info_card(ui, "内存信息", icons::SVG_ACTIVITY, "sys_ram", |ui| {
        let total_gb = bytes_to_gb(hw.ram_total_bytes);
        let used_gb = bytes_to_gb(hw.ram_used_bytes);
        let ratio = if hw.ram_total_bytes > 0 {
            (hw.ram_used_bytes as f32 / hw.ram_total_bytes as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new("共计:").color(theme::TEXT_SECONDARY).size(12.5));
            ui.label(
                RichText::new(format!("{total_gb:.1} GB"))
                    .color(Color32::WHITE)
                    .monospace()
                    .strong()
                    .size(12.5),
            );
            ui.add_space(16.0);
            ui.label(RichText::new("已使用:").color(theme::TEXT_SECONDARY).size(12.5));
            ui.label(
                RichText::new(format!("{used_gb:.1} GB ({}%)", hw.ram_load_percent))
                    .color(theme::ACCENT_CYAN)
                    .monospace()
                    .strong()
                    .size(12.5),
            );
        });
        ui.add_space(6.0);
        ui.add(
            egui::ProgressBar::new(ratio)
                .fill(theme::ACCENT_CYAN)
                .desired_height(8.0),
        );
    });
    ui.add_space(theme::SPACING_SECTION);

    // Card 4: Storage Devices
    render_info_card(ui, "储存装置信息", icons::SVG_SPEEDOMETER, "sys_ssd", |ui| {
        if hw.disks.is_empty() {
            ui.label(
                RichText::new("未检测到物理磁盘")
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
            );
            return;
        }
        for (idx, disk) in hw.disks.iter().enumerate() {
            if idx > 0 {
                ui.add_space(6.0);
            }
            egui::Frame::none()
                .fill(theme::BG_CARD_SUBTLE)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_CARD))
                .rounding(theme::ROUNDING_CARD)
                .inner_margin(Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&disk.model)
                                .color(Color32::WHITE)
                                .strong()
                                .size(12.5),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            icons::render_badge(
                                ui,
                                &disk.interface,
                                theme::BTN_INACTIVE_BG,
                                theme::TEXT_SECONDARY,
                                None,
                            );
                        });
                    });
                    ui.add_space(3.0);
                    match (disk.power_cycles, disk.power_on_hours) {
                        (Some(cycles), Some(hours)) => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("SSD 使用次数: {cycles} 次"))
                                        .color(theme::TEXT_SECONDARY)
                                        .monospace()
                                        .size(11.5),
                                );
                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new(format!(
                                        "SSD 使用时间: {}",
                                        format_power_on_hours(hours)
                                    ))
                                    .color(theme::TEXT_SECONDARY)
                                    .monospace()
                                    .size(11.5),
                                );
                            });
                        }
                        _ => {
                            ui.label(
                                RichText::new("SMART 健康计数: 需通过 mechrevo-ctld 服务或管理员权限读取")
                                    .color(theme::TEXT_MUTED)
                                    .size(11.0),
                            );
                        }
                    }
                });
        }
    });
}

fn render_info_card(
    ui: &mut egui::Ui,
    title: &str,
    icon_svg: &'static str,
    icon_name: &'static str,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::render_svg(
                    ui,
                    icon_name,
                    icon_svg,
                    Vec2::splat(15.0),
                    theme::ACCENT_CYAN,
                );
                ui.label(
                    RichText::new(title)
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
            });
            ui.add_space(6.0);
            body(ui);
        });
}
