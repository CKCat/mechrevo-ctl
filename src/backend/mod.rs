//! Cross-platform hardware backend abstraction.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::core::platform::ProfileApplyResult;
use crate::daemon::SystemInfoReport;
use crate::error::{MechrevoError, Result};

pub mod linux;
pub mod windows;

/// Display MUX output routing mode stored in UEFI `UniWillVariable.OemDisplayMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuxMode {
    IgpuOnly,
    DgpuOnly,
    Hybrid,
}

impl MuxMode {
    /// Returns the raw `OemDisplayMode` byte value for Intel or AMD platforms.
    pub fn to_nvram_byte(self, is_amd: bool) -> u8 {
        if is_amd {
            match self {
                Self::Hybrid => 0,
                Self::DgpuOnly => 1,
                Self::IgpuOnly => 2,
            }
        } else {
            match self {
                Self::IgpuOnly => 1,
                Self::DgpuOnly => 2,
                Self::Hybrid => 4,
            }
        }
    }

    /// Decodes a raw `OemDisplayMode` byte from UEFI NVRAM.
    pub fn from_nvram_byte(val: u8, is_amd: bool) -> Option<Self> {
        if is_amd {
            match val {
                0 => Some(Self::Hybrid),
                1 => Some(Self::DgpuOnly),
                2 => Some(Self::IgpuOnly),
                _ => None,
            }
        } else {
            match val {
                1 => Some(Self::IgpuOnly),
                2 => Some(Self::DgpuOnly),
                4 => Some(Self::Hybrid),
                _ => None,
            }
        }
    }

    pub fn display_zh(self) -> &'static str {
        match self {
            Self::IgpuOnly => "核显模式",
            Self::DgpuOnly => "独显直连",
            Self::Hybrid => "混合输出",
        }
    }

    pub fn as_slug(self) -> &'static str {
        match self {
            Self::IgpuOnly => "igpu",
            Self::DgpuOnly => "dgpu",
            Self::Hybrid => "hybrid",
        }
    }
}

impl fmt::Display for MuxMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.display_zh(), self.as_slug())
    }
}

impl FromStr for MuxMode {
    type Err = MechrevoError;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "igpu" | "igpu-only" | "igpu_only" => Ok(Self::IgpuOnly),
            "dgpu" | "dgpu-only" | "dgpu_only" => Ok(Self::DgpuOnly),
            "hybrid" | "mshybrid" => Ok(Self::Hybrid),
            other => Err(MechrevoError::InvalidParameter(format!(
                "Invalid MUX mode '{other}': expected igpu, dgpu, or hybrid"
            ))),
        }
    }
}

/// Fast switches and Windows hardware device toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareSwitch {
    WinLock,
    FnLock,
    NumLock,
    UsbCharger,
    AcRecovery,
    Touchpad,
    Camera,
    Wifi,
    Bluetooth,
}

impl HardwareSwitch {
    /// Returns true if the toggle must run in the interactive desktop session (Session 1).
    pub fn is_session_local(self) -> bool {
        matches!(self, Self::NumLock)
    }

    /// Returns true if this switch controls a volatile/EC hardware flag managed and persisted by the daemon.
    pub const fn is_ec_persisted(self) -> bool {
        matches!(
            self,
            Self::WinLock
                | Self::FnLock
                | Self::UsbCharger
                | Self::AcRecovery
                | Self::Touchpad
                | Self::Camera
        )
    }

    pub fn as_slug(self) -> &'static str {
        match self {
            Self::WinLock => "win-lock",
            Self::FnLock => "fn-lock",
            Self::NumLock => "num-lock",
            Self::UsbCharger => "usb-charger",
            Self::AcRecovery => "ac-recovery",
            Self::Touchpad => "touchpad",
            Self::Camera => "camera",
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
        }
    }

    pub fn display_zh(self) -> &'static str {
        match self {
            Self::WinLock => "Win 键锁定",
            Self::FnLock => "功能键锁定 (Fn Lock)",
            Self::NumLock => "数字键盘锁定 (NumLock)",
            Self::UsbCharger => "关机 USB 供电",
            Self::AcRecovery => "来电自动开机",
            Self::Touchpad => "触摸板开关",
            Self::Camera => "网络摄像头开关",
            Self::Wifi => "WiFi 开关",
            Self::Bluetooth => "蓝牙开关",
        }
    }
}

impl fmt::Display for HardwareSwitch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

