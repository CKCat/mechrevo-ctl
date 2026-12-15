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

pub fn render_sysinfo_tab(
    ui: &mut egui::Ui,
    info: Option<&SystemHardwareInfo>,
    is_loading: &mut bool,
    _action_tx: &Sender<IpcAction>,
) {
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
                    .color(theme::TEXT_SECONDARY)
                    .size(12.5),
                );
            },
        );
        return;
    };

    // Row 1: 2 equal-width full-fill cards (CPU | GPU)
    ui.columns(2, |cols| {
        render_equal_info_card(
            &mut cols[0],
            "处理器",
            icons::SVG_CPU,
            "sys_cpu",
            |ui| {
                let mhz_str = hw
                    .cpu
                    .base_mhz
                    .map(|m| format!("{m} MHz"))
                    .unwrap_or_else(|| "--".to_string());
                ui.add(
                    egui::Label::new(
                        RichText::new(&hw.cpu.name)
                            .color(theme::TEXT_PRIMARY)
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
                        .color(theme::ACCENT_TEXT)
                        .monospace()
                        .size(12.0),
                    );
                    ui.label(
                        RichText::new(format!("· 基频 {mhz_str}"))
                            .color(theme::TEXT_SECONDARY)
                            .monospace()
                            .size(12.0),
                    );
                });
            },
        );

        render_equal_info_card(
            &mut cols[1],
            "显示适配器",
            icons::SVG_GPU,
            "sys_gpu",
            |ui| {
                if hw.gpus.is_empty() {
                    let fallback = if hw.gpu_core_clock_mhz.is_some() {
                        "NVIDIA 独立显卡 (详情仅桌面会话可枚举)"
                    } else {
                        "未检测到显示适配器"
                    };
                    ui.label(
                        RichText::new(fallback)
                            .color(theme::TEXT_SECONDARY)
                            .size(12.5),
                    );
                } else {
                    for gpu in &hw.gpus {
                        ui.add(
                            egui::Label::new(
                                RichText::new(gpu)
                                    .color(theme::TEXT_PRIMARY)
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
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                        );
                        ui.label(
                            RichText::new(format!("{core} MHz"))
                                .color(theme::ACCENT_TEXT)
                                .monospace()
                                .strong()
                                .size(12.0),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("显存频率")
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                        );
                        ui.label(
                            RichText::new(format!("{mem} MHz"))
                                .color(theme::ACCENT_TEXT)
                                .monospace()
                                .strong()
                                .size(12.0),
                        );
                    });
                }
            },
        );
    });
    ui.add_space(theme::SPACING_SECTION);

    // Row 2: Full-width RAM card
    render_section_surface(
        ui,
        "内存占用",
        |ui| {
            let total_gb = bytes_to_gb(hw.ram_total_bytes);
            let used_gb = bytes_to_gb(hw.ram_used_bytes);
            ui.label(
                RichText::new(format!(
                    "{used_gb:.1} / {total_gb:.1} GB ({}%)",
                    hw.ram_load_percent
                ))
                .color(theme::ACCENT_TEXT)
                .monospace()
                .strong()
                .size(12.5),
            );
        },
        |ui| {
            let ratio = if hw.ram_total_bytes > 0 {
                (hw.ram_used_bytes as f32 / hw.ram_total_bytes as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(ratio)
                    .fill(theme::ACCENT_CYAN)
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
            ui.label(
                RichText::new(format!("共 {} 个设备", hw.disks.len()))
                    .color(theme::TEXT_MUTED)
                    .size(11.5),
            );
        },
        |ui| {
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
                    ui.add_space(8.0);
                }
                let row_w = ui.available_width();
                egui::Frame::none()
                    .fill(theme::BG_CARD_SUBTLE)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .rounding(theme::ROUNDING_CARD)
                    .inner_margin(Margin::symmetric(12.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width((row_w - 26.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&disk.model)
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(13.0),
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
                        ui.add_space(4.0);
                        match (disk.power_cycles, disk.power_on_hours) {
                            (Some(cycles), Some(hours)) => {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("通电次数: {cycles} 次"))
                                            .color(theme::TEXT_SECONDARY)
                                            .monospace()
                                            .size(11.5),
                                    );
                                    ui.add_space(16.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "通电时长: {}",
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
                                    RichText::new("SMART 健康计数仅对本地 NVMe/SATA 直连通道可用")
                                        .color(theme::TEXT_MUTED)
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
    body: impl FnOnce(&mut egui::Ui),
) {
    let col_w = ui.available_width();
    egui::Frame::none()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.set_width((col_w - 34.0).max(180.0));
            ui.set_min_height(98.0);
            ui.horizontal(|ui| {
                icons::render_svg(
                    ui,
                    icon_name,
                    icon_svg,
                    Vec2::splat(14.0),
                    theme::ACCENT_TEXT,
                );
                ui.label(
                    RichText::new(title)
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(12.5),
                );
            });
            ui.add_space(8.0);
            body(ui);
        });
}
