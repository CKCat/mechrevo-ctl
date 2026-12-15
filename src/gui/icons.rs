//! High-fidelity SVG vector icons and rendering utilities, eliminating Unicode/Emoji dependencies.

use eframe::egui::{self, Color32, Image, Response, Sense, Stroke, Vec2};

use super::theme;

pub const APP_LOGO_ICO: &[u8] = include_bytes!("../../gui/controlcenter_MR.ico");
pub const TRAY_OFFICE_ICO: &[u8] = include_bytes!("../../gui/TrayIcon/tray_icon_office_mode.ico");
pub const TRAY_BALANCED_ICO: &[u8] = include_bytes!("../../gui/TrayIcon/tray_icon_gaming_mode.ico");
pub const TRAY_TURBO_ICO: &[u8] = include_bytes!("../../gui/TrayIcon/tray_icon_turbo_mode.ico");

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

/// Renders an SVG icon with customizable size and color tint.
pub fn render_svg(
    ui: &mut egui::Ui,
    name: &'static str,
    svg_str: &'static str,
    size: Vec2,
    tint: Color32,
) -> Response {
    let uri = format!("bytes://mechrevo_icon_{}.svg", name);
    let image = Image::from_bytes(uri, svg_str.as_bytes())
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
        let btn = if let Some((name, svg)) = icon {
            let uri = format!("bytes://mechrevo_icon_{name}.svg");
            let image = Image::from_bytes(uri, svg.as_bytes())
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
    icon_name: &'static str,
    icon_svg: &'static str,
    icon_size: Vec2,
    tint: Color32,
    small: bool,
) -> Response {
    let uri = format!("bytes://mechrevo_icon_{icon_name}.svg");
    let image = Image::from_bytes(uri, icon_svg.as_bytes())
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

/// Extracts the payload slice of the first image entry from an `.ico` container.
pub fn extract_first_ico_entry(ico: &[u8]) -> Option<&[u8]> {
    // ICONDIR (6 bytes: reserved=0, type=1, count>=1) + first ICONDIRENTRY (16 bytes)
    if ico.len() < 22 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let res_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    if reserved != 0 || res_type != 1 || count == 0 {
        return None;
    }

    let data_size = usize::try_from(u32::from_le_bytes([ico[14], ico[15], ico[16], ico[17]])).ok()?;
    let data_offset = usize::try_from(u32::from_le_bytes([ico[18], ico[19], ico[20], ico[21]])).ok()?;
    let end = data_offset.checked_add(data_size)?;
    if data_size == 0 || end > ico.len() {
        return None;
    }
    Some(&ico[data_offset..end])
}

/// Converts a 32-bit BGRA pixel buffer to RGBA in place.
pub fn bgra_to_rgba_in_place(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

#[cfg(windows)]
mod win_icon {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{FALSE, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC, RGBQUAD,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, GetIconInfo, HICON, ICONINFO, LR_DEFAULTCOLOR,
    };

    use super::{APP_LOGO_ICO, bgra_to_rgba_in_place, extract_first_ico_entry};

    struct OwnedIcon(HICON);

    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was created via `CreateIconFromResourceEx`.
                unsafe {
                    DestroyIcon(self.0);
                }
            }
        }
    }

    struct OwnedBitmap(HBITMAP);

    impl Drop for OwnedBitmap {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an `HBITMAP` allocated by `GetIconInfo`.
                unsafe {
                    DeleteObject(self.0.cast::<c_void>());
                }
            }
        }
    }

    struct OwnedDc(HDC);

    impl Drop for OwnedDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was created via `CreateCompatibleDC`.
                unsafe {
                    DeleteDC(self.0);
                }
            }
        }
    }

    /// Creates a native Win32 `HICON` handle from embedded `.ico` bytes.
    /// Caller owns the returned handle (`isize`) or passes it directly to `tray_icon::Icon::from_handle`.
    pub fn create_hicon_from_ico_bytes(ico: &[u8]) -> Result<isize, String> {
        let entry = extract_first_ico_entry(ico)
            .ok_or_else(|| "Invalid or empty embedded .ico resource".to_string())?;
        let entry_len = u32::try_from(entry.len())
            .map_err(|_| "Embedded .ico entry too large".to_string())?;

        // SAFETY: `entry` points to `entry_len` readable bytes from a validated ICO directory entry.
        let handle = unsafe {
            CreateIconFromResourceEx(
                entry.as_ptr(),
                entry_len,
                TRUE,
                0x0003_0000,
                0,
                0,
                LR_DEFAULTCOLOR,
            )
        };
        if handle.is_null() {
            return Err("CreateIconFromResourceEx returned null handle".to_string());
        }
        Ok(handle as isize)
    }

    /// Decodes the embedded `controlcenter_MR.ico` into top-down RGBA8 pixels for `egui`.
    pub fn load_app_logo_rgba() -> Option<(Vec<u8>, u32, u32)> {
        let raw_handle = create_hicon_from_ico_bytes(APP_LOGO_ICO).ok()?;
        let icon = OwnedIcon(raw_handle as HICON);

        // SAFETY: `ICONINFO` is a POD Win32 struct filled by `GetIconInfo`.
        let mut info: ICONINFO = unsafe { std::mem::zeroed() };
        // SAFETY: `icon.0` is a valid non-null `HICON`; `info` receives owned `HBITMAP` handles.
        if unsafe { GetIconInfo(icon.0, &raw mut info) } == FALSE {
            return None;
        }
        let color_bmp = OwnedBitmap(info.hbmColor);
        let _mask_bmp = OwnedBitmap(info.hbmMask);
        if color_bmp.0.is_null() {
            return None;
        }

        // SAFETY: `BITMAP` is a POD struct filled by `GetObjectW`.
        let mut bmp: BITMAP = unsafe { std::mem::zeroed() };
        let bmp_sz = i32::try_from(std::mem::size_of::<BITMAP>()).ok()?;
        // SAFETY: Querying dimensions of valid `HBITMAP` `color_bmp.0`.
        if unsafe { GetObjectW(color_bmp.0.cast::<c_void>(), bmp_sz, (&raw mut bmp).cast::<c_void>()) } == 0 {
            return None;
        }

        let width = u32::try_from(bmp.bmWidth).ok()?;
        let height = u32::try_from(bmp.bmHeight).ok()?;
        if width == 0 || height == 0 {
            return None;
        }

        // SAFETY: Creating a memory DC compatible with the screen (`null_mut()`).
        let dc = OwnedDc(unsafe { CreateCompatibleDC(null_mut()) });
        if dc.0.is_null() {
            return None;
        }

        let neg_height = -i32::try_from(height).ok()?;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).ok()?,
                biWidth: i32::try_from(width).ok()?,
                biHeight: neg_height, // Negative height requests top-down DIB rows.
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbReserved: 0,
            }],
        };

        let byte_len = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(4)?;
        let mut pixels = vec![0u8; byte_len];
        // SAFETY: `pixels` has exact 32bpp capacity `width * height * 4` matching `bmi`.
        let scanlines = unsafe {
            GetDIBits(
                dc.0,
                color_bmp.0,
                0,
                height,
                pixels.as_mut_ptr().cast::<c_void>(),
                &raw mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if scanlines <= 0 {
            return None;
        }

        bgra_to_rgba_in_place(&mut pixels);
        Some((pixels, width, height))
    }
}

