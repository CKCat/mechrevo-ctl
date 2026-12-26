//! Linux sysfs/hwmon/powercap/efivarfs/rfkill hardware backend wrapping existing drivers.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use crate::backend::windows::sysinfo::parse_nvidia_clocks;
use crate::backend::windows::uefi::{NvramStore, UefiMuxController};
use crate::core::battery::{BatteryDriver, POWER_SUPPLY_BASE};
use crate::core::cpu::IntelRaplDriver;
use crate::core::gpu::NvidiaSmiDriver;
use crate::core::keyboard::KeyboardDriver;
use crate::core::platform::{AcpiPlatformDriver, FanDriver, ProfileApplyResult, ProfileManager};
use crate::daemon::{SystemInfoReport, AC_ONLINE_NODE};
use crate::error::{MechrevoError, Result};
use crate::hal::SysfsContext;

use super::{
    CpuHardwareInfo, HardwareBackend, HardwareSwitch, HardwareSwitchesState, MuxMode,
    StorageDiskInfo, SystemHardwareInfo,
};

pub const LINUX_UNIWILL_EFIVAR_PATH: &str =
    "/sys/firmware/efi/efivars/UniWillVariable-9f33f85c-13ca-4fd1-9c4a-96217722c593";
pub const LINUX_NVRAM_BACKUP_PATH: &str = "/var/lib/mechrevo/nvram_backup.bin";

pub const TUXEDO_FN_LOCK_PATH: &str = "/sys/devices/platform/tuxedo_keyboard/fn_lock";
pub const TUXEDO_AC_AUTO_BOOT_PATH: &str =
    "/sys/devices/platform/tuxedo_keyboard/ac_auto_boot/ac_auto_boot";
pub const TUXEDO_USB_POWERSHARE_PATH: &str =
    "/sys/devices/platform/tuxedo_keyboard/usb_powershare/usb_powershare";
pub const RFKILL_BASE_PATH: &str = "/sys/class/rfkill";

/// Linux `efivarfs`-backed store for UEFI `UniWillVariable`.
///
/// `efivarfs` prepends a 4-byte UEFI attribute header to the variable payload and
/// typically sets `FS_IMMUTABLE_FL` on the sysfs inode. Live writes clear the immutable
/// flag via `ioctl`, write `[attrs, payload]` in a single syscall, and restore the flag.
pub struct LinuxEfivarfsStore {
    ctx: SysfsContext,
    var_path: String,
}

impl LinuxEfivarfsStore {
    pub fn new(ctx: SysfsContext) -> Self {
        Self {
            ctx,
            var_path: LINUX_UNIWILL_EFIVAR_PATH.to_string(),
        }
    }

    #[cfg(test)]
    pub fn with_path(ctx: SysfsContext, var_path: impl Into<String>) -> Self {
        Self {
            ctx,
            var_path: var_path.into(),
        }
    }

    fn read_raw_bytes(&self) -> Result<Vec<u8>> {
        let target = self.ctx.resolve(&self.var_path);
        match std::fs::read(&target) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(MechrevoError::PermissionDenied)
            }
            Err(e) => Err(MechrevoError::HardwareInterface(format!(
                "Failed to read efivarfs {}: {e}",
                self.var_path
            ))),
        }
    }
}

impl NvramStore for LinuxEfivarfsStore {
    fn read_variable(&self) -> Result<Vec<u8>> {
        let raw = self.read_raw_bytes()?;
        if raw.len() < 4 {
            return Err(MechrevoError::HardwareInterface(format!(
                "efivarfs {} too short: {} bytes (missing 4-byte UEFI attribute header)",
                self.var_path,
                raw.len()
            )));
        }
        Ok(raw[4..].to_vec())
    }

    fn write_variable(&self, data: &[u8]) -> Result<()> {
        let attrs: [u8; 4] = self
            .read_raw_bytes()
            .ok()
            .and_then(|raw| raw.get(..4).and_then(|s| s.try_into().ok()))
            .unwrap_or([0x07, 0x00, 0x00, 0x00]);

        let mut full_buf = Vec::with_capacity(4 + data.len());
        full_buf.extend_from_slice(&attrs);
        full_buf.extend_from_slice(data);

        let target = self.ctx.resolve(&self.var_path);
        if self.ctx.root_path().is_some() {
            return std::fs::write(&target, &full_buf).map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    MechrevoError::PermissionDenied
                } else {
                    MechrevoError::HardwareInterface(format!(
                        "Failed to write mock efivarfs {}: {e}",
                        self.var_path
                    ))
                }
            });
        }

        #[cfg(target_os = "linux")]
        {
            write_live_efivarfs(&target, &full_buf, &self.var_path)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = target;
            Err(MechrevoError::HardwareInterface(
                "Live efivarfs write is only supported on Linux".to_string(),
            ))
        }
    }

    fn is_amd_platform(&self) -> bool {
        self.ctx
            .read_text("/proc/cpuinfo")
            .map(|s| s.contains("AuthenticAMD"))
            .unwrap_or(false)
    }
}

