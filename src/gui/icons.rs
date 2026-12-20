//! High-fidelity SVG vector icons and rendering utilities, eliminating Unicode/Emoji dependencies.

use std::sync::OnceLock;

use eframe::egui::{self, Color32, Image, Response, Sense, Stroke, Vec2};

use super::theme;

pub const APP_LOGO_PNG: &[u8] = include_bytes!("../../gui/mechrevo-control-center.png");
pub const TRAY_OFFICE_PNG: &[u8] =
    include_bytes!("../../gui/TrayIcon/tray_icon_office_mode.png");
pub const TRAY_BALANCED_PNG: &[u8] =
    include_bytes!("../../gui/TrayIcon/tray_icon_gaming_mode.png");
pub const TRAY_TURBO_PNG: &[u8] =
    include_bytes!("../../gui/TrayIcon/tray_icon_turbo_mode.png");

pub const SVG_CHECK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>"#;

pub const SVG_ALERT_TRIANGLE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/></svg>"#;

pub const SVG_CLOSE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>"#;

pub const SVG_CPU: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/><line x1="9" y1="1" x2="9" y2="4"/><line x1="15" y1="1" x2="15" y2="4"/><line x1="9" y1="20" x2="9" y2="23"/><line x1="15" y1="20" x2="15" y2="23"/><line x1="20" y1="9" x2="23" y2="9"/><line x1="20" y1="14" x2="23" y2="14"/><line x1="1" y1="9" x2="4" y2="9"/><line x1="1" y1="14" x2="4" y2="14"/></svg>"#;

pub const SVG_GPU: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2"/><circle cx="8" cy="12" r="3"/><circle cx="16" cy="12" r="3"/><line x1="6" y1="2" x2="6" y2="6"/><line x1="10" y1="2" x2="10" y2="6"/></svg>"#;

pub const SVG_FAN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="2.5"/><path d="M12 9.5V3a2.5 2.5 0 0 1 2.5 2.5v2M9.5 12H3a2.5 2.5 0 0 1 2.5-2.5h2M12 14.5V21a2.5 2.5 0 0 1-2.5-2.5v-2M14.5 12H21a2.5 2.5 0 0 1-2.5 2.5h-2"/></svg>"#;

pub const SVG_BATTERY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="1" y="6" width="18" height="12" rx="2"/><line x1="23" y1="11" x2="23" y2="13"/></svg>"#;

pub const SVG_BATTERY_CHARGING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 18H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h3.19M15 6h2a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-3.19"/><line x1="23" y1="11" x2="23" y2="13"/><polyline points="11 6 7 12 13 12 9 18"/></svg>"#;

pub const SVG_KEYBOARD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="4" width="20" height="16" rx="2"/><line x1="6" y1="8" x2="6.01" y2="8"/><line x1="10" y1="8" x2="10.01" y2="8"/><line x1="14" y1="8" x2="14.01" y2="8"/><line x1="18" y1="8" x2="18.01" y2="8"/><line x1="6" y1="12" x2="6.01" y2="12"/><line x1="18" y1="12" x2="18.01" y2="12"/><line x1="7" y1="16" x2="17" y2="16"/></svg>"#;

pub const SVG_SPEEDOMETER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2a10 10 0 0 0-7.07 17.07A10 10 0 0 0 19.07 4.93 9.94 9.94 0 0 0 12 2z"/><path d="M12 6v6l4 2"/></svg>"#;

pub const SVG_REFRESH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/></svg>"#;

pub const SVG_AC_PLUG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 7v6a6 6 0 0 0 12 0V7"/><line x1="9" y1="2" x2="9" y2="7"/><line x1="15" y1="2" x2="15" y2="7"/><line x1="12" y1="19" x2="12" y2="22"/></svg>"#;

pub const SVG_ACTIVITY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="22 12 18 12 15 21 9 3 6 12 2 12"/></svg>"#;

pub const SVG_SLIDERS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="4" y1="21" x2="4" y2="14"/><line x1="4" y1="10" x2="4" y2="3"/><line x1="12" y1="21" x2="12" y2="12"/><line x1="12" y1="8" x2="12" y2="3"/><line x1="20" y1="21" x2="20" y2="16"/><line x1="20" y1="12" x2="20" y2="3"/><line x1="1" y1="14" x2="7" y2="14"/><line x1="9" y1="8" x2="15" y2="8"/><line x1="17" y1="16" x2="23" y2="16"/></svg>"#;

pub const SVG_PALETTE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r="1.2"/><circle cx="17.5" cy="10.5" r="1.2"/><circle cx="8.5" cy="7.5" r="1.2"/><circle cx="6.5" cy="12.5" r="1.2"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.9 0 1.6-.7 1.6-1.6 0-.4-.2-.8-.4-1.1-.3-.3-.4-.7-.4-1.1 0-.9.7-1.6 1.6-1.6H16c3.3 0 6-2.7 6-6 0-5.2-4.5-8.6-10-8.6z"/></svg>"#;

pub const SVG_INFO: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg>"#;

