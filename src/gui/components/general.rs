//! General settings & Windows hardware switches tab (MUX, refresh rate, fast switches, devices).

use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, Margin, RichText, Stroke, Vec2};

use crate::backend::windows::display::{DisplayPrefs, DisplayRefreshInfo};
use crate::backend::{HardwareSwitch, HardwareSwitchesState, MuxMode};
use crate::gui::components::render_pill_button;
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
    // Card 1: Display MUX Switch
    render_mux_card(ui, mux_mode, mux_error, action_tx);
    ui.add_space(theme::SPACING_SECTION);

    // Card 2: Screen Refresh Rate & DC Auto-Drop
    render_refresh_card(ui, display_info, display_prefs, action_tx);
    ui.add_space(theme::SPACING_SECTION);

    // Card 3: Fast Switches
    render_switch_grid_card(
        ui,
        "快速切换 (FAST SWITCHES)",
        &[
            (
                HardwareSwitch::WinLock,
                switches.win_lock,
                "游戏时屏蔽 Win 键防止误触切出",
            ),
            (
                HardwareSwitch::FnLock,
                switches.fn_lock,
                "锁定 F1-F12 默认作为功能热键",
            ),
            (
                HardwareSwitch::NumLock,
                switches.num_lock,
                "切换右侧小键盘数字输入锁定状态",
            ),
            (
                HardwareSwitch::UsbCharger,
                switches.usb_charger,
                "关机或休眠状态下继续为 USB 外设供电",
            ),
            (
                HardwareSwitch::AcRecovery,
                switches.ac_recovery,
                "关机接通电源适配器时自动开机",
            ),
        ],
        action_tx,
    );
    ui.add_space(theme::SPACING_SECTION);

    // Card 4: Windows Device Toggles
    render_switch_grid_card(
        ui,
        "WINDOWS 设备开关 (DEVICE TOGGLES)",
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
                "控制 EC 电子快门并同步禁用/启用摄像头",
            ),
            (
                HardwareSwitch::Touchpad,
                switches.touchpad,
                "锁定或恢复内置触控板响应",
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
    egui::Frame::none()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(theme::ROUNDING_CONTAINER)
        .inner_margin(theme::MARGIN_CARD)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::render_svg(
                    ui,
                    "mux_gpu",
                    icons::SVG_GPU,
                    Vec2::splat(15.0),
                    theme::TEXT_SECONDARY,
                );
                ui.label(
                    RichText::new("双显三模设置 (MUX SWITCH)")
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(mode) = mux_mode {
                        icons::render_badge(
                            ui,
                            mode.display_zh(),
                            Color32::from_rgb(8, 145, 178),
                            Color32::WHITE,
                            None,
                        );
                    } else {
                        icons::render_badge(
                            ui,
                            "需服务/管理员权限",
                            theme::BTN_INACTIVE_BG,
                            theme::TEXT_SECONDARY,
                            None,
                        );
                    }
                });
            });
            ui.add_space(8.0);

            let modes = [
                (
                    MuxMode::DgpuOnly,
                    "独显直连",
                    "由 NVIDIA 独显直接输出屏幕，最低延迟与最高帧率",
                ),
                (
                    MuxMode::Hybrid,
                    "混合输出",
                    "日常动态调度核显与独显（MSHybrid），兼顾性能与续航",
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
                    let bg = if is_active {
                        Color32::from_rgb(20, 46, 62)
                    } else {
                        theme::BG_CARD_SUBTLE
                    };
                    let stroke = if is_active {
                        Stroke::new(1.5_f32, theme::ACCENT_CYAN)
                    } else {
                        Stroke::new(1.0_f32, theme::BORDER_CARD)
                    };

                    let res = egui::Frame::none()
                        .fill(bg)
                        .stroke(stroke)
                        .rounding(theme::ROUNDING_CARD)
                        .inner_margin(Margin::symmetric(10.0, 8.0))
                        .show(&mut cols[idx], |ui| {
                            ui.set_min_height(66.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(*title)
                                        .color(if is_active {
                                            Color32::WHITE
                                        } else {
                                            theme::TEXT_PRIMARY
                                        })
                                        .strong()
                                        .size(13.0),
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
                                                theme::ACCENT_CYAN,
                                            );
                                        },
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(*desc).color(theme::TEXT_SECONDARY).size(10.5),
                                )
                                .wrap(true),
                            );
                        });

                    let interact = cols[idx].interact(
                        res.response.rect,
                        res.response.id.with(mode.as_slug()),
                        egui::Sense::click(),
                    );
                    if interact.hovered() {
                        cols[idx].ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if interact.clicked() {
                        let _ = action_tx.send(IpcAction::SetMux(*mode));
                    }
                }
            });

            ui.add_space(6.0);
            if let Some(err) = mux_error {
                ui.label(
                    RichText::new(format!(
                        "提示: 当前未能读取 UEFI NVRAM ({err})；请启动 mechrevo-ctld 服务或以管理员运行。"
                    ))
                    .color(theme::ACCENT_ORANGE)
                    .size(11.0),
                );
            } else {
                ui.label(
                    RichText::new("说明: 修改写入 UEFI UniWillVariable（首次变更自动备份出厂 NVRAM），重启电脑后生效。")
                        .color(theme::TEXT_MUTED)
                        .size(11.0),
                );
            }
        });
}

