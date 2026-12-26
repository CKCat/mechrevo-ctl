//! Windows display color enhancement (3x256 Gamma LUT + DWM Magnification saturation matrix)
//! and WCS ICC monitor color profile management.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{MechrevoError, Result};

/// Preset display color modes ported from the official Control Center.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorPreset {
    Standard,
    Vivid,
    Gaming,
    Movie,
    Reading,
    Custom,
}

impl ColorPreset {
    pub fn display_zh(self) -> &'static str {
        match self {
            Self::Standard => "标准默认",
            Self::Vivid => "多彩模式",
            Self::Gaming => "游戏模式",
            Self::Movie => "电影模式",
            Self::Reading => "阅读护眼",
            Self::Custom => "自定义模式",
        }
    }

    pub fn as_slug(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Vivid => "vivid",
            Self::Gaming => "gaming",
            Self::Movie => "movie",
            Self::Reading => "reading",
            Self::Custom => "custom",
        }
    }
}

impl fmt::Display for ColorPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_zh())
    }
}

impl FromStr for ColorPreset {
    type Err = MechrevoError;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "standard" | "default" => Ok(Self::Standard),
            "vivid" | "colorful" => Ok(Self::Vivid),
            "gaming" | "game" => Ok(Self::Gaming),
            "movie" | "video" | "cinema" => Ok(Self::Movie),
            "reading" | "read" | "eyecare" => Ok(Self::Reading),
            "custom" => Ok(Self::Custom),
            other => Err(MechrevoError::InvalidParameter(format!(
                "Unknown color preset '{other}': expected standard, vivid, gaming, movie, reading, or custom"
            ))),
        }
    }
}

/// Persisted display color enhancement settings (Session 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayColorSettings {
    pub enabled: bool,
    pub preset: ColorPreset,
    /// Brightness offset in `[-50, 50]` (0 = neutral).
    pub brightness: i32,
    /// Color temperature in Kelvin (`3500..=10000`, `6500` = neutral D65).
    pub color_temp_k: u32,
    /// Color saturation percentage (`0..=200`, `100` = neutral).
    pub saturation_percent: u32,
    /// Display gamma exponent (`0.50..=2.50`, `1.00` = neutral).
    pub gamma: f32,
    /// Red channel gain percentage (`50..=150`, `100` = neutral).
    pub red_percent: u32,
    /// Green channel gain percentage (`50..=150`, `100` = neutral).
    pub green_percent: u32,
    /// Blue channel gain percentage (`50..=150`, `100` = neutral).
    pub blue_percent: u32,
    /// Persisted monitor ICC/ICM profile path to verify and re-apply on startup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icc_profile_path: Option<String>,
}

impl Default for DisplayColorSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: ColorPreset::Standard,
            brightness: 0,
            color_temp_k: 6500,
            saturation_percent: 100,
            gamma: 1.0,
            red_percent: 100,
            green_percent: 100,
            blue_percent: 100,
            icc_profile_path: None,
        }
    }
}

impl DisplayColorSettings {
    pub fn apply_preset(&mut self, preset: ColorPreset) {
        match preset {
            ColorPreset::Standard => {
                let icc_profile_path = self.icc_profile_path.take();
                *self = Self {
                    icc_profile_path,
                    ..Self::default()
                };
            }
            ColorPreset::Vivid => {
                self.enabled = true;
                self.preset = ColorPreset::Vivid;
                self.brightness = 4;
                self.color_temp_k = 6500;
                self.saturation_percent = 125;
                self.gamma = 1.05;
                self.red_percent = 100;
                self.green_percent = 100;
                self.blue_percent = 100;
            }
            ColorPreset::Gaming => {
                self.enabled = true;
                self.preset = ColorPreset::Gaming;
                self.brightness = 8;
                self.color_temp_k = 6800;
                self.saturation_percent = 120;
                self.gamma = 1.15;
                self.red_percent = 100;
                self.green_percent = 100;
                self.blue_percent = 100;
            }
            ColorPreset::Movie => {
                self.enabled = true;
                self.preset = ColorPreset::Movie;
                self.brightness = 2;
                self.color_temp_k = 6200;
                self.saturation_percent = 115;
                self.gamma = 1.08;
                self.red_percent = 100;
                self.green_percent = 100;
                self.blue_percent = 100;
            }
            ColorPreset::Reading => {
                self.enabled = true;
                self.preset = ColorPreset::Reading;
                self.brightness = -5;
                self.color_temp_k = 4800;
                self.saturation_percent = 90;
                self.gamma = 1.0;
                self.red_percent = 100;
                self.green_percent = 96;
                self.blue_percent = 82;
            }
            ColorPreset::Custom => {
                self.enabled = true;
                self.preset = ColorPreset::Custom;
            }
        }
    }

    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            preset: self.preset,
            brightness: self.brightness.clamp(-50, 50),
            color_temp_k: self.color_temp_k.clamp(3500, 10000),
            saturation_percent: self.saturation_percent.clamp(0, 200),
            gamma: self.gamma.clamp(0.50, 2.50),
            red_percent: self.red_percent.clamp(50, 150),
            green_percent: self.green_percent.clamp(50, 150),
            blue_percent: self.blue_percent.clamp(50, 150),
            icc_profile_path: self.icc_profile_path.clone(),
        }
    }

    pub fn default_path() -> PathBuf {
        #[cfg(windows)]
        {
            let base = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("display_color.json")
        }
        #[cfg(not(windows))]
        {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("display_color.json")
        }
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .map(|s| s.clamped())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(&self.clamped()).map_err(|e| {
            MechrevoError::HardwareInterface(format!("Failed to serialize color settings: {e}"))
        })?;
        crate::config::atomic_write_file(path, json.as_bytes())?;
        Ok(())
    }

    pub fn load_default() -> Self {
        Self::load_from(&Self::default_path())
    }

    pub fn save_default(&self) -> Result<()> {
        self.save_to(&Self::default_path())
    }
}

