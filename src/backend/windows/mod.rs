//! Windows hardware backend powered by `UWACPIDriver.sys` (`\\.\ACPIDriver`) and native Win32 APIs.

pub mod color;
pub mod devices;
pub mod display;
pub mod ec_transport;
pub mod nvml;
pub mod power;
pub mod sysinfo;
pub mod uefi;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

use crate::backend::{
    HardwareBackend, HardwareSwitch, HardwareSwitchesState, MuxMode, SystemHardwareInfo,
};
use crate::config::get_profile_by_name;
use crate::core::battery::{MAX_THRESHOLD, MIN_THRESHOLD};
use crate::core::platform::ProfileApplyResult;
use crate::daemon::SystemInfoReport;
use crate::error::{MechrevoError, Result};
use crate::probe::{
    BatteryHealthMode, EcDecodedStatus, EcPerformanceMode, EC_ADDR_BAT_LIMIT_DOWN,
    EC_ADDR_BAT_LIMIT_UP, EC_ADDR_BAT_RSOC, EC_ADDR_BIOS_OEM_BYTE, EC_ADDR_CPU_FAN_RPM_HI,
    EC_ADDR_CPU_FAN_RPM_LO, EC_ADDR_ESHUTTER, EC_ADDR_FAN_CTRL, EC_ADDR_GPU_FAN_RPM_HI,
    EC_ADDR_GPU_FAN_RPM_LO, EC_ADDR_OEM_BYTE3, EC_ADDR_OEM_BYTE4, EC_ADDR_OEM_BYTE9,
    EC_ADDR_SINGLE_KBL, EC_ADDR_STATUS_BYTE, EC_ADDR_TRIGGER_BYTE,
};
#[cfg(test)]
use crate::probe::{EC_ADDR_FAN_L_DUTY, EC_ADDR_FAN_R_DUTY};

use devices::{UnavailableWinDeviceOps, WinDeviceOps};
use ec_transport::EcTransport;
use power::WinPlatformOps;
use uefi::{NvramStore, UefiMuxController, UnavailableNvramStore};
#[cfg(windows)]
use devices::LiveWinDeviceOps;
#[cfg(windows)]
use ec_transport::UwAcpiTransport;
#[cfg(windows)]
use power::LiveWinPlatformOps;
#[cfg(windows)]
use uefi::LiveNvramStore;

// Minimal set of EC registers actually consumed by `SystemInfoReport`.
// Unused registers (`0x075B`, `0x075C`, `0x07D0`) and fallback-only `0x04AB` are omitted.
const STATUS_EC_ADDRS: &[u16] = &[
    EC_ADDR_FAN_CTRL,
    EC_ADDR_OEM_BYTE9,
    EC_ADDR_CPU_FAN_RPM_HI,
    EC_ADDR_CPU_FAN_RPM_LO,
    EC_ADDR_GPU_FAN_RPM_LO,
    EC_ADDR_GPU_FAN_RPM_HI,
    EC_ADDR_OEM_BYTE4,
    EC_ADDR_BAT_LIMIT_UP,
    EC_ADDR_SINGLE_KBL,
];

pub struct WindowsBackend<T: EcTransport, P: WinPlatformOps> {
    ec: T,
    platform: P,
    nvram: Box<dyn NvramStore>,
    devices: Box<dyn WinDeviceOps>,
    smapc_pl_cache: Mutex<Option<(EcPerformanceMode, f64, f64)>>,
}

#[cfg(windows)]
impl WindowsBackend<UwAcpiTransport, LiveWinPlatformOps> {
    pub fn open() -> Result<Self> {
        let ec = UwAcpiTransport::open()?;
        Ok(Self::with_controllers(
            ec,
            LiveWinPlatformOps,
            Box::new(LiveNvramStore),
            Box::new(LiveWinDeviceOps),
        ))
    }
}

impl<T: EcTransport, P: WinPlatformOps> WindowsBackend<T, P> {
    pub fn new(ec: T, platform: P) -> Self {
        Self::with_controllers(
            ec,
            platform,
            Box::new(UnavailableNvramStore),
            Box::new(UnavailableWinDeviceOps),
        )
    }

    pub fn with_controllers(
        ec: T,
        platform: P,
        nvram: Box<dyn NvramStore>,
        devices: Box<dyn WinDeviceOps>,
    ) -> Self {
        Self {
            ec,
            platform,
            nvram,
            devices,
            smapc_pl_cache: Mutex::new(None),
        }
    }

    fn read_cached_smapc_power_limits(
        &self,
        mode: Option<EcPerformanceMode>,
    ) -> (Option<f64>, Option<f64>) {
        if let Some(m) = mode {
            if let Ok(guard) = self.smapc_pl_cache.lock() {
                if let Some((cached_mode, pl1, pl2)) = *guard {
                    if cached_mode == m {
                        return (Some(pl1), Some(pl2));
                    }
                }
            }
        }
        match self.ec.read_smapc_power_limits() {
            Ok((raw_pl1, raw_pl2)) => {
                let pl1 = f64::from(raw_pl1);
                let pl2 = f64::from(raw_pl2);
                if let Some(m) = mode {
                    if let Ok(mut guard) = self.smapc_pl_cache.lock() {
                        *guard = Some((m, pl1, pl2));
                    }
                }
                (Some(pl1), Some(pl2))
            }
            Err(_) => (None, None),
        }
    }

    fn mux_controller(&self) -> UefiMuxController<&dyn NvramStore> {
        UefiMuxController::with_default_backup(self.nvram.as_ref())
    }

