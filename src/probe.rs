//! Read-only hardware diagnostic probe for Windows (Phase 0 verification).

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

pub const IOCTL_GPD_ACPI_ECREAD: u32 = 0x9C40_A488;
pub const IOCTL_GPD_ACPI_SMAPCTABLE: u32 = 0x9C40_A500;

pub const UNIWILL_NVRAM_NAME: &str = "UniWillVariable";
pub const UNIWILL_NVRAM_GUID: &str = "{9f33f85c-13ca-4fd1-9c4a-96217722c593}";
pub const NVRAM_EXPECTED_SIZE: usize = 180;

pub const EC_ADDR_CPU_FAN_RPM_HI: u16 = 0x0464;
pub const EC_ADDR_CPU_FAN_RPM_LO: u16 = 0x0465;
pub const EC_ADDR_GPU_FAN_RPM_LO: u16 = 0x046B;
pub const EC_ADDR_GPU_FAN_RPM_HI: u16 = 0x046C;
pub const EC_ADDR_POW_SOURCE: u16 = 0x0490;
pub const EC_ADDR_BAT_CYCLE_LO: u16 = 0x04A6;
pub const EC_ADDR_BAT_CYCLE_HI: u16 = 0x04A7;
pub const EC_ADDR_BAT_RSOC: u16 = 0x04AB;
pub const EC_ADDR_OEM_BYTE9: u16 = 0x0726;
pub const EC_ADDR_ESHUTTER: u16 = 0x0727;
pub const EC_ADDR_GPU_CTRL: u16 = 0x0743;
pub const EC_ADDR_GPU_CTGP: u16 = 0x0744;
pub const EC_ADDR_GPU_TPP: u16 = 0x0745;
pub const EC_ADDR_GPU_DB_MAX: u16 = 0x0746;
pub const EC_ADDR_BIOS_OEM_BYTE: u16 = 0x074E;
pub const EC_ADDR_FAN_CTRL: u16 = 0x0751;
pub const EC_ADDR_FAN_L_DUTY: u16 = 0x075B;
pub const EC_ADDR_FAN_R_DUTY: u16 = 0x075C;
pub const EC_ADDR_SUPPORT_BYTE2: u16 = 0x0766;
pub const EC_ADDR_TRIGGER_BYTE: u16 = 0x0767;
pub const EC_ADDR_STATUS_BYTE: u16 = 0x0768;
pub const EC_ADDR_RGB_R: u16 = 0x0769;
pub const EC_ADDR_RGB_G: u16 = 0x076A;
pub const EC_ADDR_RGB_B: u16 = 0x076B;
pub const EC_ADDR_PL1: u16 = 0x0783;
pub const EC_ADDR_PL2: u16 = 0x0784;
pub const EC_ADDR_PL4: u16 = 0x0785;
pub const EC_ADDR_TCC_OFFSET: u16 = 0x0786;
pub const EC_ADDR_GPU_DSTATE: u16 = 0x078B;
pub const EC_ADDR_SINGLE_KBL: u16 = 0x078C;
pub const EC_ADDR_OEM_BYTE3: u16 = 0x07A5;
pub const EC_ADDR_OEM_BYTE4: u16 = 0x07A6;
pub const EC_ADDR_BAT_LIMIT_UP: u16 = 0x07B9;
pub const EC_ADDR_BAT_LIMIT_DOWN: u16 = 0x07D0;

pub const PROBE_EC_ADDRS: &[u16] = &[
    EC_ADDR_CPU_FAN_RPM_HI,
    EC_ADDR_CPU_FAN_RPM_LO,
    EC_ADDR_GPU_FAN_RPM_LO,
    EC_ADDR_GPU_FAN_RPM_HI,
    EC_ADDR_POW_SOURCE,
    EC_ADDR_BAT_CYCLE_LO,
    EC_ADDR_BAT_CYCLE_HI,
    EC_ADDR_BAT_RSOC,
    EC_ADDR_OEM_BYTE9,
    EC_ADDR_ESHUTTER,
    EC_ADDR_GPU_CTRL,
    EC_ADDR_GPU_CTGP,
    EC_ADDR_GPU_TPP,
    EC_ADDR_GPU_DB_MAX,
    EC_ADDR_BIOS_OEM_BYTE,
    EC_ADDR_FAN_CTRL,
    EC_ADDR_FAN_L_DUTY,
    EC_ADDR_FAN_R_DUTY,
    EC_ADDR_SUPPORT_BYTE2,
    EC_ADDR_TRIGGER_BYTE,
    EC_ADDR_STATUS_BYTE,
    EC_ADDR_RGB_R,
    EC_ADDR_RGB_G,
    EC_ADDR_RGB_B,
    EC_ADDR_PL1,
    EC_ADDR_PL2,
    EC_ADDR_PL4,
    EC_ADDR_TCC_OFFSET,
    EC_ADDR_GPU_DSTATE,
    EC_ADDR_SINGLE_KBL,
    EC_ADDR_OEM_BYTE3,
    EC_ADDR_OEM_BYTE4,
    EC_ADDR_BAT_LIMIT_UP,
    EC_ADDR_BAT_LIMIT_DOWN,
];