fn render_refresh_card(
    ui: &mut egui::Ui,
    display_info: Option<&DisplayRefreshInfo>,
    display_prefs: &mut DisplayPrefs,
    action_tx: &Sender<IpcAction>,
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
                    "disp_activity",
                    icons::SVG_ACTIVITY,
                    Vec2::splat(15.0),
                    theme::TEXT_SECONDARY,
                );
                ui.label(
                    RichText::new("屏幕刷新率与续航策略 (DISPLAY REFRESH)")
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(info) = display_info {
                        icons::render_badge(
                            ui,
                            &format!("{}x{} @ {} Hz", info.width, info.height, info.current_hz),
                            Color32::from_rgb(20, 83, 45),
                            Color32::from_rgb(187, 247, 208),
                            None,
                        );
                    }
                });
            });
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("选择刷新率 (Hz):")
                        .color(theme::TEXT_PRIMARY)
                        .size(12.5),
                );

                if let Some(info) = display_info {
                    let selected_label = format!("{} Hz", info.current_hz);
                    egui::ComboBox::from_id_source("primary_refresh_rate_combo")
                        .selected_text(selected_label)
                        .width(120.0)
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

                    ui.add_space(12.0);
                    let mut auto_dc = display_prefs.auto_refresh_dc;
                    let cb = ui.checkbox(
                        &mut auto_dc,
                        "自动刷新率 (DC 电池模式自动降至最低刷新率，接通 AC 恢复)",
                    );
                    if cb.changed() {
                        display_prefs.auto_refresh_dc = auto_dc;
                        if auto_dc && display_prefs.preferred_ac_hz.is_none() {
                            display_prefs.preferred_ac_hz = info.supported_hz.last().copied();
                        }
                        let _ = display_prefs.save_default();
                    }
                } else {
                    ui.label(
                        RichText::new("非 Windows 桌面或暂未获取主屏幕刷新率列表")
                            .color(theme::TEXT_MUTED)
                            .size(11.5),
                    );
                }
            });
        });
}

fn render_switch_grid_card(
    ui: &mut egui::Ui,
    title: &str,
    items: &[(HardwareSwitch, Option<bool>, &str)],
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
                    RichText::new(title)
                        .color(theme::TEXT_SECONDARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if render_pill_button(ui, "刷新状态", false, theme::ACCENT_CYAN) {
                        let _ = action_tx.send(IpcAction::FetchPhase2State);
                    }
                });
            });
            ui.add_space(8.0);

            for pair in items.chunks(2) {
                ui.columns(2, |cols| {
                    for (idx, (sw, state_opt, desc)) in pair.iter().enumerate() {
                        render_switch_tile(&mut cols[idx], *sw, *state_opt, desc, action_tx);
                    }
                });
                ui.add_space(6.0);
            }
        });
}

fn render_switch_tile(
    ui: &mut egui::Ui,
    switch: HardwareSwitch,
    state_opt: Option<bool>,
    desc: &str,
    action_tx: &Sender<IpcAction>,
) {
    let is_on = state_opt == Some(true);
    let (badge_text, badge_bg, badge_fg) = match state_opt {
        Some(true) => ("已开启", Color32::from_rgb(20, 83, 45), Color32::from_rgb(187, 247, 208)),
        Some(false) => ("已关闭", theme::BTN_INACTIVE_BG, theme::TEXT_SECONDARY),
        None => ("未知", theme::BTN_INACTIVE_BG, theme::TEXT_MUTED),
    };

    egui::Frame::none()
        .fill(theme::BG_CARD_SUBTLE)
        .stroke(Stroke::new(
            1.0_f32,
            if is_on {
                Color32::from_rgb(21, 94, 117)
            } else {
                theme::BORDER_CARD
            },
        ))
        .rounding(theme::ROUNDING_CARD)
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(switch.display_zh())
                                .color(Color32::WHITE)
                                .strong()
                                .size(12.5),
                        );
                        icons::render_badge(ui, badge_text, badge_bg, badge_fg, None);
                    });
                    ui.label(RichText::new(desc).color(theme::TEXT_MUTED).size(10.5));
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let target = !is_on;
                    let btn_text = if is_on { "关闭" } else { "开启" };
                    if render_pill_button(ui, btn_text, is_on, theme::ACCENT_CYAN) {
                        let _ = action_tx.send(IpcAction::SetSwitch(switch, target));
                    }
                });
            });
        });
}
