//! Live hardware telemetry dashboard with large monospace primary readings (0-CLS).

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use crate::daemon::SystemInfoReport;

use crate::gui::components::render_section_surface;
use crate::gui::icons;
use crate::gui::theme;

/// Classifies CPU temperature into localized status and alert color for the given palette.
pub fn classify_cpu_temp_for(temp: Option<i32>, p: &theme::ThemePalette) -> (String, Color32) {
    match temp {
        Some(t) if t >= 80 => (format!("{}°C (高温)", t), p.accent_red),
        Some(t) if t >= 65 => (format!("{}°C (温热)", t), p.accent_orange),
        Some(t) => (format!("{}°C (正常)", t), p.accent_cyan),
        None => ("--°C".to_string(), p.text_muted),
    }
}

/// Classifies GPU temperature into localized status and alert color for the given palette.
pub fn classify_gpu_temp_for(temp: Option<i32>, p: &theme::ThemePalette) -> (String, Color32) {
    match temp {
        Some(t) if t >= 80 => (format!("{}°C (高温)", t), p.accent_red),
        Some(t) if t >= 65 => (format!("{}°C (温热)", t), p.accent_orange),
        Some(t) => (format!("{}°C (清凉)", t), p.accent_cyan),
        None => ("--°C".to_string(), p.text_muted),
    }
}

/// Classifies CPU temperature into localized status and alert color (dark palette default).
#[cfg_attr(not(test), allow(dead_code))]
pub fn classify_cpu_temp(temp: Option<i32>) -> (String, Color32) {
    classify_cpu_temp_for(temp, &theme::DARK_PALETTE)
}

/// Classifies GPU temperature into localized status and alert color (dark palette default).
#[cfg_attr(not(test), allow(dead_code))]
pub fn classify_gpu_temp(temp: Option<i32>) -> (String, Color32) {
    classify_gpu_temp_for(temp, &theme::DARK_PALETTE)
}

/// Formats CPU PL1/PL2 power limit telemetry. Avoids misleading 0W when readings are unavailable.
pub fn format_cpu_pl(pl1: Option<f64>, pl2: Option<f64>) -> String {
    match (pl1, pl2) {
        (Some(p1), Some(p2)) => format!("PL1: {:.0}W | PL2: {:.0}W", p1, p2),
        (Some(p1), None) => format!("PL1: {:.0}W | PL2: --W", p1),
        (None, Some(p2)) => format!("PL1: --W | PL2: {:.0}W", p2),
        (None, None) => "PL1: --W | PL2: --W".to_string(),
    }
}

/// Formats dual cooling fan RPM and boost telemetry description.
pub fn format_fan_status(fan1: Option<u32>, fan2: Option<u32>, boost: Option<bool>) -> String {
    match (fan1, fan2) {
        (Some(f1), Some(f2)) => format!("F1: {} | F2: {} RPM", f1, f2),
        (Some(f1), None) => format!("F1: {} RPM", f1),
        (None, Some(f2)) => format!("F2: {} RPM", f2),
        _ => if boost == Some(true) {
            "双风扇 100% 满速强冷".to_string()
        } else {
            "EC 固件智能调速".to_string()
        },
    }
}

/// Formats GPU power limit telemetry.
pub fn format_gpu_power(gpu_power_w: Option<f64>) -> String {
    match gpu_power_w {
        Some(p) if p > 0.0 => format!("活跃 · 功耗上限 {:.0}W", p),
        _ => "活跃 · 基础功耗释放".to_string(),
    }
}