#[cfg(target_os = "linux")]
fn write_live_efivarfs(target: &std::path::Path, full_buf: &[u8], display_path: &str) -> Result<()> {
    use std::fs::OpenOptions;
    use std::io::Write as _;
    use std::os::unix::io::AsRawFd;

    const FS_IOC_GETFLAGS: u64 = 0x8008_6601;
    const FS_IOC_SETFLAGS: u64 = 0x4008_6602;
    const FS_IMMUTABLE_FL: libc::c_long = 0x0000_0010;

    let read_file = std::fs::File::open(target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            MechrevoError::PermissionDenied
        } else {
            MechrevoError::HardwareInterface(format!(
                "Failed to open efivarfs {display_path} for flags: {e}"
            ))
        }
    })?;

    let mut orig_flags: libc::c_long = 0;
    // SAFETY: `read_file` is a valid open fd and `orig_flags` matches kernel `long` expectation for FS_IOC_GETFLAGS.
    let get_rc = unsafe { libc::ioctl(read_file.as_raw_fd(), FS_IOC_GETFLAGS as _, &raw mut orig_flags) };
    let had_immutable = get_rc == 0 && (orig_flags & FS_IMMUTABLE_FL) != 0;

    if had_immutable {
        let unlocked = orig_flags & !FS_IMMUTABLE_FL;
        // SAFETY: Clearing `FS_IMMUTABLE_FL` on efivarfs variable inode before single-syscall write.
        let set_rc = unsafe { libc::ioctl(read_file.as_raw_fd(), FS_IOC_SETFLAGS as _, &raw const unlocked) };
        if set_rc != 0 {
            let err = std::io::Error::last_os_error();
            return Err(if err.kind() == std::io::ErrorKind::PermissionDenied {
                MechrevoError::PermissionDenied
            } else {
                MechrevoError::HardwareInterface(format!(
                    "Failed to clear immutable flag on {display_path}: {err}"
                ))
            });
        }
    }

    let write_res = (|| -> Result<()> {
        let mut wf = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(target)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    MechrevoError::PermissionDenied
                } else {
                    MechrevoError::HardwareInterface(format!(
                        "Failed to open efivarfs {display_path} for writing: {e}"
                    ))
                }
            })?;
        // Single `write` call required by efivarfs semantics.
        wf.write_all(full_buf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                MechrevoError::PermissionDenied
            } else {
                MechrevoError::HardwareInterface(format!(
                    "Failed to write efivarfs {display_path}: {e}"
                ))
            }
        })?;
        Ok(())
    })();

    if had_immutable {
        // SAFETY: Always restore the original inode flags (including `FS_IMMUTABLE_FL`).
        let _ = unsafe { libc::ioctl(read_file.as_raw_fd(), FS_IOC_SETFLAGS as _, &raw const orig_flags) };
    }

    write_res
}

pub struct LinuxSysfsBackend {
    ctx: SysfsContext,
    profile_mgr: ProfileManager,
    battery_drv: BatteryDriver,
    keyboard_drv: KeyboardDriver,
    fan_drv: FanDriver,
    mux_ctrl: UefiMuxController<LinuxEfivarfsStore>,
    cached_chassis: OnceLock<Option<String>>,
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
        let backup_path = ctx.resolve(LINUX_NVRAM_BACKUP_PATH);
        let mux_ctrl = UefiMuxController::new(LinuxEfivarfsStore::new(ctx.clone()), backup_path);