/// Returns `Some(path)` when a saved ICC profile exists on disk and does not match the currently active profile filename.
pub fn pending_icc_restore_path(
    saved_path: Option<&str>,
    active_icc_name: Option<&str>,
) -> Option<PathBuf> {
    let path_str = saved_path?.trim();
    if path_str.is_empty() {
        return None;
    }
    let path = PathBuf::from(path_str);
    if !path.is_file() {
        return None;
    }
    let file_name = path.file_name()?.to_str()?;
    if active_icc_name.is_some_and(|cur| cur.eq_ignore_ascii_case(file_name)) {
        return None;
    }
    Some(path)
}

/// Loads `display_color.json` and applies saved color enhancement (if enabled)
/// plus saved monitor ICC profile (if missing from active WCS association).
pub fn restore_saved_display_color_and_icc() {
    let settings = DisplayColorSettings::load_default();
    if settings.enabled {
        if let Err(e) = apply_display_color(&settings) {
            tracing::warn!("Failed to restore saved display color settings: {e}");
        }
    }
    let active_icc = get_active_monitor_icc_profile();
    if let Some(icc_path) =
        pending_icc_restore_path(settings.icc_profile_path.as_deref(), active_icc.as_deref())
    {
        if let Err(e) = apply_icc_profile(&icc_path) {
            tracing::warn!(
                "Failed to restore saved ICC profile '{}': {e}",
                icc_path.display()
            );
        }
    }
}

/// Discovered ICC/ICM color profile file on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IccProfileEntry {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

/// Builds the Windows ICC profile search directory list in priority order:
/// install-dir `icc` first, Windows Color store second, legacy `oem_backup` and OEM dir last.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_icc_search_dirs(
    exe_dir: Option<&Path>,
    program_data: &Path,
    sys_root: &Path,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("icc"));
    }
    candidates.push(sys_root.join("System32").join("spool").join("drivers").join("color"));
    candidates.push(program_data.join("mechrevo").join("oem_backup").join("ICCProfile"));
    candidates.push(PathBuf::from(
        r"C:\Program Files\OEM\机械革命电竞控制台\UniwillService\MyControlCenter\ICCProfile",
    ));
    candidates
}

/// Scans candidate directories in priority order for non-empty `.icm`/`.icc` files,
/// deduplicating by case-insensitive filename so higher-priority directories win.
// Tested cross-platform on Linux (`mod tests`) even though production callers live under `#[cfg(windows)]`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn discover_icc_profiles_in_dirs(dirs: &[PathBuf]) -> Vec<IccProfileEntry> {
    let mut seen_names = HashSet::new();
    let mut results = Vec::new();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if ext != "icm" && ext != "icc" {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() == 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let key = name.to_ascii_lowercase();
            if seen_names.insert(key) {
                results.push(IccProfileEntry {
                    name,
                    path: path.to_string_lossy().to_string(),
                    size_bytes: meta.len(),
                });
            }
        }
    }

    results
}

fn raw_kelvin_rgb(kelvin: u32) -> (f32, f32, f32) {
    let temp = (kelvin.clamp(3500, 10000) as f32) / 100.0;
    let r = if temp <= 66.0 {
        255.0
    } else {
        (329.698_73 * (temp - 60.0).powf(-0.133_204_76)).clamp(0.0, 255.0)
    };
    let g = if temp <= 66.0 {
        (99.470_8 * temp.ln() - 161.119_57).clamp(0.0, 255.0)
    } else {
        (288.122_16 * (temp - 60.0).powf(-0.075_514_846)).clamp(0.0, 255.0)
    };
    let b = if temp >= 66.0 {
        255.0
    } else if temp <= 19.0 {
        0.0
    } else {
        (138.517_73 * (temp - 10.0).ln() - 305.044_8).clamp(0.0, 255.0)
    };
    (r / 255.0, g / 255.0, b / 255.0)
}

/// Converts color temperature in Kelvin (`3500..=10000`) to normalized RGB multipliers,
/// anchored strictly at `(1.0, 1.0, 1.0)` for `6500K`.
pub fn kelvin_to_rgb_gains(kelvin: u32) -> (f32, f32, f32) {
    let clamped = kelvin.clamp(3500, 10000);
    if clamped == 6500 {
        return (1.0, 1.0, 1.0);
    }
    let (r65, g65, b65) = raw_kelvin_rgb(6500);
    let (r, g, b) = raw_kelvin_rgb(clamped);
    let rn = r / r65.max(0.01);
    let gn = g / g65.max(0.01);
    let bn = b / b65.max(0.01);
    let peak = rn.max(gn).max(bn).max(0.001);
    (rn / peak, gn / peak, bn / peak)
}

/// Builds a 3x256 16-bit RGB Gamma LUT (`[R, G, B][0..256]`) suitable for `SetDeviceGammaRamp`.
pub fn build_gamma_ramp(settings: &DisplayColorSettings) -> [[u16; 256]; 3] {
    if !settings.enabled {
        let mut linear = [[0u16; 256]; 3];
        for (i, slot) in linear[0].iter_mut().enumerate() {
            *slot = u16::try_from(i * 257).unwrap_or(u16::MAX);
        }
        linear[1] = linear[0];
        linear[2] = linear[0];
        return linear;
    }

    let s = settings.clamped();
    let bright_offset = (s.brightness as f32) * 0.004; // Safe [-0.20, +0.20] range
    let inv_gamma = 1.0 / s.gamma;
    let (kt_r, kt_g, kt_b) = kelvin_to_rgb_gains(s.color_temp_k);
    let gains = [
        kt_r * (s.red_percent as f32 / 100.0),
        kt_g * (s.green_percent as f32 / 100.0),
        kt_b * (s.blue_percent as f32 / 100.0),
    ];

    let mut ramp = [[0u16; 256]; 3];
    for (lut, gain) in ramp.iter_mut().zip(gains.iter()) {
        let mut prev = 0u16;
        for (i, slot) in lut.iter_mut().enumerate() {
            let x = (i as f32) / 255.0;
            let gamma_ed = x.powf(inv_gamma);
            let mapped = (gamma_ed * (*gain) + bright_offset).clamp(0.0, 1.0);
            let raw_u16 = (mapped * 65535.0).round();
            let clamped = (raw_u16 as u32).min(u32::from(u16::MAX)) as u16;
            // Enforce monotonic non-decreasing LUT to avoid GDI driver rejection.
            let val = clamped.max(prev);
            *slot = val;
            prev = val;
        }
    }
    ramp
}

