//! Linux sysfs/hwmon/powercap hardware backend wrapping existing drivers.

use std::fmt::Write as _;

use crate::core::battery::{BatteryDriver, POWER_SUPPLY_BASE};
use crate::core::cpu::IntelRaplDriver;
use crate::core::gpu::NvidiaSmiDriver;
use crate::core::keyboard::KeyboardDriver;
use crate::core::platform::{AcpiPlatformDriver, FanDriver, ProfileApplyResult, ProfileManager};
use crate::daemon::{SystemInfoReport, AC_ONLINE_NODE};
use crate::error::Result;
use crate::hal::SysfsContext;

use super::HardwareBackend;

pub struct LinuxSysfsBackend {
    ctx: SysfsContext,
    profile_mgr: ProfileManager,
    battery_drv: BatteryDriver,
    keyboard_drv: KeyboardDriver,
    fan_drv: FanDriver,
}

impl LinuxSysfsBackend {
    pub fn new(ctx: SysfsContext) -> Self {
        let cpu = IntelRaplDriver::new(ctx.clone());
        let gpu = NvidiaSmiDriver::default().with_ctx(ctx.clone());
        let platform = AcpiPlatformDriver::new(ctx.clone());
        let fan = FanDriver::new(ctx.clone());
        let profile_mgr = ProfileManager::new(cpu, gpu, platform, fan.clone());
        let battery_drv = BatteryDriver::new(ctx.clone());
        let keyboard_drv = KeyboardDriver::new(ctx.clone());

        Self {
            ctx,
            profile_mgr,
            battery_drv,
            keyboard_drv,
            fan_drv: fan,
        }
    }
}

impl HardwareBackend for LinuxSysfsBackend {
    fn apply_profile(&self, mode: &str) -> Result<ProfileApplyResult> {
        self.profile_mgr.apply_profile(mode)
    }

    fn set_charge_threshold(&self, threshold: u32) -> Result<()> {
        self.battery_drv.set_charge_threshold(threshold)
    }

    fn get_battery_threshold(&self) -> Option<u32> {
        self.battery_drv
            .get_battery_status()
            .map(|s| s.charge_threshold)
            .ok()
    }

    fn set_keyboard_brightness(&self, brightness_percent: u32) -> Result<()> {
        self.keyboard_drv.set_brightness_percent(brightness_percent)
    }

    fn set_fan_boost(&self, enable: bool) -> Result<()> {
        self.fan_drv.set_fan_boost(enable)
    }

