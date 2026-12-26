//! Display color enhancement sliders, smooth 256-step calibration preview bar, and WCS ICC UI.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

use crate::backend::windows::color::{
    ColorPreset, DisplayColorSettings, IccProfileEntry, build_saturation_matrix,
    kelvin_to_rgb_gains,
};
use crate::gui::components::{
    render_pill_button, render_primary_button, render_secondary_button, render_section_surface,
    render_toggle_switch,
};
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

const COLOR_DRAG_SEND_INTERVAL: Duration = Duration::from_millis(50);

fn render_enhancement_card(
    ui: &mut egui::Ui,
    settings: &mut DisplayColorSettings,
    action_tx: &Sender<IpcAction>,
) {
    let mut dirty_immediate = false;
    let mut slider_changed = false;
    let mut slider_stopped = false;
    let mut reset_clicked = false;
    let mut toggle_clicked = false;
    let initial_enabled = settings.enabled;

    render_section_surface(
        ui,
        "显示色彩增强",
        |ui| {
            let p = theme::of(ui);
            if render_secondary_button(ui, "恢复默认").clicked() {
                reset_clicked = true;
            }
            ui.add_space(8.0);
            if render_toggle_switch(ui, initial_enabled, true).clicked() {
                toggle_clicked = true;
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("启用增强")
                    .color(p.text_secondary)
                    .size(12.0),
            );
        },
        |ui| {
            let p = theme::of(ui);
            // Preset chips
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.label(
                    RichText::new("场景预设")
                        .color(p.text_secondary)
                        .size(12.0),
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
                        p.accent_cyan,
                    ) {
                        settings.apply_preset(preset);
                        dirty_immediate = true;
                    }
                }
                if settings.preset == ColorPreset::Custom {
                    icons::render_badge(
                        ui,
                        "自定义",
                        p.accent_tint_bg,
                        p.accent_text,
                        None,
                    );
                }
            });
            ui.add_space(10.0);

            // Smooth 256-step spectrum + grayscale calibration strip
            render_color_preview_bar(ui, settings);
            ui.add_space(12.0);

            // 7 responsive full-column sliders
            ui.columns(2, |cols| {
                let col_w0 = cols[0].available_width();
                let slider_w0 = (col_w0 - 148.0).clamp(110.0, 260.0);
                cols[0].vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let (c, s) = labeled_int_slider(
                        ui,
                        "亮度",
                        &mut settings.brightness,
                        -50..=50,
                        "",
                        slider_w0,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    let (c, s) = labeled_u32_slider(
                        ui,
                        "色温",
                        &mut settings.color_temp_k,
                        3500..=10000,
                        " K",
                        slider_w0,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    let (c, s) = labeled_u32_slider(
                        ui,
                        "饱和度",
                        &mut settings.saturation_percent,
                        0..=200,
                        "%",
                        slider_w0,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    let (c, s) = labeled_gamma_slider(ui, &mut settings.gamma, slider_w0);
                    slider_changed |= c;
                    slider_stopped |= s;
                });

                let col_w1 = cols[1].available_width();
                let slider_w1 = (col_w1 - 148.0).clamp(110.0, 260.0);
                cols[1].vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let (c, s) = labeled_u32_slider(
                        ui,
                        "红色增益",
                        &mut settings.red_percent,
                        50..=150,
                        "%",
                        slider_w1,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    let (c, s) = labeled_u32_slider(
                        ui,
                        "绿色增益",
                        &mut settings.green_percent,
                        50..=150,
                        "%",
                        slider_w1,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    let (c, s) = labeled_u32_slider(
                        ui,
                        "蓝色增益",
                        &mut settings.blue_percent,
                        50..=150,
                        "%",
                        slider_w1,
                    );
                    slider_changed |= c;
                    slider_stopped |= s;
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("实时调节屏幕色温、伽马与饱和度，不修改磁盘校色文件。")
                            .color(p.text_muted)
                            .size(11.0),
                    )
                    .on_hover_text("底层通过 16-bit Gamma LUT 与 DWM 色彩矩阵实时生效。");
                });
            });

            if slider_changed || slider_stopped {
                settings.enabled = true;
                settings.preset = ColorPreset::Custom;
            }
        },
    );

    if reset_clicked {
        settings.apply_preset(ColorPreset::Standard);
        dirty_immediate = true;
    } else if toggle_clicked {
        settings.enabled = !settings.enabled;
        dirty_immediate = true;
    }

    let throttle_id = egui::Id::new("display_color_last_send_at");
    let now = Instant::now();
    let should_send = if dirty_immediate || slider_stopped {
        true
    } else if slider_changed {
        let last = ui.ctx().memory(|m| m.data.get_temp::<Instant>(throttle_id));
        last.is_none_or(|t| now.duration_since(t) >= COLOR_DRAG_SEND_INTERVAL)
    } else {
        false
    };

    if should_send {
        ui.ctx().memory_mut(|m| m.data.insert_temp(throttle_id, now));
        let _ = action_tx.send(IpcAction::ApplyDisplayColor(settings.clamped()));
    }
}