    /// Maps a 0..=100% keyboard brightness to EC SingleZone level 0..=4.
    pub fn map_percent_to_ec_level(percent: u32) -> Result<u8> {
        match percent {
            0 => Ok(0),
            1..=25 => Ok(1),
            26..=50 => Ok(2),
            51..=75 => Ok(3),
            76..=100 => Ok(4),
            _ => Err(MechrevoError::InvalidParameter(format!(
                "Brightness percentage must be between 0 and 100 (got {percent})"
            ))),
        }
    }

    /// Decodes SingleZone keyboard backlight percentage from EC register `0x078C`.
    pub fn decode_keyboard_brightness(reg_078c: u8) -> u32 {
        if (reg_078c & 0x02) != 0 {
            0
        } else {
            u32::from((reg_078c >> 5).min(4)) * 25
        }
    }

    pub fn get_keyboard_brightness_percent(&self) -> Result<u32> {
        let raw = self.ec.read_ec(EC_ADDR_SINGLE_KBL)?;
        Ok(Self::decode_keyboard_brightness(raw))
    }

    fn read_ec_snapshot(&self) -> BTreeMap<u16, u8> {
        let mut regs = BTreeMap::new();
        for &addr in STATUS_EC_ADDRS {
            if let Ok(val) = self.ec.read_ec(addr) {
                regs.insert(addr, val);
            }
        }
        regs
    }

    fn profile_slug(mode: EcPerformanceMode, fallback: &str) -> String {
        match mode {
            EcPerformanceMode::Office => "office".to_string(),
            EcPerformanceMode::Balanced => "balanced".to_string(),
            EcPerformanceMode::Turbo => "turbo".to_string(),
            EcPerformanceMode::Custom { .. } => fallback.to_string(),
        }
    }

    fn battery_threshold_from_regs(regs: &BTreeMap<u16, u8>) -> Option<u32> {
        if let Some(&up) = regs.get(&EC_ADDR_BAT_LIMIT_UP) {
            let masked = up & 0x7F;
            if masked != 0 {
                return Some(u32::from(masked));
            }
        }
        regs.get(&EC_ADDR_OEM_BYTE4).map(|&r7a6| {
            match BatteryHealthMode::decode(r7a6) {
                BatteryHealthMode::Workstation => 80,
                BatteryHealthMode::Balanced => 90,
                BatteryHealthMode::HighCapacity | BatteryHealthMode::Unknown(_) => 100,
            }
        })
    }
}

impl<T: EcTransport, P: WinPlatformOps> HardwareBackend for WindowsBackend<T, P> {
    fn apply_profile(&self, mode: &str) -> Result<ProfileApplyResult> {
        let profile = get_profile_by_name(mode)?;

        let (mode_bits, led_bits) = match profile.name.as_str() {
            "office" => (0xA0u8, 0u8),
            "turbo" => (0x10u8, 2u8),
            _ => (0x00u8, 1u8),
        };

        // 1. Update EC 0x0751 while preserving FanBoost bit 6 (0x40).
        let r751 = self.ec.read_ec(EC_ADDR_FAN_CTRL)?;
        let boost_bit = r751 & 0x40;
        self.ec.write_ec(EC_ADDR_FAN_CTRL, mode_bits | boost_bit)?;

        // 2. Clear Custom mode bit 7 (0x80) in EC 0x0726 while preserving ACRecovery and other bits.
        let r726 = self.ec.read_ec(EC_ADDR_OEM_BYTE9)?;
        self.ec.write_ec(EC_ADDR_OEM_BYTE9, r726 & 0x7F)?;

        // 3. Synchronize chassis power LED bits [1:0] in EC 0x07A5.
        let r7a5 = self.ec.read_ec(EC_ADDR_OEM_BYTE3)?;
        self.ec
            .write_ec(EC_ADDR_OEM_BYTE3, (r7a5 & !0x03) | led_bits)?;

        // Invalidate cached SMAPCTable PL1/PL2 so the next telemetry read reflects the new mode.
        if let Ok(mut guard) = self.smapc_pl_cache.lock() {
            *guard = None;
        }

        // 4. Notify Windows Power Mode Overlay scheme (best-effort).
        if let Err(e) = self.platform.set_power_overlay(&profile.name) {
            tracing::warn!(
                "Failed to switch Windows Power Overlay for '{}': {}",
                profile.name,
                e
            );
        }

        let message = format!(
            "Successfully applied profile '{}' ({}) via Windows EC & Power Overlay",
            profile.name, profile.display_name
        );
        Ok(ProfileApplyResult {
            is_success: true,
            applied_profile: profile,
            message,
        })
    }