        Self {
            ctx,
            profile_mgr,
            battery_drv,
            keyboard_drv,
            fan_drv: fan,
            mux_ctrl,
            cached_chassis: OnceLock::new(),
        }
    }

    fn chassis_name(&self) -> Option<&str> {
        self.cached_chassis
            .get_or_init(|| self.profile_mgr.platform().get_dmi_product_name())
            .as_deref()
    }

    fn read_bool_node(&self, path: &str) -> Option<bool> {
        let val = self.ctx.read_text(path).ok()?;
        match val.trim() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        }
    }

    fn write_bool_node(&self, path: &str, enable: bool) -> Result<()> {
        if !self.ctx.exists(path) {
            return Err(MechrevoError::HardwareInterface(format!(
                "Sysfs switch node not found: {path} (install/load tuxedo-drivers to enable)"
            )));
        }
        self.ctx.write_text(path, if enable { "1\n" } else { "0\n" })
    }

    fn find_rfkill_entries(&self, target_type: &str) -> Vec<String> {
        let mut entries_out = Vec::new();
        let base = self.ctx.resolve(RFKILL_BASE_PATH);
        let Ok(entries) = std::fs::read_dir(&base) else {
            return entries_out;
        };
        let mut sorted: Vec<_> = entries.flatten().collect();
        sorted.sort_by_key(|e| e.file_name());
        for entry in sorted {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !name_str.starts_with("rfkill") {
                continue;
            }
            let dev_path = format!("{RFKILL_BASE_PATH}/{name_str}");
            let type_node = format!("{dev_path}/type");
            if let Ok(t) = self.ctx.read_text(&type_node) {
                if t.trim().eq_ignore_ascii_case(target_type) {
                    entries_out.push(dev_path);
                }
            }
        }
        entries_out
    }

    fn get_rfkill_enabled(&self, target_type: &str) -> Option<bool> {
        let devs = self.find_rfkill_entries(target_type);
        if devs.is_empty() {
            return None;
        }
        let mut any_enabled = false;
        for dev in devs {
            let soft = self.ctx.read_text(&format!("{dev}/soft")).ok();
            let hard = self.ctx.read_text(&format!("{dev}/hard")).ok();
            if soft.as_deref().map(str::trim) == Some("0")
                && hard.as_deref().map(str::trim) == Some("0")
            {
                any_enabled = true;
            }
        }
        Some(any_enabled)
    }

    fn set_rfkill_enabled(&self, target_type: &str, enable: bool) -> Result<()> {
        let devs = self.find_rfkill_entries(target_type);
        if devs.is_empty() {
            return Err(MechrevoError::HardwareInterface(format!(
                "No rfkill device found for type '{target_type}'"
            )));
        }
        if enable {
            for dev in &devs {
                if self
                    .ctx
                    .read_text(&format!("{dev}/hard"))
                    .ok()
                    .as_deref()
                    .map(str::trim)
                    == Some("1")
                {
                    return Err(MechrevoError::HardwareInterface(format!(
                        "Cannot enable {target_type}: device is hardware-blocked (rfkill hard block)"
                    )));
                }
            }
        }
        let target_val = if enable { "0\n" } else { "1\n" };
        let mut updated = 0usize;
        let mut last_err = None;
        for dev in &devs {
            match self.ctx.write_text(&format!("{dev}/soft"), target_val) {
                Ok(()) => updated += 1,
                Err(e) => last_err = Some(e),
            }
        }
        if updated > 0 {
            Ok(())
        } else if let Some(err) = last_err {
            Err(err)
        } else {
            Err(MechrevoError::HardwareInterface(format!(
                "Failed to update rfkill '{target_type}'"
            )))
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

    fn normalize_charge_threshold(&self, threshold: u32) -> u32 {
        self.battery_drv.effective_threshold(threshold)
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
                    let scope_node = format!("{}/scope", dev_path);
                    if let Ok(scope_val) = self.ctx.read_text(&scope_node) {
                        if scope_val.trim().eq_ignore_ascii_case("device") {
                            continue;
                        }
                    }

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
            let lower = status.status.trim().to_lowercase();
            // Check "discharging" and "not charging" before "charging" because both contain "charging".
            if lower.contains("discharging") {
                return false;
            }
            if lower.contains("not charging") {
                return status.capacity_percent + 2 >= status.charge_threshold;
            }
            if lower == "charging" || lower == "full" {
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
        let platform_drv = self.profile_mgr.platform();
        if let Some(chassis) = self.chassis_name() {
            let _ = writeln!(out, "[*] Hardware Chassis: {}", chassis);
        }

        // 1. CPU
        let cpu_drv = self.profile_mgr.cpu();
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
        if let Some(curr_epp) = cpu_drv.read_first_epp() {
            let _ = writeln!(out, "    Energy Perf Preference (EPP): {}", curr_epp);
        }

        // 2. GPU (call get_gpu_info directly so D3cold short-circuits without spawning `nvidia-smi -L`)
        let gpu_drv = self.profile_mgr.gpu();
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
            Err(_) => {
                let _ = writeln!(out, "[-] NVIDIA dGPU: Not available or driver not loaded");
            }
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
        let platform_drv = self.profile_mgr.platform();
        let chassis = self
            .chassis_name()
            .unwrap_or("Unknown Chassis")
            .to_string();
        let acpi_profile = platform_drv.get_current_profile().ok();

        let cpu_drv = self.profile_mgr.cpu();
        let hwmon = self.fan_drv.get_hwmon_snapshot();
        let (cpu_pl1_w, cpu_pl2_w) = match cpu_drv.get_power_limits() {
            Ok(limits) => (Some(limits.pl1_w), Some(limits.pl2_w)),
            Err(_) => (None, None),
        };
        let cpu_temp_c = hwmon.cpu_temp_c;
        let cpu_epp = cpu_drv.read_first_epp();

        let gpu_drv = self.profile_mgr.gpu();
        let (gpu_name, gpu_power_w, gpu_temp_c, gpu_d3cold, gpu_dynamic_boost) =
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

    fn get_mux_mode(&self) -> Result<MuxMode> {
        self.mux_ctrl.get_mux_mode()
    }

    fn set_mux_mode(&self, mode: MuxMode) -> Result<()> {
        self.mux_ctrl.set_mux_mode(mode)
    }

    fn get_switches(&self) -> HardwareSwitchesState {
        HardwareSwitchesState {
            win_lock: None,
            fn_lock: self.read_bool_node(TUXEDO_FN_LOCK_PATH),
            num_lock: crate::backend::windows::devices::get_num_lock_state(),
            usb_charger: self.read_bool_node(TUXEDO_USB_POWERSHARE_PATH),
            ac_recovery: self.read_bool_node(TUXEDO_AC_AUTO_BOOT_PATH),
            touchpad: None,
            camera: None,
            wifi: self.get_rfkill_enabled("wlan"),
            bluetooth: self.get_rfkill_enabled("bluetooth"),
        }
    }

    fn set_switch(&self, switch: HardwareSwitch, enable: bool) -> Result<()> {
        match switch {
            HardwareSwitch::FnLock => self.write_bool_node(TUXEDO_FN_LOCK_PATH, enable),
            HardwareSwitch::AcRecovery => self.write_bool_node(TUXEDO_AC_AUTO_BOOT_PATH, enable),
            HardwareSwitch::UsbCharger => self.write_bool_node(TUXEDO_USB_POWERSHARE_PATH, enable),
            HardwareSwitch::Wifi => self.set_rfkill_enabled("wlan", enable),
            HardwareSwitch::Bluetooth => self.set_rfkill_enabled("bluetooth", enable),
            HardwareSwitch::NumLock => crate::backend::windows::devices::set_num_lock_state(enable),
            HardwareSwitch::WinLock | HardwareSwitch::Touchpad | HardwareSwitch::Camera => {
                Err(MechrevoError::HardwareInterface(format!(
                    "Switch '{}' is not currently exposed by Linux kernel drivers on this chassis",
                    switch
                )))
            }
        }
    }

    fn get_detailed_sysinfo(&self) -> Result<SystemHardwareInfo> {
        collect_linux_system_hardware_info(&self.ctx)
    }
}

/// Parses `/proc/cpuinfo` into CPU model name, physical core count, logical processor count, and fallback MHz.
pub(crate) fn parse_proc_cpuinfo(content: &str) -> (String, u32, u32, Option<u32>) {
    let mut model_name: Option<String> = None;
    let mut cpu_cores_fallback: Option<u32> = None;
    let mut fallback_mhz: Option<u32> = None;
    let mut logical_count = 0u32;
    let mut physical_id: Option<String> = None;
    let mut core_id: Option<String> = None;
    let mut seen_cores = BTreeSet::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let (Some(p), Some(c)) = (physical_id.take(), core_id.take()) {
                seen_cores.insert((p, c));
            }
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "processor" => logical_count = logical_count.saturating_add(1),
            "model name" if model_name.is_none() && !val.is_empty() => {
                model_name = Some(val.to_string());
            }
            "cpu cores" if cpu_cores_fallback.is_none() => {
                cpu_cores_fallback = val.parse::<u32>().ok();
            }
            "cpu MHz" if fallback_mhz.is_none() => {
                fallback_mhz = val.parse::<f64>().ok().map(|v| v.round() as u32);
            }
            "physical id" => physical_id = Some(val.to_string()),
            "core id" => core_id = Some(val.to_string()),
            _ => {}
        }
    }
    if let (Some(p), Some(c)) = (physical_id, core_id) {
        seen_cores.insert((p, c));
    }

    let physical_cores = if !seen_cores.is_empty() {
        seen_cores.len() as u32
    } else {
        cpu_cores_fallback.unwrap_or(logical_count)
    };

    (
        model_name.unwrap_or_else(|| "Unknown CPU".to_string()),
        physical_cores,
        logical_count,
        fallback_mhz,
    )
}

/// Parses `/proc/meminfo` returning `(total_bytes, used_bytes, load_percent)`.
pub(crate) fn parse_proc_meminfo(content: &str) -> (u64, u64, u32) {
    let mut total_kb = 0u64;
    let mut available_kb: Option<u64> = None;
    let mut free_kb = 0u64;
    let mut buffers_kb = 0u64;
    let mut cached_kb = 0u64;

    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let val_kb = rest
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        match key.trim() {
            "MemTotal" => total_kb = val_kb,
            "MemAvailable" => available_kb = Some(val_kb),
            "MemFree" => free_kb = val_kb,
            "Buffers" => buffers_kb = val_kb,
            "Cached" => cached_kb = val_kb,
            _ => {}
        }
    }

    let avail_kb = available_kb
        .unwrap_or_else(|| free_kb.saturating_add(buffers_kb).saturating_add(cached_kb))
        .min(total_kb);
    let used_kb = total_kb.saturating_sub(avail_kb);
    let total_bytes = total_kb.saturating_mul(1024);
    let used_bytes = used_kb.saturating_mul(1024);
    let load_percent = if total_kb > 0 {
        ((used_kb as f64 / total_kb as f64) * 100.0).round() as u32
    } else {
        0
    };
    (total_bytes, used_bytes, load_percent)
}

