//! Primary display refresh rate enumeration, switching, and DC auto-drop policy.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{MechrevoError, Result};

/// Supported refresh rates and current mode of the primary display.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayRefreshInfo {
    pub width: u32,
    pub height: u32,
    pub current_hz: u32,
    pub supported_hz: Vec<u32>,
}

/// Persisted GUI preferences for Session-1 display refresh management.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayPrefs {
    pub auto_refresh_dc: bool,
    pub preferred_ac_hz: Option<u32>,
}

impl DisplayPrefs {
    pub fn default_path() -> PathBuf {
        #[cfg(windows)]
        {
            let base = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("gui_prefs.json")
        }
        #[cfg(not(windows))]
        {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("mechrevo").join("gui_prefs.json")
        }
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| MechrevoError::HardwareInterface(format!("Failed to serialize display prefs: {e}")))?;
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

/// Pure decision state machine for AC/DC refresh rate switching.
pub struct RefreshPolicy;

impl RefreshPolicy {
    /// Evaluates whether the primary display refresh rate should change upon an AC/DC state update.
    /// Returns `Some(target_hz)` only when a switch is required.
    pub fn evaluate_ac_transition(
        prev_ac: Option<bool>,
        now_ac: bool,
        prefs: &mut DisplayPrefs,
        info: &DisplayRefreshInfo,
    ) -> Option<u32> {
        if !prefs.auto_refresh_dc || info.supported_hz.len() < 2 {
            return None;
        }

        let min_hz = *info.supported_hz.first()?;
        let max_hz = *info.supported_hz.last()?;
        if min_hz >= max_hz {
            return None;
        }

        let transitioned = prev_ac != Some(now_ac);
        if !transitioned {
            return None;
        }

        if !now_ac {
            // Transitioned to battery (DC): remember current AC rate if above min, then drop to min_hz.
            if info.current_hz > min_hz {
                prefs.preferred_ac_hz = Some(info.current_hz);
                return Some(min_hz);
            }
            None
        } else {
            // Transitioned to AC: restore remembered rate (if still supported) or highest supported rate.
            let target = prefs
                .preferred_ac_hz
                .filter(|hz| info.supported_hz.contains(hz))
                .unwrap_or(max_hz);
            if target != info.current_hz {
                Some(target)
            } else {
                None
            }
        }
    }

    /// Evaluates the initial refresh rate to apply once on startup from saved `DisplayPrefs`.
    pub fn evaluate_startup_target(
        ac_online: bool,
        prefs: &mut DisplayPrefs,
        info: &DisplayRefreshInfo,
    ) -> Option<u32> {
        if prefs.auto_refresh_dc {
            return Self::evaluate_ac_transition(None, ac_online, prefs, info);
        }
        let target = prefs.preferred_ac_hz?;
        if info.supported_hz.contains(&target) && target != info.current_hz {
            Some(target)
        } else {
            None
        }
    }
}

#[cfg(windows)]
mod win_disp {
    use std::collections::BTreeSet;
    use std::ptr::null;

    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::Graphics::Gdi::{
        CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
        DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };

    use crate::error::{MechrevoError, Result};

    use super::DisplayRefreshInfo;

    fn zeroed_devmode() -> DEVMODEW {
        // SAFETY: `DEVMODEW` is a plain C struct composed solely of integers and fixed arrays.
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = u16::try_from(std::mem::size_of::<DEVMODEW>())
            .expect("DEVMODEW size fits in u16");
        dm
    }