    fn set_charge_threshold(&self, threshold: u32) -> Result<()> {
        if !(MIN_THRESHOLD..=MAX_THRESHOLD).contains(&threshold) {
            return Err(MechrevoError::InvalidParameter(format!(
                "Battery threshold must be between {MIN_THRESHOLD} and {MAX_THRESHOLD} (got {threshold})"
            )));
        }

        let health_bits = if threshold <= 80 {
            0x20u8
        } else if threshold <= 90 {
            0x10u8
        } else {
            0x00u8
        };

        // Preserve touchpad disable bit 6 (0x40) and all unrelated bits in 0x07A6.
        let r7a6 = self.ec.read_ec(EC_ADDR_OEM_BYTE4)?;
        self.ec
            .write_ec(EC_ADDR_OEM_BYTE4, (r7a6 & !0x30) | health_bits)?;

        // Update custom upper limit (0x07B9) and lower hysteresis limit (0x07D0), preserving bit 7.
        let r7b9 = self.ec.read_ec(EC_ADDR_BAT_LIMIT_UP)?;
        let up_val = if threshold == 100 {
            0u8
        } else {
            u8::try_from(threshold).map_err(|_| {
                MechrevoError::InvalidParameter(format!("Invalid battery threshold: {threshold}"))
            })?
        };
        self.ec
            .write_ec(EC_ADDR_BAT_LIMIT_UP, (r7b9 & 0x80) | (up_val & 0x7F))?;

        let r7d0 = self.ec.read_ec(EC_ADDR_BAT_LIMIT_DOWN)?;
        let down_val = u8::try_from(threshold.saturating_sub(5).clamp(1, 95)).map_err(|_| {
            MechrevoError::InvalidParameter(format!("Invalid battery lower threshold: {threshold}"))
        })?;
        self.ec
            .write_ec(EC_ADDR_BAT_LIMIT_DOWN, (r7d0 & 0x80) | (down_val & 0x7F))?;

        Ok(())
    }

    fn get_battery_threshold(&self) -> Option<u32> {
        if let Ok(r7b9) = self.ec.read_ec(EC_ADDR_BAT_LIMIT_UP) {
            let masked = r7b9 & 0x7F;
            if masked != 0 {
                return Some(u32::from(masked));
            }
        }
        let r7a6 = self.ec.read_ec(EC_ADDR_OEM_BYTE4).ok()?;
        let threshold = match BatteryHealthMode::decode(r7a6) {
            BatteryHealthMode::Workstation => 80,
            BatteryHealthMode::Balanced => 90,
            BatteryHealthMode::HighCapacity | BatteryHealthMode::Unknown(_) => 100,
        };
        Some(threshold)
    }

    fn set_keyboard_brightness(&self, brightness_percent: u32) -> Result<()> {
        let level = Self::map_percent_to_ec_level(brightness_percent)?;
        let r78c = self.ec.read_ec(EC_ADDR_SINGLE_KBL)?;
        let power_disable_bit = if level == 0 { 0x02u8 } else { 0x00u8 };
        // Clear bits [7:5] and bit 1 (disable), preserve bits 0/2/3/4, apply bit 4 (0x10).
        let next = (r78c & 0x1D) | 0x10 | (level << 5) | power_disable_bit;
        self.ec.write_ec(EC_ADDR_SINGLE_KBL, next)
    }

    fn set_fan_boost(&self, enable: bool) -> Result<()> {
        let r751 = self.ec.read_ec(EC_ADDR_FAN_CTRL)?;
        let next = if enable { r751 | 0x40 } else { r751 & !0x40 };
        self.ec.write_ec(EC_ADDR_FAN_CTRL, next)
    }

    fn is_ac_online(&self) -> bool {
        self.platform
            .power_status()
            .map(|ps| ps.ac_online)
            .unwrap_or(true)
    }