pub const KBD_SCAN_ADDRS: &[u16] = &[
    0x0766, 0x0767, 0x0768, 0x0769, 0x076A, 0x076B, 0x076C, 0x076D, 0x076E,
    0x078C,
    0x1800, 0x1801, 0x1802, 0x1803, 0x1804, 0x1805, 0x1806, 0x1807,
    0x1808, 0x1809, 0x180A, 0x180B, 0x180C, 0x180D, 0x180E, 0x180F,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EcPerformanceMode {
    Balanced,
    Office,
    Turbo,
    Custom { overclock: bool },
}

impl EcPerformanceMode {
    /// Decodes performance mode from EC registers `0x0751` and `0x0726`.
    pub fn decode(r0751: u8, r0726: u8) -> Self {
        let is_custom = (r0726 & 0x80) != 0;
        let bit4_turbo = (r0751 & 0x10) != 0;
        if is_custom {
            return Self::Custom {
                overclock: bit4_turbo,
            };
        }

        let bit7_office = (r0751 & 0x80) != 0;
        match (bit4_turbo, bit7_office) {
            (false, false) => Self::Balanced,
            (false, true) => Self::Office,
            (true, false) | (true, true) => Self::Turbo,
        }
    }
}

impl fmt::Display for EcPerformanceMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Balanced => write!(f, "Balanced (均衡模式)"),
            Self::Office => write!(f, "Office (办公模式)"),
            Self::Turbo => write!(f, "Turbo (狂暴模式)"),
            Self::Custom { overclock: true } => write!(f, "Custom (自定义超频)"),
            Self::Custom { overclock: false } => write!(f, "Custom (自定义)"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryHealthMode {
    HighCapacity,
    Balanced,
    Workstation,
    Unknown(u8),
}

impl BatteryHealthMode {
    /// Decodes battery health mode from EC register `0x07A6` bits `[5:4]`.
    pub fn decode(r07a6: u8) -> Self {
        match (r07a6 >> 4) & 0x03 {
            0 => Self::HighCapacity,
            1 => Self::Balanced,
            2 => Self::Workstation,
            v => Self::Unknown(v),
        }
    }
}

impl fmt::Display for BatteryHealthMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HighCapacity => write!(f, "长效模式 (HighCapacity / 100%)"),
            Self::Balanced => write!(f, "平衡模式 (Balanced / ~90%)"),
            Self::Workstation => write!(f, "工作站模式 (Workstation / ~80%)"),
            Self::Unknown(v) => write!(f, "Unknown (0x{v:02X})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OemDisplayMode {
    IntelIgpuOnly,
    IntelDgpuOnly,
    IntelHybrid,
    Unknown(u8),
}

impl OemDisplayMode {
    /// Decodes Intel `OemDisplayMode` from `UniWillVariable`.
    pub fn from_intel_byte(val: u8) -> Self {
        match val {
            1 => Self::IntelIgpuOnly,
            2 => Self::IntelDgpuOnly,
            4 => Self::IntelHybrid,
            v => Self::Unknown(v),
        }
    }
}

impl fmt::Display for OemDisplayMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IntelIgpuOnly => write!(f, "核显模式 (1)"),
            Self::IntelDgpuOnly => write!(f, "独显直连 (2)"),
            Self::IntelHybrid => write!(f, "混合输出 (4)"),
            Self::Unknown(v) => write!(f, "Unknown ({v})"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EcDecodedStatus {
    pub mode: Option<EcPerformanceMode>,
    pub fan_boost: Option<bool>,
    pub cpu_fan_rpm: Option<u16>,
    pub gpu_fan_rpm: Option<u16>,
    pub cpu_fan_duty_percent: Option<u8>,
    pub gpu_fan_duty_percent: Option<u8>,
    pub battery_health: Option<BatteryHealthMode>,
    pub charge_limit_up: Option<u8>,
    pub charge_limit_down: Option<u8>,
    pub battery_rsoc: Option<u8>,
    pub win_lock: Option<bool>,
    pub fn_lock: Option<bool>,
    pub usb_charger: Option<bool>,
    pub ac_recovery: Option<bool>,
    pub touchpad_enabled: Option<bool>,
    pub custom_pl1_w: Option<u8>,
    pub custom_pl2_w: Option<u8>,
    pub custom_pl4_w: Option<u8>,
    pub gpu_db_enabled: Option<bool>,
    pub gpu_ctgp_delta_w: Option<u8>,
    pub gpu_db_max_w: Option<u8>,
}

impl EcDecodedStatus {
    /// Decodes hardware status from a snapshot of EC RAM registers.
    pub fn from_registers(regs: &BTreeMap<u16, u8>) -> Self {
        let r0751 = regs.get(&EC_ADDR_FAN_CTRL).copied();
        let r0726 = regs.get(&EC_ADDR_OEM_BYTE9).copied();
        let mode = match (r0751, r0726) {
            (Some(v51), Some(v26)) => Some(EcPerformanceMode::decode(v51, v26)),
            _ => None,
        };
        let fan_boost = r0751.map(|v| (v & 0x40) != 0);

        let cpu_fan_rpm = match (
            regs.get(&EC_ADDR_CPU_FAN_RPM_HI),
            regs.get(&EC_ADDR_CPU_FAN_RPM_LO),
        ) {
            (Some(&hi), Some(&lo)) => Some(u16::from_be_bytes([hi, lo])),
            _ => None,
        };

        // GPU fan RPM uses 0x046C as high byte and 0x046B as low byte.
        let gpu_fan_rpm = match (
            regs.get(&EC_ADDR_GPU_FAN_RPM_HI),
            regs.get(&EC_ADDR_GPU_FAN_RPM_LO),
        ) {
            (Some(&hi), Some(&lo)) => Some(u16::from_be_bytes([hi, lo])),
            _ => None,
        };

        let cpu_fan_duty_percent = regs.get(&EC_ADDR_FAN_L_DUTY).map(|&v| v / 2);
        let gpu_fan_duty_percent = regs.get(&EC_ADDR_FAN_R_DUTY).map(|&v| v / 2);

        let r07a6 = regs.get(&EC_ADDR_OEM_BYTE4).copied();
        let battery_health = r07a6.map(BatteryHealthMode::decode);
        let touchpad_enabled = r07a6.map(|v| (v & 0x40) == 0);

        let charge_limit_up = regs.get(&EC_ADDR_BAT_LIMIT_UP).map(|&raw| {
            let masked = raw & 0x7F;
            if masked == 0 { 100 } else { masked }
        });
        let charge_limit_down = regs.get(&EC_ADDR_BAT_LIMIT_DOWN).map(|&raw| {
            let masked = raw & 0x7F;
            if masked == 0 { 95 } else { masked }
        });

        Self {
            mode,
            fan_boost,
            cpu_fan_rpm,
            gpu_fan_rpm,
            cpu_fan_duty_percent,
            gpu_fan_duty_percent,
            battery_health,
            charge_limit_up,
            charge_limit_down,
            battery_rsoc: regs.get(&EC_ADDR_BAT_RSOC).copied(),
            win_lock: regs.get(&EC_ADDR_STATUS_BYTE).map(|&v| (v & 0x01) != 0),
            fn_lock: regs.get(&EC_ADDR_BIOS_OEM_BYTE).map(|&v| (v & 0x10) != 0),
            usb_charger: regs.get(&EC_ADDR_TRIGGER_BYTE).map(|&v| (v & 0x10) != 0),
            ac_recovery: r0726.map(|v| (v & 0x08) != 0),
            touchpad_enabled,
            custom_pl1_w: regs.get(&EC_ADDR_PL1).copied(),
            custom_pl2_w: regs.get(&EC_ADDR_PL2).copied(),
            custom_pl4_w: regs.get(&EC_ADDR_PL4).copied(),
            gpu_db_enabled: regs.get(&EC_ADDR_GPU_CTRL).map(|&v| (v & 0x02) != 0),
            gpu_ctgp_delta_w: regs.get(&EC_ADDR_GPU_CTGP).copied(),
            gpu_db_max_w: regs.get(&EC_ADDR_GPU_DB_MAX).copied(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmapcTable {
    pub pl1_w: u8,
    pub pl2_w: u8,
    pub pl4_w: u8,
    pub tcc_offset: u8,
    pub configurable_tgp_w: u8,
    pub dynamic_boost_w: u8,
    pub target_temperature_c: u8,
    pub default_tgp_w: u8,
    pub dynamic_boost_cpu_tdp_w: u8,
}

impl SmapcTable {
    /// Parses `SMAPCTABLE_STRUCT` from at least 9 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 9 {
            return None;
        }
        Some(Self {
            pl1_w: bytes[0],
            pl2_w: bytes[1],
            pl4_w: bytes[2],
            tcc_offset: bytes[3],
            configurable_tgp_w: bytes[4],
            dynamic_boost_w: bytes[5],
            target_temperature_c: bytes[6],
            default_tgp_w: bytes[7],
            dynamic_boost_cpu_tdp_w: bytes[8],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvramSummary {
    pub oem_board_ssid: u32,
    pub support_byte: u16,
    pub project_id: u8,
    pub keyboard_type: u8,
    pub color_calibration_support: u8,
    pub power_mode: u8,
    pub battery_limitation: u8,
    pub charge_max_limit: u8,
    pub charge_min_limit: u8,
    pub ap_version_check: u8,
    pub ap_exist_flag: u8,
    pub ac_recovery_support: u8,
    pub ac_recovery_status: u8,
    pub ap_use_flag: u8,
    pub oem_display_mode: OemDisplayMode,
    pub fn_key_status_aligned: u8,
    pub fn_key_status_packed: u8,
    pub audio_codec_id: u32,
}

impl NvramSummary {
    /// Decodes key fields from `UniWillVariable` raw bytes using .NET Sequential layout offsets.
    pub fn decode_sequential(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 112 {
            return None;
        }
        let oem_board_ssid = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let support_byte = u16::from_le_bytes([bytes[4], bytes[5]]);
        let audio_codec_id = u32::from_le_bytes([bytes[104], bytes[105], bytes[106], bytes[107]]);
        Some(Self {
            oem_board_ssid,
            support_byte,
            project_id: bytes[6],
            keyboard_type: bytes[7],
            color_calibration_support: bytes[13],
            power_mode: bytes[47],
            battery_limitation: bytes[48],
            charge_max_limit: bytes[49],
            charge_min_limit: bytes[50],
            ap_version_check: bytes[67],
            ap_exist_flag: bytes[93],
            ac_recovery_support: bytes[94],
            ac_recovery_status: bytes[95],
            ap_use_flag: bytes[97],
            oem_display_mode: OemDisplayMode::from_intel_byte(bytes[98]),
            fn_key_status_aligned: bytes[103],
            fn_key_status_packed: bytes[102],
            audio_codec_id,
        })
    }
}

/// Formats a byte slice as a 16-byte-per-row hex dump.
pub fn format_hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let offset = row_idx * 16;
        let _ = write!(out, "0x{offset:04X}:");
        for b in chunk {
            let _ = write!(out, " {b:02X}");
        }
        out.push('\n');
    }
    out
}

#[cfg(windows)]
mod win_hw {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::fmt::Write as _;
    use std::ptr::{null, null_mut};
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_PRIVILEGE_NOT_HELD,
        FALSE, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LUID,
    };
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        SE_SYSTEM_ENVIRONMENT_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::System::WindowsProgramming::GetFirmwareEnvironmentVariableW;

    use crate::error::{MechrevoError, Result};

    use super::{
        format_hex_dump, BatteryHealthMode, EcDecodedStatus, NvramSummary, SmapcTable,
        IOCTL_GPD_ACPI_ECREAD, IOCTL_GPD_ACPI_SMAPCTABLE, KBD_SCAN_ADDRS, PROBE_EC_ADDRS,
        UNIWILL_NVRAM_GUID, UNIWILL_NVRAM_NAME,
    };

    const EC_IOCTL_DELAY: Duration = Duration::from_millis(10);

    struct OwnedHandle(HANDLE);

    impl OwnedHandle {
        fn new(handle: HANDLE) -> Option<Self> {
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(handle))
            }
        }

        fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // SAFETY: `self.0` was validated as non-null and not INVALID_HANDLE_VALUE on construction.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn map_win32_error(code: u32, context: &str) -> MechrevoError {
        if code == ERROR_ACCESS_DENIED
            || code == ERROR_NOT_ALL_ASSIGNED
            || code == ERROR_PRIVILEGE_NOT_HELD
        {
            MechrevoError::PermissionDenied
        } else {
            MechrevoError::HardwareInterface(format!("{context} (Win32 error {code})"))
        }
    }

    struct UwAcpiReader {
        handle: OwnedHandle,
    }

    impl UwAcpiReader {
        fn open() -> Result<Self> {
            let dev_path = to_wide_null(r"\\.\ACPIDriver");
            // SAFETY: `dev_path` is null-terminated UTF-16; returned handle is wrapped in `OwnedHandle`.
            // IOCTL_GPD_ACPI_ECREAD encodes FILE_WRITE_ACCESS in bits 14..15, so GENERIC_READ | GENERIC_WRITE is required.
            let raw = unsafe {
                CreateFileW(
                    dev_path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                )
            };
            match OwnedHandle::new(raw) {
                Some(handle) => Ok(Self { handle }),
                None => {
                    // SAFETY: `GetLastError` reads thread-local error code set by `CreateFileW`.
                    let err = unsafe { GetLastError() };
                    Err(map_win32_error(err, r"Failed to open \\.\ACPIDriver"))
                }
            }
        }

        fn read_ec_byte(&self, addr: u16) -> Result<u8> {
            let in_addr = u32::from(addr);
            let mut out_val: u32 = 0;
            let mut returned: u32 = 0;
            // SAFETY: `self.handle` is a valid device handle; `in_addr` is 4-byte aligned input and `out_val` is 4-byte output.
            let ok = unsafe {
                DeviceIoControl(
                    self.handle.raw(),
                    IOCTL_GPD_ACPI_ECREAD,
                    (&raw const in_addr).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                    (&raw mut out_val).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                    &raw mut returned,
                    null_mut(),
                )
            };
            thread::sleep(EC_IOCTL_DELAY);
            if ok == FALSE {
                // SAFETY: `GetLastError` retrieves failure code for the `DeviceIoControl` call above.
                let err = unsafe { GetLastError() };
                return Err(map_win32_error(
                    err,
                    &format!("EC read failed at 0x{addr:04X}"),
                ));
            }
            Ok((out_val & 0xFF) as u8)
        }

        fn read_smapc_table(&self) -> Result<[u8; 12]> {
            let mut table = [0u8; 12];
            for (offset, slot) in table.iter_mut().enumerate() {
                let offset_u8 = u8::try_from(offset).map_err(|_| {
                    MechrevoError::InvalidParameter("SMAPCTable offset overflow".to_string())
                })?;
                let in_buf = [0xBBu8, offset_u8];
                let mut out_buf = [0xFFu8; 4];
                let mut returned: u32 = 0;
                // SAFETY: `self.handle` is valid; `in_buf` (2 bytes) and `out_buf` (4 bytes) match `AcpiCtrl.ReadSmartApcTableByKey`.
                let ok = unsafe {
                    DeviceIoControl(
                        self.handle.raw(),
                        IOCTL_GPD_ACPI_SMAPCTABLE,
                        in_buf.as_ptr().cast::<c_void>(),
                        in_buf.len() as u32,
                        out_buf.as_mut_ptr().cast::<c_void>(),
                        out_buf.len() as u32,
                        &raw mut returned,
                        null_mut(),
                    )
                };
                thread::sleep(EC_IOCTL_DELAY);
                if ok == FALSE {
                    // SAFETY: `GetLastError` retrieves failure code for the `DeviceIoControl` call above.
                    let err = unsafe { GetLastError() };
                    return Err(map_win32_error(
                        err,
                        &format!("SMAPCTable read failed at offset {offset}"),
                    ));
                }
                *slot = out_buf[0];
            }
            Ok(table)
        }
    }

    fn enable_system_environment_privilege() -> Result<()> {
        let mut token_raw: HANDLE = null_mut();
        // SAFETY: `GetCurrentProcess` returns pseudo-handle requiring no close; `token_raw` receives open token handle.
        let opened = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &raw mut token_raw,
            )
        };
        if opened == FALSE {
            // SAFETY: `GetLastError` retrieves failure code for `OpenProcessToken`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_error(err, "OpenProcessToken failed"));
        }
        let token = OwnedHandle::new(token_raw).ok_or_else(|| {
            MechrevoError::HardwareInterface("OpenProcessToken returned invalid handle".to_string())
        })?;

        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        // SAFETY: `SE_SYSTEM_ENVIRONMENT_NAME` is a valid null-terminated UTF-16 constant.
        let looked_up = unsafe { LookupPrivilegeValueW(null(), SE_SYSTEM_ENVIRONMENT_NAME, &raw mut luid) };
        if looked_up == FALSE {
            // SAFETY: `GetLastError` retrieves failure code for `LookupPrivilegeValueW`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_error(err, "LookupPrivilegeValueW failed"));
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        // SAFETY: `token` is a valid token with TOKEN_ADJUST_PRIVILEGES; `tp` is initialized for 1 privilege.
        let adjusted = unsafe {
            AdjustTokenPrivileges(
                token.raw(),
                FALSE,
                &raw const tp,
                std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
                null_mut(),
                null_mut(),
            )
        };
        // SAFETY: `AdjustTokenPrivileges` can return TRUE while setting ERROR_NOT_ALL_ASSIGNED (1300).
        let last_err = unsafe { GetLastError() };
        if adjusted == FALSE || last_err != 0 {
            return Err(map_win32_error(last_err, "AdjustTokenPrivileges failed"));
        }
        Ok(())
    }

    fn read_uniwill_nvram() -> Result<Vec<u8>> {
        enable_system_environment_privilege()?;
        let name = to_wide_null(UNIWILL_NVRAM_NAME);
        let guid = to_wide_null(UNIWILL_NVRAM_GUID);
        let mut buf = vec![0u8; 512];
        // SAFETY: `name` and `guid` are null-terminated UTF-16; `buf` has capacity 512 bytes.
        let len = unsafe {
            GetFirmwareEnvironmentVariableW(
                name.as_ptr(),
                guid.as_ptr(),
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len() as u32,
            )
        };
        if len == 0 {
            // SAFETY: `GetLastError` retrieves failure code for `GetFirmwareEnvironmentVariableW`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_error(
                err,
                "GetFirmwareEnvironmentVariableW(UniWillVariable) failed",
            ));
        }
        let slice_len = usize::try_from(len).unwrap_or(buf.len()).min(buf.len());
        buf.truncate(slice_len);
        Ok(buf)
    }

    struct WinPowerStatus {
        ac_online: Option<bool>,
        battery_percent: Option<u8>,
        battery_flag: u8,
    }

    fn read_power_status() -> Result<WinPowerStatus> {
        let mut sps = SYSTEM_POWER_STATUS {
            ACLineStatus: 255,
            BatteryFlag: 255,
            BatteryLifePercent: 255,
            SystemStatusFlag: 0,
            BatteryLifeTime: 0,
            BatteryFullLifeTime: 0,
        };
        // SAFETY: `sps` is a properly initialized `SYSTEM_POWER_STATUS` struct passed by mutable pointer.
        let ok = unsafe { GetSystemPowerStatus(&raw mut sps) };
        if ok == FALSE {
            // SAFETY: `GetLastError` retrieves failure code for `GetSystemPowerStatus`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_error(err, "GetSystemPowerStatus failed"));
        }
        let ac_online = match sps.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let battery_percent = if sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };
        Ok(WinPowerStatus {
            ac_online,
            battery_percent,
            battery_flag: sps.BatteryFlag,
        })
    }

    fn format_opt<T: std::fmt::Display>(val: Option<T>) -> String {
        val.map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string())
    }

    fn write_ec_grid(out: &mut String, entries: impl Iterator<Item = (u16, Option<u8>)>) {
        let mut count = 0usize;
        for (idx, (addr, val_opt)) in entries.enumerate() {
            if idx.is_multiple_of(4) {
                let _ = write!(out, "     ");
            }
            match val_opt {
                Some(val) => {
                    let _ = write!(out, " 0x{addr:04X}=0x{val:02X}");
                }
                None => {
                    let _ = write!(out, " 0x{addr:04X}=ERR ");
                }
            }
            if idx % 4 == 3 {
                out.push('\n');
            }
            count += 1;
        }
        if !count.is_multiple_of(4) {
            out.push('\n');
        }
    }

    pub fn run_probe(kbd_scan: bool) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "==================================================");
        let _ = writeln!(out, "   MECHREVO Windows Read-Only Hardware Probe");
        let _ = writeln!(out, "==================================================");

        // 1. Windows Power Status
        match read_power_status() {
            Ok(ps) => {
                let ac = match ps.ac_online {
                    Some(true) => "Online (AC)",
                    Some(false) => "Offline (Battery)",
                    None => "Unknown",
                };
                let pct = ps
                    .battery_percent
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "N/A".to_string());
                let _ = writeln!(
                    out,
                    "[*] Win32 PowerStatus: AC = {ac} | Battery = {pct} | Flag = 0x{:02X}",
                    ps.battery_flag
                );
            }
            Err(e) => {
                let _ = writeln!(out, "[-] Win32 PowerStatus: Error ({e})");
            }
        }

        // 2. UWACPIDriver EC RAM & SMAPCTable
        match UwAcpiReader::open() {
            Ok(reader) => {
                let mut regs = BTreeMap::new();
                let mut ec_errors = 0usize;
                for &addr in PROBE_EC_ADDRS {
                    match reader.read_ec_byte(addr) {
                        Ok(val) => {
                            regs.insert(addr, val);
                        }
                        Err(_) => {
                            ec_errors += 1;
                        }
                    }
                }
                let decoded = EcDecodedStatus::from_registers(&regs);
                let _ = writeln!(
                    out,
                    "[*] UWACPIDriver (\\\\.\\ACPIDriver): Read {}/{} registers (errors: {ec_errors})",
                    regs.len(),
                    PROBE_EC_ADDRS.len()
                );
                let _ = writeln!(out, "    Mode        : {}", format_opt(decoded.mode));
                let _ = writeln!(out, "    Fan Boost   : {}", format_opt(decoded.fan_boost));
                let _ = writeln!(
                    out,
                    "    CPU Fan     : {} RPM ({}%)",
                    format_opt(decoded.cpu_fan_rpm),
                    format_opt(decoded.cpu_fan_duty_percent)
                );
                let _ = writeln!(
                    out,
                    "    GPU Fan     : {} RPM ({}%)",
                    format_opt(decoded.gpu_fan_rpm),
                    format_opt(decoded.gpu_fan_duty_percent)
                );
                let _ = writeln!(
                    out,
                    "    Battery     : RSOC={}% | Health={} | Limit=[{}%..{}%]",
                    format_opt(decoded.battery_rsoc),
                    decoded
                        .battery_health
                        .unwrap_or(BatteryHealthMode::Unknown(0xFF)),
                    format_opt(decoded.charge_limit_down),
                    format_opt(decoded.charge_limit_up)
                );
                let _ = writeln!(
                    out,
                    "    Switches    : WinLock={} | FnLock={} | UsbCharger={} | AcRecovery={} | Touchpad={}",
                    format_opt(decoded.win_lock),
                    format_opt(decoded.fn_lock),
                    format_opt(decoded.usb_charger),
                    format_opt(decoded.ac_recovery),
                    format_opt(decoded.touchpad_enabled)
                );
                let _ = writeln!(
                    out,
                    "    Custom PL   : PL1={}W | PL2={}W | PL4={}W | GPU DB={} | cTGP_delta={}W | DB_max={}W",
                    format_opt(decoded.custom_pl1_w),
                    format_opt(decoded.custom_pl2_w),
                    format_opt(decoded.custom_pl4_w),
                    format_opt(decoded.gpu_db_enabled),
                    format_opt(decoded.gpu_ctgp_delta_w),
                    format_opt(decoded.gpu_db_max_w)
                );

                let _ = writeln!(out, "    Raw EC Registers:");
                write_ec_grid(
                    &mut out,
                    regs.iter().map(|(&addr, &val)| (addr, Some(val))),
                );

                if kbd_scan {
                    let _ = writeln!(out, "[*] Keyboard Backlight EC Scan (read-only):");
                    write_ec_grid(
                        &mut out,
                        KBD_SCAN_ADDRS
                            .iter()
                            .map(|&addr| (addr, reader.read_ec_byte(addr).ok())),
                    );
                }

                match reader.read_smapc_table() {
                    Ok(raw_smapc) => {
                        let _ = write!(out, "[*] SMAPCTable (12B raw):");
                        for b in raw_smapc {
                            let _ = write!(out, " {b:02X}");
                        }
                        out.push('\n');
                        if let Some(t) = SmapcTable::from_bytes(&raw_smapc) {
                            let _ = writeln!(
                                out,
                                "    PL1={}W PL2={}W PL4={}W Tcc={} cTGP={}W DB={}W TargetTemp={}C DefaultTGP={}W CpuTdp={}W",
                                t.pl1_w,
                                t.pl2_w,
                                t.pl4_w,
                                t.tcc_offset,
                                t.configurable_tgp_w,
                                t.dynamic_boost_w,
                                t.target_temperature_c,
                                t.default_tgp_w,
                                t.dynamic_boost_cpu_tdp_w
                            );
                        }
                    }
                    Err(e) => {
                        let _ = writeln!(out, "[-] SMAPCTable: Unavailable ({e})");
                    }
                }
            }
            Err(MechrevoError::PermissionDenied) => {
                let _ = writeln!(
                    out,
                    "[-] UWACPIDriver (\\\\.\\ACPIDriver): Permission denied (run from an Administrator terminal)"
                );
            }
            Err(e) => {
                let _ = writeln!(out, "[-] UWACPIDriver (\\\\.\\ACPIDriver): Unavailable ({e})");
            }
        }

        // 3. UEFI UniWillVariable
        match read_uniwill_nvram() {
            Ok(raw_nvram) => {
                let _ = writeln!(
                    out,
                    "[*] UEFI UniWillVariable: {} bytes read",
                    raw_nvram.len()
                );
                if let Some(s) = NvramSummary::decode_sequential(&raw_nvram) {
                    let _ = writeln!(
                        out,
                        "    OemBoardSsid=0x{:08X} | SupportByte=0x{:04X} | ProjectID={} | KbdType={} | APVer={}",
                        s.oem_board_ssid,
                        s.support_byte,
                        s.project_id,
                        s.keyboard_type,
                        s.ap_version_check
                    );
                    let _ = writeln!(
                        out,
                        "    OemDisplayMode={} | ACRecovery(sup={}, st={}) | FnKey(aligned={}, packed={})",
                        s.oem_display_mode,
                        s.ac_recovery_support,
                        s.ac_recovery_status,
                        s.fn_key_status_aligned,
                        s.fn_key_status_packed
                    );
                    let _ = writeln!(
                        out,
                        "    PowerMode={} | BatLim={} | ChargeMax={} | ChargeMin={} | ApExist={} | ApUse={} | AudioCodecID=0x{:08X}",
                        s.power_mode,
                        s.battery_limitation,
                        s.charge_max_limit,
                        s.charge_min_limit,
                        s.ap_exist_flag,
                        s.ap_use_flag,
                        s.audio_codec_id
                    );
                }
                let _ = writeln!(out, "    UniWillVariable Hex Dump:");
                for line in format_hex_dump(&raw_nvram).lines() {
                    let _ = writeln!(out, "      {line}");
                }
            }
            Err(MechrevoError::PermissionDenied) => {
                let _ = writeln!(
                    out,
                    "[-] UEFI UniWillVariable: Permission denied (SeSystemEnvironmentPrivilege requires an Administrator terminal)"
                );
            }
            Err(e) => {
                let _ = writeln!(out, "[-] UEFI UniWillVariable: Unavailable ({e})");
            }
        }

        let _ = write!(out, "==================================================");
        out
    }
}