#[cfg(windows)]
pub use win_icon::{create_hicon_from_ico_bytes, load_app_logo_rgba};

#[cfg(not(windows))]
pub fn load_app_logo_rgba() -> Option<(Vec<u8>, u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_first_ico_entry_embedded_assets() {
        for (name, bytes) in [
            ("app_logo", APP_LOGO_ICO),
            ("office", TRAY_OFFICE_ICO),
            ("balanced", TRAY_BALANCED_ICO),
            ("turbo", TRAY_TURBO_ICO),
        ] {
            let entry = extract_first_ico_entry(bytes)
                .unwrap_or_else(|| panic!("Embedded ICO '{name}' failed directory validation"));
            assert!(!entry.is_empty(), "ICO '{name}' entry must not be empty");
        }

        // Reject truncated / wrong-type headers
        assert!(extract_first_ico_entry(&[0u8; 10]).is_none());
        let mut bad_bounds = vec![0u8; 22];
        bad_bounds[2] = 1; // icon type
        bad_bounds[4] = 1; // count = 1
        bad_bounds[14] = 100; // size = 100 > len
        bad_bounds[18] = 22;
        assert!(extract_first_ico_entry(&bad_bounds).is_none());
    }

    #[test]
    fn test_bgra_to_rgba_in_place() {
        let mut buf = vec![0x11, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0x80];
        bgra_to_rgba_in_place(&mut buf);
        assert_eq!(buf, vec![0x33, 0x22, 0x11, 0xFF, 0xCC, 0xBB, 0xAA, 0x80]);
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

    #[cfg(windows)]
    #[test]
    fn test_load_app_logo_and_tray_hicons_on_windows() {
        let (rgba, w, h) = load_app_logo_rgba().expect("controlcenter_MR.ico must decode");
        assert_eq!(w, 256);
        assert_eq!(h, 256);
        assert_eq!(rgba.len(), 256 * 256 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));

        for (name, bytes) in [
            ("office", TRAY_OFFICE_ICO),
            ("balanced", TRAY_BALANCED_ICO),
            ("turbo", TRAY_TURBO_ICO),
        ] {
            let hicon = create_hicon_from_ico_bytes(bytes)
                .unwrap_or_else(|e| panic!("Failed to create HICON for {name}: {e}"));
            assert_ne!(hicon, 0);
            // SAFETY: Cleaning up the temporary test HICON created by `create_hicon_from_ico_bytes`.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(
                    hicon as windows_sys::Win32::UI::WindowsAndMessaging::HICON,
                );
            }
        }
    }
}


