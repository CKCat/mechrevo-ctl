//! Device & Display tab (MUX switch, display refresh rate, fast switches, Windows devices).

use std::sync::mpsc::Sender;

use eframe::egui::{self, Margin, RichText, Stroke, Vec2};

use crate::backend::windows::display::{DisplayPrefs, DisplayRefreshInfo};
use crate::backend::{HardwareSwitch, HardwareSwitchesState, MuxMode};
use crate::gui::components::{render_section_surface, render_toggle_switch};
use crate::gui::icons;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

#[allow(clippy::too_many_arguments)]
pub fn render_general_tab(
    ui: &mut egui::Ui,
    mux_mode: Option<MuxMode>,
    mux_error: Option<&str>,
    switches: &HardwareSwitchesState,
    display_info: Option<&DisplayRefreshInfo>,
    display_prefs: &mut DisplayPrefs,
    action_tx: &Sender<IpcAction>,
) {
    render_mux_card(ui, mux_mode, mux_error, action_tx);
    ui.add_space(theme::SPACING_SECTION);

    render_refresh_card(ui, display_info, display_prefs, action_tx);
    ui.add_space(theme::SPACING_SECTION);

    render_switch_grid_card(
        ui,
        "快捷功能开关",
        &[
            (
                HardwareSwitch::WinLock,
                switches.win_lock,
                "全屏游戏时屏蔽 Win 键防止误触切出",
            ),
            (
                HardwareSwitch::FnLock,
                switches.fn_lock,
                "锁定 F1-F12 默认作为功能热键触发",
            ),
            (
                HardwareSwitch::NumLock,
                switches.num_lock,
                "切换右侧数字小键盘输入锁定状态",
            ),
            (
                HardwareSwitch::UsbCharger,
                switches.usb_charger,
                "关机或休眠状态下继续为 USB 外设供电",
            ),
            (
                HardwareSwitch::AcRecovery,
                switches.ac_recovery,
                "断电后重新接通电源适配器时自动开机",
            ),
        ],
        action_tx,
    );
    ui.add_space(theme::SPACING_SECTION);

    render_switch_grid_card(
        ui,
        "设备开关控制",
        &[
            (
                HardwareSwitch::Wifi,
                switches.wifi,
                "启用或关闭无线网卡 WLAN 射频",
            ),
            (
                HardwareSwitch::Bluetooth,
                switches.bluetooth,
                "启用或关闭蓝牙主控适配器",
            ),
            (
                HardwareSwitch::Camera,
                switches.camera,
                "控制 EC 电子快门并同步启用/禁用摄像头",
            ),
            (
                HardwareSwitch::Touchpad,
                switches.touchpad,
                "开启或锁定内置触控板响应",
            ),
        ],
        action_tx,
    );
}