    pub fn query_primary_display_refresh() -> Result<DisplayRefreshInfo> {
        let mut current = zeroed_devmode();
        // SAFETY: `current.dmSize` is initialized and passed to `EnumDisplaySettingsW`.
        let ok = unsafe { EnumDisplaySettingsW(null(), ENUM_CURRENT_SETTINGS, &raw mut current) };
        if ok == FALSE {
            return Err(MechrevoError::HardwareInterface(
                "EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS) failed".to_string(),
            ));
        }

        let width = current.dmPelsWidth;
        let height = current.dmPelsHeight;
        let bpp = current.dmBitsPerPel;
        let current_hz = current.dmDisplayFrequency;

        let mut rates = BTreeSet::new();
        if current_hz > 1 {
            rates.insert(current_hz);
        }

        let mut mode_idx: u32 = 0;
        loop {
            let mut mode = zeroed_devmode();
            // SAFETY: `mode.dmSize` is initialized; enumerating modes until `EnumDisplaySettingsW` returns FALSE.
            let has_mode = unsafe { EnumDisplaySettingsW(null(), mode_idx, &raw mut mode) };
            if has_mode == FALSE {
                break;
            }
            if mode.dmPelsWidth == width
                && mode.dmPelsHeight == height
                && mode.dmBitsPerPel == bpp
                && mode.dmDisplayFrequency > 1
            {
                rates.insert(mode.dmDisplayFrequency);
            }
            mode_idx = mode_idx.saturating_add(1);
            if mode_idx > 4096 {
                break;
            }
        }

        Ok(DisplayRefreshInfo {
            width,
            height,
            current_hz,
            supported_hz: rates.into_iter().collect(),
        })
    }

    pub fn set_primary_display_refresh(target_hz: u32) -> Result<()> {
        let info = query_primary_display_refresh()?;
        if !info.supported_hz.contains(&target_hz) {
            return Err(MechrevoError::InvalidParameter(format!(
                "Refresh rate {target_hz} Hz is not supported at {}x{} (supported: {:?})",
                info.width, info.height, info.supported_hz
            )));
        }
        if info.current_hz == target_hz {
            return Ok(());
        }

        let mut dm = zeroed_devmode();
        // SAFETY: Reading current `DEVMODEW` before overriding `dmDisplayFrequency`.
        let ok = unsafe { EnumDisplaySettingsW(null(), ENUM_CURRENT_SETTINGS, &raw mut dm) };
        if ok == FALSE {
            return Err(MechrevoError::HardwareInterface(
                "EnumDisplaySettingsW failed prior to mode switch".to_string(),
            ));
        }

        dm.dmFields = DM_DISPLAYFREQUENCY;
        dm.dmDisplayFrequency = target_hz;

        // SAFETY: `dm` is a valid `DEVMODEW` obtained from `EnumDisplaySettingsW` with updated frequency.
        let disp_rc =
            unsafe { ChangeDisplaySettingsExW(null(), &raw const dm, null_mut_hwnd(), CDS_UPDATEREGISTRY, null()) };
        if disp_rc != DISP_CHANGE_SUCCESSFUL {
            return Err(MechrevoError::HardwareInterface(format!(
                "ChangeDisplaySettingsExW({target_hz} Hz) failed (DISP_CHANGE={disp_rc})"
            )));
        }
        Ok(())
    }

    fn null_mut_hwnd() -> windows_sys::Win32::Foundation::HWND {
        std::ptr::null_mut()
    }
}

#[cfg(target_os = "linux")]
mod linux_disp {
    use std::collections::BTreeSet;
    use std::process::Command;

    use crate::error::{MechrevoError, Result};

    use super::DisplayRefreshInfo;

