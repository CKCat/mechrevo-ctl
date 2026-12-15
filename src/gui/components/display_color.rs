//! Display color enhancement sliders, presets, vector preview bar, and WCS ICC calibration UI.

use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

use crate::backend::windows::color::{
    ColorPreset, DisplayColorSettings, IccProfileEntry, build_saturation_matrix,
    kelvin_to_rgb_gains,
};
use crate::gui::components::render_pill_button;
use crate::gui::icons;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

#[allow(clippy::too_many_arguments)]
pub fn render_display_color_tab(
    ui: &mut egui::Ui,
    settings: &mut DisplayColorSettings,
    active_icc: Option<&str>,
    icc_profiles: &[IccProfileEntry],
    selected_icc_idx: &mut usize,
    action_tx: &Sender<IpcAction>,
) {
    render_enhancement_card(ui, settings, action_tx);
    ui.add_space(theme::SPACING_SECTION);
    render_icc_card(
        ui,
        active_icc,
        icc_profiles,
        selected_icc_idx,
        action_tx,
    );
}

fn render_enhancement_card(
    ui: &mut egui::Ui,
    settings: &mut DisplayColorSettings,
    action_tx: &Sender<IpcAction>,
) {
    let mut dirty = false;

    egui::Frame::none()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::render_svg(
                    ui,
                    "color_enhance",
                    icons::SVG_ACTIVITY,
                    Vec2::splat(15.0),
                    theme::ACCENT_CYAN,
                );
                ui.label(
                    RichText::new("显示色彩增强 (DISPLAY COLOR ENHANCEMENT)")
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("恢复默认").clicked() {
                        settings.apply_preset(ColorPreset::Standard);
                        dirty = true;
                    }
                    ui.add_space(6.0);
                    let mut enabled = settings.enabled;
                    if ui.checkbox(&mut enabled, "启用色彩增强").changed() {
                        settings.enabled = enabled;
                        dirty = true;
                    }
                });
            });
            ui.add_space(8.0);

            // Preset chips
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("场景模式:")
                        .color(theme::TEXT_PRIMARY)
                        .size(12.5),
                );
                for preset in [
                    ColorPreset::Standard,
                    ColorPreset::Vivid,
                    ColorPreset::Gaming,
                    ColorPreset::Movie,
                    ColorPreset::Reading,
                ] {
                    if render_pill_button(
                        ui,
                        preset.display_zh(),
                        settings.preset == preset,
                        theme::ACCENT_CYAN,
                    ) {
                        settings.apply_preset(preset);
                        dirty = true;
                    }
                }
                if settings.preset == ColorPreset::Custom {
                    icons::render_badge(
                        ui,
                        "自定义参数",
                        Color32::from_rgb(20, 46, 62),
                        theme::ACCENT_CYAN,
                        None,
                    );
                }
            });
            ui.add_space(10.0);

            // Live simulated color strip preview (pure vector, zero image bloat)
            render_color_preview_bar(ui, settings);
            ui.add_space(10.0);

            // 7 parameter sliders
            let mut slider_changed = false;
            ui.columns(2, |cols| {
                cols[0].vertical(|ui| {
                    slider_changed |= labeled_int_slider(
                        ui,
                        "亮度",
                        &mut settings.brightness,
                        -50..=50,
                        "",
                    );
                    slider_changed |= labeled_u32_slider(
                        ui,
                        "色温",
                        &mut settings.color_temp_k,
                        3500..=10000,
                        " K",
                    );
                    slider_changed |= labeled_u32_slider(
                        ui,
                        "颜色饱和度",
                        &mut settings.saturation_percent,
                        0..=200,
                        "%",
                    );
                    slider_changed |= labeled_gamma_slider(ui, &mut settings.gamma);
                });

                cols[1].vertical(|ui| {
                    slider_changed |= labeled_u32_slider(
                        ui,
                        "红色增益",
                        &mut settings.red_percent,
                        50..=150,
                        "%",
                    );
                    slider_changed |= labeled_u32_slider(
                        ui,
                        "绿色增益",
                        &mut settings.green_percent,
                        50..=150,
                        "%",
                    );
                    slider_changed |= labeled_u32_slider(
                        ui,
                        "蓝色增益",
                        &mut settings.blue_percent,
                        50..=150,
                        "%",
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("注：色彩增强通过硬件 16-bit Gamma LUT 与 DWM 色彩矩阵实时生效，不修改文件，点击「恢复默认」可随时还原。")
                            .color(theme::TEXT_MUTED)
                            .size(10.5),
                    );
                });
            });

            if slider_changed {
                settings.enabled = true;
                settings.preset = ColorPreset::Custom;
                dirty = true;
            }
        });

    if dirty {
        let _ = action_tx.send(IpcAction::ApplyDisplayColor(settings.clamped()));
    }
}

fn labeled_int_slider(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    suffix: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new(label).size(12.0)));
        let resp = ui.add(egui::Slider::new(val, range).suffix(suffix).clamp_to_range(true));
        if resp.changed() {
            changed = true;
        }
    });
    changed
}

fn labeled_u32_slider(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    suffix: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new(label).size(12.0)));
        let resp = ui.add(egui::Slider::new(val, range).suffix(suffix).clamp_to_range(true));
        if resp.changed() {
            changed = true;
        }
    });
    changed
}

