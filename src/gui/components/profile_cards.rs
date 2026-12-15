//! Performance profile selector cards (no hardcoded wattage specs or fake action buttons).

use std::sync::mpsc::Sender;
use eframe::egui::{self, Color32, RichText, Stroke};

use crate::gui::components::render_section_surface;
use crate::gui::icons;
use crate::gui::theme;
use crate::gui::worker::IpcAction;

struct ProfileCardMeta {
    slug: &'static str,
    title: &'static str,
    shortcut: &'static str,
    summary: &'static str,
    accent: Color32,
    active_bg: Color32,
}

fn render_profile_card(
    ui: &mut egui::Ui,
    meta: &ProfileCardMeta,
    is_active: bool,
) -> bool {
    let col_w = ui.available_width();
    let card_id = ui.make_persistent_id(("profile_card", meta.slug));
    let mut hovered = false;
    let mut has_focus = false;
    if let Some(prev_rect) = ui.ctx().memory(|m| m.data.get_temp::<egui::Rect>(card_id)) {
        let probe = ui.interact(prev_rect, card_id.with("hover_probe"), egui::Sense::hover());
        hovered = probe.hovered();
    }

    let bg = if is_active {
        meta.active_bg
    } else if hovered {
        theme::BTN_HOVERED_BG
    } else {
        theme::BG_CARD_SUBTLE
    };
    let stroke = if is_active {
        Stroke::new(1.5_f32, meta.accent)
    } else if hovered {
        Stroke::new(1.0_f32, theme::BORDER_CONTROL)
    } else {
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
    };

    let card = egui::Frame::none()
        .fill(bg)
        .stroke(stroke)
        .rounding(theme::ROUNDING_CARD)
        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_width((col_w - 30.0).max(120.0));
            ui.set_min_height(74.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(meta.title)
                            .color(if is_active {
                                meta.accent
                            } else {
                                theme::TEXT_PRIMARY
                            })
                            .strong()
                            .size(14.0),
                    )
                    .selectable(false),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_active {
                        icons::render_badge(
                            ui,
                            "当前",
                            meta.accent,
                            theme::TEXT_ON_ACCENT,
                            Some(("prof_chk", icons::SVG_CHECK)),
                        );
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta.shortcut)
                                    .color(theme::TEXT_MUTED)
                                    .monospace()
                                    .size(11.0),
                            )
                            .selectable(false),
                        );
                    }
                });
            });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(meta.summary)
                        .color(theme::TEXT_SECONDARY)
                        .size(11.5),
                )
                .wrap(true)
                .selectable(false),
            );
        });

    let rect = card.response.rect;
    ui.ctx().memory_mut(|m| m.data.insert_temp(card_id, rect));

    if is_active && ui.is_rect_visible(rect) {
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.top()),
            egui::pos2(rect.right() - 8.0, rect.top() + 3.0),
        );
        ui.painter().rect_filled(bar, 1.5_f32, meta.accent);
    }

    let interact = ui.interact(rect, card_id, egui::Sense::click());
    has_focus |= interact.has_focus();
    if has_focus && ui.is_rect_visible(rect) {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            theme::ROUNDING_CARD,
            Stroke::new(1.5_f32, theme::ACCENT_TEXT),
        );
    }
    if interact.hovered() && !is_active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    interact.clicked() && !is_active
}

pub fn render_profile_section(
    ui: &mut egui::Ui,
    current_profile: &str,
    action_tx: &Sender<IpcAction>,
) {
    let cards = [
        ProfileCardMeta {
            slug: "turbo",
            title: "狂暴满血",
            shortcut: "[1]",
            summary: "全力释放处理器与显卡功耗上限，适合 3A 游戏与渲染场景。",
            accent: theme::ACCENT_ORANGE,
            active_bg: Color32::from_rgb(38, 30, 22),
        },
        ProfileCardMeta {
            slug: "balanced",
            title: "日常平衡",
            shortcut: "[2]",
            summary: "动态平衡性能、温控与风扇噪音，兼顾日常开发与轻度娱乐。",
            accent: theme::ACCENT_CYAN,
            active_bg: Color32::from_rgb(20, 36, 38),
        },
        ProfileCardMeta {
            slug: "office",
            title: "办公静音",
            shortcut: "[3]",
            summary: "降低功耗并促使独显深度休眠，优先保障续航与低噪体验。",
            accent: theme::ACCENT_GREEN,
            active_bg: Color32::from_rgb(18, 36, 30),
        },
    ];

    render_section_surface(
        ui,
        "性能模式",
        |ui| {
            ui.label(
                RichText::new("点击卡片或按数字键 1-3 切换")
                    .color(theme::TEXT_MUTED)
                    .size(11.0),
            );
        },
        |ui| {
            ui.columns(3, |columns| {
                for (idx, meta) in cards.iter().enumerate() {
                    if render_profile_card(&mut columns[idx], meta, current_profile == meta.slug) {
                        let _ = action_tx.send(IpcAction::SetProfile(meta.slug.to_string()));
                    }
                }
            });
        },
    );
}
