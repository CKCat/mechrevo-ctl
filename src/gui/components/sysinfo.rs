//! On-demand System Hardware Info tab (equal-width 2-col CPU/GPU, full-width RAM & NVMe SMART).

use std::sync::mpsc::Sender;

use eframe::egui::{self, Margin, RichText, Stroke, Vec2};

use crate::backend::windows::sysinfo::format_power_on_hours;
use crate::backend::SystemHardwareInfo;
use crate::gui::components::render_section_surface;
use crate::gui::icons;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

fn bytes_to_gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

fn sysinfo_pair_card_min_height(gpu_count: usize, has_clocks: bool) -> f32 {
    let gpu_lines = gpu_count.max(1) as f32;
    let clocks_h = if has_clocks { 26.0 } else { 0.0 };
    let estimated = 34.0 + gpu_lines * 21.0 + clocks_h;
    98.0_f32.max(estimated)
}

fn render_cpu_gpu_row(ui: &mut egui::Ui, hw: &SystemHardwareInfo) -> (f32, f32) {
    let p = theme::of(ui);
    let has_clocks = hw.gpu_core_clock_mhz.is_some() && hw.gpu_mem_clock_mhz.is_some();
    let base_min_h = sysinfo_pair_card_min_height(hw.gpus.len(), has_clocks);
    let width_bucket = (ui.available_width() / 4.0).round() as u64;
    let fp = ((hw.cpu.name.len() as u64) << 32)
        ^ ((hw.gpus.len() as u64) << 16)
        ^ (u64::from(has_clocks) << 8)
        ^ width_bucket;
    let mem_id = egui::Id::new("sysinfo_cpu_gpu_pair_min_inner_h");
    let cached_h = ui
        .ctx()
        .memory(|m| m.data.get_temp::<(u64, f32)>(mem_id))
        .filter(|(saved_fp, _)| *saved_fp == fp)
        .map(|(_, h)| h);
    let target_inner_h = cached_h.unwrap_or(base_min_h).max(base_min_h);

    let mut cpu_h = 0.0_f32;
    let mut gpu_h = 0.0_f32;
    ui.columns(2, |cols| {
        cpu_h = render_equal_info_card(
            &mut cols[0],
            "处理器",
            icons::SVG_CPU,
            "sys_cpu",
            target_inner_h,
            |ui| {
                let mhz_str = hw
                    .cpu
                    .base_mhz
                    .map(|m| format!("{m} MHz"))
                    .unwrap_or_else(|| "--".to_string());
                ui.add(
                    egui::Label::new(
                        RichText::new(&hw.cpu.name)
                            .color(p.text_primary)
                            .strong()
                            .size(14.0),
                    )
                    .wrap(true),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} 核心 · {} 线程",
                            hw.cpu.physical_cores, hw.cpu.logical_processors
                        ))
                        .color(p.accent_text)
                        .monospace()
                        .size(12.0),
                    );
                    ui.label(
                        RichText::new(format!("· 基频 {mhz_str}"))
                            .color(p.text_secondary)
                            .monospace()
                            .size(12.0),
                    );
                });
            },
        );

        gpu_h = render_equal_info_card(
            &mut cols[1],
            "显示适配器",
            icons::SVG_GPU,
            "sys_gpu",
            target_inner_h,
            |ui| {
                if hw.gpus.is_empty() {
                    let fallback = if hw.gpu_core_clock_mhz.is_some() {
                        "NVIDIA 独立显卡 (详情仅桌面会话可枚举)"
                    } else {
                        "未检测到显示适配器"
                    };
                    ui.label(
                        RichText::new(fallback)
                            .color(p.text_secondary)
                            .size(12.5),
                    );
                } else {
                    for gpu in &hw.gpus {
                        ui.add(
                            egui::Label::new(
                                RichText::new(gpu)
                                    .color(p.text_primary)
                                    .size(12.5),
                            )
                            .truncate(true),
                        )
                        .on_hover_text(gpu);
                    }
                }

                if let (Some(core), Some(mem)) = (hw.gpu_core_clock_mhz, hw.gpu_mem_clock_mhz) {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("核心频率")
                                .color(p.text_muted)
                                .size(11.5),
                        );
                        ui.label(
                            RichText::new(format!("{core} MHz"))
                                .color(p.accent_text)
                                .monospace()
                                .strong()
                                .size(12.0),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("显存频率")
                                .color(p.text_muted)
                                .size(11.5),
                        );
                        ui.label(
                            RichText::new(format!("{mem} MHz"))
                                .color(p.accent_text)
                                .monospace()
                                .strong()
                                .size(12.0),
                        );
                    });
                }
            },
        );
    });

    let margin_v = theme::MARGIN_CARD.top + theme::MARGIN_CARD.bottom;
    let measured_inner_h = (cpu_h.max(gpu_h) - margin_v).max(base_min_h);
    if (cpu_h - gpu_h).abs() > 0.5 || cached_h.is_none_or(|c| (measured_inner_h - c).abs() > 0.5) {
        ui.ctx()
            .memory_mut(|m| m.data.insert_temp(mem_id, (fp, measured_inner_h)));
        ui.ctx().request_repaint();
    }

    (cpu_h, gpu_h)
}