/// Runs the read-only hardware diagnostic probe and returns a formatted report.
pub fn run_probe(kbd_scan: bool) -> String {
    #[cfg(windows)]
    {
        win_hw::run_probe(kbd_scan)
    }
    #[cfg(not(windows))]
    {
        let _ = kbd_scan;
        "probe 子命令仅用于 Windows 硬件只读验证；在 Linux 下请运行 `mechrevo-ctl status`。".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ec_performance_mode_decode() {
        assert_eq!(EcPerformanceMode::decode(0x00, 0x00), EcPerformanceMode::Balanced);
        assert_eq!(EcPerformanceMode::decode(0xA0, 0x00), EcPerformanceMode::Office);
        assert_eq!(EcPerformanceMode::decode(0x10, 0x00), EcPerformanceMode::Turbo);
        assert_eq!(EcPerformanceMode::decode(0x50, 0x00), EcPerformanceMode::Turbo);
        assert_eq!(
            EcPerformanceMode::decode(0x00, 0x80),
            EcPerformanceMode::Custom { overclock: false }
        );
        assert_eq!(
            EcPerformanceMode::decode(0x10, 0x80),
            EcPerformanceMode::Custom { overclock: true }
        );
    }

    #[test]
    fn test_ec_fan_rpm_and_duty_decode() {
        let mut regs = BTreeMap::new();
        // CPU fan: 3000 RPM = 0x0BB8 (0x0464 = 0x0B, 0x0465 = 0xB8)
        regs.insert(EC_ADDR_CPU_FAN_RPM_HI, 0x0B);
        regs.insert(EC_ADDR_CPU_FAN_RPM_LO, 0xB8);
        // GPU fan: 3100 RPM = 0x0C1C (0x046C = 0x0C, 0x046B = 0x1C - note reversed address order)
        regs.insert(EC_ADDR_GPU_FAN_RPM_HI, 0x0C);
        regs.insert(EC_ADDR_GPU_FAN_RPM_LO, 0x1C);
        regs.insert(EC_ADDR_FAN_L_DUTY, 180);
        regs.insert(EC_ADDR_FAN_R_DUTY, 190);

        let decoded = EcDecodedStatus::from_registers(&regs);
        assert_eq!(decoded.cpu_fan_rpm, Some(3000));
        assert_eq!(decoded.gpu_fan_rpm, Some(3100));
        assert_eq!(decoded.cpu_fan_duty_percent, Some(90));
        assert_eq!(decoded.gpu_fan_duty_percent, Some(95));
    }

    #[test]
    fn test_battery_health_and_limits_decode() {
        assert_eq!(BatteryHealthMode::decode(0x20), BatteryHealthMode::Workstation);
        assert_eq!(BatteryHealthMode::decode(0x10), BatteryHealthMode::Balanced);
        assert_eq!(BatteryHealthMode::decode(0x00), BatteryHealthMode::HighCapacity);
        assert_eq!(BatteryHealthMode::decode(0x30), BatteryHealthMode::Unknown(3));

        let mut regs = BTreeMap::new();
        regs.insert(EC_ADDR_BAT_LIMIT_UP, 0x00);
        regs.insert(EC_ADDR_BAT_LIMIT_DOWN, 0x00);
        let d1 = EcDecodedStatus::from_registers(&regs);
        assert_eq!(d1.charge_limit_up, Some(100));
        assert_eq!(d1.charge_limit_down, Some(95));

        regs.insert(EC_ADDR_BAT_LIMIT_UP, 0x80);
        let d2 = EcDecodedStatus::from_registers(&regs);
        assert_eq!(d2.charge_limit_up, Some(100));

        regs.insert(EC_ADDR_BAT_LIMIT_UP, 0x80 | 80);
        regs.insert(EC_ADDR_BAT_LIMIT_DOWN, 0x80 | 75);
        let d3 = EcDecodedStatus::from_registers(&regs);
        assert_eq!(d3.charge_limit_up, Some(80));
        assert_eq!(d3.charge_limit_down, Some(75));
    }

    #[test]
    fn test_fast_switches_decode() {
        let mut regs = BTreeMap::new();
        regs.insert(EC_ADDR_STATUS_BYTE, 0x01); // WinLock ON
        regs.insert(EC_ADDR_BIOS_OEM_BYTE, 0x10); // FnLock ON
        regs.insert(EC_ADDR_TRIGGER_BYTE, 0x10); // USB Charger ON
        regs.insert(EC_ADDR_OEM_BYTE9, 0x08); // AC Recovery ON
        regs.insert(EC_ADDR_OEM_BYTE4, 0x40); // Touchpad OFF (bit6 = 1 -> disabled)

        let decoded = EcDecodedStatus::from_registers(&regs);
        assert_eq!(decoded.win_lock, Some(true));
        assert_eq!(decoded.fn_lock, Some(true));
        assert_eq!(decoded.usb_charger, Some(true));
        assert_eq!(decoded.ac_recovery, Some(true));
        assert_eq!(decoded.touchpad_enabled, Some(false));

        regs.insert(EC_ADDR_OEM_BYTE4, 0x00);
        let decoded2 = EcDecodedStatus::from_registers(&regs);
        assert_eq!(decoded2.touchpad_enabled, Some(true));
    }

    #[test]
    fn test_smapc_table_from_bytes() {
        let short = [0u8; 8];
        assert_eq!(SmapcTable::from_bytes(&short), None);

        let raw = [140u8, 165, 250, 5, 0, 25, 87, 115, 45, 0, 0, 0];
        let parsed = SmapcTable::from_bytes(&raw).expect("valid 12-byte SMAPCTable");
        assert_eq!(
            parsed,
            SmapcTable {
                pl1_w: 140,
                pl2_w: 165,
                pl4_w: 250,
                tcc_offset: 5,
                configurable_tgp_w: 0,
                dynamic_boost_w: 25,
                target_temperature_c: 87,
                default_tgp_w: 115,
                dynamic_boost_cpu_tdp_w: 45,
            }
        );
    }

    #[test]
    fn test_nvram_summary_decode_and_hex_dump() {
        let short = vec![0u8; 50];
        assert_eq!(NvramSummary::decode_sequential(&short), None);

        let mut raw = vec![0u8; NVRAM_EXPECTED_SIZE];
        raw[0..4].copy_from_slice(&0x142C_1D05u32.to_le_bytes());
        raw[4..6].copy_from_slice(&0x1234u16.to_le_bytes());
        raw[6] = 16; // ProjectID
        raw[7] = 1;  // KeyboardType
        raw[13] = 1; // ColorCalibrationSupport
        raw[47] = 2; // PowerMode
        raw[48] = 1; // BatteryLimitation
        raw[49] = 80; // ChargeMaximumLimit
        raw[50] = 75; // ChargeMinimumLimit
        raw[67] = 23; // APVersionCheck
        raw[93] = 1; // ApExistFlag
        raw[94] = 1; // ACRecoverySupport
        raw[95] = 0; // ACRecoveryStatus
        raw[97] = 1; // ApUseFlag
        raw[98] = 4; // OemDisplayMode (IntelHybrid)
        raw[102] = 0;
        raw[103] = 1; // FnKeyStatus (aligned)
        raw[104..108].copy_from_slice(&0x14F1_1F87u32.to_le_bytes());

        let summary = NvramSummary::decode_sequential(&raw).expect("valid 180B NVRAM buffer");
        assert_eq!(summary.oem_board_ssid, 0x142C_1D05);
        assert_eq!(summary.support_byte, 0x1234);
        assert_eq!(summary.project_id, 16);
        assert_eq!(summary.ap_version_check, 23);
        assert_eq!(summary.oem_display_mode, OemDisplayMode::IntelHybrid);
        assert_eq!(summary.fn_key_status_aligned, 1);
        assert_eq!(summary.audio_codec_id, 0x14F1_1F87);

        let dump = format_hex_dump(&raw[..20]);
        assert!(dump.contains("0x0000:"), "dump must contain 0x0000 offset: {dump}");
        assert!(dump.contains("0x0010:"), "dump must contain 0x0010 offset: {dump}");
    }
}
