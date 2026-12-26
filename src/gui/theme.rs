//! Theme definitions, surface elevation tokens, and styling standards
//! adhering to the Graphite + Mechanical Teal Precision Hardware Instrument system.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Margin, Rounding, Stroke, Vec2};
use serde::{Deserialize, Serialize};

/// User-selected theme preference (defaults to following OS theme).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePreference {
    pub const fn display_zh(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Dark => "深色模式",
            Self::Light => "浅色模式",
        }
    }
}

/// Concrete resolved GUI theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedTheme {
    Dark,
    Light,
}

/// Semantic color palette for dark and light modes.
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub bg_base: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_card_subtle: Color32,
    pub border_subtle: Color32,
    pub border_card: Color32,
    pub border_control: Color32,
    pub btn_inactive_bg: Color32,
    pub btn_hovered_bg: Color32,
    pub btn_active_bg: Color32,
    pub accent_cyan: Color32,
    pub accent_text: Color32,
    pub text_on_accent: Color32,
    pub accent_orange: Color32,
    pub accent_green: Color32,
    pub accent_red: Color32,
    pub danger_fill: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub nav_active_bg: Color32,
    pub accent_tint_bg: Color32,
    pub turbo_tint_bg: Color32,
    pub balanced_tint_bg: Color32,
    pub office_tint_bg: Color32,
    pub status_ok_bg: Color32,
    pub status_err_bg: Color32,
    pub spectrum_border: Color32,
}

const fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiThemePrefs {
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default = "default_true")]
    pub auto_refresh: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
}

impl Default for UiThemePrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            auto_refresh: true,
            minimize_to_tray: true,
        }
    }
}

impl UiThemePrefs {
    pub fn default_path() -> PathBuf {
        #[cfg(windows)]
        {
            let base = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("ui_prefs.json")
        }
        #[cfg(not(windows))]
        {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("ui_prefs.json")
        }
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(std::io::Error::other)?;
        crate::config::atomic_write_file(path, json.as_bytes())
    }

    pub fn load_default() -> Self {
        Self::load_from(&Self::default_path())
    }

    pub fn save_default(&self) -> std::io::Result<()> {
        self.save_to(&Self::default_path())
    }
}

/// Resolves a `ThemePreference` given whether the host OS currently prefers dark mode.
pub const fn resolve_theme(pref: ThemePreference, system_is_dark: bool) -> ResolvedTheme {
    match pref {
        ThemePreference::System => {
            if system_is_dark {
                ResolvedTheme::Dark
            } else {
                ResolvedTheme::Light
            }
        }
        ThemePreference::Dark => ResolvedTheme::Dark,
        ThemePreference::Light => ResolvedTheme::Light,
    }
}

/// Parses `gsettings` color-scheme values (`'prefer-dark'`, `'prefer-light'`, `'default'`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_linux_color_scheme(val: &str) -> Option<bool> {
    match val.trim().trim_matches('\'').trim_matches('"').to_ascii_lowercase().as_str() {
        "prefer-dark" | "dark" => Some(true),
        "prefer-light" | "light" => Some(false),
        _ => None,
    }
}

/// Parses a GTK theme name (`'Mint-Y-Dark-Aqua'`) to detect dark mode.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_gtk_theme_is_dark(val: &str) -> Option<bool> {
    let clean = val.trim().trim_matches('\'').trim_matches('"');
    if clean.is_empty() {
        return None;
    }
    Some(clean.to_ascii_lowercase().contains("dark"))
}