    /// Parses `xrandr --query` stdout and returns `(output_name, DisplayRefreshInfo)`
    /// for the primary connected output (falling back to the first connected output with a mode).
    pub(crate) fn parse_xrandr_primary_output(stdout: &str) -> Option<(String, DisplayRefreshInfo)> {
        let mut fallback: Option<(String, DisplayRefreshInfo)> = None;
        let mut cur_name: Option<String> = None;
        let mut cur_primary = false;
        let mut cur_res: Option<(u32, u32)> = None;
        let mut cur_active_hz: Option<u32> = None;
        let mut cur_rates: BTreeSet<u32> = BTreeSet::new();

        let flush = |name_opt: &mut Option<String>,
                     is_primary: bool,
                     res_opt: &mut Option<(u32, u32)>,
                     active_hz_opt: &mut Option<u32>,
                     rates: &mut BTreeSet<u32>,
                     fallback: &mut Option<(String, DisplayRefreshInfo)>|
         -> Option<(String, DisplayRefreshInfo)> {
            let name = name_opt.take()?;
            let res = res_opt.take();
            let active = active_hz_opt.take();
            let collected_rates: Vec<u32> = std::mem::take(rates).into_iter().collect();
            if let (Some((w, h)), Some(cur_hz)) = (res, active) {
                let mut supported = collected_rates;
                if supported.is_empty() {
                    supported.push(cur_hz);
                }
                let entry = (
                    name,
                    DisplayRefreshInfo {
                        width: w,
                        height: h,
                        current_hz: cur_hz,
                        supported_hz: supported,
                    },
                );
                if is_primary {
                    return Some(entry);
                }
                if fallback.is_none() {
                    *fallback = Some(entry);
                }
            }
            None
        };

        for line in stdout.lines() {
            if !line.starts_with(' ') && !line.starts_with('\t') {
                if let Some(found) = flush(
                    &mut cur_name,
                    cur_primary,
                    &mut cur_res,
                    &mut cur_active_hz,
                    &mut cur_rates,
                    &mut fallback,
                ) {
                    return Some(found);
                }
                cur_primary = false;
                let mut tokens = line.split_whitespace();
                if let (Some(out_name), Some(state)) = (tokens.next(), tokens.next()) {
                    if state == "connected" {
                        cur_name = Some(out_name.to_string());
                        cur_primary = tokens.any(|t| t == "primary");
                    }
                }
                continue;
            }

            if cur_name.is_none() {
                continue;
            }
            let mut tokens = line.split_whitespace();
            let Some(mode_str) = tokens.next() else {
                continue;
            };
            let Some((w_str, h_str)) = mode_str.split_once('x') else {
                continue;
            };
            let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) else {
                continue;
            };

            let mut mode_active_hz: Option<u32> = None;
            let mut mode_rates: Vec<u32> = Vec::new();
            for rate_tok in tokens {
                let is_active = rate_tok.contains('*');
                let num_str = rate_tok.trim_end_matches(['*', '+']);
                if let Ok(rate_f) = num_str.parse::<f64>() {
                    let hz = rate_f.round() as u32;
                    if hz > 1 {
                        mode_rates.push(hz);
                        if is_active {
                            mode_active_hz = Some(hz);
                        }
                    }
                }
            }

            if let Some(active_hz) = mode_active_hz {
                cur_res = Some((w, h));
                cur_active_hz = Some(active_hz);
                cur_rates.extend(mode_rates);
            } else if cur_res == Some((w, h)) {
                cur_rates.extend(mode_rates);
            }
        }

        flush(
            &mut cur_name,
            cur_primary,
            &mut cur_res,
            &mut cur_active_hz,
            &mut cur_rates,
            &mut fallback,
        )
        .or(fallback)
    }

    pub fn query_primary_output_and_refresh() -> Result<(String, DisplayRefreshInfo)> {
        let output = Command::new("xrandr")
            .arg("--query")
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!("Failed to execute xrandr: {e}"))
            })?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "xrandr --query failed: {}",
                err.trim()
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_xrandr_primary_output(&stdout).ok_or_else(|| {
            MechrevoError::HardwareInterface(
                "No active connected display found in xrandr output".to_string(),
            )
        })
    }

    pub fn query_primary_display_refresh() -> Result<DisplayRefreshInfo> {
        query_primary_output_and_refresh().map(|(_, info)| info)
    }

    pub fn set_primary_display_refresh(target_hz: u32) -> Result<()> {
        let (output_name, info) = query_primary_output_and_refresh()?;
        if !info.supported_hz.contains(&target_hz) {
            return Err(MechrevoError::InvalidParameter(format!(
                "Refresh rate {target_hz} Hz is not supported at {}x{} (supported: {:?})",
                info.width, info.height, info.supported_hz
            )));
        }
        if info.current_hz == target_hz {
            return Ok(());
        }

        let mode_arg = format!("{}x{}", info.width, info.height);
        let rate_arg = format!("{target_hz}");
        let output = Command::new("xrandr")
            .args([
                "--output",
                &output_name,
                "--mode",
                &mode_arg,
                "--rate",
                &rate_arg,
            ])
            .output()
            .map_err(|e| {
                MechrevoError::HardwareInterface(format!("Failed to execute xrandr: {e}"))
            })?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "xrandr set refresh rate failed: {}",
                err.trim()
            )));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use win_disp::{query_primary_display_refresh, set_primary_display_refresh};