fn render_mux_card(
    ui: &mut egui::Ui,
    mux_mode: Option<MuxMode>,
    mux_error: Option<&str>,
    action_tx: &Sender<IpcAction>,
) {
    render_section_surface(
        ui,
        "双显三模",
        |ui| {
            let p = theme::of(ui);
            if let Some(mode) = mux_mode {
                icons::render_badge(
                    ui,
                    mode.display_zh(),
                    p.accent_cyan,
                    p.text_on_accent,
                    None,
                );
            } else {
                icons::render_badge(
                    ui,
                    "需服务/管理员权限",
                    p.btn_inactive_bg,
                    p.text_secondary,
                    None,
                );
            }
        },
        |ui| {
            let p = theme::of(ui);
            let modes = [
                (
                    MuxMode::DgpuOnly,
                    "独显直连",
                    "由 NVIDIA 独显直接输出屏幕，最低延迟与最高帧率",
                ),
                (
                    MuxMode::Hybrid,
                    "混合输出",
                    "日常动态调度核显与独显，兼顾图形性能与续航",
                ),
                (
                    MuxMode::IgpuOnly,
                    "核显模式",
                    "屏蔽独显仅使用核显输出，最大化移动电池续航",
                ),
            ];

            ui.columns(3, |cols| {
                for (idx, (mode, title, desc)) in modes.iter().enumerate() {
                    let is_active = mux_mode == Some(*mode);
                    let col_w = cols[idx].available_width();
                    let tile_id = cols[idx].make_persistent_id(("mux_tile", mode.as_slug()));
                    let mut hovered = false;
                    if let Some(prev_rect) =
                        cols[idx].ctx().memory(|m| m.data.get_temp::<egui::Rect>(tile_id))
                    {
                        hovered = cols[idx]
                            .interact(prev_rect, tile_id.with("hover_probe"), egui::Sense::hover())
                            .hovered();
                    }

                    let bg = if is_active {
                        p.accent_tint_bg
                    } else if hovered {
                        p.btn_hovered_bg
                    } else {
                        p.bg_card_subtle
                    };
                    let stroke = if is_active {
                        Stroke::new(1.5_f32, p.accent_cyan)
                    } else if hovered {
                        Stroke::new(1.0_f32, p.border_control)
                    } else {
                        Stroke::new(1.0_f32, p.border_subtle)
                    };

                    let res = egui::Frame::none()
                        .fill(bg)
                        .stroke(stroke)
                        .rounding(theme::ROUNDING_CARD)
                        .inner_margin(Margin::symmetric(12.0, 10.0))
                        .show(&mut cols[idx], |ui| {
                            ui.set_width((col_w - 26.0).max(110.0));
                            ui.set_min_height(62.0);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*title)
                                            .color(if is_active {
                                                p.accent_text
                                            } else {
                                                p.text_primary
                                            })
                                            .strong()
                                            .size(13.0),
                                    )
                                    .selectable(false),
                                );
                                if is_active {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            icons::render_svg(
                                                ui,
                                                "mux_chk",
                                                icons::SVG_CHECK,
                                                Vec2::splat(13.0),
                                                p.accent_text,
                                            );
                                        },
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(*desc)
                                        .color(p.text_secondary)
                                        .size(11.0),
                                )
                                .wrap(true)
                                .selectable(false),
                            );
                        });

                    let rect = res.response.rect;
                    cols[idx].ctx().memory_mut(|m| m.data.insert_temp(tile_id, rect));
                    let interact = cols[idx].interact(rect, tile_id, egui::Sense::click());
                    if interact.has_focus() && cols[idx].is_rect_visible(rect) {
                        cols[idx].painter().rect_stroke(
                            rect.expand(1.5),
                            theme::ROUNDING_CARD,
                            Stroke::new(1.5_f32, p.accent_text),
                        );
                    }
                    if interact.hovered() {
                        cols[idx]
                            .ctx()
                            .set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if interact.clicked() {
                        let _ = action_tx.send(IpcAction::SetMux(*mode));
                    }
                }
            });

            ui.add_space(8.0);
            if let Some(err) = mux_error {
                let svc_name = if cfg!(windows) {
                    "MechrevoCtld"
                } else {
                    "mechrevo-ctld"
                };
                ui.label(
                    RichText::new(format!(
                        "提示: 当前未能读取双显状态 ({err})，请确保 {svc_name} 服务正在运行。"
                    ))
                    .color(p.accent_orange)
                    .size(11.0),
                );
            } else {
                ui.label(
                    RichText::new("修改显卡输出模式后需重启电脑生效。")
                        .color(p.text_muted)
                        .size(11.0),
                )
                .on_hover_text("设置写入 UEFI UniWillVariable；首次修改会自动备份出厂 NVRAM。");
            }
        },
    );
}