/// Builds a 5x5 row-major `MAGCOLOREFFECT` matrix for full-screen DWM saturation adjustment.
pub fn build_saturation_matrix(settings: &DisplayColorSettings) -> [f32; 25] {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    if !settings.enabled {
        return identity;
    }

    let sat_pct = settings.saturation_percent.clamp(0, 200);
    if sat_pct == 100 {
        return identity;
    }

    // Rec.709 luminance weights for row-vector multiplication (`out = in * M`).
    let s = (sat_pct as f32) / 100.0;
    let inv = 1.0 - s;
    let r_w = 0.2126 * inv;
    let g_w = 0.7152 * inv;
    let b_w = 0.0722 * inv;

    [
        r_w + s, r_w,     r_w,     0.0, 0.0, //
        g_w,     g_w + s, g_w,     0.0, 0.0, //
        b_w,     b_w,     b_w + s, 0.0, 0.0, //
        0.0,     0.0,     0.0,     1.0, 0.0, //
        0.0,     0.0,     0.0,     0.0, 1.0,
    ]
}

#[cfg(windows)]
mod win_color {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::Foundation::{FALSE, GetLastError, HWND, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_MULTI_DRIVER,
        DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, EnumDisplayDevicesW, GetDC, HDC,
        ReleaseDC,
    };
    use windows_sys::Win32::UI::ColorSystem::{
        CPT_ICC, CPST_NONE, CPST_RGB_WORKING_SPACE, InstallColorProfileW, SetDeviceGammaRamp,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER, WcsAssociateColorProfileWithDevice,
        WcsDisassociateColorProfileFromDevice, WcsGetDefaultColorProfile,
        WcsGetDefaultColorProfileSize, WcsSetCalibrationManagementState,
        WcsSetDefaultColorProfile, WcsSetUsePerUserProfiles,
    };
    use windows_sys::Win32::UI::Magnification::{
        MAGCOLOREFFECT, MagInitialize, MagSetFullscreenColorEffect, MagUninitialize,
    };

    use crate::error::{MechrevoError, Result};

    use super::{
        DisplayColorSettings, IccProfileEntry, build_gamma_ramp, build_saturation_matrix,
    };

    const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 1;
    const CLASS_MONITOR: u32 = 0x6D6E_7472; // 'mntr'

    static MAG_INITIALIZED: AtomicBool = AtomicBool::new(false);

    struct OwnedScreenDc(HDC);

    impl Drop for OwnedScreenDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was acquired via `GetDC(null_mut())`.
                unsafe {
                    ReleaseDC(null_mut() as HWND, self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn utf16_slice_to_string(slice: &[u16]) -> String {
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..end]).trim().to_string()
    }

    fn apply_saturation_effect(settings: &DisplayColorSettings) -> Result<()> {
        let needs_non_identity = settings.enabled && settings.saturation_percent != 100;
        if !needs_non_identity && !MAG_INITIALIZED.load(Ordering::Relaxed) {
            return Ok(());
        }

        if !MAG_INITIALIZED.load(Ordering::Relaxed) {
            // SAFETY: Initializes Windows Magnification API once for the desktop session.
            if unsafe { MagInitialize() } == FALSE {
                return Err(MechrevoError::HardwareInterface(
                    "MagInitialize failed (desktop compositor unavailable)".to_string(),
                ));
            }
            MAG_INITIALIZED.store(true, Ordering::Relaxed);
        }

        let effect = MAGCOLOREFFECT {
            transform: build_saturation_matrix(settings),
        };
        // SAFETY: `effect` is an initialized 5x5 `MAGCOLOREFFECT`.
        if unsafe { MagSetFullscreenColorEffect(&raw const effect) } == FALSE {
            // SAFETY: Reads last error from `MagSetFullscreenColorEffect`.
            let err = unsafe { GetLastError() };
            return Err(MechrevoError::HardwareInterface(format!(
                "MagSetFullscreenColorEffect failed (Win32 error {err})"
            )));
        }
        Ok(())
    }

    /// Applies 3x256 GDI Gamma LUT and DWM fullscreen saturation matrix in Session 1.
    pub fn apply_display_color(settings: &DisplayColorSettings) -> Result<()> {
        // SAFETY: Passing null HWND retrieves the primary display screen DC.
        let dc = OwnedScreenDc(unsafe { GetDC(null_mut()) });
        if dc.0.is_null() {
            return Err(MechrevoError::HardwareInterface(
                "GetDC(NULL) failed when applying display color".to_string(),
            ));
        }

        let ramp = build_gamma_ramp(settings);
        // SAFETY: `ramp` is a contiguous 3x256 `[u16; 256]` Gamma LUT required by `SetDeviceGammaRamp`.
        let ok = unsafe { SetDeviceGammaRamp(dc.0, ramp.as_ptr().cast::<c_void>()) };
        if ok == FALSE {
            // SAFETY: Reads error set by `SetDeviceGammaRamp`.
            let err = unsafe { GetLastError() };
            return Err(MechrevoError::HardwareInterface(format!(
                "SetDeviceGammaRamp failed (Win32 error {err}); ensure display supports 16-bit gamma LUT"
            )));
        }

        if let Err(e) = apply_saturation_effect(settings) {
            tracing::warn!("Display saturation effect skipped: {}", e);
        }
        Ok(())
    }

