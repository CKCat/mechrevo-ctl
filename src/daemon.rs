//! Background daemon for hardware monitoring, uevents, and IPC.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backend::linux::LinuxSysfsBackend;
use crate::backend::{HardwareBackend, HardwareSwitch, MuxMode};
use crate::hal::SysfsContext;

pub const DEFAULT_SOCKET_PATH: &str = "/run/mechrevo-ctl.sock";
pub const AC_ONLINE_NODE: &str = "/sys/class/power_supply/AC/online";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum IpcRequest {
    Profile { mode: String },
    Battery { threshold: u32 },
    Keyboard { brightness: u32 },
    FanBoost { enable: bool },
    ReloadProfile,
    Status,
    GetInfo,
    GetMux,
    SetMux { mode: MuxMode },
    GetSwitches,
    SetSwitch { switch: HardwareSwitch, enable: bool },
    GetDetailedSysInfo,
}

pub const DEFAULT_STATE_FILE_PATH: &str = "/var/lib/mechrevo/state.json";

/// Returns the platform-appropriate default state persistence file path.
pub fn default_state_file_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("mechrevo").join("state.json")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(DEFAULT_STATE_FILE_PATH)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemInfoReport {
    pub chassis: String,
    pub active_profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acpi_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_pl1_w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_pl2_w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_temp_c: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_epp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_power_w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_temp_c: Option<i32>,
    pub gpu_d3cold: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_dynamic_boost: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_threshold: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard_brightness: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan_boost: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan1_rpm: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan2_rpm: Option<u32>,
    pub ac_online: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersistedEcSwitches {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub win_lock: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fn_lock: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_charger: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_recovery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touchpad: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<bool>,
}

impl PersistedEcSwitches {
    pub const fn is_empty(&self) -> bool {
        self.win_lock.is_none()
            && self.fn_lock.is_none()
            && self.usb_charger.is_none()
            && self.ac_recovery.is_none()
            && self.touchpad.is_none()
            && self.camera.is_none()
    }

    pub fn set(&mut self, switch: HardwareSwitch, enable: bool) {
        match switch {
            HardwareSwitch::WinLock => self.win_lock = Some(enable),
            HardwareSwitch::FnLock => self.fn_lock = Some(enable),
            HardwareSwitch::UsbCharger => self.usb_charger = Some(enable),
            HardwareSwitch::AcRecovery => self.ac_recovery = Some(enable),
            HardwareSwitch::Touchpad => self.touchpad = Some(enable),
            HardwareSwitch::Camera => self.camera = Some(enable),
            HardwareSwitch::NumLock | HardwareSwitch::Wifi | HardwareSwitch::Bluetooth => {}
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = (HardwareSwitch, bool)> {
        [
            self.win_lock.map(|v| (HardwareSwitch::WinLock, v)),
            self.fn_lock.map(|v| (HardwareSwitch::FnLock, v)),
            self.usb_charger.map(|v| (HardwareSwitch::UsbCharger, v)),
            self.ac_recovery.map(|v| (HardwareSwitch::AcRecovery, v)),
            self.touchpad.map(|v| (HardwareSwitch::Touchpad, v)),
            self.camera.map(|v| (HardwareSwitch::Camera, v)),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard_brightness: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan_boost: Option<bool>,
    #[serde(default, skip_serializing_if = "PersistedEcSwitches::is_empty")]
    pub switches: PersistedEcSwitches,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IpcResponse {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub struct MechrevoDaemon {
    backend: Box<dyn HardwareBackend>,
    socket_path: String,
    state_file_path: Option<PathBuf>,
    pub last_ac_state: Option<bool>,
    pub manual_profile_override: Option<String>,
    pub last_active_profile: String,
    pub persisted_charge_threshold: Option<u32>,
    pub persisted_keyboard_brightness: Option<u32>,
    pub persisted_fan_boost: Option<bool>,
    pub persisted_switches: PersistedEcSwitches,
}

impl MechrevoDaemon {
    pub fn new(ctx: SysfsContext, socket_path: Option<String>) -> Self {
        let state_file_path = Some(ctx.resolve(DEFAULT_STATE_FILE_PATH));
        let backend = Box::new(LinuxSysfsBackend::new(ctx));
        Self::with_backend(
            backend,
            socket_path.unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_string()),
            state_file_path,
        )
    }

    /// Creates a daemon instance backed by any `HardwareBackend` implementation.
    pub fn with_backend(
        backend: Box<dyn HardwareBackend>,
        endpoint: impl Into<String>,
        state_file_path: Option<PathBuf>,
    ) -> Self {
        let mut daemon = Self {
            backend,
            socket_path: endpoint.into(),
            state_file_path,
            last_ac_state: None,
            manual_profile_override: None,
            last_active_profile: "balanced".to_string(),
            persisted_charge_threshold: None,
            persisted_keyboard_brightness: None,
            persisted_fan_boost: None,
            persisted_switches: PersistedEcSwitches::default(),
        };

        // Automatically restore persisted state on startup (fixes volatile EC reset on cold boot)
        daemon.load_and_restore_state();
        daemon
    }

    pub fn state_file_path(&self) -> Option<&Path> {
        self.state_file_path.as_deref()
    }

    pub fn set_state_file_path(&mut self, path: Option<PathBuf>) {
        self.state_file_path = path;
    }

    /// Restores persisted charge threshold, profile lock, keyboard backlight, fan boost, and EC switches from disk.
    pub fn load_and_restore_state(&mut self) {
        if let Some(ref target) = self.state_file_path {
            if target.exists() {
                if let Ok(content) = std::fs::read_to_string(target) {
                    if let Ok(state) = serde_json::from_str::<DaemonState>(&content) {
                        if let Some(threshold) = state.charge_threshold {
                            tracing::info!("Restored battery threshold from disk: {}%", threshold);
                            self.persisted_charge_threshold = Some(threshold);
                            if let Err(e) = self.backend.set_charge_threshold(threshold) {
                                tracing::warn!(
                                    "Failed initial apply of battery threshold: {} (will auto-sync once driver is ready)",
                                    e
                                );
                            }
                        }
                        if let Some(ref profile) = state.manual_profile {
                            tracing::info!("Restored manual profile lock from disk: {}", profile);
                            self.manual_profile_override = Some(profile.clone());
                            self.last_active_profile = profile.clone();
                        }
                        self.persisted_keyboard_brightness = state.keyboard_brightness;
                        self.persisted_fan_boost = state.fan_boost;
                        self.persisted_switches = state.switches;
                        self.apply_persisted_extras(self.is_ac_online());
                    }
                }
            }
        }
    }

    /// Re-applies persisted keyboard brightness, EC switches, and fan boost safely.
    fn apply_persisted_extras(&self, ac_online: bool) {
        if let Some(br) = self.persisted_keyboard_brightness {
            tracing::info!("Restoring persisted keyboard brightness: {}%", br);
            if let Err(e) = self.backend.set_keyboard_brightness(br) {
                tracing::warn!("Failed to restore keyboard brightness {}%: {}", br, e);
            }
        }
        for (sw, val) in self.persisted_switches.entries() {
            tracing::info!("Restoring persisted switch {}: {}", sw, val);
            if let Err(e) = self.backend.set_switch(sw, val) {
                tracing::warn!("Failed to restore switch {} to {}: {}", sw, val, e);
            }
        }
        if let Some(enable) = self.persisted_fan_boost {
            if !enable || ac_online {
                tracing::info!("Restoring persisted fan boost: {}", enable);
                if let Err(e) = self.backend.set_fan_boost(enable) {
                    tracing::warn!("Failed to restore fan boost {}: {}", enable, e);
                }
            } else {
                tracing::info!("Skipping persisted fan boost=true while running on battery");
            }
        }
    }

    /// Saves the current charge threshold and profile configuration to disk atomically.
    pub fn save_state(&self) {
        if let Some(ref target) = self.state_file_path {
            let current_threshold = self
                .persisted_charge_threshold
                .or_else(|| self.backend.get_battery_threshold());
            let state = DaemonState {
                charge_threshold: current_threshold,
                manual_profile: self.manual_profile_override.clone(),
                keyboard_brightness: self.persisted_keyboard_brightness,
                fan_boost: self.persisted_fan_boost,
                switches: self.persisted_switches.clone(),
            };
            if let Ok(json) = serde_json::to_string_pretty(&state) {
                if let Err(e) = crate::config::atomic_write_file(target, json.as_bytes()) {
                    tracing::warn!("Failed to persist daemon state to {}: {e}", target.display());
                }
            }
        }
    }

    pub fn socket_path(&self) -> &str {
        &self.socket_path
    }

    /// Checks if AC power adapter is currently connected.
    pub fn is_ac_online(&self) -> bool {
        self.backend.is_ac_online()
    }

    /// Generates a complete, human-readable hardware status summary.
    pub fn get_system_status_summary(&self) -> String {
        self.backend.get_system_status_summary(&self.last_active_profile)
    }

    /// Gathers structured telemetry and status for GUI and automated consumers.
    pub fn get_system_status_info(&self) -> SystemInfoReport {
        self.backend.get_system_status_info(&self.last_active_profile)
    }

    /// Evaluates AC state transition and applies power profile safely.
    pub fn evaluate_ac_state(&mut self) {
        let ac_online = self.is_ac_online();
        if self.last_ac_state != Some(ac_online) {
            self.last_ac_state = Some(ac_online);
            if ac_online {
                let target = self
                    .manual_profile_override
                    .clone()
                    .unwrap_or_else(|| "balanced".to_string());
                tracing::info!("AC adapter connected -> Applying {} profile", target);
                let _ = self.backend.apply_profile(&target);
                self.last_active_profile = target;
                if self.persisted_fan_boost == Some(true) {
                    if let Err(e) = self.backend.set_fan_boost(true) {
                        tracing::warn!("Failed to restore fan boost on AC connect: {e}");
                    }
                }
            } else {
                tracing::info!("On battery power -> Applying office power saving profile");
                if self.persisted_fan_boost == Some(true) {
                    if let Err(e) = self.backend.set_fan_boost(false) {
                        tracing::warn!("Failed to disable fan boost on battery transition: {e}");
                    }
                }
                let _ = self.backend.apply_profile("office");
                self.last_active_profile = "office".to_string();
            }
        }

        // Automatically sync persisted battery threshold if hardware is currently out of sync.
        // Normalize against discrete hardware profiles (e.g. Tuxedo stationary=80%) to avoid rewrite loops.
        if let Some(thresh) = self.persisted_charge_threshold {
            let expected_hw = self.backend.normalize_charge_threshold(thresh);
            if let Some(hw_thresh) = self.backend.get_battery_threshold() {
                if hw_thresh != expected_hw {
                    if let Ok(()) = self.backend.set_charge_threshold(thresh) {
                        tracing::info!(
                            "Synchronized battery charge threshold to {}% (hardware was {}%)",
                            thresh,
                            hw_thresh
                        );
                    }
                }
            }
        }
    }

    /// Serves pure read-only IPC requests under a shared read lock (`&self`).
    /// Returns `None` for mutating requests or malformed JSON so the caller can acquire a write lock.
    pub fn handle_ipc_read_only(&self, payload: &str) -> Option<String> {
        let req: IpcRequest = serde_json::from_str(payload).ok()?;
        let response = match req {
            IpcRequest::Status => IpcResponse {
                success: true,
                message: Some(self.get_system_status_summary()),
                error: None,
            },
            IpcRequest::GetInfo => {
                let info = self.get_system_status_info();
                match serde_json::to_string(&info) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize system info: {e}")),
                    },
                }
            }
            IpcRequest::GetMux => match self.backend.get_mux_mode() {
                Ok(mode) => match serde_json::to_string(&mode) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize MUX mode: {e}")),
                    },
                },
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },
            IpcRequest::GetSwitches => {
                let switches = self.backend.get_switches();
                match serde_json::to_string(&switches) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize switches state: {e}")),
                    },
                }
            }
            IpcRequest::GetDetailedSysInfo => match self.backend.get_detailed_sysinfo() {
                Ok(info) => match serde_json::to_string(&info) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize detailed sysinfo: {e}")),
                    },
                },
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },
            IpcRequest::Profile { .. }
            | IpcRequest::Battery { .. }
            | IpcRequest::Keyboard { .. }
            | IpcRequest::FanBoost { .. }
            | IpcRequest::ReloadProfile
            | IpcRequest::SetMux { .. }
            | IpcRequest::SetSwitch { .. } => return None,
        };

        Some(serde_json::to_string(&response).unwrap_or_else(|_| {
            r#"{"success":false,"error":"Serialization error"}"#.to_string()
        }))
    }

    /// Processes an incoming JSON payload string and produces an IPC response.
    pub fn handle_ipc_request(&mut self, payload: &str) -> String {
        let req: Result<IpcRequest, serde_json::Error> = serde_json::from_str(payload);
        let response = match req {
            Ok(IpcRequest::Profile { mode }) => match self.backend.apply_profile(&mode) {
                Ok(res) => {
                    self.manual_profile_override = Some(mode.clone());
                    self.last_active_profile = mode;
                    self.save_state();
                    IpcResponse {
                        success: true,
                        message: Some(res.message),
                        error: None,
                    }
                }
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },
            Ok(IpcRequest::Battery { threshold }) => {
                match self.backend.set_charge_threshold(threshold) {
                    Ok(()) => {
                        self.persisted_charge_threshold = Some(threshold);
                        self.save_state();
                        let note = self.backend.battery_threshold_set_note().unwrap_or("");
                        IpcResponse {
                            success: true,
                            message: Some(format!(
                                "Battery charge threshold set to {}%{}",
                                threshold, note
                            )),
                            error: None,
                        }
                    }
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(e.to_string()),
                    },
                }
            }
            Ok(IpcRequest::Keyboard { brightness }) => {
                match self.backend.set_keyboard_brightness(brightness) {
                    Ok(()) => {
                        self.persisted_keyboard_brightness = Some(brightness);
                        self.save_state();
                        IpcResponse {
                            success: true,
                            message: Some(format!("Keyboard brightness set to {}%", brightness)),
                            error: None,
                        }
                    }
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(e.to_string()),
                    },
                }
            }
            Ok(IpcRequest::FanBoost { enable }) => {
                match self.backend.set_fan_boost(enable) {
                    Ok(()) => {
                        self.persisted_fan_boost = Some(enable);
                        self.save_state();
                        let state_str = if enable {
                            "enabled (maximum cooling)"
                        } else {
                            "disabled (automatic thermal curve)"
                        };
                        IpcResponse {
                            success: true,
                            message: Some(format!("Fan boost {}", state_str)),
                            error: None,
                        }
                    }
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(e.to_string()),
                    },
                }
            }
            Ok(IpcRequest::ReloadProfile) => {
                let ac_online = self.is_ac_online();
                self.last_ac_state = Some(ac_online);
                let target = if ac_online {
                    self.manual_profile_override
                        .clone()
                        .unwrap_or_else(|| self.last_active_profile.clone())
                } else {
                    "office".to_string()
                };

                match self.backend.apply_profile(&target) {
                    Ok(_) => {
                        self.last_active_profile = target.clone();
                        let bat_rearm_msg = if let Some(thresh) = self.persisted_charge_threshold {
                            match self.backend.set_charge_threshold(thresh) {
                                Ok(()) => format!(" (Battery threshold re-armed: {}%)", thresh),
                                Err(e) => format!(" (Battery re-arm failed: {})", e),
                            }
                        } else {
                            String::new()
                        };
                        self.apply_persisted_extras(ac_online);
                        self.save_state();
                        IpcResponse {
                            success: true,
                            message: Some(format!("Re-armed profile: {}{}", target, bat_rearm_msg)),
                            error: None,
                        }
                    }
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(e.to_string()),
                    },
                }
            }
            Ok(IpcRequest::Status) => {
                let report = self.get_system_status_summary();
                IpcResponse {
                    success: true,
                    message: Some(report),
                    error: None,
                }
            }
            Ok(IpcRequest::GetInfo) => {
                let info = self.get_system_status_info();
                match serde_json::to_string(&info) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize system info: {}", e)),
                    },
                }
            }
            Ok(IpcRequest::GetMux) => match self.backend.get_mux_mode() {
                Ok(mode) => match serde_json::to_string(&mode) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize MUX mode: {e}")),
                    },
                },
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },
            Ok(IpcRequest::SetMux { mode }) => match self.backend.set_mux_mode(mode) {
                Ok(()) => IpcResponse {
                    success: true,
                    message: Some(format!(
                        "MUX mode set to {} (需重启电脑生效)",
                        mode
                    )),
                    error: None,
                },
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },
            Ok(IpcRequest::GetSwitches) => {
                let switches = self.backend.get_switches();
                match serde_json::to_string(&switches) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize switches state: {e}")),
                    },
                }
            }
            Ok(IpcRequest::SetSwitch { switch, enable }) => {
                if switch.is_session_local() {
                    IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!(
                            "Switch '{}' operates in the user desktop session and must be called locally",
                            switch
                        )),
                    }
                } else {
                    match self.backend.set_switch(switch, enable) {
                        Ok(()) => {
                            if switch.is_ec_persisted() {
                                self.persisted_switches.set(switch, enable);
                                self.save_state();
                            }
                            let state = if enable { "on" } else { "off" };
                            IpcResponse {
                                success: true,
                                message: Some(format!("Switch {} set to {}", switch, state)),
                                error: None,
                            }
                        }
                        Err(e) => IpcResponse {
                            success: false,
                            message: None,
                            error: Some(e.to_string()),
                        },
                    }
                }
            }
            Ok(IpcRequest::GetDetailedSysInfo) => match self.backend.get_detailed_sysinfo() {
                Ok(info) => match serde_json::to_string(&info) {
                    Ok(json_str) => IpcResponse {
                        success: true,
                        message: Some(json_str),
                        error: None,
                    },
                    Err(e) => IpcResponse {
                        success: false,
                        message: None,
                        error: Some(format!("Failed to serialize detailed sysinfo: {e}")),
                    },
                },
                Err(e) => IpcResponse {
                    success: false,
                    message: None,
                    error: Some(e.to_string()),
                },
            },

            Err(e) => IpcResponse {
                success: false,
                message: None,
                error: Some(format!("Invalid IPC JSON request: {}", e)),
            },
        };

        serde_json::to_string(&response).unwrap_or_else(|_| {
            r#"{"success":false,"error":"Serialization error"}"#.to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_daemon_ipc_profile_and_battery() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock environment
        let rapl_base = ctx.resolve(crate::core::cpu::RAPL_BASE_PATH);
        std::fs::create_dir_all(&rapl_base).unwrap();
        std::fs::write(rapl_base.join("constraint_0_power_limit_uw"), "75000000\n").unwrap();
        std::fs::write(rapl_base.join("constraint_1_power_limit_uw"), "90000000\n").unwrap();

        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "80\n").unwrap();
        std::fs::write(bat_base.join("status"), "Discharging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx, None);

        // 1. Profile command
        let res_str = daemon.handle_ipc_request(r#"{"action":"profile","mode":"turbo"}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(resp.success);
        assert_eq!(daemon.last_active_profile, "turbo");
        assert_eq!(daemon.manual_profile_override.as_deref(), Some("turbo"));

        // 2. Battery command
        let res_str = daemon.handle_ipc_request(r#"{"action":"battery","threshold":80}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(resp.success);
        assert!(
            resp.message.as_ref().unwrap().contains("0x087F"),
            "Battery response must provide EC register 0x087F firmware guidance"
        );

        // 3. Invalid command
        let res_str = daemon.handle_ipc_request(r#"{"action":"unknown"}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(!resp.success);
    }

    #[test]
    fn test_daemon_user_profile_lock() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        let ac_node = ctx.resolve(AC_ONLINE_NODE);
        std::fs::create_dir_all(ac_node.parent().unwrap()).unwrap();
        std::fs::write(&ac_node, "1\n").unwrap();

        let rapl_base = ctx.resolve(crate::core::cpu::RAPL_BASE_PATH);
        std::fs::create_dir_all(&rapl_base).unwrap();
        std::fs::write(rapl_base.join("constraint_0_power_limit_uw"), "75000000\n").unwrap();
        std::fs::write(rapl_base.join("constraint_1_power_limit_uw"), "90000000\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);
        daemon.evaluate_ac_state();
        assert_eq!(daemon.last_active_profile, "balanced");

        // User locks turbo
        daemon.handle_ipc_request(r#"{"action":"profile","mode":"turbo"}"#);
        assert_eq!(daemon.last_active_profile, "turbo");

        // Disconnect AC
        std::fs::write(&ac_node, "0\n").unwrap();
        daemon.evaluate_ac_state();
        assert_eq!(daemon.last_active_profile, "office");

        // Reconnect AC -> Must restore locked turbo profile!
        std::fs::write(&ac_node, "1\n").unwrap();
        daemon.evaluate_ac_state();
        assert_eq!(daemon.last_active_profile, "turbo");
    }

    #[test]
    fn test_daemon_dynamic_ac_detection_mains() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // AC adapter named ACAD with type=Mains instead of AC
        let acad_dir = ctx.resolve("/sys/class/power_supply/ACAD");
        std::fs::create_dir_all(&acad_dir).unwrap();
        std::fs::write(acad_dir.join("type"), "Mains\n").unwrap();
        std::fs::write(acad_dir.join("online"), "1\n").unwrap();

        let daemon = MechrevoDaemon::new(ctx.clone(), None);
        assert!(daemon.is_ac_online(), "ACAD with type=Mains and online=1 should be detected as online");

        std::fs::write(acad_dir.join("online"), "0\n").unwrap();
        assert!(!daemon.is_ac_online(), "ACAD with online=0 should be detected as offline");
    }

    #[test]
    fn test_daemon_battery_not_charging_heuristic() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // No AC node present, only battery with conservation mode active
        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "80\n").unwrap();
        std::fs::write(bat_base.join("status"), "Not charging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "80\n").unwrap();

        let daemon = MechrevoDaemon::new(ctx.clone(), None);
        assert!(
            daemon.is_ac_online(),
            "Battery 'Not charging' at configured threshold (80%) must be detected as AC connected"
        );
    }

    #[test]
    fn test_daemon_cold_boot_persistence_recovery() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // 1. Setup mock battery with 100% threshold simulating volatile EC reset upon power cycle
        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "50\n").unwrap();
        std::fs::write(bat_base.join("status"), "Charging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();

        // 2. Setup mock AC adapter
        let ac_node = ctx.resolve(AC_ONLINE_NODE);
        std::fs::create_dir_all(ac_node.parent().unwrap()).unwrap();
        std::fs::write(&ac_node, "1\n").unwrap();

        // 3. Write persisted state file
        let state_file = ctx.resolve(DEFAULT_STATE_FILE_PATH);
        std::fs::create_dir_all(state_file.parent().unwrap()).unwrap();
        std::fs::write(&state_file, r#"{"charge_threshold": 80, "manual_profile": "turbo"}"#).unwrap();

        // 4. Instantiate daemon with state recovery
        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);
        daemon.load_and_restore_state();

        // Assert: Battery threshold must be re-applied to EC sysfs node!
        let end_threshold = std::fs::read_to_string(bat_base.join("charge_control_end_threshold")).unwrap();
        assert_eq!(end_threshold.trim(), "80", "Cold boot must re-arm battery threshold to 80%");

        // Assert: Manual profile must be restored
        assert_eq!(daemon.manual_profile_override.as_deref(), Some("turbo"));
    }

    #[test]
    fn test_daemon_reload_profile_rearms_battery_threshold() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock battery
        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "50\n").unwrap();
        std::fs::write(bat_base.join("status"), "Charging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();

        // Setup mock AC
        let ac_node = ctx.resolve(AC_ONLINE_NODE);
        std::fs::create_dir_all(ac_node.parent().unwrap()).unwrap();
        std::fs::write(&ac_node, "1\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);

        // 1. User configures 80% threshold via IPC
        let resp_str = daemon.handle_ipc_request(r#"{"action":"battery","threshold":80}"#);
        assert!(resp_str.contains("\"success\":true"));
        assert_eq!(
            std::fs::read_to_string(bat_base.join("charge_control_end_threshold")).unwrap().trim(),
            "80"
        );

        // 2. Simulate suspend/resume: hardware EC volatile reset restores register to 100%
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();

        // 3. Systemd sleep resume hook sends reload_profile IPC request
        let reload_resp = daemon.handle_ipc_request(r#"{"action":"reload_profile"}"#);
        assert!(reload_resp.contains("\"success\":true"));

        // 4. Verification: The reload_profile action MUST re-arm the battery threshold back to 80%!
        let end_threshold_after_resume = std::fs::read_to_string(bat_base.join("charge_control_end_threshold")).unwrap();
        assert_eq!(
            end_threshold_after_resume.trim(),
            "80",
            "Resume reload_profile MUST re-arm battery threshold after hardware EC volatile reset!"
        );
    }

    #[test]
    fn test_daemon_reload_profile_on_battery_forces_office_profile() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock RAPL
        let rapl_base = ctx.resolve(crate::core::cpu::RAPL_BASE_PATH);
        std::fs::create_dir_all(&rapl_base).unwrap();
        std::fs::write(rapl_base.join("constraint_0_power_limit_uw"), "75000000\n").unwrap();
        std::fs::write(rapl_base.join("constraint_1_power_limit_uw"), "90000000\n").unwrap();

        // Setup AC node: offline (0) simulating unplugged while suspended
        let ac_node = ctx.resolve(AC_ONLINE_NODE);
        std::fs::create_dir_all(ac_node.parent().unwrap()).unwrap();
        std::fs::write(&ac_node, "0\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);
        // User had previously locked turbo mode while on AC
        daemon.manual_profile_override = Some("turbo".to_string());
        daemon.last_active_profile = "turbo".to_string();

        // ReloadProfile received upon resume in a coffee shop on battery
        let resp_str = daemon.handle_ipc_request(r#"{"action":"reload_profile"}"#);
        let resp: IpcResponse = serde_json::from_str(&resp_str).unwrap();
        assert!(resp.success);

        // Crucial safety guarantee: MUST be forced to office mode on battery!
        assert_eq!(
            daemon.last_active_profile, "office",
            "Waking up on battery MUST force office power-saving mode, even if turbo was set on AC"
        );
    }

    #[test]
    fn test_daemon_type_c_pd_charging_detected_as_online_when_mains_is_offline() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // 1. Primary DC Mains adapter is unplugged (e.g. ACAD with online=0)
        let acad_dir = ctx.resolve("/sys/class/power_supply/ACAD");
        std::fs::create_dir_all(&acad_dir).unwrap();
        std::fs::write(acad_dir.join("type"), "Mains\n").unwrap();
        std::fs::write(acad_dir.join("online"), "0\n").unwrap();

        // 2. USB Type-C PD charger is plugged in (e.g. tcpm-source-psy-0-0022 with type=USB_PD and online=1)
        let pd_dir = ctx.resolve("/sys/class/power_supply/tcpm-source-psy-0-0022");
        std::fs::create_dir_all(&pd_dir).unwrap();
        std::fs::write(pd_dir.join("type"), "USB_PD\n").unwrap();
        std::fs::write(pd_dir.join("online"), "1\n").unwrap();

        let daemon = MechrevoDaemon::new(ctx.clone(), None);

        // Core requirement: USB Type-C PD charger must be recognized as AC online!
        assert!(
            daemon.is_ac_online(),
            "USB_PD power supply with online=1 MUST be detected as online, even if DC Mains is offline (0)"
        );
    }

    #[test]
    fn test_daemon_ipc_status_request() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock environment
        let rapl_base = ctx.resolve(crate::core::cpu::RAPL_BASE_PATH);
        std::fs::create_dir_all(&rapl_base).unwrap();
        std::fs::write(rapl_base.join("constraint_0_power_limit_uw"), "75000000\n").unwrap();
        std::fs::write(rapl_base.join("constraint_1_power_limit_uw"), "90000000\n").unwrap();

        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "80\n").unwrap();
        std::fs::write(bat_base.join("status"), "Charging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "80\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx, None);

        let res_str = daemon.handle_ipc_request(r#"{"action":"status"}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(resp.success, "IPC status request must succeed");
        let msg = resp.message.expect("IPC status response must contain status report");
        assert!(msg.contains("PL1"), "Status message must report CPU PL1 power limit");
        assert!(msg.contains("Battery"), "Status message must report battery status");
    }

    #[test]
    fn test_daemon_ipc_fan_boost_and_status_hwmon() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock fan_boost node
        let fan_node = ctx.resolve("/sys/devices/platform/tuxedo_keyboard/fan_boost");
        std::fs::create_dir_all(fan_node.parent().unwrap()).unwrap();
        std::fs::write(&fan_node, "0\n").unwrap();

        // Setup mock hwmon with coretemp (CPU 54C) and fans (2400 / 2700 RPM)
        let hwmon0 = ctx.resolve("/sys/class/hwmon/hwmon0");
        std::fs::create_dir_all(&hwmon0).unwrap();
        std::fs::write(hwmon0.join("name"), "coretemp\n").unwrap();
        std::fs::write(hwmon0.join("temp1_input"), "54000\n").unwrap();

        let hwmon1 = ctx.resolve("/sys/class/hwmon/hwmon1");
        std::fs::create_dir_all(&hwmon1).unwrap();
        std::fs::write(hwmon1.join("name"), "uniwill_laptop\n").unwrap();
        std::fs::write(hwmon1.join("fan1_input"), "2400\n").unwrap();
        std::fs::write(hwmon1.join("fan2_input"), "2700\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx, None);

        // 1. Send FanBoost IPC enable
        let boost_on = daemon.handle_ipc_request(r#"{"action":"fan_boost","enable":true}"#);
        assert!(boost_on.contains("\"success\":true"));
        assert_eq!(std::fs::read_to_string(&fan_node).unwrap().trim(), "1");

        // 2. Query status: must contain CPU temperature and Fan RPMs and Boost status
        let status_res = daemon.handle_ipc_request(r#"{"action":"status"}"#);
        let resp: IpcResponse = serde_json::from_str(&status_res).unwrap();
        assert!(resp.success);
        let msg = resp.message.unwrap();
        assert!(msg.contains("54°C"), "Status must report CPU temperature (54°C)");
        assert!(msg.contains("2400 RPM"), "Status must report Fan 1 RPM");
        assert!(msg.contains("2700 RPM"), "Status must report Fan 2 RPM");
        assert!(msg.contains("Boost: ON"), "Status must report Fan Boost: ON");
    }

    #[test]
    fn test_daemon_status_reports_software_fallback_profile_when_acpi_node_absent() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Note: ACPI platform_profile node is NOT created in this mock environment
        let mut daemon = MechrevoDaemon::new(ctx, None);
        daemon.last_active_profile = "turbo".to_string();

        let res_str = daemon.handle_ipc_request(r#"{"action":"status"}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(resp.success);
        let msg = resp.message.unwrap();

        // Must report transparent software fallback profile and RAPL management
        assert!(
            msg.contains("Active software profile: 'turbo'"),
            "Status report must transparently display active software profile when ACPI node is absent"
        );
        assert!(
            msg.contains("managed via native Intel RAPL & EPP"),
            "Status report must indicate RAPL & EPP management mode"
        );
        assert!(
            msg.contains("EC fan curve not synchronized"),
            "Status report must indicate EC fan curve is not synchronized when ACPI is absent"
        );
    }

    #[test]
    fn test_daemon_status_reports_gpu_dynamic_boost_status() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock PCI NVIDIA GPU
        let pci_dev = ctx.resolve("/sys/bus/pci/devices/0000:01:00.0");
        std::fs::create_dir_all(pci_dev.join("power")).unwrap();
        std::fs::write(pci_dev.join("vendor"), "0x10de\n").unwrap();
        std::fs::write(pci_dev.join("class"), "0x030000\n").unwrap();
        std::fs::write(pci_dev.join("power").join("runtime_status"), "suspended\n").unwrap();

        // 1. Without dynamic boost mock node -> inactive
        let daemon1 = MechrevoDaemon::new(ctx.clone(), None);
        let summary1 = daemon1.get_system_status_summary();
        assert!(summary1.contains("RTD3 D3cold"));

        // 2. With dynamic boost mock node -> active
        let mock_active = ctx.resolve(crate::core::gpu::DYNAMIC_BOOST_MOCK_NODE);
        std::fs::create_dir_all(mock_active.parent().unwrap()).unwrap();
        std::fs::write(&mock_active, "active\n").unwrap();

        let daemon2 = MechrevoDaemon::new(ctx.clone(), None);
        let summary2 = daemon2.get_system_status_summary();
        assert!(summary2.contains("nvidia-powerd active") || summary2.contains("Dynamic Boost"));
    }

    #[test]
    fn test_daemon_ipc_get_info_request() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        // Setup mock environment
        let rapl_base = ctx.resolve(crate::core::cpu::RAPL_BASE_PATH);
        std::fs::create_dir_all(&rapl_base).unwrap();
        std::fs::write(rapl_base.join("constraint_0_power_limit_uw"), "75000000\n").unwrap();
        std::fs::write(rapl_base.join("constraint_1_power_limit_uw"), "90000000\n").unwrap();

        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "85\n").unwrap();
        std::fs::write(bat_base.join("status"), "Discharging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "80\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx, None);
        daemon.last_active_profile = "balanced".to_string();

        let res_str = daemon.handle_ipc_request(r#"{"action":"get_info"}"#);
        let resp: IpcResponse = serde_json::from_str(&res_str).unwrap();
        assert!(resp.success, "IPC get_info request must succeed");
        let msg = resp.message.expect("IPC get_info response must contain JSON report");
        let info: SystemInfoReport = serde_json::from_str(&msg).expect("Message must be valid SystemInfoReport JSON");
        assert_eq!(info.active_profile, "balanced");
        assert_eq!(info.battery_percent, Some(85));
        assert_eq!(info.battery_threshold, Some(80));
        assert_eq!(info.cpu_pl1_w, Some(75.0));
        assert_eq!(info.cpu_pl2_w, Some(90.0));
    }

    #[test]
    fn test_daemon_auto_sync_persisted_battery_threshold() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        let bat0 = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat0).unwrap();
        std::fs::write(bat0.join("capacity"), "85\n").unwrap();
        std::fs::write(bat0.join("status"), "Discharging\n").unwrap();
        let thresh_node = bat0.join("charge_control_end_threshold");
        std::fs::write(&thresh_node, "100\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);
        daemon.persisted_charge_threshold = Some(80);

        // Hardware is currently at 100, but persisted is 80.
        daemon.evaluate_ac_state();

        assert_eq!(std::fs::read_to_string(&thresh_node).unwrap().trim(), "80");
    }

    #[test]
    fn test_daemon_phase2_ipc_requests_unsupported_on_linux_and_reject_session_local() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        let mut daemon = MechrevoDaemon::new(ctx, None);

        let mux_res: IpcResponse =
            serde_json::from_str(&daemon.handle_ipc_request(r#"{"action":"get_mux"}"#)).unwrap();
        assert!(!mux_res.success);

        let sw_get: IpcResponse =
            serde_json::from_str(&daemon.handle_ipc_request(r#"{"action":"get_switches"}"#))
                .unwrap();
        assert!(sw_get.success);

        let numlock_res: IpcResponse = serde_json::from_str(
            &daemon.handle_ipc_request(
                r#"{"action":"set_switch","switch":"num_lock","enable":true}"#,
            ),
        )
        .unwrap();
        assert!(!numlock_res.success);
        assert!(numlock_res.error.unwrap_or_default().contains("user desktop session"));
    }

    struct MockHardwareBackend {
        state: std::sync::Arc<std::sync::Mutex<MockHwState>>,
    }

    #[derive(Debug)]
    struct MockHwState {
        ac_online: bool,
        profile: String,
        charge_threshold: Option<u32>,
        keyboard_brightness: u32,
        fan_boost: bool,
        switches: crate::backend::HardwareSwitchesState,
    }

    impl Default for MockHwState {
        fn default() -> Self {
            Self {
                ac_online: true,
                profile: "balanced".to_string(),
                charge_threshold: Some(100),
                keyboard_brightness: 0,
                fan_boost: false,
                switches: crate::backend::HardwareSwitchesState::default(),
            }
        }
    }

    impl HardwareBackend for MockHardwareBackend {
        fn apply_profile(&self, mode: &str) -> crate::error::Result<crate::core::platform::ProfileApplyResult> {
            let prof = crate::config::get_profile_by_name(mode)?;
            self.state.lock().unwrap().profile = prof.name.clone();
            Ok(crate::core::platform::ProfileApplyResult {
                is_success: true,
                applied_profile: prof,
                message: format!("Applied {mode}"),
            })
        }

        fn set_charge_threshold(&self, threshold: u32) -> crate::error::Result<()> {
            self.state.lock().unwrap().charge_threshold = Some(threshold);
            Ok(())
        }

        fn get_battery_threshold(&self) -> Option<u32> {
            self.state.lock().unwrap().charge_threshold
        }

        fn set_keyboard_brightness(&self, brightness_percent: u32) -> crate::error::Result<()> {
            self.state.lock().unwrap().keyboard_brightness = brightness_percent;
            Ok(())
        }

        fn set_fan_boost(&self, enable: bool) -> crate::error::Result<()> {
            self.state.lock().unwrap().fan_boost = enable;
            Ok(())
        }

        fn is_ac_online(&self) -> bool {
            self.state.lock().unwrap().ac_online
        }

        fn get_system_status_summary(&self, active_profile: &str) -> String {
            format!("Mock summary ({active_profile})")
        }

        fn get_system_status_info(&self, active_profile: &str) -> SystemInfoReport {
            let st = self.state.lock().unwrap();
            SystemInfoReport {
                chassis: "MockChassis".to_string(),
                active_profile: active_profile.to_string(),
                acpi_profile: Some(active_profile.to_string()),
                cpu_pl1_w: None,
                cpu_pl2_w: None,
                cpu_temp_c: None,
                cpu_epp: None,
                gpu_name: None,
                gpu_power_w: None,
                gpu_temp_c: None,
                gpu_d3cold: false,
                gpu_dynamic_boost: None,
                battery_percent: Some(90),
                battery_status: Some("Charging".to_string()),
                battery_threshold: st.charge_threshold,
                keyboard_brightness: Some(st.keyboard_brightness),
                fan_boost: Some(st.fan_boost),
                fan1_rpm: None,
                fan2_rpm: None,
                ac_online: st.ac_online,
            }
        }

        fn get_switches(&self) -> crate::backend::HardwareSwitchesState {
            self.state.lock().unwrap().switches.clone()
        }

        fn set_switch(&self, switch: HardwareSwitch, enable: bool) -> crate::error::Result<()> {
            let mut st = self.state.lock().unwrap();
            match switch {
                HardwareSwitch::WinLock => st.switches.win_lock = Some(enable),
                HardwareSwitch::FnLock => st.switches.fn_lock = Some(enable),
                HardwareSwitch::NumLock => st.switches.num_lock = Some(enable),
                HardwareSwitch::UsbCharger => st.switches.usb_charger = Some(enable),
                HardwareSwitch::AcRecovery => st.switches.ac_recovery = Some(enable),
                HardwareSwitch::Touchpad => st.switches.touchpad = Some(enable),
                HardwareSwitch::Camera => st.switches.camera = Some(enable),
                HardwareSwitch::Wifi => st.switches.wifi = Some(enable),
                HardwareSwitch::Bluetooth => st.switches.bluetooth = Some(enable),
            }
            Ok(())
        }
    }

    #[test]
    fn test_daemon_state_backward_compat_deserialization() {
        let legacy = r#"{"charge_threshold":80,"manual_profile":"turbo"}"#;
        let state: DaemonState = serde_json::from_str(legacy).unwrap();
        assert_eq!(state.charge_threshold, Some(80));
        assert_eq!(state.manual_profile.as_deref(), Some("turbo"));
        assert_eq!(state.keyboard_brightness, None);
        assert_eq!(state.fan_boost, None);
        assert!(state.switches.is_empty());
    }

    #[test]
    fn test_daemon_persists_and_restores_keyboard_fan_boost_and_ec_switches_on_cold_boot_and_resume() {
        let dir = tempdir().unwrap();
        let state_path = dir.path().join("state.json");

        // 1. Live session: configure keyboard, fan_boost, EC switches, and a non-EC switch (Wifi).
        let hw1 = std::sync::Arc::new(std::sync::Mutex::new(MockHwState::default()));
        let mut daemon1 = MechrevoDaemon::with_backend(
            Box::new(MockHardwareBackend { state: hw1.clone() }),
            "test-pipe",
            Some(state_path.clone()),
        );

        let r1: IpcResponse =
            serde_json::from_str(&daemon1.handle_ipc_request(r#"{"action":"profile","mode":"turbo"}"#)).unwrap();
        assert!(r1.success);
        let r2: IpcResponse =
            serde_json::from_str(&daemon1.handle_ipc_request(r#"{"action":"battery","threshold":80}"#)).unwrap();
        assert!(r2.success);
        let r3: IpcResponse =
            serde_json::from_str(&daemon1.handle_ipc_request(r#"{"action":"keyboard","brightness":75}"#)).unwrap();
        assert!(r3.success);
        let r4: IpcResponse =
            serde_json::from_str(&daemon1.handle_ipc_request(r#"{"action":"fan_boost","enable":true}"#)).unwrap();
        assert!(r4.success);
        let r5: IpcResponse = serde_json::from_str(
            &daemon1.handle_ipc_request(r#"{"action":"set_switch","switch":"win_lock","enable":true}"#),
        )
        .unwrap();
        assert!(r5.success);
        let r6: IpcResponse = serde_json::from_str(
            &daemon1.handle_ipc_request(r#"{"action":"set_switch","switch":"touchpad","enable":false}"#),
        )
        .unwrap();
        assert!(r6.success);
        // Non-EC OS switch (wifi) must not be persisted into state.json.
        let r7: IpcResponse = serde_json::from_str(
            &daemon1.handle_ipc_request(r#"{"action":"set_switch","switch":"wifi","enable":false}"#),
        )
        .unwrap();
        assert!(r7.success);

        let raw_json = std::fs::read_to_string(&state_path).unwrap();
        let saved: DaemonState = serde_json::from_str(&raw_json).unwrap();
        assert_eq!(saved.charge_threshold, Some(80));
        assert_eq!(saved.manual_profile.as_deref(), Some("turbo"));
        assert_eq!(saved.keyboard_brightness, Some(75));
        assert_eq!(saved.fan_boost, Some(true));
        assert_eq!(saved.switches.win_lock, Some(true));
        assert_eq!(saved.switches.touchpad, Some(false));
        assert!(!raw_json.contains("wifi"));

        // 2. Simulate cold boot on AC: hardware state resets to defaults, new daemon loads state.json.
        let hw2 = std::sync::Arc::new(std::sync::Mutex::new(MockHwState::default()));
        let mut daemon2 = MechrevoDaemon::with_backend(
            Box::new(MockHardwareBackend { state: hw2.clone() }),
            "test-pipe",
            Some(state_path.clone()),
        );
        {
            let st = hw2.lock().unwrap();
            assert_eq!(st.charge_threshold, Some(80));
            assert_eq!(st.keyboard_brightness, 75);
            assert!(st.fan_boost);
            assert_eq!(st.switches.win_lock, Some(true));
            assert_eq!(st.switches.touchpad, Some(false));
            assert_eq!(st.switches.wifi, None);
        }

        // 3. Simulate sleep/resume EC volatile wipe + unplugged AC (battery mode):
        //    reload_profile must restore keyboard & EC switches, but suppress fan_boost=true on battery.
        {
            let mut st = hw2.lock().unwrap();
            st.ac_online = false;
            st.keyboard_brightness = 0;
            st.fan_boost = false;
            st.switches.win_lock = Some(false);
            st.switches.touchpad = Some(true);
        }
        let reload: IpcResponse =
            serde_json::from_str(&daemon2.handle_ipc_request(r#"{"action":"reload_profile"}"#)).unwrap();
        assert!(reload.success);
        {
            let st = hw2.lock().unwrap();
            assert_eq!(st.profile, "office");
            assert_eq!(st.keyboard_brightness, 75);
            assert!(!st.fan_boost, "fan_boost=true must be suppressed on battery");
            assert_eq!(st.switches.win_lock, Some(true));
            assert_eq!(st.switches.touchpad, Some(false));
        }
    }

    #[test]
    fn test_linux_ac_detection_discharging_and_low_cap_not_charging() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "50\n").unwrap();
        std::fs::write(bat_base.join("status"), "Discharging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "80\n").unwrap();

        let daemon = MechrevoDaemon::new(ctx.clone(), None);
        assert!(
            !daemon.is_ac_online(),
            "Battery 'Discharging' must be detected as AC offline (not matched by 'charging' substring)"
        );

        std::fs::write(bat_base.join("status"), "Not charging\n").unwrap();
        std::fs::write(bat_base.join("capacity"), "40\n").unwrap();
        assert!(
            !daemon.is_ac_online(),
            "Battery 'Not charging' well below threshold (40% < 80%) must be detected as AC offline"
        );

        std::fs::write(bat_base.join("capacity"), "80\n").unwrap();
        assert!(
            daemon.is_ac_online(),
            "Battery 'Not charging' at threshold (80%) must be detected as AC online"
        );
    }

    #[test]
    fn test_daemon_tuxedo_60_percent_no_infinite_rewrite() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "70\n").unwrap();
        std::fs::write(bat_base.join("status"), "Not charging\n").unwrap();

        let tuxedo_node = ctx.resolve(
            "/sys/devices/platform/tuxedo_keyboard/charging_profile/charging_profile",
        );
        std::fs::create_dir_all(tuxedo_node.parent().unwrap()).unwrap();
        std::fs::write(&tuxedo_node, "stationary\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx, None);
        let resp: IpcResponse =
            serde_json::from_str(&daemon.handle_ipc_request(r#"{"action":"battery","threshold":60}"#))
                .unwrap();
        assert!(resp.success);

        // Overwrite with a distinct marker value that still maps to 80 only if unchanged:
        // Replace file with read-only permissions so any redundant rewrite fails or check exact content
        let orig_perms = std::fs::metadata(&tuxedo_node).unwrap().permissions();
        let mut ro_perms = orig_perms.clone();
        ro_perms.set_readonly(true);
        std::fs::set_permissions(&tuxedo_node, ro_perms).unwrap();

        // If evaluate_ac_state compares normalized thresholds (80 == 80), it MUST NOT attempt to write.
        daemon.evaluate_ac_state();

        std::fs::set_permissions(&tuxedo_node, orig_perms).unwrap();
        assert_eq!(std::fs::read_to_string(&tuxedo_node).unwrap().trim(), "stationary");
    }

    #[test]
    fn test_daemon_unplug_ac_disables_fan_boost_on_battery() {
        let hw = std::sync::Arc::new(std::sync::Mutex::new(MockHwState {
            ac_online: true,
            fan_boost: true,
            ..MockHwState::default()
        }));
        let mut daemon = MechrevoDaemon::with_backend(
            Box::new(MockHardwareBackend { state: hw.clone() }),
            "test-pipe",
            None,
        );
        daemon.persisted_fan_boost = Some(true);
        daemon.evaluate_ac_state();
        assert!(hw.lock().unwrap().fan_boost);

        // Unplug AC while running -> fan boost must be disabled on battery
        hw.lock().unwrap().ac_online = false;
        daemon.evaluate_ac_state();
        assert!(!hw.lock().unwrap().fan_boost, "Unplugging AC must disable fan boost");
    }
}


