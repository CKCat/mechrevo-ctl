//! Theme definitions, surface elevation tokens, and styling standards
//! adhering to the Graphite + Mechanical Teal Precision Hardware Instrument system.

use eframe::egui::{self, Color32, Margin, Rounding, Stroke, Vec2};

// Surface Hierarchy Palette (Single-hue Graphite Neutral)
pub const BG_BASE: Color32 = Color32::from_rgb(17, 19, 22); // #111316 Main canvas background
pub const BG_PANEL: Color32 = Color32::from_rgb(22, 25, 30); // #16191E Sidebar & slim bottom bar
pub const BG_CARD: Color32 = Color32::from_rgb(27, 31, 38); // #1B1F26 Primary section surface
pub const BG_CARD_SUBTLE: Color32 = Color32::from_rgb(21, 24, 30); // #15181E Nested telemetry / disk tiles
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(42, 48, 59); // #2A303B 1.0px structural hairline
pub const BORDER_CARD: Color32 = BORDER_SUBTLE;
pub const BORDER_CONTROL: Color32 = Color32::from_rgb(100, 112, 132); // #647084 >=3.0:1 interactive outline

// Interactive Controls
pub const BTN_INACTIVE_BG: Color32 = Color32::from_rgb(35, 40, 50); // #232832 Default buttons & chips
pub const BTN_HOVERED_BG: Color32 = Color32::from_rgb(44, 51, 64); // #2C3340 Hover feedback
pub const BTN_ACTIVE_BG: Color32 = Color32::from_rgb(54, 63, 78); // #363F4E Pressed state

// Accents & Semantic Status (WCAG 2.2 AA verified against BG_CARD / fills)
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(20, 184, 166); // #14B8A6 Primary action fill & toggle ON
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(45, 212, 191); // #2DD4BF Highlighted text, focus ring & active values
pub const TEXT_ON_ACCENT: Color32 = Color32::from_rgb(7, 21, 20); // #071514 Dark text/knob on ACCENT_CYAN
pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B Turbo indicator, warm temp & fan boost
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(52, 211, 153); // #34D399 AC online, cool, D3cold & healthy
pub const ACCENT_RED: Color32 = Color32::from_rgb(251, 113, 133); // #FB7185 >=80C high temp & error text on dark
pub const DANGER_FILL: Color32 = Color32::from_rgb(190, 18, 60); // #BE123C Error badge & destructive button fill (white text)

// Typography
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 244, 248); // #F2F4F8 15.0:1 on BG_CARD
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(163, 173, 189); // #A3ADBD 7.3:1 on BG_CARD
pub const TEXT_MUTED: Color32 = Color32::from_rgb(141, 152, 170); // #8D98AA 5.67:1 on BG_CARD

// Layout & Geometric Tokens
pub const SIDEBAR_WIDTH: f32 = 196.0;
pub const CONTENT_MAX_WIDTH: f32 = 920.0;

pub const ROUNDING_CONTAINER: Rounding = Rounding::same(8.0_f32);
pub const ROUNDING_CARD: Rounding = Rounding::same(6.0_f32);
pub const ROUNDING_CONTROL: Rounding = Rounding::same(6.0_f32);
pub const ROUNDING_PILL: Rounding = Rounding::same(10.0_f32);

pub const MARGIN_CARD: Margin = Margin {
    left: 16.0_f32,
    right: 16.0_f32,
    top: 14.0_f32,
    bottom: 14.0_f32,
};

pub const MARGIN_PANEL: Margin = Margin {
    left: 12.0_f32,
    right: 12.0_f32,
    top: 12.0_f32,
    bottom: 12.0_f32,
};

pub const PADDING_BUTTON: Vec2 = Vec2::new(10.0_f32, 5.0_f32);
pub const SPACING_ITEM: Vec2 = Vec2::new(8.0_f32, 8.0_f32);
pub const SPACING_SECTION: f32 = 14.0_f32;

/// Configures global visuals, focus rings, geometry, and spacing on an `egui::Context`.
pub fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_BASE;
    visuals.faint_bg_color = BG_CARD_SUBTLE;
    visuals.extreme_bg_color = BG_BASE;
    visuals.slider_trailing_fill = true;

    // Non-interactive containers
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.rounding = ROUNDING_CONTROL;

    // Interactive controls (inactive / hovered / active)
    visuals.widgets.inactive.bg_fill = BTN_INACTIVE_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_CONTROL);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = ROUNDING_CONTROL;

    visuals.widgets.hovered.bg_fill = BTN_HOVERED_BG;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_TEXT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.rounding = ROUNDING_CONTROL;

    visuals.widgets.active.bg_fill = BTN_ACTIVE_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
    visuals.widgets.active.rounding = ROUNDING_CONTROL;

    visuals.selection.bg_fill = ACCENT_CYAN;
    visuals.selection.stroke = Stroke::new(1.5_f32, ACCENT_TEXT);

    ctx.set_visuals(visuals);

    // Ergonomic spacing tokens
    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = PADDING_BUTTON;
    style.spacing.item_spacing = SPACING_ITEM;
    ctx.set_style(style);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Color32) -> f64 {
        let lin = |channel: u8| -> f64 {
            let v = f64::from(channel) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast_ratio(a: Color32, b: Color32) -> f64 {
        let l1 = relative_luminance(a);
        let l2 = relative_luminance(b);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn test_palette_meets_wcag_aa_contrast() {
        for (name, fg, bg, min_ratio) in [
            ("TEXT_PRIMARY on BG_CARD", TEXT_PRIMARY, BG_CARD, 4.5),
            ("TEXT_SECONDARY on BG_CARD", TEXT_SECONDARY, BG_CARD, 4.5),
            ("TEXT_MUTED on BG_CARD", TEXT_MUTED, BG_CARD, 4.5),
            ("TEXT_MUTED on BG_CARD_SUBTLE", TEXT_MUTED, BG_CARD_SUBTLE, 4.5),
            ("TEXT_ON_ACCENT on ACCENT_CYAN", TEXT_ON_ACCENT, ACCENT_CYAN, 4.5),
            ("ACCENT_TEXT on BG_CARD", ACCENT_TEXT, BG_CARD, 4.5),
            ("ACCENT_ORANGE on BG_CARD", ACCENT_ORANGE, BG_CARD, 4.5),
            ("ACCENT_GREEN on BG_CARD", ACCENT_GREEN, BG_CARD, 4.5),
            ("ACCENT_RED on BG_CARD", ACCENT_RED, BG_CARD, 4.5),
            ("WHITE on DANGER_FILL", Color32::WHITE, DANGER_FILL, 4.5),
            ("BORDER_CONTROL on BG_CARD", BORDER_CONTROL, BG_CARD, 3.0),
            ("ACCENT_CYAN on BG_CARD (toggle/focus)", ACCENT_CYAN, BG_CARD, 3.0),
        ] {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= min_ratio,
                "{name} contrast {ratio:.2}:1 is below {min_ratio:.1}:1"
            );
        }
    }
}