pub fn render_sysinfo_tab(
    ui: &mut egui::Ui,
    info: Option<&SystemHardwareInfo>,
    is_loading: &mut bool,
    _action_tx: &Sender<IpcAction>,
) {
    let p = theme::of(ui);
    let Some(hw) = info else {
        render_section_surface(
            ui,
            "硬件检测就绪",
            |_| {},
            |ui| {
                ui.label(
                    RichText::new(if *is_loading {
                        "正在按需采集处理器、显卡、内存与存储设备 SMART 信息..."
                    } else {
                        "点击右上角「重新检测硬件」读取处理器、显卡、内存与存储设备健康状态。"
                    })
                    .color(p.text_secondary)
                    .size(12.5),
                );
            },
        );
        return;
    };

    // Row 1: 2 equal-width full-fill cards (CPU | GPU)
    let _ = render_cpu_gpu_row(ui, hw);
    ui.add_space(theme::SPACING_SECTION);

    // Row 2: Full-width RAM card
    render_section_surface(
        ui,
        "内存占用",
        |ui| {
            let p = theme::of(ui);
            let total_gb = bytes_to_gb(hw.ram_total_bytes);
            let used_gb = bytes_to_gb(hw.ram_used_bytes);
            ui.label(
                RichText::new(format!(
                    "{used_gb:.1} / {total_gb:.1} GB ({}%)",
                    hw.ram_load_percent
                ))
                .color(p.accent_text)
                .monospace()
                .strong()
                .size(12.5),
            );
        },
        |ui| {
            let p = theme::of(ui);
            let ratio = if hw.ram_total_bytes > 0 {
                (hw.ram_used_bytes as f32 / hw.ram_total_bytes as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(ratio)
                    .fill(p.accent_cyan)
                    .desired_height(6.0)
                    .animate(false),
            );
        },
    );
    ui.add_space(theme::SPACING_SECTION);

    // Row 3: Full-width Storage Devices card
    render_section_surface(
        ui,
        "存储设备与 SMART 健康",
        |ui| {
            let p = theme::of(ui);
            ui.label(
                RichText::new(format!("共 {} 个设备", hw.disks.len()))
                    .color(p.text_muted)
                    .size(11.5),
            );
        },
        |ui| {
            let p = theme::of(ui);
            if hw.disks.is_empty() {
                ui.label(
                    RichText::new("未检测到物理磁盘")
                        .color(p.text_muted)
                        .size(12.0),
                );
                return;
            }
            for (idx, disk) in hw.disks.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(8.0);
                }
                let row_w = ui.available_width();
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                    .rounding(theme::ROUNDING_CARD)
                    .inner_margin(Margin::symmetric(12.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width((row_w - 26.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&disk.model)
                                    .color(p.text_primary)
                                    .strong()
                                    .size(13.0),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                icons::render_badge(
                                    ui,
                                    &disk.interface,
                                    p.btn_inactive_bg,
                                    p.text_secondary,
                                    None,
                                );
                            });
                        });
                        ui.add_space(4.0);
                        match (disk.power_cycles, disk.power_on_hours) {
                            (Some(cycles), Some(hours)) => {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("通电次数: {cycles} 次"))
                                            .color(p.text_secondary)
                                            .monospace()
                                            .size(11.5),
                                    );
                                    ui.add_space(16.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "通电时长: {}",
                                            format_power_on_hours(hours)
                                        ))
                                        .color(p.text_secondary)
                                        .monospace()
                                        .size(11.5),
                                    );
                                });
                            }
                            _ => {
                                ui.label(
                                    RichText::new("SMART 健康计数仅对本地 NVMe/SATA 直连通道可用")
                                        .color(p.text_muted)
                                        .size(11.0),
                                );
                            }
                        }
                    });
            }
        },
    );
}

fn render_equal_info_card(
    ui: &mut egui::Ui,
    title: &str,
    icon_svg: &'static str,
    icon_name: &'static str,
    min_height: f32,
    body: impl FnOnce(&mut egui::Ui),
) -> f32 {
    let p = theme::of(ui);
    let col_w = ui.available_width();
    let resp = egui::Frame::none()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.set_width((col_w - 34.0).max(180.0));
            ui.set_min_height(min_height);
            ui.horizontal(|ui| {
                icons::render_svg(
                    ui,
                    icon_name,
                    icon_svg,
                    Vec2::splat(14.0),
                    p.accent_text,
                );
                ui.label(
                    RichText::new(title)
                        .color(p.text_secondary)
                        .strong()
                        .size(12.5),
                );
            });
            ui.add_space(8.0);
            body(ui);
        });
    resp.response.rect.height()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::CpuHardwareInfo;

    #[test]
    fn test_sysinfo_pair_card_min_height_scales_with_adapters() {
        assert!(sysinfo_pair_card_min_height(1, false) >= 98.0);
        assert!(
            sysinfo_pair_card_min_height(3, true) > sysinfo_pair_card_min_height(1, false),
            "3 GPUs + clocks must require taller pair minimum height than 1 GPU without clocks"
        );
    }

    #[test]
    fn test_sysinfo_cpu_and_gpu_cards_have_equal_height() {
        let hw = SystemHardwareInfo {
            cpu: CpuHardwareInfo {
                name: "Intel(R) Core(TM) i7-14650HX".to_string(),
                base_mhz: Some(2419),
                physical_cores: 16,
                logical_processors: 24,
            },
            gpus: vec![
                "Intel(R) UHD Graphics".to_string(),
                "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                "MuMu Virtual Display Adapter".to_string(),
            ],
            gpu_core_clock_mhz: Some(210),
            gpu_mem_clock_mhz: Some(405),
            ram_total_bytes: 64 * 1024 * 1024 * 1024,
            ram_used_bytes: 34 * 1024 * 1024 * 1024,
            ram_load_percent: 52,
            disks: Vec::new(),
        };

        let ctx = egui::Context::default();
        let mut heights = (0.0_f32, 0.0_f32);
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    heights = render_cpu_gpu_row(ui, &hw);
                });
            });
        }
        assert!(
            (heights.0 - heights.1).abs() < 1.0,
            "CPU card height ({}) and GPU card height ({}) must match",
            heights.0,
            heights.1
        );
    }
}