fn render_refresh_card(
    ui: &mut egui::Ui,
    display_info: Option<&DisplayRefreshInfo>,
    display_prefs: &mut DisplayPrefs,
    action_tx: &Sender<IpcAction>,
) {
    render_section_surface(
        ui,
        "屏幕刷新率",
        |ui| {
            let p = theme::of(ui);
            if let Some(info) = display_info {
                icons::render_badge(
                    ui,
                    &format!("{}×{} · {} Hz", info.width, info.height, info.current_hz),
                    p.btn_inactive_bg,
                    p.accent_text,
                    None,
                );
            }
        },
        |ui| {
            let p = theme::of(ui);
            let Some(info) = display_info else {
                ui.label(
                    RichText::new("暂未获取主屏幕刷新率列表")
                        .color(p.text_muted)
                        .size(11.5),
                );
                return;
            };

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("主屏幕刷新率")
                        .color(p.text_primary)
                        .size(12.5),
                );
                ui.add_space(6.0);
                let selected_label = format!("{} Hz", info.current_hz);
                egui::ComboBox::from_id_source("primary_refresh_rate_combo")
                    .selected_text(selected_label)
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for &hz in &info.supported_hz {
                            let label = format!("{hz} Hz");
                            let is_cur = hz == info.current_hz;
                            if ui.selectable_label(is_cur, label).clicked() && !is_cur {
                                display_prefs.preferred_ac_hz = Some(hz);
                                let _ = display_prefs.save_default();
                                let _ = action_tx.send(IpcAction::SetRefreshRate(hz));
                            }
                        }
                    });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_resp =
                        render_toggle_switch(ui, display_prefs.auto_refresh_dc, true);
                    if toggle_resp.clicked() {
                        display_prefs.auto_refresh_dc = !display_prefs.auto_refresh_dc;
                        if display_prefs.auto_refresh_dc && display_prefs.preferred_ac_hz.is_none()
                        {
                            display_prefs.preferred_ac_hz = info.supported_hz.last().copied();
                        }
                        let _ = display_prefs.save_default();
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("电池模式自动降刷")
                            .color(p.text_secondary)
                            .size(12.0),
                    )
                    .on_hover_text("拔掉适配器时自动切换至最低刷新率省电，接通电源后自动恢复");
                });
            });
        },
    );
}

fn render_switch_grid_card(
    ui: &mut egui::Ui,
    title: &str,
    items: &[(HardwareSwitch, Option<bool>, &str)],
    action_tx: &Sender<IpcAction>,
) {
    render_section_surface(
        ui,
        title,
        |_| {},
        |ui| {
            for (row_idx, pair) in items.chunks(2).enumerate() {
                if row_idx > 0 {
                    ui.add_space(8.0);
                }
                ui.columns(2, |cols| {
                    for (idx, (sw, state_opt, desc)) in pair.iter().enumerate() {
                        render_switch_tile(&mut cols[idx], *sw, *state_opt, desc, action_tx);
                    }
                });
            }
        },
    );
}

fn render_switch_tile(
    ui: &mut egui::Ui,
    switch: HardwareSwitch,
    state_opt: Option<bool>,
    desc: &str,
    action_tx: &Sender<IpcAction>,
) {
    let p = theme::of(ui);
    let is_on = state_opt == Some(true);
    let col_w = ui.available_width();

    egui::Frame::none()
        .fill(p.bg_card_subtle)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(theme::ROUNDING_CARD)
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_width((col_w - 26.0).max(160.0));
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_resp = render_toggle_switch(ui, is_on, true);
                    if toggle_resp.clicked() {
                        let _ = action_tx.send(IpcAction::SetSwitch(switch, !is_on));
                    }
                    if state_opt.is_none() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("未读取")
                                .color(p.text_muted)
                                .size(10.5),
                        );
                    }

                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(switch.display_zh())
                                    .color(p.text_primary)
                                    .strong()
                                    .size(12.5),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(desc)
                                        .color(p.text_muted)
                                        .size(11.0),
                                )
                                .wrap(true),
                            );
                        });
                    });
                });
            });
        });
}
