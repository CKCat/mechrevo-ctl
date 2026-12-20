//! 0-CLS fixed height bottom status & shortcut bar component.

use std::time::Instant;

use eframe::egui::{self, Color32, Margin, RichText, Stroke, Vec2};

use crate::gui::icons;
use crate::gui::theme;

/// Formats raw IPC result messages into human-friendly Chinese titles and platform-accurate guidance.
pub fn format_status_message(raw: &str, is_err: bool) -> (String, Option<String>) {
    format_status_message_for_platform(raw, is_err, cfg!(windows))
}

/// Platform-parameterized message formatter (testable across Windows and Linux semantics).
pub fn format_status_message_for_platform(
    raw: &str,
    is_err: bool,
    is_windows: bool,
) -> (String, Option<String>) {
    if is_err {
        if raw.contains("charge_control") || raw.contains("Battery") || raw.contains("battery") {
            let hint = if is_windows {
                "请确认 MechrevoCtld 服务与 UWACPIDriver 驱动正常运行，或以管理员权限重试"
            } else {
                "当前 Linux 内核未挂载 Uniwill/Tuxedo 电池扩展驱动，可运行 sudo ./scripts/linux/setup-tuxedo-drivers.sh 激活"
            };
            (
                "电池充电养护阈值配置失败: 硬件节点不可用".to_string(),
                Some(hint.to_string()),
            )
        } else if raw.contains("fan_boost") || raw.contains("Fan boost") || raw.contains("fan-boost") {
            let hint = if is_windows {
                "请确认 MechrevoCtld 服务与 UWACPIDriver 驱动正常运行，且官方 GCUBridge 服务已停止"
            } else {
                "请在终端运行 sudo ./scripts/linux/setup-tuxedo-drivers.sh 激活 EC 强冷控制"
            };
            (
                "散热强冷配置失败: 硬件节点不可用".to_string(),
                Some(hint.to_string()),
            )
        } else if raw.contains("Permission denied") {
            let hint = if is_windows {
                "请确认 MechrevoCtld 服务正在运行，或以管理员身份运行"
            } else {
                "请确保 mechrevo-ctld 守护进程正在以 root 身份运行"
            };
            (
                "操作权限不足: 请求被系统拒绝".to_string(),
                Some(hint.to_string()),
            )
        } else {
            (
                "操作执行失败".to_string(),
                Some(raw.to_string()),
            )
        }
    } else if raw.contains("Successfully applied profile 'turbo'") {
        let title = if is_windows {
            "已成功切换至【狂暴满血模式】"
        } else {
            "已成功切换至【狂暴满血模式】(CPU 105W / GPU 140W)"
        };
        (
            title.to_string(),
            Some("散热由 EC 固件智能接管，如需极速降温可随时按键 [B] 开启 100% 强冷".to_string()),
        )
    } else if raw.contains("Successfully applied profile 'balanced'") {
        let title = if is_windows {
            "已成功切换至【日常平衡模式】"
        } else {
            "已成功切换至【日常平衡模式】(CPU 75W / GPU 115W)"
        };
        (
            title.to_string(),
            Some("独显空载自然沉入 PCIe RTD3 D3cold 深度休眠，兼顾性能与整机能效".to_string()),
        )
    } else if raw.contains("Successfully applied profile 'office'") {
        let title = if is_windows {
            "已成功切换至【办公静音模式】"
        } else {
            "已成功切换至【办公静音模式】(CPU 45W / 独显 D3cold 断电 0W)"
        };
        let detail = if is_windows {
            "优先降低整机功耗与风扇噪音，延长电池续航"
        } else {
            "核心调频锁定节能 EPP，最大限度减少机身发热并延长电池续航"
        };
        (
            title.to_string(),
            Some(detail.to_string()),
        )
    } else if raw.contains("Battery charge threshold set to") || raw.contains("Battery threshold") {
        let th = raw
            .split("set to ")
            .nth(1)
            .and_then(|s| s.split('%').next())
            .unwrap_or("80");
        (
            format!("已成功配置电池充电养护阈值: {}%", th),
            Some("已持久化存储至 state.json，关机断电后自动恢复".to_string()),
        )
    } else if raw.contains("fan-boost") || raw.contains("Fan boost") || raw.contains("FanBoost") {
        (
            "散热强冷状态已更新".to_string(),
            Some(raw.to_string()),
        )
    } else if raw.contains("Keyboard brightness set to") {
        let br = raw
            .split("set to ")
            .nth(1)
            .and_then(|s| s.split('%').next())
            .unwrap_or("50");
        (
            format!("已成功设置键盘背光亮度: {}%", br),
            None,
        )
    } else if raw.contains("MUX mode set to ") {
        let mode_label = if raw.contains("独显直连") || raw.contains("dgpu") {
            "独显直连"
        } else if raw.contains("混合输出") || raw.contains("hybrid") {
            "混合输出"
        } else if raw.contains("核显模式") || raw.contains("igpu") {
            "核显模式"
        } else {
            "目标模式"
        };
        (
            format!("已切换双显模式：{mode_label}"),
            Some("已写入 UEFI 并备份出厂设置，重启后生效".to_string()),
        )
    } else if let Some(hz_part) = raw.strip_prefix("Refresh rate set to ") {
        (
            format!("主屏刷新率已切换至 {}", hz_part.trim()),
            None,
        )
    } else if let Some(rest) = raw.strip_prefix("Switch ") {
        let (slug, state_str) = rest
            .split_once(" set to ")
            .unwrap_or((rest.trim(), ""));
        let name_zh = match slug.trim() {
            "win-lock" => "Win 键锁定",
            "fn-lock" => "功能键锁定 (Fn Lock)",
            "num-lock" => "数字键盘锁定 (NumLock)",
            "usb-charger" => "关机 USB 供电",
            "ac-recovery" => "来电自动开机",
            "touchpad" => "触摸板",
            "camera" => "网络摄像头",
            "wifi" => "WiFi",
            "bluetooth" => "蓝牙",
            other => other,
        };
        let state_zh = match state_str.trim() {
            "on" => "已开启",
            "off" => "已关闭",
            other => other,
        };
        (format!("{name_zh}：{state_zh}"), None)
    } else if let Some(preset_part) = raw.strip_prefix("Display color applied: ") {
        (
            format!("已应用屏幕色彩方案：{}", preset_part.trim()),
            Some("硬件 Gamma LUT 与饱和度设置已保存".to_string()),
        )
    } else if raw.contains("Display color enhancement disabled") {
        (
            "已关闭屏幕色彩增强并还原默认色温伽马".to_string(),
            None,
        )
    } else if let Some(icc_part) = raw.strip_prefix("ICC profile applied: ") {
        (
            format!("已挂载主屏 ICC 校色：{}", icc_part.trim()),
            None,
        )
    } else if let Some(icc_part) = raw.strip_prefix("ICC profile removed: ") {
        (
            format!("已移除主屏 ICC 校色：{}", icc_part.trim()),
            None,
        )
    } else {
        (raw.to_string(), None)
    }
}