fn labeled_gamma_slider(ui: &mut egui::Ui, gamma: &mut f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new("伽马").size(12.0)));
        let resp = ui.add(
            egui::Slider::new(gamma, 0.50..=2.50)
                .fixed_decimals(2)
                .step_by(0.05)
                .clamp_to_range(true),
        );
        if resp.changed() {
            changed = true;
        }
    });
    changed
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - (i as f32);
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

fn preview_color(base: (f32, f32, f32), s: &DisplayColorSettings) -> Color32 {
    if !s.enabled {
        return Color32::from_rgb(
            (base.0 * 255.0).round() as u8,
            (base.1 * 255.0).round() as u8,
            (base.2 * 255.0).round() as u8,
        );
    }
    let m = build_saturation_matrix(s);
    let r_sat = (base.0 * m[0] + base.1 * m[5] + base.2 * m[10]).clamp(0.0, 1.0);
    let g_sat = (base.0 * m[1] + base.1 * m[6] + base.2 * m[11]).clamp(0.0, 1.0);
    let b_sat = (base.0 * m[2] + base.1 * m[7] + base.2 * m[12]).clamp(0.0, 1.0);

    let inv_gamma = 1.0 / s.gamma.clamp(0.50, 2.50);
    let bright = (s.brightness as f32) * 0.004;
    let (kr, kg, kb) = kelvin_to_rgb_gains(s.color_temp_k);
    let gr = kr * (s.red_percent as f32 / 100.0);
    let gg = kg * (s.green_percent as f32 / 100.0);
    let gb = kb * (s.blue_percent as f32 / 100.0);

    let r = (r_sat.powf(inv_gamma) * gr + bright).clamp(0.0, 1.0);
    let g = (g_sat.powf(inv_gamma) * gg + bright).clamp(0.0, 1.0);
    let b = (b_sat.powf(inv_gamma) * gb + bright).clamp(0.0, 1.0);

    Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

fn render_color_preview_bar(ui: &mut egui::Ui, settings: &DisplayColorSettings) {
    let width = ui.available_width().max(200.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    const STEPS: usize = 48;
    let step_w = rect.width() / (STEPS as f32);
    let painter = ui.painter();
    for i in 0..STEPS {
        let t = (i as f32) / ((STEPS - 1) as f32);
        // First 70% smooth spectrum, last 30% neutral grayscale ramp for gamma/white-point inspection.
        let base = if t < 0.70 {
            hsv_to_rgb(t / 0.70, 0.85, 0.92)
        } else {
            let lum = (t - 0.70) / 0.30;
            (lum, lum, lum)
        };
        let color = preview_color(base, settings);
        let x0 = rect.left() + (i as f32) * step_w;
        let seg = egui::Rect::from_min_max(
            egui::pos2(x0, rect.top()),
            egui::pos2((x0 + step_w + 0.5).min(rect.right()), rect.bottom()),
        );
        painter.rect_filled(seg, 0.0, color);
    }
    painter.rect_stroke(
        rect,
        theme::ROUNDING_CONTROL,
        Stroke::new(1.0_f32, theme::BORDER_CARD),
    );
}

fn render_icc_card(
    ui: &mut egui::Ui,
    active_icc: Option<&str>,
    icc_profiles: &[IccProfileEntry],
    selected_icc_idx: &mut usize,
    action_tx: &Sender<IpcAction>,
) {
    egui::Frame::none()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("屏幕 ICC 色彩校正 (WCS ICC PROFILE)")
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if render_pill_button(ui, "重新扫描", false, theme::ACCENT_CYAN) {
                        let _ = action_tx.send(IpcAction::FetchColorState);
                    }
                    ui.add_space(6.0);
                    let badge = active_icc.unwrap_or("系统默认 (未指定)");
                    icons::render_badge(
                        ui,
                        badge,
                        if active_icc.is_some() {
                            Color32::from_rgb(20, 83, 45)
                        } else {
                            theme::BTN_INACTIVE_BG
                        },
                        if active_icc.is_some() {
                            Color32::from_rgb(187, 247, 208)
                        } else {
                            theme::TEXT_SECONDARY
                        },
                        None,
                    );
                });
            });
            ui.add_space(8.0);

            if icc_profiles.is_empty() {
                ui.label(
                    RichText::new("未在备份目录 (C:\\ProgramData\\mechrevo\\oem_backup\\ICCProfile) 或 Windows 颜色库中发现非空 .icm/.icc 文件。")
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
                return;
            }

            if *selected_icc_idx >= icc_profiles.len() {
                *selected_icc_idx = 0;
            }
            let selected = &icc_profiles[*selected_icc_idx];

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("选择校色文件:")
                        .color(theme::TEXT_PRIMARY)
                        .size(12.5),
                );
                egui::ComboBox::from_id_source("icc_profile_selector")
                    .selected_text(&selected.name)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (idx, item) in icc_profiles.iter().enumerate() {
                            let label = format!("{} ({:.1} KB)", item.name, item.size_bytes as f64 / 1024.0);
                            if ui.selectable_label(*selected_icc_idx == idx, label).clicked() {
                                *selected_icc_idx = idx;
                            }
                        }
                    });

                if ui.button("应用校色文件").clicked() {
                    let _ = action_tx.send(IpcAction::ApplyIccProfile(selected.path.clone()));
                }
                if let Some(active_name) = active_icc {
                    if ui.button("移除当前校色").clicked() {
                        let _ = action_tx.send(IpcAction::ClearIccProfile(active_name.to_string()));
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("文件来源: {}", selected.path))
                    .color(theme::TEXT_MUTED)
                    .size(11.0),
            );
        });
}
