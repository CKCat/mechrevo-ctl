//! Multi-tiered font definition and CJK fallback typography configuration.
//! System fonts are mapped read-only from OS page cache to avoid triple private-heap copies.

use std::path::Path;
use std::sync::OnceLock;

use eframe::egui;

const MAX_FONT_FILE_BYTES: usize = 128 * 1024 * 1024;

static CACHED_CJK_FONT: OnceLock<(&'static [u8], String)> = OnceLock::new();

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
    let fonts_dir = Path::new(base).join("Fonts");
    vec![
        fonts_dir.join("msyh.ttc"),
        fonts_dir.join("msyhbd.ttc"),
        fonts_dir.join("simhei.ttf"),
    ]
}

fn read_leaked_fallback(path: &Path) -> std::io::Result<&'static [u8]> {
    let bytes = std::fs::read(path)?;
    if bytes.is_empty() || bytes.len() > MAX_FONT_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Font file size out of range",
        ));
    }
    Ok(Box::leak(bytes.into_boxed_slice()))
}

#[cfg(windows)]
fn load_font_bytes_static(path: &Path) -> std::io::Result<&'static [u8]> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, GetFileSizeEx, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Share only `FILE_SHARE_READ` so the backing font file cannot be mutated/truncated while mapped.
    // SAFETY: `wide` is a valid null-terminated UTF-16 path.
    let hfile = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if hfile == INVALID_HANDLE_VALUE || hfile.is_null() {
        return Err(std::io::Error::last_os_error());
    }

    let mut file_size: i64 = 0;
    // SAFETY: `hfile` is an open file handle and `file_size` is a valid output pointer.
    let size_ok = unsafe { GetFileSizeEx(hfile, &raw mut file_size) } != 0;
    if !size_ok || file_size <= 0 || (file_size as u64) > (MAX_FONT_FILE_BYTES as u64) {
        // SAFETY: Closing `hfile` on early validation error.
        unsafe {
            let _ = CloseHandle(hfile);
        }
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid font file size",
        ));
    }
    let len = file_size as usize;

    // SAFETY: Creating a read-only file mapping backed by `hfile`.
    let hmap = unsafe { CreateFileMappingW(hfile, null(), PAGE_READONLY, 0, 0, null()) };
    if hmap.is_null() {
        // SAFETY: `hfile` is valid.
        unsafe {
            let _ = CloseHandle(hfile);
        }
        return read_leaked_fallback(path);
    }

    // SAFETY: Mapping the entire read-only section; view retains an internal reference after closing `hmap`.
    let view = unsafe { MapViewOfFile(hmap, FILE_MAP_READ, 0, 0, 0) };
    // SAFETY: `hmap` can be closed immediately while the mapped view and `hfile` share-lock remain alive.
    unsafe {
        let _ = CloseHandle(hmap);
    }
    if view.Value.is_null() {
        // SAFETY: Closing `hfile` before heap fallback.
        unsafe {
            let _ = CloseHandle(hfile);
        }
        return read_leaked_fallback(path);
    }

    // Intentionally keep `hfile` (share=READ) and the read-only mapped view for process lifetime so `&'static [u8]`
    // stays immutable and never copies ~19 MB x 3 into private heap pages.
    // SAFETY: `view.Value` points to `len` readable bytes valid for the lifetime of the process.
    Ok(unsafe { std::slice::from_raw_parts(view.Value.cast::<u8>(), len) })
}

#[cfg(unix)]
fn load_font_bytes_static(path: &Path) -> std::io::Result<&'static [u8]> {
    use std::fs::File;
    use std::os::unix::io::AsRawFd;
    use std::ptr::null_mut;

    let file = File::open(path)?;
    let meta = file.metadata()?;
    let len_u64 = meta.len();
    if len_u64 == 0 || len_u64 > (MAX_FONT_FILE_BYTES as u64) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid font file size",
        ));
    }
    let len = usize::try_from(len_u64)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "Font too large"))?;

    // SAFETY: Read-only private mapping backed by `file`; kernel retains reference even after `file` closes.
    let ptr = unsafe {
        libc::mmap(
            null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return read_leaked_fallback(path);
    }

    // SAFETY: `ptr` points to `len` immutable bytes mapped for the lifetime of the process.
    Ok(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })
}

#[cfg(all(not(windows), not(unix)))]
fn load_font_bytes_static(path: &Path) -> std::io::Result<&'static [u8]> {
    read_leaked_fallback(path)
}

