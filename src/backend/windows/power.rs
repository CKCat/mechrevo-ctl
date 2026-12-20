//! Windows platform operations: power status, overlay scheme, CPU thermal, chassis, GPU, and GCUBridge guard.

use crate::core::gpu::GpuInfo;
use crate::error::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinPowerSnapshot {
    pub ac_online: bool,
    pub battery_percent: Option<u32>,
    pub battery_status: String,
}

/// Abstracts Win32 system telemetry and power-overlay APIs for unit-testable `WindowsBackend`.
pub trait WinPlatformOps: Send + Sync {
    fn power_status(&self) -> Result<WinPowerSnapshot>;
    fn set_power_overlay(&self, mode: &str) -> Result<()>;
    fn cpu_temp_c(&self) -> Option<i32>;
    fn chassis_name(&self) -> String;
    fn gpu_info(&self) -> Result<GpuInfo>;
}

#[cfg(windows)]
mod win_ops {
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{
        ERROR_SUCCESS, FALSE, FreeLibrary, GetLastError, HMODULE,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_LONG, PdhAddEnglishCounterW, PdhCloseQuery,
        PdhCollectQueryData, PdhGetFormattedCounterValue, PdhOpenQueryW,
    };
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_HANDLE,
        SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS,
    };

    use crate::backend::windows::nvml::query_windows_gpu_info;
    use crate::core::gpu::GpuInfo;
    use crate::error::{MechrevoError, Result};

    use super::{WinPlatformOps, WinPowerSnapshot};

    // Windows Power Mode Overlay GUIDs (verified from PowerPlanSetting.cs).
    const GUID_OVERLAY_OFFICE: GUID = GUID {
        data1: 0x961c_c777,
        data2: 0x2547,
        data3: 0x4f9d,
        data4: [0x81, 0x74, 0x7d, 0x86, 0x18, 0x1b, 0x8a, 0x7a],
    };
    const GUID_OVERLAY_BALANCED: GUID = GUID {
        data1: 0x3af9_b8d9,
        data2: 0x7c97,
        data3: 0x431d,
        data4: [0xad, 0x78, 0x34, 0xa8, 0xbf, 0xea, 0x43, 0x9f],
    };
    const GUID_OVERLAY_TURBO: GUID = GUID {
        data1: 0xded5_74b5,
        data2: 0x45a0,
        data3: 0x4f42,
        data4: [0x87, 0x37, 0x46, 0x34, 0x5c, 0x09, 0xc2, 0x38],
    };

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedModule(HMODULE);

    impl Drop for OwnedModule {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was successfully obtained from `LoadLibraryW`.
                unsafe {
                    FreeLibrary(self.0);
                }
            }
        }
    }

    struct OwnedPdhQuery(isize);

    impl Drop for OwnedPdhQuery {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` was returned by `PdhOpenQueryW`.
                unsafe {
                    PdhCloseQuery(self.0);
                }
            }
        }
    }

    struct OwnedHkey(HKEY);

    impl Drop for OwnedHkey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was opened via `RegOpenKeyExW`.
                unsafe {
                    RegCloseKey(self.0);
                }
            }
        }
    }

    struct OwnedScHandle(SC_HANDLE);

    impl Drop for OwnedScHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was opened via `OpenSCManagerW` or `OpenServiceW`.
                unsafe {
                    CloseServiceHandle(self.0);
                }
            }
        }
    }

    struct CachedPdhQuery {
        query: OwnedPdhQuery,
        counter: isize,
    }

    // SAFETY: Access to `CachedPdhQuery` is serialized under a global `Mutex`.
    unsafe impl Send for CachedPdhQuery {}

    static PDH_THERMAL: OnceLock<Mutex<Option<CachedPdhQuery>>> = OnceLock::new();
    static CHASSIS_NAME: OnceLock<String> = OnceLock::new();

    impl CachedPdhQuery {
        fn open() -> Option<Self> {
            let mut query: isize = 0;
            // SAFETY: `query` receives valid PDH query handle; owned by `OwnedPdhQuery`.
            let open_status = unsafe { PdhOpenQueryW(null(), 0, &raw mut query) };
            if open_status != 0 || query == 0 {
                return None;
            }
            let owned = OwnedPdhQuery(query);

            let candidates = [
                r"\Thermal Zone Information(\_TZ.TZ00)\Temperature",
                r"\Thermal Zone Information(\_SB.ECTZ)\Temperature",
            ];
            let mut counter: isize = 0;
            for path in candidates {
                let wide_path = to_wide_null(path);
                // SAFETY: `owned.0` is open and `wide_path` is null-terminated UTF-16.
                if unsafe { PdhAddEnglishCounterW(owned.0, wide_path.as_ptr(), 0, &raw mut counter) }
                    == 0
                {
                    return Some(Self {
                        query: owned,
                        counter,
                    });
                }
            }
            None
        }

        fn sample_celsius(&self) -> Option<i32> {
            // SAFETY: `self.query.0` has an active counter registered on open.
            if unsafe { PdhCollectQueryData(self.query.0) } != 0 {
                return None;
            }
            // SAFETY: `PDH_FMT_COUNTERVALUE` is a POD C union.
            let mut value: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
            // SAFETY: `self.counter` belongs to `self.query.0`.
            if unsafe {
                PdhGetFormattedCounterValue(self.counter, PDH_FMT_LONG, null_mut(), &raw mut value)
            } != 0
            {
                return None;
            }
            // SAFETY: Reading `longValue` after requesting `PDH_FMT_LONG`.
            let kelvin = unsafe { value.Anonymous.longValue };
            if (250..=420).contains(&kelvin) {
                Some(kelvin - 273)
            } else {
                None
            }
        }
    }

    fn read_chassis_name_from_registry() -> String {
        let subkey = to_wide_null(r"HARDWARE\DESCRIPTION\System\BIOS");
        let mut hkey: HKEY = null_mut();
        // SAFETY: `subkey` is null-terminated UTF-16; `hkey` is closed by `OwnedHkey`.
        let open_res = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &raw mut hkey,
            )
        };
        if open_res != ERROR_SUCCESS || hkey.is_null() {
            return "MECHREVO Laptop".to_string();
        }
        let _key_guard = OwnedHkey(hkey);

        let value_name = to_wide_null("SystemProductName");
        let mut value_type: u32 = 0;
        let mut buf = [0u16; 128];
        let mut byte_len = std::mem::size_of_val(&buf) as u32;
        // SAFETY: `buf` provides `byte_len` bytes of storage for the UTF-16 string query.
        let query_res = unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                null(),
                &raw mut value_type,
                buf.as_mut_ptr().cast::<u8>(),
                &raw mut byte_len,
            )
        };
        if query_res != ERROR_SUCCESS || value_type != REG_SZ {
            return "MECHREVO Laptop".to_string();
        }

        let word_len = (byte_len as usize / 2).min(buf.len());
        let decoded = String::from_utf16_lossy(&buf[..word_len]);
        let trimmed = decoded.trim_end_matches('\0').trim();
        if trimmed.is_empty() {
            "MECHREVO Laptop".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Production Win32 implementation of `WinPlatformOps`.
    pub struct LiveWinPlatformOps;

    impl WinPlatformOps for LiveWinPlatformOps {
        fn power_status(&self) -> Result<WinPowerSnapshot> {
            let mut sps = SYSTEM_POWER_STATUS {
                ACLineStatus: 255,
                BatteryFlag: 255,
                BatteryLifePercent: 255,
                SystemStatusFlag: 0,
                BatteryLifeTime: 0,
                BatteryFullLifeTime: 0,
            };
            // SAFETY: `sps` is an initialized `SYSTEM_POWER_STATUS` passed by mutable pointer.
            let ok = unsafe { GetSystemPowerStatus(&raw mut sps) };
            if ok == FALSE {
                // SAFETY: `GetLastError` reads error set by `GetSystemPowerStatus`.
                let err = unsafe { GetLastError() };
                return Err(MechrevoError::HardwareInterface(format!(
                    "GetSystemPowerStatus failed (Win32 error {err})"
                )));
            }

            let ac_online = sps.ACLineStatus != 0;
            let battery_percent = if sps.BatteryLifePercent <= 100 {
                Some(u32::from(sps.BatteryLifePercent))
            } else {
                None
            };
            let battery_status = if !ac_online {
                "Discharging".to_string()
            } else if (sps.BatteryFlag & 0x08) != 0 {
                "Charging".to_string()
            } else if battery_percent == Some(100) {
                "Full".to_string()
            } else {
                "Not charging".to_string()
            };

            Ok(WinPowerSnapshot {
                ac_online,
                battery_percent,
                battery_status,
            })
        }

        fn set_power_overlay(&self, mode: &str) -> Result<()> {
            let guid = match mode.trim().to_lowercase().as_str() {
                "office" => GUID_OVERLAY_OFFICE,
                "turbo" => GUID_OVERLAY_TURBO,
                _ => GUID_OVERLAY_BALANCED,
            };

            let dll_name = to_wide_null("powrprof.dll");
            // SAFETY: `dll_name` is null-terminated UTF-16; returned handle is owned and freed by `OwnedModule`.
            let hmod = unsafe { LoadLibraryW(dll_name.as_ptr()) };
            if hmod.is_null() {
                // SAFETY: `GetLastError` reads error set by `LoadLibraryW`.
                let err = unsafe { GetLastError() };
                return Err(MechrevoError::HardwareInterface(format!(
                    "Failed to load powrprof.dll (Win32 error {err})"
                )));
            }
            let _module = OwnedModule(hmod);

            // SAFETY: `hmod` is valid and symbol name is a valid null-terminated C string.
            let proc_addr = unsafe {
                GetProcAddress(hmod, c"PowerSetActiveOverlayScheme".as_ptr().cast())
            };
            let Some(func_ptr) = proc_addr else {
                return Err(MechrevoError::HardwareInterface(
                    "PowerSetActiveOverlayScheme export not found in powrprof.dll".to_string(),
                ));
            };

            type OverlayFn = unsafe extern "system" fn(*const GUID) -> u32;
            // SAFETY: `PowerSetActiveOverlayScheme` takes `*const GUID` using `stdcall`/`system` ABI and returns `u32`.
            let func: OverlayFn = unsafe { std::mem::transmute(func_ptr) };
            // SAFETY: `guid` is a valid stack-allocated `GUID` reference for the duration of the call.
            let status = unsafe { func(&raw const guid) };
            if status != ERROR_SUCCESS {
                return Err(MechrevoError::HardwareInterface(format!(
                    "PowerSetActiveOverlayScheme failed with status {status}"
                )));
            }
            Ok(())
        }

        fn cpu_temp_c(&self) -> Option<i32> {
            let slot = PDH_THERMAL.get_or_init(|| Mutex::new(None));
            let mut guard = slot.lock().ok()?;
            if guard.is_none() {
                *guard = CachedPdhQuery::open();
            }
            let sample = guard.as_ref()?.sample_celsius();
            if sample.is_none() {
                // Drop handle so the next poll re-initializes if the counter became invalid.
                *guard = None;
            }
            sample
        }

        fn chassis_name(&self) -> String {
            CHASSIS_NAME
                .get_or_init(read_chassis_name_from_registry)
                .clone()
        }

        fn gpu_info(&self) -> Result<GpuInfo> {
            query_windows_gpu_info()
        }
    }

    /// Checks whether the official OEM `GCUBridge` Windows Service is currently running.
    /// Used as a hard guard so two background daemons never race on EC registers.
    pub fn is_gcu_bridge_running() -> bool {
        // SAFETY: Opening local SCM with read-only connect access; handle wrapped in `OwnedScHandle`.
        let scm = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
        if scm.is_null() {
            return false;
        }
        let _scm_guard = OwnedScHandle(scm);

        let svc_name = to_wide_null("GCUBridge");
        // SAFETY: `scm` is valid and `svc_name` is null-terminated UTF-16.
        let svc = unsafe { OpenServiceW(scm, svc_name.as_ptr(), SERVICE_QUERY_STATUS) };
        if svc.is_null() {
            return false;
        }
        let _svc_guard = OwnedScHandle(svc);

        let mut status = SERVICE_STATUS {
            dwServiceType: 0,
            dwCurrentState: 0,
            dwControlsAccepted: 0,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: 0,
        };
        // SAFETY: `svc` is valid and `status` is initialized stack storage.
        let ok = unsafe { QueryServiceStatus(svc, &raw mut status) };
        ok != FALSE && status.dwCurrentState == SERVICE_RUNNING
    }
}

#[cfg(windows)]
pub use win_ops::{LiveWinPlatformOps, is_gcu_bridge_running};

#[cfg(not(windows))]
pub fn is_gcu_bridge_running() -> bool {
    false
}