fn temp_status_word(temp: Option<i32>, cool_word: &'static str) -> &'static str {
    match temp {
        Some(t) if t >= 80 => "高温",
        Some(t) if t >= 65 => "温热",
        Some(_) => cool_word,
        None => "",
    }
}

pub fn render_telemetry_section(
    ui: &mut egui::Ui,
    info_opt: Option<&SystemInfoReport>,
) {
    render_section_surface(
        ui,
        "实时硬件仪表",
        |ui| {
            let p = theme::of(ui);
            if let Some(info) = info_opt {
                let mode_text = match info.active_profile.as_str() {
                    "turbo" => "狂暴满血",
                    "office" => "办公静音",
                    _ => "日常平衡",
                };
                ui.label(
                    RichText::new(format!("当前模式: {mode_text}"))
                        .color(p.text_muted)
                        .size(11.0),
                );
            }
        },
        |ui| {
            let p = theme::of(ui);
            ui.columns(3, |columns| {
                // 1. CPU Tile
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                    .rounding(theme::ROUNDING_CARD)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                    .show(&mut columns[0], |ui| {
                        ui.set_width((ui.available_width()).max(100.0));
                        ui.set_min_height(86.0);
                        ui.horizontal(|ui| {
                            icons::render_svg(ui, "cpu_tile", icons::SVG_CPU, Vec2::splat(13.0), p.text_muted);
                            ui.label(RichText::new("处理器 (CPU)").color(p.text_muted).size(11.0));
                        });
                        ui.add_space(4.0);
                        if let Some(info) = info_opt {
                            let (_, temp_color) = classify_cpu_temp_for(info.cpu_temp_c, p);
                            let temp_num = info
                                .cpu_temp_c
                                .map(|t| format!("{t}°C"))
                                .unwrap_or_else(|| "--°C".to_string());
                            let word = temp_status_word(info.cpu_temp_c, "正常");
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(temp_num)
                                        .color(temp_color)
                                        .monospace()
                                        .strong()
                                        .size(21.0),
                                );
                                if !word.is_empty() {
                                    ui.label(RichText::new(word).color(temp_color).size(11.5));
                                }
                            });
                            ui.add_space(4.0);
                            let pl_str = format_cpu_pl(info.cpu_pl1_w, info.cpu_pl2_w);
                            let epp = info.cpu_epp.as_deref().unwrap_or("balance");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{pl_str} · {epp}"))
                                        .color(p.text_secondary)
                                        .monospace()
                                        .size(11.0),
                                )
                                .truncate(true),
                            );
                        } else {
                            ui.label(RichText::new("读取中...").color(p.text_muted).size(13.0));
                        }
                    });

                // 2. GPU Tile
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                    .rounding(theme::ROUNDING_CARD)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                    .show(&mut columns[1], |ui| {
                        ui.set_width((ui.available_width()).max(100.0));
                        ui.set_min_height(86.0);
                        let gpu_title = info_opt
                            .and_then(|i| i.gpu_name.as_deref())
                            .unwrap_or("独立显卡");
                        ui.horizontal(|ui| {
                            icons::render_svg(ui, "gpu_tile", icons::SVG_GPU, Vec2::splat(13.0), p.text_muted);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(gpu_title)
                                        .color(p.text_muted)
                                        .size(11.0),
                                )
                                .truncate(true),
                            )
                            .on_hover_text(gpu_title);
                        });
                        ui.add_space(4.0);
                        if let Some(info) = info_opt {
                            if info.gpu_d3cold {
                                ui.horizontal(|ui| {
                                    icons::render_status_dot(ui, p.accent_green, 3.0);
                                    ui.label(
                                        RichText::new("0W 休眠")
                                            .color(p.accent_green)
                                            .monospace()
                                            .strong()
                                            .size(21.0),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("PCIe RTD3 深度断电待机")
                                        .color(p.text_secondary)
                                        .size(11.0),
                                );
                            } else {
                                let (_, temp_color) = classify_gpu_temp_for(info.gpu_temp_c, p);
                                let temp_num = info
                                    .gpu_temp_c
                                    .map(|t| format!("{t}°C"))
                                    .unwrap_or_else(|| "--°C".to_string());
                                let word = temp_status_word(info.gpu_temp_c, "清凉");
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(temp_num)
                                            .color(temp_color)
                                            .monospace()
                                            .strong()
                                            .size(21.0),
                                    );
                                    if !word.is_empty() {
                                        ui.label(RichText::new(word).color(temp_color).size(11.5));
                                    }
                                });
                                ui.add_space(4.0);
                                let p_str = format_gpu_power(info.gpu_power_w);
                                ui.label(
                                    RichText::new(p_str)
                                        .color(p.text_secondary)
                                        .monospace()
                                        .size(11.0),
                                );
                            }
                        } else {
                            ui.label(RichText::new("读取中...").color(p.text_muted).size(13.0));
                        }
                    });

                // 3. Fans & Power Tile
                egui::Frame::none()
                    .fill(p.bg_card_subtle)
                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                    .rounding(theme::ROUNDING_CARD)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                    .show(&mut columns[2], |ui| {
                        ui.set_width((ui.available_width()).max(100.0));
                        ui.set_min_height(86.0);
                        ui.horizontal(|ui| {
                            icons::render_svg(ui, "fan_tile", icons::SVG_FAN, Vec2::splat(13.0), p.text_muted);
                            ui.label(RichText::new("散热与供电").color(p.text_muted).size(11.0));
                        });
                        ui.add_space(4.0);
                        if let Some(info) = info_opt {
                            let is_boost = info.fan_boost == Some(true);
                            let primary_rpm = match (info.fan1_rpm, info.fan2_rpm) {
                                (Some(f1), Some(f2)) => format!("{f1} / {f2}"),
                                (Some(f1), None) => format!("{f1}"),
                                (None, Some(f2)) => format!("{f2}"),
                                _ if is_boost => "100%".to_string(),
                                _ => "自动".to_string(),
                            };
                            let rpm_color = if is_boost {
                                p.accent_orange
                            } else {
                                p.accent_text
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(primary_rpm)
                                        .color(rpm_color)
                                        .monospace()
                                        .strong()
                                        .size(21.0),
                                );
                                if info.fan1_rpm.is_some() || info.fan2_rpm.is_some() {
                                    ui.label(RichText::new("RPM").color(p.text_muted).size(11.0));
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let (dot, pwr) = if info.ac_online {
                                    (p.accent_green, "原装适配器供电")
                                } else {
                                    (p.accent_orange, "正在使用电池")
                                };
                                icons::render_status_dot(ui, dot, 2.5);
                                ui.label(RichText::new(pwr).color(p.text_secondary).size(11.0));
                                if is_boost {
                                    ui.label(
                                        RichText::new("· 强冷中")
                                            .color(p.accent_orange)
                                            .size(11.0),
                                    );
                                }
                            });
                        } else {
                            ui.label(RichText::new("读取中...").color(p.text_muted).size(13.0));
                        }
                    });
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_telemetry_pure_functions() {
        // CPU PL formatting
        assert_eq!(format_cpu_pl(Some(75.0), Some(90.0)), "PL1: 75W | PL2: 90W");
        assert_eq!(format_cpu_pl(Some(105.0), None), "PL1: 105W | PL2: --W");
        assert_eq!(format_cpu_pl(None, None), "PL1: --W | PL2: --W");

        // CPU & GPU Temperature Classification
        let (cpu_str, cpu_color) = classify_cpu_temp(Some(85));
        assert_eq!(cpu_str, "85°C (高温)");
        assert_eq!(cpu_color, theme::ACCENT_RED);

        let (cpu_str_warn, cpu_color_warn) = classify_cpu_temp(Some(70));
        assert_eq!(cpu_str_warn, "70°C (温热)");
        assert_eq!(cpu_color_warn, theme::ACCENT_ORANGE);

        let (cpu_str_norm, cpu_color_norm) = classify_cpu_temp(Some(55));
        assert_eq!(cpu_str_norm, "55°C (正常)");
        assert_eq!(cpu_color_norm, theme::ACCENT_CYAN);

        let (gpu_str_cool, gpu_color_cool) = classify_gpu_temp(Some(45));
        assert_eq!(gpu_str_cool, "45°C (清凉)");
        assert_eq!(gpu_color_cool, theme::ACCENT_CYAN);

        let (none_str, none_color) = classify_cpu_temp(None);
        assert_eq!(none_str, "--°C");
        assert_eq!(none_color, theme::TEXT_MUTED);

        // Fan RPM and Boost formatting
        assert_eq!(format_fan_status(Some(2400), Some(2600), Some(false)), "F1: 2400 | F2: 2600 RPM");
        assert_eq!(format_fan_status(Some(3000), None, Some(false)), "F1: 3000 RPM");
        assert_eq!(format_fan_status(None, None, Some(true)), "双风扇 100% 满速强冷");
        assert_eq!(format_fan_status(None, None, Some(false)), "EC 固件智能调速");

        // GPU Power formatting
        assert_eq!(format_gpu_power(Some(140.0)), "活跃 · 功耗上限 140W");
        assert_eq!(format_gpu_power(Some(0.0)), "活跃 · 基础功耗释放");
        assert_eq!(format_gpu_power(None), "活跃 · 基础功耗释放");
    }
}