fn find_and_map_cjk_font() -> Option<(&'static [u8], String)> {
    #[cfg(windows)]
    {
        let windir = std::env::var("WINDIR").ok();
        for path in windows_font_candidates(windir.as_deref()) {
            if path.exists() {
                if let Ok(bytes) = load_font_bytes_static(&path) {
                    return Some((bytes, path.to_string_lossy().into_owned()));
                }
            }
        }
    }

    for path_str in STATIC_FONT_CANDIDATES {
        let path = Path::new(path_str);
        if path.exists() {
            if let Ok(bytes) = load_font_bytes_static(path) {
                return Some((bytes, (*path_str).to_string()));
            }
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        let user_candidates = [
            format!("{home}/.local/share/fonts/NotoSansCJK-Regular.ttc"),
            format!("{home}/.local/share/fonts/DroidSansFallbackFull.ttf"),
            format!("{home}/.wine/drive_c/windows/Fonts/msyh.ttc"),
            format!("{home}/.wine/drive_c/windows/Fonts/simhei.ttf"),
        ];

        for path_str in &user_candidates {
            let path = Path::new(path_str);
            if path.exists() {
                if let Ok(bytes) = load_font_bytes_static(path) {
                    return Some((bytes, path_str.clone()));
                }
            }
        }
    }

    None
}

/// Builds lean `FontDefinitions` using zero-copy static CJK font data and dropping unused emoji fonts.
pub fn build_lean_font_definitions(cjk_bytes: &'static [u8]) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();

    // All UI icons are vector SVGs; drop bundled emoji fonts to save atlas & font parsing memory.
    for unused in ["NotoEmoji-Regular", "emoji-icon-font"] {
        fonts.font_data.remove(unused);
        for family_list in fonts.families.values_mut() {
            family_list.retain(|name| name != unused);
        }
    }

    fonts.font_data.insert(
        "cjk_fallback".to_owned(),
        egui::FontData::from_static(cjk_bytes),
    );

    if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        vec.insert(0, "cjk_fallback".to_owned());
    }
    if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        vec.push("cjk_fallback".to_owned());
    }

    fonts
}

/// Configures fallback font definitions prioritizing CJK glyphs to prevent placeholder '?' boxes.
pub fn setup_custom_fonts(ctx: &egui::Context) {
    if let Some((bytes, path)) = CACHED_CJK_FONT.get() {
        apply_cjk_font(ctx, bytes, path);
        return;
    }

    if let Some((bytes, path)) = find_and_map_cjk_font() {
        let (cached_bytes, cached_path) = CACHED_CJK_FONT.get_or_init(|| (bytes, path));
        apply_cjk_font(ctx, cached_bytes, cached_path);
    }
}

fn apply_cjk_font(ctx: &egui::Context, bytes: &'static [u8], path: &str) {
    let fonts = build_lean_font_definitions(bytes);
    ctx.set_fonts(fonts);
    tracing::info!("Mapped CJK fallback font (zero-copy) from: {}", path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_loading() {
        for path_str in &[
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        ] {
            let path = Path::new(path_str);
            if path.exists() {
                let bytes = load_font_bytes_static(path).unwrap();
                let fonts = build_lean_font_definitions(bytes);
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

    #[test]
    fn test_lean_font_definitions_uses_borrowed_static_and_drops_emoji_fonts() {
        static DUMMY_FONT: &[u8] = b"dummy-font-bytes";
        let defs = build_lean_font_definitions(DUMMY_FONT);
        assert!(
            matches!(
                defs.font_data.get("cjk_fallback").map(|d| &d.font),
                Some(std::borrow::Cow::Borrowed(_))
            ),
            "cjk_fallback must use Cow::Borrowed to prevent triple heap copies"
        );
        assert!(!defs.font_data.contains_key("NotoEmoji-Regular"));
        assert!(!defs.font_data.contains_key("emoji-icon-font"));
        assert_eq!(
            defs.families
                .get(&egui::FontFamily::Proportional)
                .and_then(|v| v.first())
                .map(String::as_str),
            Some("cjk_fallback")
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_mmap_windows_font_returns_valid_sfnt_header() {
        let windir = std::env::var("WINDIR").ok();
        let font_path = windows_font_candidates(windir.as_deref())
            .into_iter()
            .find(|p| p.exists())
            .expect("Windows CJK font must exist");

        let mapped = load_font_bytes_static(&font_path)
            .expect("Windows font mmap must succeed");
        assert!(mapped.len() > 1024);
        let header = &mapped[..4];
        assert!(
            header == b"ttcf" || header == [0, 1, 0, 0] || header == b"OTTO",
            "Expected SFNT/TTC header, got {header:?}"
        );
    }
}
