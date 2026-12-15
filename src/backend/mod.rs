//! Cross-platform hardware backend abstraction.

use crate::core::platform::ProfileApplyResult;
use crate::daemon::SystemInfoReport;
use crate::error::Result;

pub mod linux;
pub mod windows;

/// Abstracts platform-specific hardware control and telemetry for `MechrevoDaemon`.
pub trait HardwareBackend: Send {
    fn apply_profile(&self, mode: &str) -> Result<ProfileApplyResult>;
    fn set_charge_threshold(&self, threshold: u32) -> Result<()>;
    fn get_battery_threshold(&self) -> Option<u32>;
    fn set_keyboard_brightness(&self, brightness_percent: u32) -> Result<()>;
    fn set_fan_boost(&self, enable: bool) -> Result<()>;
    fn is_ac_online(&self) -> bool;
    fn get_system_status_summary(&self, active_profile: &str) -> String;
    fn get_system_status_info(&self, active_profile: &str) -> SystemInfoReport;

    /// Optional platform-specific guidance appended after setting the battery charge threshold.
    fn battery_threshold_set_note(&self) -> Option<&'static str> {
        None
    }
}