    fn get_system_status_summary(&self, active_profile: &str) -> String {
        let info = self.get_system_status_info(active_profile);
        let mut out = String::new();
        let _ = writeln!(out, "==================================================");
        let _ = writeln!(out, "      MECHREVO Control Center - System Status");
        let _ = writeln!(out, "==================================================");
        let _ = writeln!(out, "[*] Hardware Chassis: {}", info.chassis);

        match (info.cpu_pl1_w, info.cpu_pl2_w) {
            (Some(pl1), Some(pl2)) => {
                let temp_str = info
                    .cpu_temp_c
                    .map(|t| format!(" | Temp: {t}°C"))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "[*] Intel RAPL (CPU): PL1 = {pl1:.0}W | PL2 = {pl2:.0}W{temp_str}"
                );
            }
            _ => {
                let temp_str = info
                    .cpu_temp_c
                    .map(|t| format!(" (Temp: {t}°C)"))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "[-] Intel RAPL (CPU): Unavailable via SMAPCTable{temp_str}"
                );
            }
        }

        if let Some(ref gpu_name) = info.gpu_name {
            let _ = writeln!(out, "[*] NVIDIA dGPU: {gpu_name}");
            if let Some(tgp) = info.gpu_power_w {
                let _ = writeln!(out, "    TGP Limit: {tgp:.0}W");
            }
            if let Some(temp) = info.gpu_temp_c {
                let _ = writeln!(out, "    Temperature: {temp}°C");
            }
        } else {
            let _ = writeln!(out, "[-] NVIDIA dGPU: Not available or driver not loaded");
        }

        let _ = writeln!(
            out,
            "[*] ACPI Platform Profile: {}",
            info.acpi_profile
                .as_deref()
                .unwrap_or(&info.active_profile)
        );

        match (
            info.battery_percent,
            info.battery_status.as_deref(),
            info.battery_threshold,
        ) {
            (Some(pct), Some(st), Some(th)) => {
                let _ = writeln!(out, "[*] Battery: {pct}% ({st}) | Threshold Limit: {th}%");
            }
            _ => {
                let _ = writeln!(out, "[-] Battery: Unavailable");
            }
        }

        match info.keyboard_brightness {
            Some(br) => {
                let _ = writeln!(out, "[*] Keyboard Backlight: {br}%");
            }
            None => {
                let _ = writeln!(out, "[-] Keyboard Backlight: Unavailable");
            }
        }

        let boost_str = match info.fan_boost {
            Some(true) => "Boost: ON",
            Some(false) => "Boost: OFF",
            None => "Boost: N/A",
        };
        let fan_rpm_str = match (info.fan1_rpm, info.fan2_rpm) {
            (Some(f1), Some(f2)) => format!("Fan 1: {f1} RPM | Fan 2: {f2} RPM"),
            (Some(f1), None) => format!("Fan 1: {f1} RPM"),
            (None, Some(f2)) => format!("Fan 2: {f2} RPM"),
            (None, None) => "Managed by EC firmware".to_string(),
        };
        let _ = writeln!(out, "[*] Cooling (Fans): {fan_rpm_str} ({boost_str})");
        let _ = write!(out, "==================================================");
        out
    }

    fn get_system_status_info(&self, active_profile: &str) -> SystemInfoReport {
        let regs = self.read_ec_snapshot();
        let decoded = EcDecodedStatus::from_registers(&regs);

        let detected_profile = decoded
            .mode
            .map(|m| Self::profile_slug(m, active_profile))
            .unwrap_or_else(|| active_profile.to_string());
        let acpi_profile = decoded.mode.map(|m| Self::profile_slug(m, active_profile));

        let (cpu_pl1_w, cpu_pl2_w) = self.read_cached_smapc_power_limits(decoded.mode);

        let (gpu_name, gpu_power_w, gpu_temp_c, gpu_d3cold, gpu_dynamic_boost) =
            match self.platform.gpu_info() {
                Ok(info) if info.is_suspended => (
                    Some(info.name),
                    None,
                    None,
                    true,
                    info.dynamic_boost_active,
                ),
                Ok(info) => (
                    Some(info.name),
                    Some(info.current_power_limit_w),
                    Some(info.temperature_c),
                    false,
                    info.dynamic_boost_active,
                ),
                Err(_) => (None, None, None, false, None),
            };

        let power = self.platform.power_status().ok();
        let battery_percent = power
            .as_ref()
            .and_then(|p| p.battery_percent)
            .or_else(|| self.ec.read_ec(EC_ADDR_BAT_RSOC).ok().map(u32::from));
        let battery_status = power.as_ref().map(|p| p.battery_status.clone());
        let ac_online = power.map(|p| p.ac_online).unwrap_or(true);
        let battery_threshold = Self::battery_threshold_from_regs(&regs);
        let keyboard_brightness = regs
            .get(&EC_ADDR_SINGLE_KBL)
            .copied()
            .map(Self::decode_keyboard_brightness);

        SystemInfoReport {
            chassis: self.platform.chassis_name(),
            active_profile: detected_profile,
            acpi_profile,
            cpu_pl1_w,
            cpu_pl2_w,
            cpu_temp_c: self.platform.cpu_temp_c(),
            cpu_epp: None,
            gpu_name,
            gpu_power_w,
            gpu_temp_c,
            gpu_d3cold,
            gpu_dynamic_boost,
            battery_percent,
            battery_status,
            battery_threshold,
            keyboard_brightness,
            fan_boost: decoded.fan_boost,
            fan1_rpm: decoded.cpu_fan_rpm.map(u32::from),
            fan2_rpm: decoded.gpu_fan_rpm.map(u32::from),
            ac_online,
        }
    }

    fn get_mux_mode(&self) -> Result<MuxMode> {
        self.mux_controller().get_mux_mode()
    }

    fn set_mux_mode(&self, mode: MuxMode) -> Result<()> {
        self.mux_controller().set_mux_mode(mode)
    }

    fn get_switches(&self) -> HardwareSwitchesState {
        let win_lock = self
            .ec
            .read_ec(EC_ADDR_STATUS_BYTE)
            .ok()
            .map(|r| (r & 0x01) != 0);
        let fn_lock = self
            .ec
            .read_ec(EC_ADDR_BIOS_OEM_BYTE)
            .ok()
            .map(|r| (r & 0x10) != 0);
        let usb_charger = self
            .ec
            .read_ec(EC_ADDR_TRIGGER_BYTE)
            .ok()
            .map(|r| (r & 0x10) != 0);
        let ac_recovery = self
            .ec
            .read_ec(EC_ADDR_OEM_BYTE9)
            .ok()
            .map(|r| (r & 0x08) != 0);
        let touchpad = self
            .ec
            .read_ec(EC_ADDR_OEM_BYTE4)
            .ok()
            .map(|r| (r & 0x40) == 0);
        let camera = self
            .ec
            .read_ec(EC_ADDR_ESHUTTER)
            .ok()
            .map(|r| (r & 0x08) == 0);

        HardwareSwitchesState {
            win_lock,
            fn_lock,
            num_lock: devices::get_num_lock_state(),
            usb_charger,
            ac_recovery,
            touchpad,
            camera,
            wifi: self.devices.get_wifi_enabled(),
            bluetooth: self.devices.get_bluetooth_enabled(),
        }
    }

    fn set_switch(&self, switch: HardwareSwitch, enable: bool) -> Result<()> {
        match switch {
            HardwareSwitch::WinLock => {
                let current = (self.ec.read_ec(EC_ADDR_STATUS_BYTE)? & 0x01) != 0;
                if current != enable {
                    let r767 = self.ec.read_ec(EC_ADDR_TRIGGER_BYTE)?;
                    self.ec
                        .write_ec(EC_ADDR_TRIGGER_BYTE, (r767 & 0xFE) | 0x01)?;
                }
                Ok(())
            }
            HardwareSwitch::FnLock => {
                let r74e = self.ec.read_ec(EC_ADDR_BIOS_OEM_BYTE)?;
                let next = if enable { r74e | 0x10 } else { r74e & !0x10 };
                self.ec.write_ec(EC_ADDR_BIOS_OEM_BYTE, next)?;
                // Best-effort sync to UEFI UniWillVariable FnKeyStatus; do not fail EC toggle if unprivileged.
                if let Err(e) = self.mux_controller().sync_fn_key_status(enable) {
                    tracing::debug!("Skipping UEFI FnKeyStatus sync: {}", e);
                }
                Ok(())
            }
            HardwareSwitch::NumLock => devices::set_num_lock_state(enable),
            HardwareSwitch::UsbCharger => {
                let r767 = self.ec.read_ec(EC_ADDR_TRIGGER_BYTE)?;
                let next = if enable { r767 | 0x10 } else { r767 & !0x10 };
                self.ec.write_ec(EC_ADDR_TRIGGER_BYTE, next)
            }
            HardwareSwitch::AcRecovery => {
                let r726 = self.ec.read_ec(EC_ADDR_OEM_BYTE9)?;
                let next = if enable { r726 | 0x08 } else { r726 & !0x08 };
                self.ec.write_ec(EC_ADDR_OEM_BYTE9, next)
            }
            HardwareSwitch::Touchpad => {
                let r7a6 = self.ec.read_ec(EC_ADDR_OEM_BYTE4)?;
                // EC bit 6 = 0 means enabled, 1 means disabled; preserve bits[5:4] battery health.
                let next = if enable { r7a6 & !0x40 } else { r7a6 | 0x40 };
                self.ec.write_ec(EC_ADDR_OEM_BYTE4, next)
            }
            HardwareSwitch::Camera => {
                let r727 = self.ec.read_ec(EC_ADDR_ESHUTTER)?;
                // Preserve bits [7:5] and [2:0].
                // Bit 4 = 1 triggers E-Shutter update; bit 3 matches `get_switches()` polarity:
                // 0 = camera enabled (0x10), 1 = camera disabled/shutter closed (0x18).
                let bits = if enable { 0x10u8 } else { 0x18u8 };
                self.ec
                    .write_ec(EC_ADDR_ESHUTTER, (r727 & 0xE7) | bits)?;
                if let Err(e) = self.devices.sync_camera_pnp(enable) {
                    tracing::warn!("Camera PnP sync after EC E-Shutter failed: {}", e);
                }
                Ok(())
            }
            HardwareSwitch::Wifi => self.devices.set_wifi_enabled(enable),
            HardwareSwitch::Bluetooth => self.devices.set_bluetooth_enabled(enable),
        }
    }

    fn get_detailed_sysinfo(&self) -> Result<SystemHardwareInfo> {
        sysinfo::collect_system_hardware_info()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use crate::core::gpu::GpuInfo;
    use crate::daemon::{IpcResponse, MechrevoDaemon};

    use super::power::WinPowerSnapshot;
    use super::*;

    struct MockEcTransport {
        regs: Mutex<BTreeMap<u16, u8>>,
        smapc: [u8; 12],
    }

    impl MockEcTransport {
        fn with_gm6iq0c_snapshot() -> Self {
            let mut regs = BTreeMap::new();
            // Live probe snapshot from GM6IQ0C (Turbo, FanBoost OFF, CPU 6023 RPM, GPU 4773 RPM, Workstation 80%)
            regs.insert(EC_ADDR_CPU_FAN_RPM_HI, 0x17);
            regs.insert(EC_ADDR_CPU_FAN_RPM_LO, 0x87);
            regs.insert(EC_ADDR_GPU_FAN_RPM_LO, 0xA5);
            regs.insert(EC_ADDR_GPU_FAN_RPM_HI, 0x12);
            regs.insert(EC_ADDR_BAT_RSOC, 0x64);
            regs.insert(EC_ADDR_OEM_BYTE9, 0x00);
            regs.insert(EC_ADDR_FAN_CTRL, 0x10);
            regs.insert(EC_ADDR_FAN_L_DUTY, 0xBE);
            regs.insert(EC_ADDR_FAN_R_DUTY, 0xBE);
            regs.insert(EC_ADDR_SINGLE_KBL, 0x62);
            regs.insert(EC_ADDR_OEM_BYTE3, 0x00);
            regs.insert(EC_ADDR_OEM_BYTE4, 0x28);
            regs.insert(EC_ADDR_BAT_LIMIT_UP, 0x00);
            regs.insert(EC_ADDR_BAT_LIMIT_DOWN, 0x00);

            Self {
                regs: Mutex::new(regs),
                smapc: [0x8C, 0xA5, 0xFA, 0x05, 0x00, 0x19, 0x57, 0x73, 0xFF, 0xBB, 0xBB, 0xBB],
            }
        }

        fn reg(&self, addr: u16) -> u8 {
            *self.regs.lock().unwrap().get(&addr).unwrap_or(&0)
        }
    }

    impl EcTransport for MockEcTransport {
        fn read_ec(&self, addr: u16) -> Result<u8> {
            Ok(*self.regs.lock().unwrap().get(&addr).unwrap_or(&0))
        }

        fn write_ec(&self, addr: u16, value: u8) -> Result<()> {
            self.regs.lock().unwrap().insert(addr, value);
            Ok(())
        }

        fn read_smapc_table(&self) -> Result<[u8; 12]> {
            Ok(self.smapc)
        }
    }

    struct MockWinPlatformOps {
        ac_online: bool,
        battery_percent: u32,
        battery_status: String,
        cpu_temp_c: Option<i32>,
        overlay_calls: Mutex<Vec<String>>,
    }

    impl Default for MockWinPlatformOps {
        fn default() -> Self {
            Self {
                ac_online: true,
                battery_percent: 100,
                battery_status: "Full".to_string(),
                cpu_temp_c: Some(68),
                overlay_calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl WinPlatformOps for MockWinPlatformOps {
        fn power_status(&self) -> Result<WinPowerSnapshot> {
            Ok(WinPowerSnapshot {
                ac_online: self.ac_online,
                battery_percent: Some(self.battery_percent),
                battery_status: self.battery_status.clone(),
            })
        }

        fn set_power_overlay(&self, mode: &str) -> Result<()> {
            self.overlay_calls.lock().unwrap().push(mode.to_string());
            Ok(())
        }

        fn cpu_temp_c(&self) -> Option<i32> {
            self.cpu_temp_c
        }

        fn chassis_name(&self) -> String {
            "JiguangX Series GM6IQ0C".to_string()
        }

        fn gpu_info(&self) -> Result<GpuInfo> {
            Ok(GpuInfo {
                name: "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                current_power_limit_w: 140.0,
                max_power_limit_w: 140.0,
                temperature_c: 60,
                is_suspended: false,
                dynamic_boost_active: None,
            })
        }
    }

    #[test]
    fn test_windows_apply_profile_preserves_fan_boost_and_updates_ec_and_overlay() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        // Pre-enable FanBoost (bit 6 = 0x40) + Custom mode (0x0726 bit 7 = 0x80)
        ec.write_ec(EC_ADDR_FAN_CTRL, 0x50).unwrap();
        ec.write_ec(EC_ADDR_OEM_BYTE9, 0x88).unwrap();
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());

        let res = backend.apply_profile("office").unwrap();
        assert!(res.is_success);
        // Office (0xA0) | FanBoost (0x40) = 0xE0
        assert_eq!(backend.ec.reg(EC_ADDR_FAN_CTRL), 0xE0);
        // Custom bit 7 cleared while bit 3 (ACRecovery) preserved: 0x88 & 0x7F = 0x08
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE9), 0x08);
        // Power LED bits [1:0] set to 0 for office
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE3) & 0x03, 0);

        backend.apply_profile("turbo").unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_FAN_CTRL), 0x50);
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE3) & 0x03, 2);

        backend.apply_profile("balanced").unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_FAN_CTRL), 0x40);
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE3) & 0x03, 1);

        assert_eq!(
            *backend.platform.overlay_calls.lock().unwrap(),
            vec!["office", "turbo", "balanced"]
        );
    }

    #[test]
    fn test_windows_fan_boost_preserves_performance_mode_bits() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        ec.write_ec(EC_ADDR_FAN_CTRL, 0xA0).unwrap(); // Office
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());

        backend.set_fan_boost(true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_FAN_CTRL), 0xE0);

        backend.set_fan_boost(false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_FAN_CTRL), 0xA0);
    }

    #[test]
    fn test_windows_battery_threshold_preserves_touchpad_and_upper_bits() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        // Initially 0x07A6=0x28 (Workstation), 0x07B9=0x00
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());
        assert_eq!(backend.get_battery_threshold(), Some(80));

        // Validation bounds
        assert!(backend.set_charge_threshold(15).is_err());
        assert!(backend.set_charge_threshold(105).is_err());

        // Set 60% while bit6 (touchpad disabled) and bit7 on 0x07B9/0x07D0 are set
        backend.ec.write_ec(EC_ADDR_OEM_BYTE4, 0x48).unwrap();
        backend.ec.write_ec(EC_ADDR_BAT_LIMIT_UP, 0x80).unwrap();
        backend.ec.write_ec(EC_ADDR_BAT_LIMIT_DOWN, 0x80).unwrap();

        backend.set_charge_threshold(60).unwrap();
        // bits[5:4] = 0b10 (0x20), preserving bit6 (0x40) and bit3 (0x08) => 0x68
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE4), 0x68);
        assert_eq!(backend.ec.reg(EC_ADDR_BAT_LIMIT_UP), 0x80 | 60);
        assert_eq!(backend.ec.reg(EC_ADDR_BAT_LIMIT_DOWN), 0x80 | 55);
        assert_eq!(backend.get_battery_threshold(), Some(60));

        // Set 90% -> Balanced (0x10)
        backend.set_charge_threshold(90).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE4) & 0x30, 0x10);
        assert_eq!(backend.ec.reg(EC_ADDR_BAT_LIMIT_UP), 0x80 | 90);
        assert_eq!(backend.get_battery_threshold(), Some(90));

        // Set 100% -> HighCapacity (0x00), 0x07B9 writes 0 preserving bit7
        backend.set_charge_threshold(100).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE4) & 0x30, 0x00);
        assert_eq!(backend.ec.reg(EC_ADDR_BAT_LIMIT_UP), 0x80);
        assert_eq!(backend.get_battery_threshold(), Some(100));
    }

    #[test]
    fn test_windows_keyboard_brightness_ec_mapping() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        // Snapshot has 0x078C = 0x62 (bit1=1 disabled, level bits[7:5]=3) -> must report 0%
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());
        assert_eq!(backend.get_keyboard_brightness_percent().unwrap(), 0);
        assert!(backend.set_keyboard_brightness(101).is_err());

        backend.set_keyboard_brightness(75).unwrap();
        // level 3 (0b011 << 5 = 0x60) | apply bit4 (0x10) | bit1=0 => 0x70
        assert_eq!(backend.ec.reg(EC_ADDR_SINGLE_KBL), 0x70);
        assert_eq!(backend.get_keyboard_brightness_percent().unwrap(), 75);

        backend.set_keyboard_brightness(100).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_SINGLE_KBL), 0x90);
        assert_eq!(backend.get_keyboard_brightness_percent().unwrap(), 100);

        backend.set_keyboard_brightness(0).unwrap();
        // level 0 | apply bit4 (0x10) | disable bit1 (0x02) => 0x12
        assert_eq!(backend.ec.reg(EC_ADDR_SINGLE_KBL), 0x12);
        assert_eq!(backend.get_keyboard_brightness_percent().unwrap(), 0);
    }

    #[test]
    fn test_windows_system_status_info_decodes_gm6iq0c_snapshot() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());

        let info = backend.get_system_status_info("balanced");
        assert_eq!(info.chassis, "JiguangX Series GM6IQ0C");
        assert_eq!(info.active_profile, "turbo");
        assert_eq!(info.acpi_profile.as_deref(), Some("turbo"));
        assert_eq!(info.cpu_pl1_w, Some(140.0));
        assert_eq!(info.cpu_pl2_w, Some(165.0));
        assert_eq!(info.cpu_temp_c, Some(68));
        assert_eq!(info.gpu_power_w, Some(140.0));
        assert_eq!(info.gpu_temp_c, Some(60));
        assert_eq!(info.fan1_rpm, Some(6023));
        assert_eq!(info.fan2_rpm, Some(4773));
        assert_eq!(info.fan_boost, Some(false));
        assert_eq!(info.battery_percent, Some(100));
        assert_eq!(info.battery_threshold, Some(80));
        assert_eq!(info.keyboard_brightness, Some(0));
        assert!(info.ac_online);
    }

    #[test]
    fn test_windows_backend_daemon_ipc_roundtrip() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        let backend = Box::new(WindowsBackend::new(ec, MockWinPlatformOps::default()));
        let mut daemon = MechrevoDaemon::with_backend(backend, "mock://pipe", None);

        let r1: IpcResponse = serde_json::from_str(
            &daemon.handle_ipc_request(r#"{"action":"profile","mode":"turbo"}"#),
        )
        .unwrap();
        assert!(r1.success);

        let r2: IpcResponse = serde_json::from_str(
            &daemon.handle_ipc_request(r#"{"action":"battery","threshold":80}"#),
        )
        .unwrap();
        assert!(r2.success);

        let r3: IpcResponse = serde_json::from_str(
            &daemon.handle_ipc_request(r#"{"action":"fan_boost","enable":true}"#),
        )
        .unwrap();
        assert!(r3.success);

        let r4: IpcResponse = serde_json::from_str(
            &daemon.handle_ipc_request(r#"{"action":"keyboard","brightness":50}"#),
        )
        .unwrap();
        assert!(r4.success);

        let r5: IpcResponse =
            serde_json::from_str(&daemon.handle_ipc_request(r#"{"action":"get_info"}"#)).unwrap();
        assert!(r5.success);
        let info: SystemInfoReport =
            serde_json::from_str(r5.message.as_deref().unwrap()).unwrap();
        assert_eq!(info.active_profile, "turbo");
        assert_eq!(info.fan_boost, Some(true));
        assert_eq!(info.battery_threshold, Some(80));
        assert_eq!(info.keyboard_brightness, Some(50));
    }

    struct MockWinDeviceOps {
        wifi: Mutex<bool>,
        bt: Mutex<bool>,
        cam_pnp_calls: Mutex<Vec<bool>>,
    }

    impl Default for MockWinDeviceOps {
        fn default() -> Self {
            Self {
                wifi: Mutex::new(true),
                bt: Mutex::new(true),
                cam_pnp_calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl WinDeviceOps for MockWinDeviceOps {
        fn get_wifi_enabled(&self) -> Option<bool> {
            Some(*self.wifi.lock().unwrap())
        }

        fn set_wifi_enabled(&self, enable: bool) -> Result<()> {
            *self.wifi.lock().unwrap() = enable;
            Ok(())
        }

        fn get_bluetooth_enabled(&self) -> Option<bool> {
            Some(*self.bt.lock().unwrap())
        }

        fn set_bluetooth_enabled(&self, enable: bool) -> Result<()> {
            *self.bt.lock().unwrap() = enable;
            Ok(())
        }

        fn sync_camera_pnp(&self, enable: bool) -> Result<()> {
            self.cam_pnp_calls.lock().unwrap().push(enable);
            Ok(())
        }
    }

    #[test]
    fn test_windows_ec_fast_switches_and_device_toggles() {
        let ec = MockEcTransport::with_gm6iq0c_snapshot();
        // Seed initial state:
        // 0x0768 = 0x00 (WinLock off), 0x074E = 0x00 (FnLock off), 0x0767 = 0x00 (USB charger off)
        // 0x0726 = 0x00 (AC recovery off), 0x07A6 = 0x28 (Workstation battery + Touchpad ON), 0x0727 = 0x20 (Camera ON)
        ec.write_ec(EC_ADDR_STATUS_BYTE, 0x00).unwrap();
        ec.write_ec(EC_ADDR_BIOS_OEM_BYTE, 0x00).unwrap();
        ec.write_ec(EC_ADDR_TRIGGER_BYTE, 0x00).unwrap();
        ec.write_ec(EC_ADDR_OEM_BYTE9, 0x00).unwrap();
        ec.write_ec(EC_ADDR_ESHUTTER, 0x20).unwrap();

        let backend = WindowsBackend::with_controllers(
            ec,
            MockWinPlatformOps::default(),
            Box::new(UnavailableNvramStore),
            Box::new(MockWinDeviceOps::default()),
        );

        let initial = backend.get_switches();
        assert_eq!(initial.win_lock, Some(false));
        assert_eq!(initial.fn_lock, Some(false));
        assert_eq!(initial.usb_charger, Some(false));
        assert_eq!(initial.ac_recovery, Some(false));
        assert_eq!(initial.touchpad, Some(true));
        assert_eq!(initial.camera, Some(true));
        assert_eq!(initial.wifi, Some(true));
        assert_eq!(initial.bluetooth, Some(true));

        // 1. WinLock pulse trigger
        backend.set_switch(HardwareSwitch::WinLock, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_TRIGGER_BYTE) & 0x01, 0x01);

        // 2. USB Charger (0x0767 bit 4) preserves trigger bit 0
        backend.set_switch(HardwareSwitch::UsbCharger, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_TRIGGER_BYTE), 0x11);
        backend.set_switch(HardwareSwitch::UsbCharger, false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_TRIGGER_BYTE), 0x01);

        // 3. FnLock (0x074E bit 4)
        backend.set_switch(HardwareSwitch::FnLock, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_BIOS_OEM_BYTE), 0x10);
        assert_eq!(backend.get_switches().fn_lock, Some(true));
        backend.set_switch(HardwareSwitch::FnLock, false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_BIOS_OEM_BYTE), 0x00);

        // 4. AC Recovery (0x0726 bit 3) preserves custom bit 7
        backend.ec.write_ec(EC_ADDR_OEM_BYTE9, 0x80).unwrap();
        backend.set_switch(HardwareSwitch::AcRecovery, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE9), 0x88);
        assert_eq!(backend.get_switches().ac_recovery, Some(true));
        backend.set_switch(HardwareSwitch::AcRecovery, false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE9), 0x80);

        // 5. Touchpad (0x07A6 bit 6) preserves battery health bits [5:4]
        backend.set_switch(HardwareSwitch::Touchpad, false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE4), 0x68);
        assert_eq!(backend.get_switches().touchpad, Some(false));
        backend.set_switch(HardwareSwitch::Touchpad, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_OEM_BYTE4), 0x28);

        // 6. Camera E-Shutter (0x0727 bits [4:3] preserving bit 5)
        // Must match read polarity: bit3 == 0 => enabled, bit3 == 1 => disabled.
        backend.set_switch(HardwareSwitch::Camera, false).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_ESHUTTER), 0x38);
        assert_eq!(backend.get_switches().camera, Some(false));
        backend.set_switch(HardwareSwitch::Camera, true).unwrap();
        assert_eq!(backend.ec.reg(EC_ADDR_ESHUTTER), 0x30);
        assert_eq!(backend.get_switches().camera, Some(true));

        // 7. WiFi / Bluetooth mock device toggles
        backend.set_switch(HardwareSwitch::Wifi, false).unwrap();
        backend.set_switch(HardwareSwitch::Bluetooth, false).unwrap();
        let updated = backend.get_switches();
        assert_eq!(updated.wifi, Some(false));
        assert_eq!(updated.bluetooth, Some(false));
    }

    #[test]
    fn test_windows_status_info_caches_smapc_and_trims_ec_reads() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingEc {
            inner: MockEcTransport,
            ec_reads: AtomicUsize,
            smapc_reads: AtomicUsize,
        }

        impl EcTransport for CountingEc {
            fn read_ec(&self, addr: u16) -> Result<u8> {
                self.ec_reads.fetch_add(1, Ordering::Relaxed);
                self.inner.read_ec(addr)
            }

            fn write_ec(&self, addr: u16, value: u8) -> Result<()> {
                self.inner.write_ec(addr, value)
            }

            fn read_smapc_table(&self) -> Result<[u8; 12]> {
                self.smapc_reads.fetch_add(1, Ordering::Relaxed);
                self.inner.read_smapc_table()
            }

            fn read_smapc_power_limits(&self) -> Result<(u8, u8)> {
                self.smapc_reads.fetch_add(1, Ordering::Relaxed);
                let t = self.inner.read_smapc_table()?;
                Ok((t[0], t[1]))
            }
        }

        let ec = CountingEc {
            inner: MockEcTransport::with_gm6iq0c_snapshot(),
            ec_reads: AtomicUsize::new(0),
            smapc_reads: AtomicUsize::new(0),
        };
        let backend = WindowsBackend::new(ec, MockWinPlatformOps::default());

        let first = backend.get_system_status_info("balanced");
        assert_eq!(first.cpu_pl1_w, Some(140.0));
        assert_eq!(first.cpu_pl2_w, Some(165.0));
        assert_eq!(backend.ec.ec_reads.load(Ordering::Relaxed), 9);
        assert_eq!(backend.ec.smapc_reads.load(Ordering::Relaxed), 1);

        // Steady-state second poll must hit SMAPCTable cache (0 extra SMAPCTable reads).
        let _ = backend.get_system_status_info("turbo");
        assert_eq!(backend.ec.ec_reads.load(Ordering::Relaxed), 18);
        assert_eq!(backend.ec.smapc_reads.load(Ordering::Relaxed), 1);

        // Profile change invalidates cache so next poll re-reads SMAPCTable once.
        backend.apply_profile("office").unwrap();
        let _ = backend.get_system_status_info("office");
        assert_eq!(backend.ec.smapc_reads.load(Ordering::Relaxed), 2);
    }
}