fn labeled_int_slider(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    suffix: &str,
    slider_width: f32,
) -> (bool, bool) {
    let p = theme::of(ui);
    let mut changed = false;
    let mut stopped = false;
    ui.horizontal(|ui| {
        ui.add_sized(
            [68.0, 20.0],
            egui::Label::new(
                RichText::new(label)
                    .color(p.text_secondary)
                    .size(12.0),
            ),
        );
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = slider_width;
            let resp = ui.add(
                egui::Slider::new(val, range)
                    .suffix(suffix)
                    .clamp_to_range(true),
            );
            changed = resp.changed();
            stopped = resp.drag_stopped();
        });
    });
    (changed, stopped)
}

fn labeled_u32_slider(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    suffix: &str,
    slider_width: f32,
) -> (bool, bool) {
    let p = theme::of(ui);
    let mut changed = false;
    let mut stopped = false;
    ui.horizontal(|ui| {
        ui.add_sized(
            [68.0, 20.0],
            egui::Label::new(
                RichText::new(label)
                    .color(p.text_secondary)
                    .size(12.0),
            ),
        );
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = slider_width;
            let resp = ui.add(
                egui::Slider::new(val, range)
                    .suffix(suffix)
                    .clamp_to_range(true),
            );
            changed = resp.changed();
            stopped = resp.drag_stopped();
        });
    });
    (changed, stopped)
}

fn labeled_gamma_slider(ui: &mut egui::Ui, gamma: &mut f32, slider_width: f32) -> (bool, bool) {
    let p = theme::of(ui);
    let mut changed = false;
    let mut stopped = false;
    ui.horizontal(|ui| {
        ui.add_sized(
            [68.0, 20.0],
            egui::Label::new(
                RichText::new("伽马")
                    .color(p.text_secondary)
                    .size(12.0),
            ),
        );
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = slider_width;
            let resp = ui.add(
                egui::Slider::new(gamma, 0.50..=2.50)
                    .fixed_decimals(2)
                    .step_by(0.05)
                    .clamp_to_range(true),
            );
            changed = resp.changed();
            stopped = resp.drag_stopped();
        });
    });
    (changed, stopped)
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

/// Precomputed per-frame color transform constants hoisted outside the 256-step preview loop.
#[derive(Clone, Copy, Debug)]
struct ColorPreviewTransform {
    enabled: bool,
    matrix: [f32; 25],
    inv_gamma: f32,
    bright: f32,
    gains: (f32, f32, f32),
}

impl ColorPreviewTransform {
    fn from_settings(s: &DisplayColorSettings) -> Self {
        if !s.enabled {
            return Self {
                enabled: false,
                matrix: [0.0; 25],
                inv_gamma: 1.0,
                bright: 0.0,
                gains: (1.0, 1.0, 1.0),
            };
        }
        let matrix = build_saturation_matrix(s);
        let inv_gamma = 1.0 / s.gamma.clamp(0.50, 2.50);
        let bright = (s.brightness as f32) * 0.004;
        let (kr, kg, kb) = kelvin_to_rgb_gains(s.color_temp_k);
        let gains = (
            kr * (s.red_percent as f32 / 100.0),
            kg * (s.green_percent as f32 / 100.0),
            kb * (s.blue_percent as f32 / 100.0),
        );
        Self {
            enabled: true,
            matrix,
            inv_gamma,
            bright,
            gains,
        }
    }