#[cfg(target_os = "linux")]
pub use linux_disp::{
    query_primary_display_refresh, query_primary_output_and_refresh, set_primary_display_refresh,
};

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn query_primary_display_refresh() -> Result<DisplayRefreshInfo> {
    Err(MechrevoError::HardwareInterface(
        "Primary display refresh rate query is not supported on this platform".to_string(),
    ))
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn set_primary_display_refresh(_target_hz: u32) -> Result<()> {
    Err(MechrevoError::HardwareInterface(
        "Primary display refresh rate control is not supported on this platform".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn sample_info(current_hz: u32) -> DisplayRefreshInfo {
        DisplayRefreshInfo {
            width: 2560,
            height: 1600,
            current_hz,
            supported_hz: vec![60, 165],
        }
    }

    #[test]
    fn test_refresh_policy_ac_dc_ac_transitions() {
        let mut prefs = DisplayPrefs {
            auto_refresh_dc: true,
            preferred_ac_hz: None,
        };

        // Initial AC observation: stays at 165 Hz.
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(None, true, &mut prefs, &sample_info(165)),
            None
        );

        // AC -> DC: drops to 60 Hz and remembers 165 Hz.
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(Some(true), false, &mut prefs, &sample_info(165)),
            Some(60)
        );
        assert_eq!(prefs.preferred_ac_hz, Some(165));

        // Steady DC poll: no duplicate switch.
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(Some(false), false, &mut prefs, &sample_info(60)),
            None
        );

        // DC -> AC: restores remembered 165 Hz.
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(Some(false), true, &mut prefs, &sample_info(60)),
            Some(165)
        );
    }

    #[test]
    fn test_refresh_policy_noop_when_disabled_or_single_rate() {
        let mut prefs = DisplayPrefs {
            auto_refresh_dc: false,
            preferred_ac_hz: None,
        };
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(Some(true), false, &mut prefs, &sample_info(165)),
            None
        );

        prefs.auto_refresh_dc = true;
        let single = DisplayRefreshInfo {
            width: 1920,
            height: 1080,
            current_hz: 60,
            supported_hz: vec![60],
        };
        assert_eq!(
            RefreshPolicy::evaluate_ac_transition(Some(true), false, &mut prefs, &single),
            None
        );
    }

    #[test]
    fn test_display_prefs_persistence_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("gui_prefs.json");
        let prefs = DisplayPrefs {
            auto_refresh_dc: true,
            preferred_ac_hz: Some(165),
        };
        prefs.save_to(&path).unwrap();
        let loaded = DisplayPrefs::load_from(&path);
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn test_refresh_policy_startup_target_restores_preferred_hz_even_when_auto_dc_off() {
        let mut prefs = DisplayPrefs {
            auto_refresh_dc: false,
            preferred_ac_hz: Some(165),
        };
        assert_eq!(
            RefreshPolicy::evaluate_startup_target(true, &mut prefs, &sample_info(60)),
            Some(165)
        );
        assert_eq!(
            RefreshPolicy::evaluate_startup_target(true, &mut prefs, &sample_info(165)),
            None
        );

        prefs.preferred_ac_hz = Some(240);
        assert_eq!(
            RefreshPolicy::evaluate_startup_target(true, &mut prefs, &sample_info(60)),
            None
        );

        let mut dc_prefs = DisplayPrefs {
            auto_refresh_dc: true,
            preferred_ac_hz: None,
        };
        assert_eq!(
            RefreshPolicy::evaluate_startup_target(false, &mut dc_prefs, &sample_info(165)),
            Some(60)
        );
        assert_eq!(dc_prefs.preferred_ac_hz, Some(165));

        assert_eq!(
            RefreshPolicy::evaluate_startup_target(true, &mut dc_prefs, &sample_info(60)),
            Some(165)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_parse_xrandr_primary_output_gm6iq0c() {
        let sample = "\
Screen 0: minimum 320 x 200, current 2560 x 1600, maximum 16384 x 16384
eDP-1 connected primary 2560x1600+0+0 (normal left inverted right x axis y axis) 345mm x 215mm
   2560x1600    165.00*+  60.00 +  60.00  
   2560x1440     60.00  
   1920x1080     60.00  
HDMI-1 disconnected (normal left inverted right x axis y axis)
";
        let (name, info) =
            linux_disp::parse_xrandr_primary_output(sample).expect("must parse eDP-1");
        assert_eq!(name, "eDP-1");
        assert_eq!(info.width, 2560);
        assert_eq!(info.height, 1600);
        assert_eq!(info.current_hz, 165);
        assert_eq!(info.supported_hz, vec![60, 165]);
    }
}