/// Queries whether the desktop OS currently prefers dark mode (Windows `AppsUseLightTheme`,
/// Linux Mint/Cinnamon/GNOME `gsettings`, with `eframe::Theme` fallback).
pub fn detect_system_is_dark(eframe_system_theme: Option<eframe::Theme>) -> bool {
    #[cfg(windows)]
    {
        use std::ptr::null_mut;
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
        };

        static SUBKEY_W: OnceLock<Vec<u16>> = OnceLock::new();
        static VAL_W: OnceLock<Vec<u16>> = OnceLock::new();

        let subkey_w = SUBKEY_W.get_or_init(|| {
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        });
        let val_w = VAL_W.get_or_init(|| {
            "AppsUseLightTheme"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        });
        let mut dword: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        // SAFETY: Querying a REG_DWORD value from HKCU Personalize key into stack `dword`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                val_w.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut dword).cast(),
                &raw mut size,
            )
        };
        if status == ERROR_SUCCESS {
            return dword == 0;
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::Command;

        let query = |schema: &str, key: &str| -> Option<String> {
            let out = Command::new("gsettings")
                .args(["get", schema, key])
                .output()
                .ok()?;
            if out.status.success() {
                Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
            } else {
                None
            }
        };

        for (schema, key) in [
            ("org.x.apps.portal", "color-scheme"),
            ("org.gnome.desktop.interface", "color-scheme"),
        ] {
            if let Some(raw) = query(schema, key) {
                if let Some(is_dark) = parse_linux_color_scheme(&raw) {
                    return is_dark;
                }
            }
        }
        if let Some(raw) = query("org.cinnamon.desktop.interface", "gtk-theme") {
            if let Some(is_dark) = parse_gtk_theme_is_dark(&raw) {
                return is_dark;
            }
        }
    }
    eframe_system_theme
        .map(|t| matches!(t, eframe::Theme::Dark))
        .unwrap_or(true)
}

pub const fn palette_for(resolved: ResolvedTheme) -> &'static ThemePalette {
    match resolved {
        ResolvedTheme::Dark => &DARK_PALETTE,
        ResolvedTheme::Light => &LIGHT_PALETTE,
    }
}

pub fn palette(ctx: &egui::Context) -> &'static ThemePalette {
    if ctx.style().visuals.dark_mode {
        &DARK_PALETTE
    } else {
        &LIGHT_PALETTE
    }
}