/// Parses `lspci -mm` output and extracts GPU vendor + device descriptions.
pub(crate) fn parse_lspci_mm_gpus(stdout: &str) -> Vec<String> {
    let mut gpus = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let mut fields = Vec::new();
        let mut chars = trimmed.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut val = String::new();
                while let Some(ch) = chars.next() {
                    if ch == '"' {
                        break;
                    }
                    if ch == '\\' {
                        if let Some(escaped) = chars.next() {
                            val.push(escaped);
                        }
                    } else {
                        val.push(ch);
                    }
                }
                fields.push(val);
            }
        }
        // `lspci -mm` format: slot "class" "vendor" "device" ...
        if fields.len() >= 3 {
            let class_name = fields[0].as_str();
            if class_name.contains("VGA compatible controller")
                || class_name.contains("3D controller")
                || class_name.contains("Display controller")
            {
                let desc = format!("{} {}", fields[1].trim(), fields[2].trim())
                    .trim()
                    .to_string();
                if !desc.is_empty() {
                    gpus.push(desc);
                }
            }
        }
    }
    gpus
}

/// Derives the Linux NVMe controller device path (`/dev/nvme0`) from a block name (`nvme0n1`).
pub(crate) fn nvme_controller_path(block_name: &str) -> Option<PathBuf> {
    if !block_name.starts_with("nvme") {
        return None;
    }
    let rest = &block_name[4..];
    let ctrl_idx_end = rest.find('n')?;
    let ctrl_idx = &rest[..ctrl_idx_end];
    if ctrl_idx.is_empty() || !ctrl_idx.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(PathBuf::from(format!("/dev/nvme{ctrl_idx}")))
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct NvmeAdminCmd {
    opcode: u8,
    flags: u8,
    rsvd1: u16,
    nsid: u32,
    cdw2: u32,
    cdw3: u32,
    metadata: u64,
    addr: u64,
    metadata_len: u32,
    data_len: u32,
    cdw10: u32,
    cdw11: u32,
    cdw12: u32,
    cdw13: u32,
    cdw14: u32,
    cdw15: u32,
    timeout_ms: u32,
    result: u32,
}

#[cfg(target_os = "linux")]
fn read_nvme_smart_linux(ctrl_path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::io::AsRawFd;

    const NVME_IOCTL_ADMIN_CMD: u64 = 0xC048_4E41;
    const NVME_ADMIN_GET_LOG_PAGE: u8 = 0x02;
    const NVME_NSID_ALL: u32 = 0xFFFF_FFFF;
    const NVME_LOG_HEALTH_INFO: u32 = 0x02;
    const SMART_BYTES: usize = 512;
    const NUMD: u32 = (SMART_BYTES as u32 / 4) - 1; // 0x7F

    let file = std::fs::File::open(ctrl_path).ok()?;
    let mut buf = [0u8; SMART_BYTES];
    let mut cmd = NvmeAdminCmd {
        opcode: NVME_ADMIN_GET_LOG_PAGE,
        nsid: NVME_NSID_ALL,
        addr: buf.as_mut_ptr() as u64,
        data_len: SMART_BYTES as u32,
        cdw10: NVME_LOG_HEALTH_INFO | (NUMD << 16),
        timeout_ms: 2000,
        ..Default::default()
    };

    // SAFETY: `file` is an open NVMe character device fd; `cmd` is 72 bytes matching Linux `struct nvme_admin_cmd`,
    // and `buf` provides `data_len` writable bytes valid for the synchronous ioctl duration.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), NVME_IOCTL_ADMIN_CMD as _, &raw mut cmd) };
    if rc != 0 {
        return None;
    }
    crate::backend::windows::sysinfo::parse_nvme_smart_log(&buf)
}

#[cfg(not(target_os = "linux"))]
fn read_nvme_smart_linux(_ctrl_path: &std::path::Path) -> Option<(u64, u64)> {
    None
}

/// Collects detailed CPU, GPU, RAM, and disk/NVMe SMART hardware inventory on Linux.
pub fn collect_linux_system_hardware_info(ctx: &SysfsContext) -> Result<SystemHardwareInfo> {
    let is_live = ctx.root_path().is_none();

    // 1. CPU
    let cpuinfo_raw = ctx.read_text("/proc/cpuinfo").unwrap_or_default();
    let (cpu_name, physical_cores, logical_processors, fallback_mhz) =
        parse_proc_cpuinfo(&cpuinfo_raw);
    let base_mhz = ctx
        .read_text("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .map(|khz| khz / 1000)
        .or_else(|| {
            ctx.read_text("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .map(|khz| khz / 1000)
        })
        .or(fallback_mhz);

    // 2. GPUs (never wake a D3cold discrete GPU!)
    let mut gpus = if is_live {
        Command::new("lspci")
            .arg("-mm")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| parse_lspci_mm_gpus(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let gpu_drv = NvidiaSmiDriver::default().with_ctx(ctx.clone());
    let (gpu_core_clock_mhz, gpu_mem_clock_mhz) = if is_live && !gpu_drv.is_runtime_suspended() {
        if gpus.is_empty() {
            if let Ok(info) = gpu_drv.get_gpu_info() {
                gpus.push(info.name);
            }
        }
        Command::new("nvidia-smi")
            .args([
                "--query-gpu=clocks.gr,clocks.mem",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| parse_nvidia_clocks(&String::from_utf8_lossy(&out.stdout)))
            .map(|(core, mem)| (Some(core), Some(mem)))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };

    // 3. RAM
    let meminfo_raw = ctx.read_text("/proc/meminfo").unwrap_or_default();
    let (ram_total_bytes, ram_used_bytes, ram_load_percent) = parse_proc_meminfo(&meminfo_raw);

    // 4. Storage disks & NVMe SMART
    let mut disks = Vec::new();
    let block_base = ctx.resolve("/sys/block");
    if let Ok(entries) = std::fs::read_dir(&block_base) {
        let mut sorted: Vec<_> = entries.flatten().collect();
        sorted.sort_by_key(|e| e.file_name());
        for entry in sorted {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("loop")
                || name.starts_with("ram")
                || name.starts_with("zram")
                || name.starts_with("dm-")
                || name.starts_with("sr")
                || name.starts_with("md")
            {
                continue;
            }
            let dev_base = format!("/sys/block/{name}");
            let model = ctx
                .read_text(&format!("{dev_base}/device/model"))
                .unwrap_or_else(|_| name.clone());
            let transport = ctx
                .read_text(&format!("{dev_base}/device/transport"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let removable = ctx
                .read_text(&format!("{dev_base}/removable"))
                .ok()
                .as_deref()
                .map(str::trim)
                == Some("1");
            let interface = if name.starts_with("nvme") {
                "NVM Express"
            } else if transport == "usb" || removable {
                "USB"
            } else if transport == "sata" || transport == "ata" {
                "SATA"
            } else {
                "Storage"
            }
            .to_string();

            let (power_cycles, power_on_hours) = if is_live {
                nvme_controller_path(&name)
                    .and_then(|ctrl| read_nvme_smart_linux(&ctrl))
                    .map(|(c, h)| (Some(c), Some(h)))
                    .unwrap_or((None, None))
            } else {
                (None, None)
            };

            disks.push(StorageDiskInfo {
                model: model.trim().to_string(),
                interface,
                power_cycles,
                power_on_hours,
            });
        }
    }

    Ok(SystemHardwareInfo {
        cpu: CpuHardwareInfo {
            name: cpu_name,
            base_mhz,
            physical_cores,
            logical_processors,
        },
        gpus,
        gpu_core_clock_mhz,
        gpu_mem_clock_mhz,
        ram_total_bytes,
        ram_used_bytes,
        ram_load_percent,
        disks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_nvme_admin_cmd_struct_size_matches_kernel_abi() {
        assert_eq!(std::mem::size_of::<NvmeAdminCmd>(), 72);
    }

    #[test]
    fn test_linux_efivarfs_mux_read_write_and_backup() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        let var_file = ctx.resolve(LINUX_UNIWILL_EFIVAR_PATH);
        std::fs::create_dir_all(var_file.parent().unwrap()).unwrap();

        // 4-byte UEFI attribute header + 180-byte payload with OemDisplayMode=4 (Hybrid) at 0x62
        let mut raw = vec![0u8; 184];
        raw[..4].copy_from_slice(&[0x07, 0x00, 0x00, 0x00]);
        raw[4 + 0x62] = 4;
        std::fs::write(&var_file, &raw).unwrap();

        let backend = LinuxSysfsBackend::new(ctx.clone());
        assert_eq!(backend.get_mux_mode().unwrap(), MuxMode::Hybrid);

        backend.set_mux_mode(MuxMode::DgpuOnly).unwrap();
        assert_eq!(backend.get_mux_mode().unwrap(), MuxMode::DgpuOnly);

        let updated = std::fs::read(&var_file).unwrap();
        assert_eq!(&updated[..4], &[0x07, 0x00, 0x00, 0x00]);
        assert_eq!(updated.len(), 184);
        assert_eq!(updated[4 + 0x62], 2);

        let backup = ctx.resolve(LINUX_NVRAM_BACKUP_PATH);
        assert!(backup.exists(), "Factory NVRAM backup must be created");
        assert_eq!(std::fs::read(&backup).unwrap()[0x62], 4);
    }

    #[test]
    fn test_linux_switches_rfkill_and_tuxedo_sysfs() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        let bt = ctx.resolve("/sys/class/rfkill/rfkill0");
        std::fs::create_dir_all(&bt).unwrap();
        std::fs::write(bt.join("type"), "bluetooth\n").unwrap();
        std::fs::write(bt.join("soft"), "1\n").unwrap();
        std::fs::write(bt.join("hard"), "0\n").unwrap();

        let wifi = ctx.resolve("/sys/class/rfkill/rfkill1");
        std::fs::create_dir_all(&wifi).unwrap();
        std::fs::write(wifi.join("type"), "wlan\n").unwrap();
        std::fs::write(wifi.join("soft"), "0\n").unwrap();
        std::fs::write(wifi.join("hard"), "0\n").unwrap();

        let fn_lock = ctx.resolve(TUXEDO_FN_LOCK_PATH);
        std::fs::create_dir_all(fn_lock.parent().unwrap()).unwrap();
        std::fs::write(&fn_lock, "0\n").unwrap();

        let ac_boot = ctx.resolve(TUXEDO_AC_AUTO_BOOT_PATH);
        std::fs::create_dir_all(ac_boot.parent().unwrap()).unwrap();
        std::fs::write(&ac_boot, "0\n").unwrap();

        let usb_ps = ctx.resolve(TUXEDO_USB_POWERSHARE_PATH);
        std::fs::create_dir_all(usb_ps.parent().unwrap()).unwrap();
        std::fs::write(&usb_ps, "1\n").unwrap();

        let backend = LinuxSysfsBackend::new(ctx);
        let sw = backend.get_switches();
        assert_eq!(sw.wifi, Some(true));
        assert_eq!(sw.bluetooth, Some(false));
        assert_eq!(sw.fn_lock, Some(false));
        assert_eq!(sw.ac_recovery, Some(false));
        assert_eq!(sw.usb_charger, Some(true));

        backend.set_switch(HardwareSwitch::Bluetooth, true).unwrap();
        assert_eq!(backend.get_switches().bluetooth, Some(true));

        backend.set_switch(HardwareSwitch::FnLock, true).unwrap();
        assert_eq!(backend.get_switches().fn_lock, Some(true));

        assert!(backend.set_switch(HardwareSwitch::WinLock, true).is_err());
    }

    #[test]
    fn test_peripheral_device_battery_excluded_from_ac_detection() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        let hidpp = ctx.resolve("/sys/class/power_supply/hidpp_battery_0");
        std::fs::create_dir_all(&hidpp).unwrap();
        std::fs::write(hidpp.join("type"), "Battery\n").unwrap();
        std::fs::write(hidpp.join("scope"), "Device\n").unwrap();
        std::fs::write(hidpp.join("online"), "1\n").unwrap();
        std::fs::write(hidpp.join("status"), "Discharging\n").unwrap();

        let bat0 = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat0).unwrap();
        std::fs::write(bat0.join("type"), "Battery\n").unwrap();
        std::fs::write(bat0.join("capacity"), "70\n").unwrap();
        std::fs::write(bat0.join("status"), "Discharging\n").unwrap();

        let backend = LinuxSysfsBackend::new(ctx);
        assert!(
            !backend.is_ac_online(),
            "Peripheral battery (scope=Device, online=1) must not trigger AC online"
        );
    }

    #[test]
    fn test_parse_proc_cpuinfo_meminfo_lspci_and_disks() {
        let cpuinfo = "\
processor\t: 0
model name\t: Intel(R) Core(TM) i7-14650HX
cpu MHz\t\t: 4199.957
physical id\t: 0
core id\t\t: 0
cpu cores\t: 16

processor\t: 1
model name\t: Intel(R) Core(TM) i7-14650HX
cpu MHz\t\t: 4200.000
physical id\t: 0
core id\t\t: 0
cpu cores\t: 16

processor\t: 2
model name\t: Intel(R) Core(TM) i7-14650HX
cpu MHz\t\t: 4200.000
physical id\t: 0
core id\t\t: 1
cpu cores\t: 16
";
        let (name, phys, logical, mhz) = parse_proc_cpuinfo(cpuinfo);
        assert_eq!(name, "Intel(R) Core(TM) i7-14650HX");
        assert_eq!(phys, 2);
        assert_eq!(logical, 3);
        assert_eq!(mhz, Some(4200));

        let meminfo = "\
MemTotal:       65568604 kB
MemFree:        36687640 kB
MemAvailable:   51299832 kB
Buffers:          566084 kB
Cached:         14391876 kB
";
        let (total_b, used_b, pct) = parse_proc_meminfo(meminfo);
        assert_eq!(total_b, 65_568_604 * 1024);
        assert_eq!(used_b, (65_568_604 - 51_299_832) * 1024);
        assert_eq!(pct, 22);

        let lspci = r#"00:02.0 "VGA compatible controller" "Intel Corporation" "Raptor Lake-S UHD Graphics" -r04 -p00 "AIstone Global Limited" "Device 139a"
01:00.0 "VGA compatible controller" "NVIDIA Corporation" "AD107M [GeForce RTX 4060 Max-Q / Mobile]" -ra1 -p00 "AIstone Global Limited" "Device 139a"
02:00.0 "Ethernet controller" "Realtek" "RTL8111"
"#;
        let gpus = parse_lspci_mm_gpus(lspci);
        assert_eq!(
            gpus,
            vec![
                "Intel Corporation Raptor Lake-S UHD Graphics",
                "NVIDIA Corporation AD107M [GeForce RTX 4060 Max-Q / Mobile]"
            ]
        );

        assert_eq!(
            nvme_controller_path("nvme0n1"),
            Some(PathBuf::from("/dev/nvme0"))
        );
        assert_eq!(
            nvme_controller_path("nvme1n1"),
            Some(PathBuf::from("/dev/nvme1"))
        );
        assert_eq!(nvme_controller_path("sda"), None);

        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());
        std::fs::create_dir_all(ctx.resolve("/proc")).unwrap();
        std::fs::write(ctx.resolve("/proc/cpuinfo"), cpuinfo).unwrap();
        std::fs::write(ctx.resolve("/proc/meminfo"), meminfo).unwrap();
        let nvme0 = ctx.resolve("/sys/block/nvme0n1/device");
        std::fs::create_dir_all(&nvme0).unwrap();
        std::fs::write(nvme0.join("model"), "YMTC PC411-1TB-B\n").unwrap();
        std::fs::write(nvme0.join("transport"), "pcie\n").unwrap();
        let loop0 = ctx.resolve("/sys/block/loop0");
        std::fs::create_dir_all(&loop0).unwrap();

        let hw = collect_linux_system_hardware_info(&ctx).unwrap();
        assert_eq!(hw.cpu.name, "Intel(R) Core(TM) i7-14650HX");
        assert_eq!(hw.disks.len(), 1);
        assert_eq!(hw.disks[0].model, "YMTC PC411-1TB-B");
        assert_eq!(hw.disks[0].interface, "NVM Express");
    }
}