    /// Restores neutral fullscreen color effect and releases Magnification API resources on exit.
    pub fn shutdown_display_color_effects() {
        if MAG_INITIALIZED.swap(false, Ordering::Relaxed) {
            let neutral = DisplayColorSettings::default();
            let effect = MAGCOLOREFFECT {
                transform: build_saturation_matrix(&neutral),
            };
            // SAFETY: Resetting fullscreen effect to identity before uninitializing Magnification.
            unsafe {
                let _ = MagSetFullscreenColorEffect(&raw const effect);
                let _ = MagUninitialize();
            }
        }
    }

    /// Enumerates non-empty `.icm`/`.icc` files prioritizing `<exe_dir>\icc` first.
    pub fn discover_icc_profiles() -> Vec<IccProfileEntry> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let program_data = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        let sys_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));

        let candidates = super::windows_icc_search_dirs(
            exe_dir.as_deref(),
            &program_data,
            &sys_root,
        );
        super::discover_icc_profiles_in_dirs(&candidates)
    }

    /// Finds the primary monitor `DeviceKey` using the two-stage `EnumDisplayDevicesW` flow.
    pub fn get_primary_monitor_device_key() -> Option<String> {
        let mut adapter_idx: u32 = 0;
        let mut primary_adapter_name: Option<String> = None;

        loop {
            // SAFETY: `DISPLAY_DEVICEW` is a POD Win32 struct.
            let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            dd.cb = u32::try_from(std::mem::size_of::<DISPLAY_DEVICEW>()).ok()?;
            // SAFETY: Enumerating primary display adapter.
            if unsafe {
                EnumDisplayDevicesW(
                    null(),
                    adapter_idx,
                    &raw mut dd,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            } == FALSE
            {
                break;
            }
            adapter_idx = adapter_idx.saturating_add(1);
            let required = DISPLAY_DEVICE_ATTACHED_TO_DESKTOP | DISPLAY_DEVICE_PRIMARY_DEVICE;
            if (dd.StateFlags & required) == required {
                primary_adapter_name = Some(utf16_slice_to_string(&dd.DeviceName));
                break;
            }
        }

        let adapter_name = primary_adapter_name?;
        let adapter_w = to_wide_null(&adapter_name);
        let mut mon_idx: u32 = 0;
        loop {
            // SAFETY: `DISPLAY_DEVICEW` is a POD Win32 struct.
            let mut mon: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            mon.cb = u32::try_from(std::mem::size_of::<DISPLAY_DEVICEW>()).ok()?;
            // SAFETY: Enumerating attached monitors on `adapter_w`.
            if unsafe {
                EnumDisplayDevicesW(
                    adapter_w.as_ptr(),
                    mon_idx,
                    &raw mut mon,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            } == FALSE
            {
                break;
            }
            mon_idx = mon_idx.saturating_add(1);
            let flags = DISPLAY_DEVICE_ATTACHED_TO_DESKTOP | DISPLAY_DEVICE_MULTI_DRIVER;
            if (mon.StateFlags & flags) == flags {
                let key = utf16_slice_to_string(&mon.DeviceKey);
                if !key.is_empty() {
                    return Some(key);
                }
            }
        }

        None
    }

    fn query_wcs_default_for_subtype(device_w: &[u16], subtype: i32) -> Option<String> {
        let mut cb_bytes: u32 = 0;
        // SAFETY: Probing required UTF-16 buffer size for `WcsGetDefaultColorProfile`.
        let ok1 = unsafe {
            WcsGetDefaultColorProfileSize(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                device_w.as_ptr(),
                CPT_ICC,
                subtype,
                0,
                &raw mut cb_bytes,
            )
        };
        if ok1 == FALSE || !(2..=2048).contains(&cb_bytes) {
            return None;
        }
        let word_len = usize::try_from(cb_bytes).ok()?.div_ceil(2);
        let mut buf = vec![0u16; word_len];
        // SAFETY: `buf` has capacity >= `cb_bytes` bytes.
        let ok2 = unsafe {
            WcsGetDefaultColorProfile(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                device_w.as_ptr(),
                CPT_ICC,
                subtype,
                0,
                cb_bytes,
                buf.as_mut_ptr(),
            )
        };
        if ok2 == FALSE {
            return None;
        }
        let name = utf16_slice_to_string(&buf);
        if name.is_empty() { None } else { Some(name) }
    }

    /// Queries the currently active default ICC profile name for the primary monitor.
    pub fn get_active_monitor_icc_profile() -> Option<String> {
        let dev_key = get_primary_monitor_device_key()?;
        let dev_w = to_wide_null(&dev_key);
        query_wcs_default_for_subtype(&dev_w, CPST_NONE)
            .or_else(|| query_wcs_default_for_subtype(&dev_w, CPST_RGB_WORKING_SPACE))
    }

    /// Installs (if external), associates, and sets a `.icm`/`.icc` file as the primary monitor's WCS profile.
    pub fn apply_icc_profile(path: &Path) -> Result<String> {
        if !path.is_file() {
            return Err(MechrevoError::InvalidParameter(format!(
                "ICC profile file not found: {}",
                path.display()
            )));
        }
        let meta = std::fs::metadata(path)?;
        if meta.len() == 0 {
            return Err(MechrevoError::InvalidParameter(format!(
                "Refusing empty 0-byte ICC profile: {}",
                path.display()
            )));
        }

        let dev_key = get_primary_monitor_device_key().ok_or_else(|| {
            MechrevoError::HardwareInterface("No active primary monitor DeviceKey found".to_string())
        })?;
        let dev_w = to_wide_null(&dev_key);

        let full_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let full_str = full_path.to_string_lossy();
        let clean_full = full_str.strip_prefix(r"\\?\").unwrap_or(&full_str);
        let full_w = to_wide_null(clean_full);

        // Best-effort install into Windows color store (ignore failure if already registered or unprivileged for system copy).
        // SAFETY: `full_w` is NUL-terminated UTF-16 path.
        unsafe {
            let _ = InstallColorProfileW(null(), full_w.as_ptr());
            let _ = WcsSetUsePerUserProfiles(dev_w.as_ptr(), CLASS_MONITOR, TRUE);
        }

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| MechrevoError::InvalidParameter("Invalid ICC filename".to_string()))?;
        let name_w = to_wide_null(file_name);

        // Try associating by filename in color store first, then fall back to full path.
        // SAFETY: `name_w` / `full_w` and `dev_w` are valid NUL-terminated UTF-16 strings.
        let assoc_ok = unsafe {
            WcsAssociateColorProfileWithDevice(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                name_w.as_ptr(),
                dev_w.as_ptr(),
            ) != FALSE
                || WcsAssociateColorProfileWithDevice(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    full_w.as_ptr(),
                    dev_w.as_ptr(),
                ) != FALSE
        };
        if !assoc_ok {
            // SAFETY: Reads last error from `WcsAssociateColorProfileWithDevice`.
            let err = unsafe { GetLastError() };
            return Err(MechrevoError::HardwareInterface(format!(
                "WcsAssociateColorProfileWithDevice('{file_name}') failed (Win32 error {err})"
            )));
        }

        // SAFETY: Sets `file_name` (or full path fallback) as the per-user default ICC profile for the primary monitor.
        let set_ok = unsafe {
            WcsSetDefaultColorProfile(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                dev_w.as_ptr(),
                CPT_ICC,
                CPST_NONE,
                0,
                name_w.as_ptr(),
            ) != FALSE
                || WcsSetDefaultColorProfile(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    dev_w.as_ptr(),
                    CPT_ICC,
                    CPST_RGB_WORKING_SPACE,
                    0,
                    name_w.as_ptr(),
                ) != FALSE
                || WcsSetDefaultColorProfile(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    dev_w.as_ptr(),
                    CPT_ICC,
                    CPST_NONE,
                    0,
                    full_w.as_ptr(),
                ) != FALSE
                || WcsSetDefaultColorProfile(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    dev_w.as_ptr(),
                    CPT_ICC,
                    CPST_RGB_WORKING_SPACE,
                    0,
                    full_w.as_ptr(),
                ) != FALSE
        };
        if !set_ok {
            // SAFETY: Reads last error from `WcsSetDefaultColorProfile`.
            let err = unsafe { GetLastError() };
            return Err(MechrevoError::HardwareInterface(format!(
                "WcsSetDefaultColorProfile('{file_name}') failed (Win32 error {err})"
            )));
        }

        // Best-effort enable WCS calibration loader; requires elevation on some builds.
        // SAFETY: `TRUE` enables WCS calibration management state.
        unsafe {
            let _ = WcsSetCalibrationManagementState(TRUE);
        }

        Ok(file_name.to_string())
    }

    /// Disassociates an ICC profile from the primary monitor (per-user WCS scope).
    pub fn clear_icc_profile(profile_name: &str) -> Result<()> {
        let dev_key = get_primary_monitor_device_key().ok_or_else(|| {
            MechrevoError::HardwareInterface("No active primary monitor DeviceKey found".to_string())
        })?;
        let dev_w = to_wide_null(&dev_key);
        let name_w = to_wide_null(profile_name);
        // SAFETY: `name_w` and `dev_w` are NUL-terminated UTF-16 strings.
        let ok = unsafe {
            WcsDisassociateColorProfileFromDevice(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                name_w.as_ptr(),
                dev_w.as_ptr(),
            )
        };
        if ok == FALSE {
            // SAFETY: Reads last error from `WcsDisassociateColorProfileFromDevice`.
            let err = unsafe { GetLastError() };
            return Err(MechrevoError::HardwareInterface(format!(
                "WcsDisassociateColorProfileFromDevice('{profile_name}') failed (Win32 error {err})"
            )));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux_color {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use crate::error::{MechrevoError, Result};

    use super::{
        DisplayColorSettings, IccProfileEntry, discover_icc_profiles_in_dirs, kelvin_to_rgb_gains,
    };

    pub(crate) fn linux_icc_search_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![PathBuf::from("/usr/local/share/mechrevo-ctl/icc")];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                dirs.push(parent.join("icc"));
            }
        }
        dirs.push(PathBuf::from("./drivers/windows/ICCProfile"));
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                dirs.push(PathBuf::from(home).join(".local/share/icc"));
            }
        }
        dirs.push(PathBuf::from("/usr/share/color/icc"));
        dirs
    }

    pub(crate) fn parse_colormgr_primary_display(stdout: &str) -> Option<(String, Option<String>)> {
        let mut fallback: Option<(String, Option<String>)> = None;
        let mut dev_id: Option<String> = None;
        let mut active_icc: Option<String> = None;
        let mut is_primary = false;

        let flush = |dev_id: &mut Option<String>,
                     active_icc: &mut Option<String>,
                     is_primary: bool,
                     fallback: &mut Option<(String, Option<String>)>|
         -> Option<(String, Option<String>)> {
            let id = dev_id.take()?;
            let icc = active_icc.take();
            let entry = (id, icc);
            if is_primary {
                return Some(entry);
            }
            if fallback.is_none() {
                *fallback = Some(entry);
            }
            None
        };

        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if let Some(found) = flush(&mut dev_id, &mut active_icc, is_primary, &mut fallback)
                {
                    return Some(found);
                }
                is_primary = false;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("Device ID:") {
                dev_id = Some(rest.trim().to_string());
            } else if trimmed == "Metadata:      OutputPriority=primary"
                || (trimmed.starts_with("Metadata:") && trimmed.contains("OutputPriority=primary"))
            {
                is_primary = true;
            } else if active_icc.is_none()
                && (trimmed.ends_with(".icc") || trimmed.ends_with(".icm")
                    || trimmed.ends_with(".ICC") || trimmed.ends_with(".ICM"))
            {
                let fname = Path::new(trimmed)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| trimmed.to_string());
                active_icc = Some(fname);
            }
        }

        flush(&mut dev_id, &mut active_icc, is_primary, &mut fallback).or(fallback)
    }

    fn find_colormgr_profile_id_by_filename(path: &Path) -> Option<String> {
        let out = Command::new("colormgr")
            .args(["find-profile-by-filename", &path.to_string_lossy()])
            .output()
            .ok()?;
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(rest) = line.trim().strip_prefix("Profile ID:") {
                    return Some(rest.trim().to_string());
                }
            }
        }
        None
    }

    fn find_colormgr_profile_id_by_name(name: &str) -> Option<String> {
        let out = Command::new("colormgr")
            .arg("get-profiles")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let target_lower = name.to_ascii_lowercase();
        let mut cur_id: Option<String> = None;
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                cur_id = None;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("Profile ID:") {
                cur_id = Some(rest.trim().to_string());
            } else if let Some(rest) = trimmed.strip_prefix("Filename:") {
                let fname = Path::new(rest.trim())
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if fname == target_lower {
                    return cur_id;
                }
            }
        }
        None
    }

    pub fn discover_icc_profiles() -> Vec<IccProfileEntry> {
        discover_icc_profiles_in_dirs(&linux_icc_search_dirs())
    }

    pub fn get_active_monitor_icc_profile() -> Option<String> {
        let out = Command::new("colormgr")
            .args(["get-devices-by-kind", "display"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_colormgr_primary_display(&String::from_utf8_lossy(&out.stdout))
            .and_then(|(_, icc)| icc)
    }

    pub fn apply_display_color(settings: &DisplayColorSettings) -> Result<()> {
        let (output_name, _) = super::super::display::query_primary_output_and_refresh()?;
        let (gamma_arg, bright_arg) = if !settings.enabled {
            ("1.000:1.000:1.000".to_string(), "1.000".to_string())
        } else {
            let (kr, kg, kb) = kelvin_to_rgb_gains(settings.color_temp_k);
            let base_g = settings.gamma.clamp(0.50, 2.50);
            let r = (base_g * kr * (settings.red_percent as f32 / 100.0)).clamp(0.20, 3.00);
            let g = (base_g * kg * (settings.green_percent as f32 / 100.0)).clamp(0.20, 3.00);
            let b = (base_g * kb * (settings.blue_percent as f32 / 100.0)).clamp(0.20, 3.00);
            let br = (1.0 + (settings.brightness as f32) * 0.01).clamp(0.30, 1.50);
            (format!("{r:.3}:{g:.3}:{b:.3}"), format!("{br:.3}"))
        };

        let out = Command::new("xrandr")
            .args([
                "--output",
                &output_name,
                "--gamma",
                &gamma_arg,
                "--brightness",
                &bright_arg,
            ])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!("Failed to execute xrandr: {e}"))
            })?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "xrandr color update failed: {}",
                err.trim()
            )));
        }
        Ok(())
    }

    pub fn shutdown_display_color_effects() {}

    pub fn apply_icc_profile(path: &Path) -> Result<String> {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| {
                MechrevoError::InvalidParameter("Invalid ICC profile path".to_string())
            })?;
        let dev_out = Command::new("colormgr")
            .args(["get-devices-by-kind", "display"])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!("Failed to execute colormgr: {e}"))
            })?;
        if !dev_out.status.success() {
            return Err(MechrevoError::HardwareInterface(
                "colormgr get-devices-by-kind display failed".to_string(),
            ));
        }
        let (dev_id, _) =
            parse_colormgr_primary_display(&String::from_utf8_lossy(&dev_out.stdout)).ok_or_else(
                || {
                    MechrevoError::HardwareInterface(
                        "No display device found in colormgr".to_string(),
                    )
                },
            )?;

        // `import-profile` may return non-zero if the profile was already imported; proceed to lookup.
        let _ = Command::new("colormgr")
            .args(["import-profile", &path.to_string_lossy()])
            .output();

        let prof_id = find_colormgr_profile_id_by_filename(path)
            .or_else(|| find_colormgr_profile_id_by_name(&file_name))
            .ok_or_else(|| {
                MechrevoError::HardwareInterface(format!(
                    "Failed to locate colormgr Profile ID for '{file_name}' after import"
                ))
            })?;

        let _ = Command::new("colormgr")
            .args(["device-add-profile", &dev_id, &prof_id])
            .output();
        let make_default = Command::new("colormgr")
            .args(["device-make-profile-default", &dev_id, &prof_id])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!(
                    "Failed to execute colormgr device-make-profile-default: {e}"
                ))
            })?;
        if !make_default.status.success() {
            let err = String::from_utf8_lossy(&make_default.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "colormgr device-make-profile-default failed: {}",
                err.trim()
            )));
        }
        Ok(file_name)
    }

    pub fn clear_icc_profile(profile_name: &str) -> Result<()> {
        let dev_out = Command::new("colormgr")
            .args(["get-devices-by-kind", "display"])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!("Failed to execute colormgr: {e}"))
            })?;
        let (dev_id, _) =
            parse_colormgr_primary_display(&String::from_utf8_lossy(&dev_out.stdout)).ok_or_else(
                || {
                    MechrevoError::HardwareInterface(
                        "No display device found in colormgr".to_string(),
                    )
                },
            )?;
        let prof_id = find_colormgr_profile_id_by_name(profile_name).ok_or_else(|| {
            MechrevoError::InvalidParameter(format!(
                "Profile '{profile_name}' not found in colormgr"
            ))
        })?;
        let rem = Command::new("colormgr")
            .args(["device-remove-profile", &dev_id, &prof_id])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!(
                    "Failed to execute colormgr device-remove-profile: {e}"
                ))
            })?;
        if !rem.status.success() {
            let err = String::from_utf8_lossy(&rem.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "colormgr device-remove-profile failed: {}",
                err.trim()
            )));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use win_color::{
    apply_display_color, apply_icc_profile, clear_icc_profile, discover_icc_profiles,
    get_active_monitor_icc_profile, shutdown_display_color_effects,
};