/// Returns a stable static URI for known SVG icon constants so identical SVGs share one texture
/// cache entry without per-frame `format!` heap allocations.
pub fn canonical_svg_uri(svg_str: &'static str) -> &'static str {
    match svg_str {
        SVG_CHECK => "bytes://mechrevo_icon_check.svg",
        SVG_ALERT_TRIANGLE => "bytes://mechrevo_icon_alert_triangle.svg",
        SVG_CLOSE => "bytes://mechrevo_icon_close.svg",
        SVG_CPU => "bytes://mechrevo_icon_cpu.svg",
        SVG_GPU => "bytes://mechrevo_icon_gpu.svg",
        SVG_FAN => "bytes://mechrevo_icon_fan.svg",
        SVG_BATTERY => "bytes://mechrevo_icon_battery.svg",
        SVG_BATTERY_CHARGING => "bytes://mechrevo_icon_battery_charging.svg",
        SVG_KEYBOARD => "bytes://mechrevo_icon_keyboard.svg",
        SVG_SPEEDOMETER => "bytes://mechrevo_icon_speedometer.svg",
        SVG_REFRESH => "bytes://mechrevo_icon_refresh.svg",
        SVG_AC_PLUG => "bytes://mechrevo_icon_ac_plug.svg",
        SVG_ACTIVITY => "bytes://mechrevo_icon_activity.svg",
        SVG_SLIDERS => "bytes://mechrevo_icon_sliders.svg",
        SVG_PALETTE => "bytes://mechrevo_icon_palette.svg",
        SVG_INFO => "bytes://mechrevo_icon_info.svg",
        _ => "bytes://mechrevo_icon_custom.svg",
    }
}

/// Renders an SVG icon with customizable size and color tint.
pub fn render_svg(
    ui: &mut egui::Ui,
    _name: &'static str,
    svg_str: &'static str,
    size: Vec2,
    tint: Color32,
) -> Response {
    let image = Image::from_bytes(canonical_svg_uri(svg_str), svg_str.as_bytes())
        .fit_to_exact_size(size)
        .tint(tint);
    ui.add(image)
}

/// Renders a crisp antialiased status dot with zero layout jitter.
pub fn render_status_dot(ui: &mut egui::Ui, color: Color32, radius: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 2.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().circle_filled(rect.center(), radius, color);
    }
    response
}

/// Renders a compact rounded status pill that shrink-wraps its content in any layout direction.
pub fn render_badge(
    ui: &mut egui::Ui,
    text: &str,
    bg: Color32,
    fg: Color32,
    icon: Option<(&'static str, &'static str)>,
) -> Response {
    let label = egui::RichText::new(text).color(fg).strong().size(11.0);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(8.0, 2.5);
        ui.spacing_mut().item_spacing.x = 4.0;
        let btn = if let Some((_name, svg)) = icon {
            let image = Image::from_bytes(canonical_svg_uri(svg), svg.as_bytes())
                .fit_to_exact_size(Vec2::splat(11.0))
                .tint(fg);
            egui::Button::image_and_text(image, label)
        } else {
            egui::Button::new(label)
        }
        .fill(bg)
        .stroke(Stroke::NONE)
        .rounding(theme::ROUNDING_PILL)
        .min_size(Vec2::ZERO)
        .sense(Sense::hover());

        ui.add(btn)
    })
    .inner
}