    fn is_ac_online(&self) -> bool {
        let base = self.ctx.resolve(POWER_SUPPLY_BASE);
        let mut found_external_supply = false;

        if base.exists() {
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    let file_name = entry.file_name();
                    let name_str = file_name.to_string_lossy();
                    let dev_path = format!("{}/{}", POWER_SUPPLY_BASE, name_str);
                    let type_node = format!("{}/type", dev_path);
                    let online_node = format!("{}/online", dev_path);

                    if let Ok(type_val) = self.ctx.read_text(&type_node) {
                        let clean_type = type_val.trim().to_uppercase();
                        // Any non-Battery power_supply (Mains, USB, USB_TYPE_C, USB_PD, UPS, Wireless) is external power.
                        if !clean_type.contains("BATTERY") {
                            found_external_supply = true;
                            if let Ok(online_val) = self.ctx.read_text(&online_node) {
                                if online_val.trim() == "1" {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }

        if found_external_supply {
            return false;
        }

        for node in &[
            AC_ONLINE_NODE,
            "/sys/class/power_supply/AC0/online",
            "/sys/class/power_supply/ADP1/online",
        ] {
            if self.ctx.exists(node) {
                if let Ok(val) = self.ctx.read_text(node) {
                    return val.trim() == "1";
                }
            }
        }

        if let Ok(status) = self.battery_drv.get_battery_status() {
            let lower = status.status.to_lowercase();
            if lower.contains("charging") || lower.contains("full") {
                return true;
            }
            if lower.contains("discharging") {
                return false;
            }
            if lower.contains("not charging")
                && status.capacity_percent + 2 >= status.charge_threshold
            {
                return true;
            }
        }

        true
    }

    fn get_system_status_summary(&self, active_profile: &str) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "==================================================");
        let _ = writeln!(out, "      MECHREVO Control Center - System Status");
        let _ = writeln!(out, "==================================================");

        // 0. Hardware Chassis
        let platform_drv = AcpiPlatformDriver::new(self.ctx.clone());
        if let Some(chassis) = platform_drv.get_dmi_product_name() {
            let _ = writeln!(out, "[*] Hardware Chassis: {}", chassis);
        }

        // 1. CPU
        let cpu_drv = IntelRaplDriver::new(self.ctx.clone());
        let hwmon = self.fan_drv.get_hwmon_snapshot();
        match cpu_drv.get_power_limits() {
            Ok(limits) => {
                let temp_str = hwmon
                    .cpu_temp_c
                    .map(|t| format!(" | Temp: {}°C", t))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "[*] Intel RAPL (CPU): PL1 = {:.0}W | PL2 = {:.0}W{}",
                    limits.pl1_w, limits.pl2_w, temp_str
                );
            }
            Err(e) => {
                let temp_str = hwmon
                    .cpu_temp_c
                    .map(|t| format!(" (Temp: {}°C)", t))
                    .unwrap_or_default();
                let _ = writeln!(out, "[-] Intel RAPL (CPU): Unavailable ({}){}", e, temp_str);
            }
        }
        let epp_nodes = cpu_drv.find_epp_nodes();
        if let Some(first_epp) = epp_nodes.first() {
            if let Ok(curr_epp) = self.ctx.read_text(first_epp) {
                let _ = writeln!(out, "    Energy Perf Preference (EPP): {}", curr_epp);
            }
        }

        // 2. GPU
        let gpu_drv = NvidiaSmiDriver::default().with_ctx(self.ctx.clone());
        if gpu_drv.is_available() {
            match gpu_drv.get_gpu_info() {
                Ok(info) if info.is_suspended => {
                    let _ = writeln!(out, "[*] NVIDIA dGPU: {}", info.name);
                    let db_str = match info.dynamic_boost_active {
                        Some(true) => " | Dynamic Boost: [nvidia-powerd active]",
                        Some(false) => " | Dynamic Boost: [nvidia-powerd inactive]",
                        None => "",
                    };
                    let _ = writeln!(
                        out,
                        "    Power State: Suspended (PCIe RTD3 D3cold - Zero Wakeup){}",
                        db_str
                    );
                }
                Ok(info) => {
                    let _ = writeln!(out, "[*] NVIDIA dGPU: {}", info.name);
                    let tgp_str = match info.dynamic_boost_active {
                        Some(true) => format!(
                            "    TGP Limit: {:.0}W (115W Base + 25W Dynamic Boost [nvidia-powerd active])",
                            info.current_power_limit_w
                        ),
                        Some(false) => format!(
                            "    TGP Limit: {:.0}W (Base TGP; 25W Dynamic Boost inactive, run 'systemctl start nvidia-powerd')",
                            info.current_power_limit_w
                        ),
                        None => format!(
                            "    TGP Limit: {:.0}W (Max: {:.0}W)",
                            info.current_power_limit_w, info.max_power_limit_w
                        ),
                    };
                    let _ = writeln!(out, "{}", tgp_str);
                    let _ = writeln!(out, "    Temperature: {}°C", info.temperature_c);
                }
                Err(e) => {
                    let _ = writeln!(out, "[-] NVIDIA dGPU: Query error ({})", e);
                }
            }
        } else {
            let _ = writeln!(out, "[-] NVIDIA dGPU: Not available or driver not loaded");
        }

        // 3. ACPI Platform Profile
        match platform_drv.get_current_profile() {
            Ok(profile) => {
                let _ = writeln!(out, "[*] ACPI Platform Profile: {}", profile);
            }
            Err(_) => {
                let _ = writeln!(
                    out,
                    "[-] ACPI Platform Profile: Not available in kernel (Active software profile: '{}', managed via native Intel RAPL & EPP; Note: EC fan curve not synchronized, consider fan-boost or tuxedo-drivers-dkms under heavy load)",
                    active_profile
                );
            }
        }

        // 4. Battery
        match self.battery_drv.get_battery_status() {
            Ok(status) => {
                let _ = writeln!(
                    out,
                    "[*] Battery: {}% ({}) | Threshold Limit: {}%",
                    status.capacity_percent, status.status, status.charge_threshold
                );
            }
            Err(e) => {
                let _ = writeln!(out, "[-] Battery: Unavailable ({})", e);
            }
        }

        // 5. Keyboard
        match self.keyboard_drv.get_brightness_percent() {
            Ok(brightness) => {
                let _ = writeln!(out, "[*] Keyboard Backlight: {}%", brightness);
            }
            Err(e) => {
                let _ = writeln!(out, "[-] Keyboard Backlight: Unavailable ({})", e);
            }
        }

        // 6. Cooling & Fans
        let boost_str = match self.fan_drv.get_fan_boost() {
            Some(true) => "Boost: ON",
            Some(false) => "Boost: OFF",
            None => "Boost: N/A",
        };
        let fan_rpm_str = match (hwmon.fan1_rpm, hwmon.fan2_rpm) {
            (Some(f1), Some(f2)) => format!("Fan 1: {} RPM | Fan 2: {} RPM", f1, f2),
            (Some(f1), None) => format!("Fan 1: {} RPM", f1),
            (None, Some(f2)) => format!("Fan 2: {} RPM", f2),
            (None, None) => "Managed by EC firmware".to_string(),
        };
        let _ = writeln!(out, "[*] Cooling (Fans): {} ({})", fan_rpm_str, boost_str);

        let _ = write!(out, "==================================================");
        out
    }

    fn get_system_status_info(&self, active_profile: &str) -> SystemInfoReport {
        let platform_drv = AcpiPlatformDriver::new(self.ctx.clone());
        let chassis = platform_drv
            .get_dmi_product_name()
            .unwrap_or_else(|| "Unknown Chassis".to_string());
        let acpi_profile = platform_drv.get_current_profile().ok();

        let cpu_drv = IntelRaplDriver::new(self.ctx.clone());
        let hwmon = self.fan_drv.get_hwmon_snapshot();
        let (cpu_pl1_w, cpu_pl2_w) = match cpu_drv.get_power_limits() {
            Ok(limits) => (Some(limits.pl1_w), Some(limits.pl2_w)),
            Err(_) => (None, None),
        };
        let cpu_temp_c = hwmon.cpu_temp_c;
        let cpu_epp = cpu_drv
            .find_epp_nodes()
            .first()
            .and_then(|node| self.ctx.read_text(node).ok());

        let gpu_drv = NvidiaSmiDriver::default().with_ctx(self.ctx.clone());
        let (gpu_name, gpu_power_w, gpu_temp_c, gpu_d3cold, gpu_dynamic_boost) =
            if gpu_drv.is_available() {
                match gpu_drv.get_gpu_info() {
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
                }
            } else {
                (None, None, None, false, None)
            };

        let (battery_percent, battery_status, battery_threshold) =
            match self.battery_drv.get_battery_status() {
                Ok(bat) => (
                    Some(bat.capacity_percent),
                    Some(bat.status),
                    Some(bat.charge_threshold),
                ),
                Err(_) => (None, None, None),
            };

        let keyboard_brightness = self.keyboard_drv.get_brightness_percent().ok();
        let fan_boost = self.fan_drv.get_fan_boost();

        SystemInfoReport {
            chassis,
            active_profile: active_profile.to_string(),
            acpi_profile,
            cpu_pl1_w,
            cpu_pl2_w,
            cpu_temp_c,
            cpu_epp,
            gpu_name,
            gpu_power_w,
            gpu_temp_c,
            gpu_d3cold,
            gpu_dynamic_boost,
            battery_percent,
            battery_status,
            battery_threshold,
            keyboard_brightness,
            fan_boost,
            fan1_rpm: hwmon.fan1_rpm,
            fan2_rpm: hwmon.fan2_rpm,
            ac_online: self.is_ac_online(),
        }
    }

    fn battery_threshold_set_note(&self) -> Option<&'static str> {
        Some(" (Note: If battery continues charging past limit, toggle conservation mode once in BIOS/Windows to initialize EC register 0x087F)")
    }
}
