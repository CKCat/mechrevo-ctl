//! Multi-tiered font definition and CJK fallback typography configuration.

use eframe::egui;

const STATIC_FONT_CANDIDATES: &[&str] = &[
    // 1. WenQuanYi Micro Hei / Zen Hei (Top priority for Linux desktop CJK glyph rendering)
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
    // 2. Noto Sans CJK SC
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
    "/usr/share/fonts/truetype/arphic/uming.ttc",
    "/usr/share/fonts/truetype/arphic/ukai.ttc",
    // 3. Microsoft YaHei / SimHei (Dual-boot Windows & Wine paths)
    "/mnt/c/Windows/Fonts/msyh.ttc",
    "/mnt/c/Windows/Fonts/msyhbd.ttc",
    "/mnt/c/Windows/Fonts/simhei.ttf",
];

/// Returns Windows system font paths prioritized for CJK rendering (`%WINDIR%\Fonts`).
pub fn windows_font_candidates(windir: Option<&str>) -> Vec<std::path::PathBuf> {
    let base = windir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(r"C:\Windows");
    let fonts_dir = std::path::Path::new(base).join("Fonts");
    vec![
        fonts_dir.join("msyh.ttc"),
        fonts_dir.join("msyhbd.ttc"),
        fonts_dir.join("simhei.ttf"),
    ]
}

/// Configures fallback font definitions prioritizing CJK glyphs to prevent placeholder '?' boxes.
pub fn setup_custom_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let windir = std::env::var("WINDIR").ok();
        for path in windows_font_candidates(windir.as_deref()) {
            if path.exists() {
                if let Ok(bytes) = std::fs::read(&path) {
                    apply_cjk_font(ctx, bytes, &path.to_string_lossy());
                    return;
                }
            }
        }
    }

    // Check static system paths first
    for path in STATIC_FONT_CANDIDATES {
        if std::path::Path::new(path).exists() {
            if let Ok(bytes) = std::fs::read(path) {
                apply_cjk_font(ctx, bytes, path);
                return;
            }
        }
    }

    // Check user local home font candidates
    if let Ok(home) = std::env::var("HOME") {
        let user_candidates = [
            format!("{}/.local/share/fonts/NotoSansCJK-Regular.ttc", home),
            format!("{}/.local/share/fonts/DroidSansFallbackFull.ttf", home),
            format!("{}/.wine/drive_c/windows/Fonts/msyh.ttc", home),
            format!("{}/.wine/drive_c/windows/Fonts/simhei.ttf", home),
        ];

        for path in &user_candidates {
            if std::path::Path::new(path).exists() {
                if let Ok(bytes) = std::fs::read(path) {
                    apply_cjk_font(ctx, bytes, path);
                    return;
                }
            }
        }
    }
}

fn apply_cjk_font(ctx: &egui::Context, bytes: Vec<u8>, path: &str) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk_fallback".to_owned(),
        egui::FontData::from_owned(bytes),
    );

    if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        vec.insert(0, "cjk_fallback".to_owned());
    }
    if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        vec.push("cjk_fallback".to_owned());
    }

    ctx.set_fonts(fonts);
    tracing::info!("Loaded CJK fallback font from: {}", path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_loading() {
        for path in &[
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        ] {
            if std::path::Path::new(path).exists() {
                let bytes = std::fs::read(path).unwrap();
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert(
                    "cjk_fallback".to_owned(),
                    egui::FontData::from_owned(bytes),
                );
                if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                    vec.push("cjk_fallback".to_owned());
                }
                let ctx = egui::Context::default();
                ctx.set_fonts(fonts);

                let _ = ctx.run(Default::default(), |ctx| {
                    let galley = ctx.fonts(|f| {
                        f.layout_no_wrap(
                            "机械革命 控制中心 狂暴模式 75W".to_owned(),
                            egui::FontId::proportional(14.0),
                            egui::Color32::WHITE,
                        )
                    });
                    assert!(!galley.rows.is_empty());
                    assert!(galley.size().x > 10.0);
                });
            }
        }
    }

    #[test]
    fn test_windows_font_candidates_and_live_load() {
        let candidates = windows_font_candidates(Some(r"D:\Win"));
        assert_eq!(
            candidates,
            vec![
                std::path::PathBuf::from(r"D:\Win\Fonts\msyh.ttc"),
                std::path::PathBuf::from(r"D:\Win\Fonts\msyhbd.ttc"),
                std::path::PathBuf::from(r"D:\Win\Fonts\simhei.ttf"),
            ]
        );
        let default_candidates = windows_font_candidates(None);
        assert_eq!(
            default_candidates[0],
            std::path::PathBuf::from(r"C:\Windows\Fonts\msyh.ttc")
        );

        #[cfg(windows)]
        {
            let windir = std::env::var("WINDIR").ok();
            let found = windows_font_candidates(windir.as_deref())
                .into_iter()
                .find(|p| p.exists());
            assert!(
                found.is_some(),
                "At least one Windows CJK font (msyh.ttc/simhei.ttf) should exist"
            );
        }
    }
}