/// Renders an `egui::Button` containing an SVG icon on the left and text on the right.
pub fn render_icon_button(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    _icon_name: &'static str,
    icon_svg: &'static str,
    icon_size: Vec2,
    tint: Color32,
    small: bool,
) -> Response {
    let image = Image::from_bytes(canonical_svg_uri(icon_svg), icon_svg.as_bytes())
        .fit_to_exact_size(icon_size)
        .tint(tint);
    let mut btn = egui::Button::image_and_text(image, label);
    if small {
        btn = btn.small();
    }
    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Decodes an embedded or external PNG buffer into top-down RGBA8 pixels.
pub fn decode_png_rgba(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let icon = eframe::icon_data::from_png_bytes(png).ok()?;
    Some((icon.rgba, icon.width, icon.height))
}

/// Decodes and caches the embedded official app logo PNG into top-down RGBA8 pixels.
pub fn load_app_logo_rgba() -> Option<(Vec<u8>, u32, u32)> {
    static LOGO_CACHE: OnceLock<Option<(Vec<u8>, u32, u32)>> = OnceLock::new();
    LOGO_CACHE.get_or_init(|| decode_png_rgba(APP_LOGO_PNG)).clone()
}

/// Decodes and caches the active performance profile's official tray PNG icon (or fallback badge).
pub fn load_tray_icon_rgba(profile: &str) -> (Vec<u8>, u32, u32) {
    static OFFICE_CACHE: OnceLock<(Vec<u8>, u32, u32)> = OnceLock::new();
    static BALANCED_CACHE: OnceLock<(Vec<u8>, u32, u32)> = OnceLock::new();
    static TURBO_CACHE: OnceLock<(Vec<u8>, u32, u32)> = OnceLock::new();

    match profile {
        "turbo" => TURBO_CACHE
            .get_or_init(|| {
                decode_png_rgba(TRAY_TURBO_PNG)
                    .or_else(load_app_logo_rgba)
                    .unwrap_or_else(|| (super::tray::generate_tray_icon_rgba("turbo"), 32, 32))
            })
            .clone(),
        "office" => OFFICE_CACHE
            .get_or_init(|| {
                decode_png_rgba(TRAY_OFFICE_PNG)
                    .or_else(load_app_logo_rgba)
                    .unwrap_or_else(|| (super::tray::generate_tray_icon_rgba("office"), 32, 32))
            })
            .clone(),
        _ => BALANCED_CACHE
            .get_or_init(|| {
                decode_png_rgba(TRAY_BALANCED_PNG)
                    .or_else(load_app_logo_rgba)
                    .unwrap_or_else(|| (super::tray::generate_tray_icon_rgba("balanced"), 32, 32))
            })
            .clone(),
    }
}

/// Converts packed RGBA8 pixels `[R, G, B, A]` into StatusNotifierItem ARGB32 network byte order `[A, R, G, B]`.
#[cfg_attr(windows, allow(dead_code))]
pub fn rgba_to_argb32_network_order(rgba: &[u8]) -> Vec<u8> {
    let mut argb = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        argb.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    argb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_png_rgba_all_embedded_assets() {
        let (logo_rgba, logo_w, logo_h) =
            decode_png_rgba(APP_LOGO_PNG).expect("APP_LOGO_PNG must decode");
        assert_eq!((logo_w, logo_h), (256, 256));
        assert_eq!(logo_rgba.len(), 256 * 256 * 4);
        assert!(logo_rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));

        for (name, bytes, expected_w, expected_h) in [
            ("office", TRAY_OFFICE_PNG, 24, 24),
            ("balanced", TRAY_BALANCED_PNG, 24, 21),
            ("turbo", TRAY_TURBO_PNG, 24, 24),
        ] {
            let (rgba, w, h) = decode_png_rgba(bytes)
                .unwrap_or_else(|| panic!("Tray PNG '{name}' must decode cleanly"));
            assert_eq!((w, h), (expected_w, expected_h), "Dimension mismatch for {name}");
            assert_eq!(rgba.len(), usize::try_from(w * h * 4).unwrap());
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                "Tray PNG '{name}' must contain visible pixels"
            );
            if name == "turbo" {
                assert!(
                    rgba.as_chunks::<4>().0.iter().any(|px| px[3] == 0),
                    "Tray PNG '{name}' must preserve transparent background"
                );
            }
        }

        // Malformed / truncated PNG bytes must return None without panicking.
        assert!(decode_png_rgba(&[0u8; 8]).is_none());
    }

    #[test]
    fn test_load_tray_icon_rgba_and_argb32_conversion() {
        let (office_rgba, ow, oh) = load_tray_icon_rgba("office");
        assert_eq!((ow, oh), (24, 24));
        assert_eq!(office_rgba.len(), 24 * 24 * 4);

        let (bal_rgba, bw, bh) = load_tray_icon_rgba("balanced");
        assert_eq!((bw, bh), (24, 21));
        assert_eq!(bal_rgba.len(), 24 * 21 * 4);

        let (turbo_rgba, tw, th) = load_tray_icon_rgba("turbo");
        assert_eq!((tw, th), (24, 24));
        assert_eq!(turbo_rgba.len(), 24 * 24 * 4);

        let sample_rgba = [0x11u8, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0x80];
        assert_eq!(
            rgba_to_argb32_network_order(&sample_rgba),
            vec![0xFF, 0x11, 0x22, 0x33, 0x80, 0xAA, 0xBB, 0xCC]
        );
    }

    #[test]
    fn test_render_badge_does_not_stretch_in_right_to_left() {
        let ctx = egui::Context::default();
        let mut badge_width = 0.0_f32;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_min_width(1000.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resp = render_badge(
                        ui,
                        "AC 适配器供电",
                        Color32::from_rgb(20, 83, 45),
                        Color32::WHITE,
                        Some(("ac_test", SVG_AC_PLUG)),
                    );
                    badge_width = resp.rect.width();
                });
            });
        });
        assert!(
            badge_width > 20.0 && badge_width < 200.0,
            "Badge must shrink-wrap its content in right_to_left layout, got width={badge_width}"
        );
    }

    #[test]
    fn test_canonical_svg_uri_deduplicates_identical_svgs() {
        assert_eq!(canonical_svg_uri(SVG_CHECK), "bytes://mechrevo_icon_check.svg");
        assert_eq!(canonical_svg_uri(SVG_CPU), "bytes://mechrevo_icon_cpu.svg");
        assert_ne!(canonical_svg_uri(SVG_CPU), canonical_svg_uri(SVG_GPU));
    }

    #[cfg(windows)]
    #[test]
    fn test_tray_icon_from_rgba_builds_on_windows() {
        for profile in ["office", "balanced", "turbo"] {
            let (rgba, width, height) = load_tray_icon_rgba(profile);
            let icon = tray_icon::Icon::from_rgba(rgba, width, height)
                .unwrap_or_else(|e| panic!("Failed to build Windows tray_icon for {profile}: {e}"));
            drop(icon);
        }
    }
}