#[cfg(target_os = "linux")]
pub use linux_color::{
    apply_display_color, apply_icc_profile, clear_icc_profile, discover_icc_profiles,
    get_active_monitor_icc_profile, shutdown_display_color_effects,
};

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn apply_display_color(_settings: &DisplayColorSettings) -> Result<()> {
    Err(MechrevoError::HardwareInterface(
        "Display color calibration is not supported on this platform".to_string(),
    ))
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn shutdown_display_color_effects() {}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn discover_icc_profiles() -> Vec<IccProfileEntry> {
    Vec::new()
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn get_active_monitor_icc_profile() -> Option<String> {
    None
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn apply_icc_profile(_path: &Path) -> Result<String> {
    Err(MechrevoError::HardwareInterface(
        "ICC profile management is not supported on this platform".to_string(),
    ))
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn clear_icc_profile(_profile_name: &str) -> Result<()> {
    Err(MechrevoError::HardwareInterface(
        "ICC profile management is not supported on this platform".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn test_kelvin_to_rgb_gains_neutral_warm_and_cool() {
        assert_eq!(kelvin_to_rgb_gains(6500), (1.0, 1.0, 1.0));

        let (rw, gw, bw) = kelvin_to_rgb_gains(4800);
        assert!(rw >= gw && gw > bw, "Warm 4800K must attenuate blue: ({rw}, {gw}, {bw})");

        let (rc, gc, bc) = kelvin_to_rgb_gains(9000);
        assert!(bc >= gc && gc > rc, "Cool 9000K must attenuate red: ({rc}, {gc}, {bc})");
    }

    #[test]
    fn test_build_gamma_ramp_disabled_vs_enabled_monotonic() {
        let mut settings = DisplayColorSettings::default();
        let linear = build_gamma_ramp(&settings);
        assert_eq!(linear[0][0], 0);
        assert_eq!(linear[0][1], 257);
        assert_eq!(linear[0][255], 65535);
        assert_eq!(linear[1], linear[0]);
        assert_eq!(linear[2], linear[0]);

        settings.apply_preset(ColorPreset::Reading);
        let reading = build_gamma_ramp(&settings);
        for (ch, lut) in reading.iter().enumerate() {
            assert!(
                lut.windows(2).all(|w| w[0] <= w[1]),
                "Gamma ramp channel {ch} must be monotonically non-decreasing"
            );
        }
        // Reading mode warms the white point: Red white-end > Blue white-end.
        assert!(reading[0][255] > reading[2][255]);

        // Higher gamma raises midtones (i=128) compared to default when neutral.
        let mut g_high = DisplayColorSettings {
            enabled: true,
            gamma: 1.5,
            ..DisplayColorSettings::default()
        };
        let high_ramp = build_gamma_ramp(&g_high);
        assert!(high_ramp[0][128] > linear[0][128]);
        g_high.gamma = 0.7;
        let low_ramp = build_gamma_ramp(&g_high);
        assert!(low_ramp[0][128] < linear[0][128]);
    }

    #[test]
    fn test_build_saturation_matrix_identity_and_grayscale() {
        let mut settings = DisplayColorSettings::default();
        let id = build_saturation_matrix(&settings);
        assert_eq!(id[0], 1.0);
        assert_eq!(id[1], 0.0);
        assert_eq!(id[6], 1.0);
        assert_eq!(id[12], 1.0);

        settings.enabled = true;
        settings.saturation_percent = 0;
        let gray = build_saturation_matrix(&settings);
        // R/G/B luminance column sum must equal 1.0
        let col_sum = gray[0] + gray[5] + gray[10];
        assert!((col_sum - 1.0).abs() < 1e-4, "Grayscale sum={col_sum}");
        assert!((gray[0] - gray[1]).abs() < 1e-6);
    }

    #[test]
    fn test_display_color_settings_persistence() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("display_color.json");
        let mut settings = DisplayColorSettings::default();
        settings.apply_preset(ColorPreset::Gaming);
        settings.save_to(&path).unwrap();

        let loaded = DisplayColorSettings::load_from(&path);
        assert!(loaded.enabled);
        assert_eq!(loaded.preset, ColorPreset::Gaming);
        assert_eq!(loaded.saturation_percent, 120);
        assert!((loaded.gamma - 1.15).abs() < 1e-5);
    }

    #[test]
    fn test_discover_icc_profiles_priority_filtering_and_dedup() {
        let dir = tempdir().unwrap();
        let dir_high = dir.path().join("high");
        let dir_low = dir.path().join("low");
        let missing_dir = dir.path().join("missing");
        std::fs::create_dir_all(&dir_high).unwrap();
        std::fs::create_dir_all(&dir_low).unwrap();

        let high_icm = dir_high.join("TMA2031_B025AA6B68A9.icm");
        std::fs::write(&high_icm, b"high-priority-profile").unwrap();
        std::fs::write(dir_high.join("empty.icm"), b"").unwrap();
        std::fs::write(dir_high.join("notes.txt"), b"not-a-profile").unwrap();

        // Same name with different casing in lower-priority directory should be skipped.
        std::fs::write(dir_low.join("tma2031_b025aa6b68a9.ICM"), b"low-priority-dup").unwrap();
        let extra_icc = dir_low.join("ExtraDisplay.icc");
        std::fs::write(&extra_icc, b"extra-icc-data").unwrap();

        let found = discover_icc_profiles_in_dirs(&[dir_high, dir_low, missing_dir]);
        assert_eq!(found.len(), 2, "Expected 2 valid deduplicated profiles, got {found:?}");

        let first = found
            .iter()
            .find(|p| p.name == "TMA2031_B025AA6B68A9.icm")
            .expect("High-priority TMA2031 profile should be present");
        assert_eq!(PathBuf::from(&first.path), high_icm);
        assert_eq!(first.size_bytes, b"high-priority-profile".len() as u64);

        let second = found
            .iter()
            .find(|p| p.name == "ExtraDisplay.icc")
            .expect("Lower-priority unique .icc profile should be present");
        assert_eq!(PathBuf::from(&second.path), extra_icc);
        assert_eq!(second.size_bytes, b"extra-icc-data".len() as u64);
    }

    #[test]
    fn test_windows_icc_search_dirs_prioritizes_install_dir() {
        let install_dir = Path::new(r"C:\Program Files\MechrevoCtl");
        let program_data = Path::new(r"C:\ProgramData");
        let sys_root = Path::new(r"C:\Windows");
        let dirs = windows_icc_search_dirs(Some(install_dir), program_data, sys_root);
        assert_eq!(
            dirs.first().map(PathBuf::as_path),
            Some(install_dir.join("icc").as_path()),
            "Install-dir icc folder must take highest priority: {dirs:?}"
        );

        let dir = tempdir().unwrap();
        let fake_exe = dir.path().join("install");
        let fake_pd = dir.path().join("programdata");
        let fake_sys = dir.path().join("windows");
        let exe_icc = fake_exe.join("icc");
        let backup_icc = fake_pd.join("mechrevo").join("oem_backup").join("ICCProfile");
        std::fs::create_dir_all(&exe_icc).unwrap();
        std::fs::create_dir_all(&backup_icc).unwrap();

        let expected = exe_icc.join("TMA2031_B025AA6B68A9.icm");
        std::fs::write(&expected, b"install-dir-icm").unwrap();
        std::fs::write(backup_icc.join("TMA2031_B025AA6B68A9.icm"), b"backup-icm").unwrap();

        let search_dirs = windows_icc_search_dirs(Some(&fake_exe), &fake_pd, &fake_sys);
        let found = discover_icc_profiles_in_dirs(&search_dirs);
        assert_eq!(found.len(), 1);
        assert_eq!(PathBuf::from(&found[0].path), expected);
    }

    #[test]
    fn test_display_color_icc_path_persists_and_survives_standard_reset() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("display_color.json");

        // Legacy JSON missing icc_profile_path must load cleanly.
        std::fs::write(
            &path,
            r#"{"enabled":true,"preset":"vivid","brightness":4,"color_temp_k":6500,"saturation_percent":125,"gamma":1.05,"red_percent":100,"green_percent":100,"blue_percent":100}"#,
        )
        .unwrap();
        let legacy = DisplayColorSettings::load_from(&path);
        assert_eq!(legacy.icc_profile_path, None);

        let mut settings = DisplayColorSettings {
            icc_profile_path: Some(r"C:\Program Files\MechrevoCtl\icc\TMA2031.icm".to_string()),
            ..DisplayColorSettings::default()
        };
        settings.apply_preset(ColorPreset::Gaming);
        assert_eq!(
            settings.icc_profile_path.as_deref(),
            Some(r"C:\Program Files\MechrevoCtl\icc\TMA2031.icm")
        );
        settings.apply_preset(ColorPreset::Standard);
        assert_eq!(
            settings.icc_profile_path.as_deref(),
            Some(r"C:\Program Files\MechrevoCtl\icc\TMA2031.icm")
        );

        settings.save_to(&path).unwrap();
        let loaded = DisplayColorSettings::load_from(&path);
        assert_eq!(
            loaded.icc_profile_path.as_deref(),
            Some(r"C:\Program Files\MechrevoCtl\icc\TMA2031.icm")
        );
    }

    #[test]
    fn test_pending_icc_restore_path_logic() {
        let dir = tempdir().unwrap();
        let icc_file = dir.path().join("TMA2031_B025AA6B68A9.icm");
        std::fs::write(&icc_file, b"icc-data").unwrap();
        let icc_str = icc_file.to_string_lossy().to_string();

        assert_eq!(
            pending_icc_restore_path(Some(&icc_str), None),
            Some(icc_file.clone())
        );
        assert_eq!(
            pending_icc_restore_path(Some(&icc_str), Some("Other.icm")),
            Some(icc_file.clone())
        );
        assert_eq!(
            pending_icc_restore_path(
                Some(&icc_str),
                Some("tma2031_b025aa6b68a9.icm")
            ),
            None
        );

        let missing = dir.path().join("Missing.icm");
        assert_eq!(
            pending_icc_restore_path(
                Some(&missing.to_string_lossy()),
                None
            ),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_parse_colormgr_primary_display_and_dirs() {
        let sample = "\
Object Path:   /org/freedesktop/ColorManager/devices/xrandr_Tianma_Microelectronics_Ltd__ckcat_1000
Type:          display
Device ID:     xrandr-Tianma Microelectronics Ltd.
Profile 1:     icc-4ad8dfeb4150a33f8c9d6aab26ceeae2
               /home/ckcat/.local/share/icc/edid-8406c4b546e50b145f5003a368b73f39.icc
Metadata:      OutputEdidMd5=8406c4b546e50b145f5003a368b73f39
Metadata:      OutputPriority=primary
Metadata:      XRANDR_name=eDP-1
";
        let (dev_id, icc) =
            linux_color::parse_colormgr_primary_display(sample).expect("must parse display");
        assert_eq!(dev_id, "xrandr-Tianma Microelectronics Ltd.");
        assert_eq!(
            icc.as_deref(),
            Some("edid-8406c4b546e50b145f5003a368b73f39.icc")
        );

        let dirs = linux_color::linux_icc_search_dirs();
        assert_eq!(
            dirs.first(),
            Some(&PathBuf::from("/usr/local/share/mechrevo-ctl/icc"))
        );
    }
}