pub fn render_status_bar(
    ctx: &egui::Context,
    status_message: &mut Option<(String, bool, Instant)>,
) {
    let p = theme::palette(ctx);
    let (has_status, is_err) = match status_message {
        Some((_, err, _)) => (true, *err),
        None => (false, false),
    };

    let bottom_bg = if has_status {
        if is_err {
            p.status_err_bg
        } else {
            p.status_ok_bg
        }
    } else {
        p.bg_panel
    };

    let bottom_stroke = if has_status {
        if is_err {
            Stroke::new(1.0_f32, p.danger_fill)
        } else {
            Stroke::new(1.0_f32, p.accent_cyan)
        }
    } else {
        Stroke::new(1.0_f32, p.border_subtle)
    };

    egui::TopBottomPanel::bottom("bottom_panel")
        .frame(
            egui::Frame::none()
                .fill(bottom_bg)
                .stroke(bottom_stroke)
                .inner_margin(Margin::symmetric(16.0, 5.0)),
        )
        .show(ctx, |ui| {
            let p = theme::of(ui);
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                if let Some((ref msg, is_err, _)) = status_message {
                    let (title, detail) = format_status_message(msg, *is_err);
                    let (badge_bg, badge_fg, icon_name, icon_svg, title_color) = if *is_err {
                        (
                            p.danger_fill,
                            Color32::WHITE,
                            "alert_triangle",
                            icons::SVG_ALERT_TRIANGLE,
                            p.accent_red,
                        )
                    } else {
                        (
                            p.accent_cyan,
                            p.text_on_accent,
                            "check",
                            icons::SVG_CHECK,
                            p.text_primary,
                        )
                    };

                    let badge_text = if *is_err { "执行失败" } else { "已应用" };
                    icons::render_badge(
                        ui,
                        badge_text,
                        badge_bg,
                        badge_fg,
                        Some((icon_name, icon_svg)),
                    );

                    let summary = match detail {
                        Some(ref det) => format!("{title} · {det}"),
                        None => title.clone(),
                    };

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close_btn = icons::render_icon_button(
                            ui,
                            RichText::new("关闭")
                                .color(p.text_secondary)
                                .size(10.5),
                            "close",
                            icons::SVG_CLOSE,
                            Vec2::splat(10.0),
                            p.text_secondary,
                            true,
                        );
                        let close_clicked = close_btn.clicked();

                        ui.add_space(6.0);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&summary)
                                        .color(title_color)
                                        .size(11.5),
                                )
                                .truncate(true),
                            )
                            .on_hover_text(&summary);
                        });

                        if close_clicked {
                            *status_message = None;
                        }
                    });
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "快捷键: [1] 狂暴 · [2] 平衡 · [3] 办公 · [B] 强冷 · [F5] 刷新 · [Ctrl+Q] 退出",
                            )
                            .color(p.text_muted)
                            .size(11.0),
                        )
                        .truncate(true),
                    );
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_status_message() {
        // Success scenarios
        let (title, detail) = format_status_message("Successfully applied profile 'turbo'", false);
        assert!(title.contains("狂暴满血模式"));
        assert!(detail.is_some());

        let (title, detail) = format_status_message("Battery charge threshold set to 80%", false);
        assert_eq!(title, "已成功配置电池充电养护阈值: 80%");
        assert!(detail.unwrap().contains("state.json"));

        // Error scenarios (Linux guidance)
        let (title, detail) = format_status_message_for_platform("Hardware sysfs node or interface not accessible: Sysfs node not found: /sys/class/power_supply/BAT0/charge_control_end_threshold", true, false);
        assert_eq!(title, "电池充电养护阈值配置失败: 硬件节点不可用");
        assert!(detail.unwrap().contains("setup-tuxedo-drivers.sh"));

        let (title, detail) = format_status_message_for_platform("Permission denied when writing battery threshold", true, false);
        assert!(title.contains("电池充电养护阈值配置失败") || title.contains("权限不足"));
        assert!(detail.is_some());

        // Windows error scenarios must not suggest Linux sudo/root/scripts
        let (_, win_bat_hint) =
            format_status_message_for_platform("Battery threshold write failed", true, true);
        let win_bat_hint = win_bat_hint.unwrap();
        assert!(win_bat_hint.contains("MechrevoCtld"));
        assert!(!win_bat_hint.contains("sudo") && !win_bat_hint.contains("tuxedo"));

        let (_, win_perm_hint) =
            format_status_message_for_platform("Permission denied", true, true);
        let win_perm_hint = win_perm_hint.unwrap();
        assert!(win_perm_hint.contains("管理员"));
        assert!(!win_perm_hint.contains("root"));

        let (win_turbo_title, _) =
            format_status_message_for_platform("Successfully applied profile 'turbo'", false, true);
        assert!(!win_turbo_title.contains("105W"));

        // Phase 2 responses
        let (title, detail) = format_status_message("MUX mode set to 独显直连 (dgpu) (需重启电脑生效)", false);
        assert_eq!(title, "已切换双显模式：独显直连");
        assert!(detail.unwrap().contains("重启后生效"));

        let (title, detail) = format_status_message("Refresh rate set to 60 Hz", false);
        assert_eq!(title, "主屏刷新率已切换至 60 Hz");
        assert!(detail.is_none());

        let (title, detail) = format_status_message("Switch win-lock set to on", false);
        assert_eq!(title, "Win 键锁定：已开启");
        assert!(detail.is_none());

        let (title, detail) = format_status_message("Display color applied: 游戏模式", false);
        assert_eq!(title, "已应用屏幕色彩方案：游戏模式");
        assert!(detail.is_some());

        let (title, _) = format_status_message("ICC profile applied: TMA2031_B025AA6B68A9.icm", false);
        assert_eq!(title, "已挂载主屏 ICC 校色：TMA2031_B025AA6B68A9.icm");
    }
}