impl FromStr for HardwareSwitch {
    type Err = MechrevoError;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "win-lock" | "win_lock" | "winlock" => Ok(Self::WinLock),
            "fn-lock" | "fn_lock" | "fnlock" => Ok(Self::FnLock),
            "num-lock" | "num_lock" | "numlock" => Ok(Self::NumLock),
            "usb-charger" | "usb_charger" | "usb" => Ok(Self::UsbCharger),
            "ac-recovery" | "ac_recovery" | "acrecovery" => Ok(Self::AcRecovery),
            "touchpad" | "tp" => Ok(Self::Touchpad),
            "camera" | "webcam" => Ok(Self::Camera),
            "wifi" | "wlan" => Ok(Self::Wifi),
            "bluetooth" | "bt" => Ok(Self::Bluetooth),
            other => Err(MechrevoError::InvalidParameter(format!(
                "Unknown switch '{other}': expected win-lock, fn-lock, num-lock, usb-charger, ac-recovery, touchpad, camera, wifi, or bluetooth"
            ))),
        }
    }
}

/// Snapshot of fast switches and device toggle states.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareSwitchesState {
    pub win_lock: Option<bool>,
    pub fn_lock: Option<bool>,
    pub num_lock: Option<bool>,
    pub usb_charger: Option<bool>,
    pub ac_recovery: Option<bool>,
    pub touchpad: Option<bool>,
    pub camera: Option<bool>,
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
}

/// Static + on-demand CPU inventory details.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuHardwareInfo {
    pub name: String,
    pub base_mhz: Option<u32>,
    pub physical_cores: u32,
    pub logical_processors: u32,
}

/// Storage disk identity and SMART health counters.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageDiskInfo {
    pub model: String,
    pub interface: String,
    pub power_cycles: Option<u64>,
    pub power_on_hours: Option<u64>,
}

/// On-demand hardware specification & inventory report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemHardwareInfo {
    pub cpu: CpuHardwareInfo,
    pub gpus: Vec<String>,
    pub gpu_core_clock_mhz: Option<u32>,
    pub gpu_mem_clock_mhz: Option<u32>,
    pub ram_total_bytes: u64,
    pub ram_used_bytes: u64,
    pub ram_load_percent: u32,
    pub disks: Vec<StorageDiskInfo>,
}

/// Abstracts platform-specific hardware control and telemetry for `MechrevoDaemon`.
pub trait HardwareBackend: Send + Sync {
    fn apply_profile(&self, mode: &str) -> Result<ProfileApplyResult>;
    fn set_charge_threshold(&self, threshold: u32) -> Result<()>;
    fn get_battery_threshold(&self) -> Option<u32>;
    fn set_keyboard_brightness(&self, brightness_percent: u32) -> Result<()>;
    fn set_fan_boost(&self, enable: bool) -> Result<()>;
    fn is_ac_online(&self) -> bool;
    fn get_system_status_summary(&self, active_profile: &str) -> String;
    fn get_system_status_info(&self, active_profile: &str) -> SystemInfoReport;

    /// Maps a requested charge threshold to the discrete value the hardware reports back.
    fn normalize_charge_threshold(&self, threshold: u32) -> u32 {
        threshold
    }

    /// Optional platform-specific guidance appended after setting the battery charge threshold.
    fn battery_threshold_set_note(&self) -> Option<&'static str> {
        None
    }

    /// Reads the current UEFI MUX display mode when supported by the platform.
    fn get_mux_mode(&self) -> Result<MuxMode> {
        Err(MechrevoError::HardwareInterface(
            "MUX mode control is not supported on this platform".to_string(),
        ))
    }

    /// Updates the UEFI MUX display mode (requires a reboot to take effect).
    fn set_mux_mode(&self, _mode: MuxMode) -> Result<()> {
        Err(MechrevoError::HardwareInterface(
            "MUX mode control is not supported on this platform".to_string(),
        ))
    }

    /// Reads the current state of EC fast switches and OS device toggles.
    fn get_switches(&self) -> HardwareSwitchesState {
        HardwareSwitchesState::default()
    }

    /// Sets an EC fast switch or OS device toggle.
    fn set_switch(&self, switch: HardwareSwitch, _enable: bool) -> Result<()> {
        Err(MechrevoError::HardwareInterface(format!(
            "Switch '{}' is not supported on this platform",
            switch
        )))
    }

    /// Collects detailed CPU/GPU/RAM/SSD hardware inventory on demand.
    fn get_detailed_sysinfo(&self) -> Result<SystemHardwareInfo> {
        Err(MechrevoError::HardwareInterface(
            "Detailed hardware inventory is not supported on this platform".to_string(),
        ))
    }
}