pub fn of(ui: &egui::Ui) -> &'static ThemePalette {
    if ui.visuals().dark_mode {
        &DARK_PALETTE
    } else {
        &LIGHT_PALETTE
    }
}

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    bg_base: BG_BASE,
    bg_panel: BG_PANEL,
    bg_card: BG_CARD,
    bg_card_subtle: BG_CARD_SUBTLE,
    border_subtle: BORDER_SUBTLE,
    border_card: BORDER_CARD,
    border_control: BORDER_CONTROL,
    btn_inactive_bg: BTN_INACTIVE_BG,
    btn_hovered_bg: BTN_HOVERED_BG,
    btn_active_bg: BTN_ACTIVE_BG,
    accent_cyan: ACCENT_CYAN,
    accent_text: ACCENT_TEXT,
    text_on_accent: TEXT_ON_ACCENT,
    accent_orange: ACCENT_ORANGE,
    accent_green: ACCENT_GREEN,
    accent_red: ACCENT_RED,
    danger_fill: DANGER_FILL,
    text_primary: TEXT_PRIMARY,
    text_secondary: TEXT_SECONDARY,
    text_muted: TEXT_MUTED,
    nav_active_bg: Color32::from_rgb(24, 38, 42),
    accent_tint_bg: Color32::from_rgb(20, 44, 46),
    turbo_tint_bg: Color32::from_rgb(38, 30, 22),
    balanced_tint_bg: Color32::from_rgb(20, 36, 38),
    office_tint_bg: Color32::from_rgb(18, 36, 30),
    status_ok_bg: Color32::from_rgb(16, 34, 36),
    status_err_bg: Color32::from_rgb(42, 18, 24),
    spectrum_border: Color32::from_rgba_premultiplied(28, 28, 28, 28),
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    bg_base: Color32::from_rgb(243, 245, 248),       // #F3F5F8 Porcelain canvas
    bg_panel: Color32::from_rgb(234, 236, 239),      // #EAECEF Sidebar & bottom bar
    bg_card: Color32::from_rgb(255, 255, 255),       // #FFFFFF Elevated section card
    bg_card_subtle: Color32::from_rgb(247, 249, 251),// #F7F9FB Nested tile surface
    border_subtle: Color32::from_rgb(220, 225, 232), // #DCE1E8 Subtle hairline
    border_card: Color32::from_rgb(220, 225, 232),
    border_control: Color32::from_rgb(118, 130, 148),// #768294 >=3.8:1 on white
    btn_inactive_bg: Color32::from_rgb(237, 240, 244),// #EDF0F4
    btn_hovered_bg: Color32::from_rgb(225, 230, 237), // #E1E6ED
    btn_active_bg: Color32::from_rgb(211, 219, 229),  // #D3DBE5
    accent_cyan: Color32::from_rgb(15, 118, 110),    // #0F766E Deep teal (5.4:1 with white)
    accent_text: Color32::from_rgb(15, 118, 110),    // #0F766E 5.4:1 on white card
    text_on_accent: Color32::from_rgb(255, 255, 255),
    accent_orange: Color32::from_rgb(180, 83, 9),    // #B45309 5.0:1 on white
    accent_green: Color32::from_rgb(4, 120, 87),     // #047857 5.5:1 on white
    accent_red: Color32::from_rgb(190, 18, 60),      // #BE123C 5.9:1 on white
    danger_fill: Color32::from_rgb(190, 18, 60),
    text_primary: Color32::from_rgb(17, 24, 39),     // #111827 17.7:1 on white
    text_secondary: Color32::from_rgb(55, 65, 81),   // #374151 10.3:1 on white
    text_muted: Color32::from_rgb(75, 85, 99),       // #4B5563 7.5:1 on white
    nav_active_bg: Color32::from_rgb(224, 242, 241), // #E0F2F1
    accent_tint_bg: Color32::from_rgb(224, 242, 241),
    turbo_tint_bg: Color32::from_rgb(254, 243, 199),
    balanced_tint_bg: Color32::from_rgb(224, 242, 241),
    office_tint_bg: Color32::from_rgb(209, 250, 229),
    status_ok_bg: Color32::from_rgb(230, 247, 245),
    status_err_bg: Color32::from_rgb(255, 228, 230),
    spectrum_border: Color32::from_rgba_premultiplied(2, 3, 6, 36),
};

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
pub fn configure_visuals(ctx: &egui::Context, resolved: ResolvedTheme) {
    let p = palette_for(resolved);
    let mut visuals = match resolved {
        ResolvedTheme::Dark => egui::Visuals::dark(),
        ResolvedTheme::Light => egui::Visuals::light(),
    };
    visuals.override_text_color = Some(p.text_primary);
    visuals.panel_fill = p.bg_panel;
    visuals.window_fill = p.bg_base;
    visuals.faint_bg_color = p.bg_card_subtle;
    visuals.extreme_bg_color = p.bg_base;
    visuals.slider_trailing_fill = true;

    // Non-interactive containers
    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    visuals.widgets.noninteractive.rounding = ROUNDING_CONTROL;

    // Interactive controls (inactive / hovered / active)
    visuals.widgets.inactive.bg_fill = p.btn_inactive_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_control);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.rounding = ROUNDING_CONTROL;

    visuals.widgets.hovered.bg_fill = p.btn_hovered_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent_text);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, p.text_primary);
    visuals.widgets.hovered.rounding = ROUNDING_CONTROL;

    visuals.widgets.active.bg_fill = p.btn_active_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, p.accent_cyan);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, p.text_primary);
    visuals.widgets.active.rounding = ROUNDING_CONTROL;

    visuals.selection.bg_fill = p.accent_cyan;
    visuals.selection.stroke = Stroke::new(1.5_f32, p.accent_text);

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

    fn assert_palette_wcag(label: &str, p: &ThemePalette) {
        for (name, fg, bg, min_ratio) in [
            ("text_primary on bg_card", p.text_primary, p.bg_card, 4.5),
            ("text_secondary on bg_card", p.text_secondary, p.bg_card, 4.5),
            ("text_muted on bg_card", p.text_muted, p.bg_card, 4.5),
            ("text_muted on bg_card_subtle", p.text_muted, p.bg_card_subtle, 4.5),
            ("text_primary on bg_panel", p.text_primary, p.bg_panel, 4.5),
            ("text_secondary on bg_panel", p.text_secondary, p.bg_panel, 4.5),
            ("text_on_accent on accent_cyan", p.text_on_accent, p.accent_cyan, 4.5),
            ("accent_text on bg_card", p.accent_text, p.bg_card, 4.5),
            ("accent_text on accent_tint_bg", p.accent_text, p.accent_tint_bg, 4.5),
            ("text_primary on nav_active_bg", p.text_primary, p.nav_active_bg, 4.5),
            ("text_primary on status_ok_bg", p.text_primary, p.status_ok_bg, 4.5),
            ("text_primary on status_err_bg", p.text_primary, p.status_err_bg, 4.5),
            ("accent_orange on bg_card", p.accent_orange, p.bg_card, 4.5),
            ("accent_green on bg_card", p.accent_green, p.bg_card, 4.5),
            ("accent_red on bg_card", p.accent_red, p.bg_card, 4.5),
            ("WHITE on danger_fill", Color32::WHITE, p.danger_fill, 4.5),
            ("border_control on bg_card", p.border_control, p.bg_card, 3.0),
            ("accent_cyan on bg_card", p.accent_cyan, p.bg_card, 3.0),
        ] {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= min_ratio,
                "[{label}] {name} contrast {ratio:.2}:1 is below {min_ratio:.1}:1"
            );
        }
    }

    #[test]
    fn test_light_and_dark_palettes_meet_wcag_aa_contrast() {
        assert_ne!(
            LIGHT_PALETTE.bg_card, DARK_PALETTE.bg_card,
            "LIGHT_PALETTE must be distinct from DARK_PALETTE"
        );
        assert_palette_wcag("DARK", &DARK_PALETTE);
        assert_palette_wcag("LIGHT", &LIGHT_PALETTE);
    }

    #[test]
    fn test_theme_preference_default_and_resolution() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(resolve_theme(ThemePreference::System, true), ResolvedTheme::Dark);
        assert_eq!(resolve_theme(ThemePreference::System, false), ResolvedTheme::Light);
        assert_eq!(resolve_theme(ThemePreference::Dark, false), ResolvedTheme::Dark);
        assert_eq!(resolve_theme(ThemePreference::Light, true), ResolvedTheme::Light);
    }

    #[test]
    fn test_ui_theme_prefs_persistence_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui_prefs.json");
        let defaults = UiThemePrefs::load_from(&path);
        assert_eq!(defaults.theme, ThemePreference::System);
        assert!(defaults.auto_refresh);
        assert!(defaults.minimize_to_tray);

        // Legacy JSON missing new fields must default them to true.
        std::fs::write(&path, r#"{"theme":"light"}"#).unwrap();
        let legacy = UiThemePrefs::load_from(&path);
        assert_eq!(legacy.theme, ThemePreference::Light);
        assert!(legacy.auto_refresh);
        assert!(legacy.minimize_to_tray);

        let prefs = UiThemePrefs {
            theme: ThemePreference::Light,
            auto_refresh: false,
            minimize_to_tray: false,
        };
        prefs.save_to(&path).unwrap();
        let loaded = UiThemePrefs::load_from(&path);
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn test_linux_theme_parsers() {
        assert_eq!(parse_linux_color_scheme("'prefer-dark'"), Some(true));
        assert_eq!(parse_linux_color_scheme("'prefer-light'"), Some(false));
        assert_eq!(parse_linux_color_scheme("'default'"), None);
        assert_eq!(parse_gtk_theme_is_dark("'Mint-Y-Dark-Aqua'"), Some(true));
        assert_eq!(parse_gtk_theme_is_dark("'Mint-Y-Aqua'"), Some(false));
        assert_eq!(parse_gtk_theme_is_dark("''"), None);
    }
}