    fn apply(&self, base: (f32, f32, f32)) -> Color32 {
        if !self.enabled {
            return Color32::from_rgb(
                (base.0 * 255.0).round() as u8,
                (base.1 * 255.0).round() as u8,
                (base.2 * 255.0).round() as u8,
            );
        }
        let m = &self.matrix;
        let r_sat = (base.0 * m[0] + base.1 * m[5] + base.2 * m[10]).clamp(0.0, 1.0);
        let g_sat = (base.0 * m[1] + base.1 * m[6] + base.2 * m[11]).clamp(0.0, 1.0);
        let b_sat = (base.0 * m[2] + base.1 * m[7] + base.2 * m[12]).clamp(0.0, 1.0);

        let r = (r_sat.powf(self.inv_gamma) * self.gains.0 + self.bright).clamp(0.0, 1.0);
        let g = (g_sat.powf(self.inv_gamma) * self.gains.1 + self.bright).clamp(0.0, 1.0);
        let b = (b_sat.powf(self.inv_gamma) * self.gains.2 + self.bright).clamp(0.0, 1.0);

        Color32::from_rgb(
            (r * 255.0).round() as u8,
            (g * 255.0).round() as u8,
            (b * 255.0).round() as u8,
        )
    }
}

fn render_color_preview_bar(ui: &mut egui::Ui, settings: &DisplayColorSettings) {
    let width = ui.available_width().max(200.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let xform = ColorPreviewTransform::from_settings(settings);
    const STEPS: usize = 256;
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
        let color = xform.apply(base);
        let x0 = rect.left() + (i as f32) * step_w;
        let seg = egui::Rect::from_min_max(
            egui::pos2(x0, rect.top()),
            egui::pos2((x0 + step_w + 0.6).min(rect.right()), rect.bottom()),
        );
        painter.rect_filled(seg, 0.0, color);
    }
    painter.rect_stroke(
        rect,
        theme::ROUNDING_CONTROL,
        Stroke::new(1.0_f32, theme::of(ui).spectrum_border),
    );
}

fn render_icc_card(
    ui: &mut egui::Ui,
    active_icc: Option<&str>,
    icc_profiles: &[IccProfileEntry],
    selected_icc_idx: &mut usize,
    action_tx: &Sender<IpcAction>,
) {
    render_section_surface(
        ui,
        "屏幕 ICC 校色",
        |ui| {
            let p = theme::of(ui);
            let (badge, bg, fg) = match active_icc {
                Some(name) => (name, p.accent_cyan, p.text_on_accent),
                None => ("系统默认", p.btn_inactive_bg, p.text_secondary),
            };
            icons::render_badge(ui, badge, bg, fg, None);
        },
        |ui| {
            let p = theme::of(ui);
            if icc_profiles.is_empty() {
                let empty_hint = if cfg!(windows) {
                    "未在软件安装目录 (icc) 或 Windows 颜色库中发现非空 .icm / .icc 文件。"
                } else {
                    "未在 /usr/local/share/mechrevo-ctl/icc 或 ~/.local/share/icc 中发现非空 .icm / .icc 文件。"
                };
                ui.label(
                    RichText::new(empty_hint)
                        .color(p.text_muted)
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
                    RichText::new("配置文件")
                        .color(p.text_secondary)
                        .size(12.0),
                );
                egui::ComboBox::from_id_source("icc_profile_selector")
                    .selected_text(&selected.name)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (idx, item) in icc_profiles.iter().enumerate() {
                            let label = format!(
                                "{} ({:.1} KB)",
                                item.name,
                                item.size_bytes as f64 / 1024.0
                            );
                            if ui.selectable_label(*selected_icc_idx == idx, label).clicked() {
                                *selected_icc_idx = idx;
                            }
                        }
                    });

                if render_primary_button(ui, "应用校色").clicked() {
                    let _ = action_tx.send(IpcAction::ApplyIccProfile(selected.path.clone()));
                }
                if let Some(active_name) = active_icc {
                    if render_secondary_button(ui, "移除校色").clicked() {
                        let _ =
                            action_tx.send(IpcAction::ClearIccProfile(active_name.to_string()));
                    }
                }
            });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("来源路径: {}", selected.path))
                        .color(p.text_muted)
                        .size(11.0),
                )
                .truncate(true),
            )
            .on_hover_text(&selected.path);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_preview_transform_matches_neutral_and_reading() {
        let neutral = DisplayColorSettings::default();
        let x_neutral = ColorPreviewTransform::from_settings(&neutral);
        assert_eq!(x_neutral.apply((0.5, 0.5, 0.5)), Color32::from_rgb(128, 128, 128));

        let mut reading = DisplayColorSettings::default();
        reading.apply_preset(ColorPreset::Reading);
        let x_reading = ColorPreviewTransform::from_settings(&reading);
        let c = x_reading.apply((1.0, 1.0, 1.0));
        assert!(
            c.r() > c.b(),
            "Reading preset must warm white point (R={} > B={})",
            c.r(),
            c.b()
        );
    }
}
