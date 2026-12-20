//! Native Windows NVML loader and kernel-level D3cold zero-wakeup detection.
//! Avoids spawning `nvidia-smi.exe` subprocesses on periodic telemetry polling.

#[cfg(not(windows))]
use crate::core::gpu::GpuInfo;
#[cfg(not(windows))]
use crate::error::Result;

/// Returns true when a Win32 `DEVICE_POWER_STATE` represents D3 (`PowerDeviceD3 = 4`).
pub const fn is_d3_power_state(power_state: i32) -> bool {
    power_state == 4
}

/// Returns true if a Windows PnP device instance ID belongs to an NVIDIA PCI display adapter.
pub fn is_nvidia_display_instance(instance_id: &str) -> bool {
    instance_id.to_ascii_uppercase().starts_with("PCI\\VEN_10DE&")
}

#[cfg(windows)]
mod win_nvml {
    use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use std::ptr::null_mut;
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GETIDLIST_FILTER_CLASS, CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW,
        CM_Get_Device_ID_List_SizeW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
    };
    use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_PowerData, DEVPROPTYPE};
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Power::CM_POWER_DATA;

    use crate::backend::windows::devices::parse_multi_sz_utf16;
    use crate::core::gpu::{GpuInfo, NvidiaSmiDriver};
    use crate::error::{MechrevoError, Result};

    use super::{is_d3_power_state, is_nvidia_display_instance};

    const CLASS_GUID_DISPLAY: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
    const NVML_SUCCESS: c_int = 0;
    const NVML_TEMPERATURE_GPU: c_int = 0;
    const NVML_CLOCK_GRAPHICS: c_int = 0;
    const NVML_CLOCK_MEM: c_int = 2;

    type NvmlDevice = *mut c_void;
    type NvmlInitFn = unsafe extern "C" fn() -> c_int;
    type NvmlGetHandleFn = unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> c_int;
    type NvmlGetNameFn = unsafe extern "C" fn(NvmlDevice, *mut c_char, c_uint) -> c_int;
    type NvmlGetTempFn = unsafe extern "C" fn(NvmlDevice, c_int, *mut c_uint) -> c_int;
    type NvmlGetU32Fn = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> c_int;
    type NvmlGetConstraintsFn = unsafe extern "C" fn(NvmlDevice, *mut c_uint, *mut c_uint) -> c_int;
    type NvmlGetClockFn = unsafe extern "C" fn(NvmlDevice, c_int, *mut c_uint) -> c_int;

    struct NvmlApi {
        // Keep the module loaded for process lifetime alongside resolved function pointers.
        _module: HMODULE,
        get_handle: NvmlGetHandleFn,
        get_name: NvmlGetNameFn,
        get_temp: NvmlGetTempFn,
        get_enforced_pl: Option<NvmlGetU32Fn>,
        get_pl: Option<NvmlGetU32Fn>,
        get_default_pl: Option<NvmlGetU32Fn>,
        get_pl_constraints: Option<NvmlGetConstraintsFn>,
        get_clock: Option<NvmlGetClockFn>,
    }

    // SAFETY: NVML v2 API functions are documented thread-safe once `nvmlInit_v2` succeeds.
    unsafe impl Send for NvmlApi {}
    // SAFETY: NVML v2 API functions are documented thread-safe once `nvmlInit_v2` succeeds.
    unsafe impl Sync for NvmlApi {}

    struct GpuMetaCache {
        name: String,
        max_power_limit_w: f64,
    }

    static NV_INSTANCE_ID: OnceLock<Option<String>> = OnceLock::new();
    static NVML_API: OnceLock<Option<NvmlApi>> = OnceLock::new();
    static GPU_META: OnceLock<Mutex<GpuMetaCache>> = OnceLock::new();

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn meta_cache() -> &'static Mutex<GpuMetaCache> {
        GPU_META.get_or_init(|| {
            Mutex::new(GpuMetaCache {
                name: "NVIDIA Discrete GPU (D3cold)".to_string(),
                max_power_limit_w: 140.0,
            })
        })
    }

    fn cached_meta() -> (String, f64) {
        meta_cache()
            .lock()
            .map(|g| (g.name.clone(), g.max_power_limit_w))
            .unwrap_or_else(|_| ("NVIDIA Discrete GPU (D3cold)".to_string(), 140.0))
    }

    fn update_cached_meta(name: &str, max_pl_w: f64) {
        if let Ok(mut g) = meta_cache().lock() {
            if !name.is_empty() {
                g.name = name.to_string();
            }
            if max_pl_w > 0.0 {
                g.max_power_limit_w = max_pl_w;
            }
        }
    }

    fn find_nvidia_display_instance() -> Option<&'static str> {
        NV_INSTANCE_ID
            .get_or_init(|| {
                let guid_w = to_wide_null(CLASS_GUID_DISPLAY);
                let mut list_len: u32 = 0;
                // SAFETY: Querying UTF-16 length for display adapter class device IDs.
                let cr_sz = unsafe {
                    CM_Get_Device_ID_List_SizeW(
                        &raw mut list_len,
                        guid_w.as_ptr(),
                        CM_GETIDLIST_FILTER_CLASS,
                    )
                };
                if cr_sz != CR_SUCCESS || list_len <= 1 {
                    return None;
                }
                let mut buf = vec![0u16; list_len as usize];
                // SAFETY: `buf` holds `list_len` UTF-16 units as reported above.
                let cr_list = unsafe {
                    CM_Get_Device_ID_ListW(
                        guid_w.as_ptr(),
                        buf.as_mut_ptr(),
                        list_len,
                        CM_GETIDLIST_FILTER_CLASS,
                    )
                };
                if cr_list != CR_SUCCESS {
                    return None;
                }
                parse_multi_sz_utf16(&buf)
                    .into_iter()
                    .find(|id| is_nvidia_display_instance(id))
            })
            .as_deref()
    }

    /// Queries the kernel PnP manager for the NVIDIA GPU's current device power state
    /// without waking the GPU from D3cold.
    pub fn is_nvidia_gpu_d3_suspended() -> bool {
        let Some(instance_id) = find_nvidia_display_instance() else {
            return false;
        };
        let id_w = to_wide_null(instance_id);
        let mut devinst: u32 = 0;
        // SAFETY: `id_w` is NUL-terminated UTF-16; locates an active present devnode.
        let cr_loc = unsafe {
            CM_Locate_DevNodeW(&raw mut devinst, id_w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL)
        };
        if cr_loc != CR_SUCCESS {
            return false;
        }

        let mut prop_type: DEVPROPTYPE = 0;
        let power_data_key = DEVPKEY_Device_PowerData;
        let mut buf = [0u8; std::mem::size_of::<CM_POWER_DATA>() + 16];
        let mut buf_size = u32::try_from(buf.len()).unwrap_or(0);
        // SAFETY: Reading `DEVPKEY_Device_PowerData` into a sized stack buffer.
        let cr_prop = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                &raw const power_data_key,
                &raw mut prop_type,
                buf.as_mut_ptr(),
                &raw mut buf_size,
                0,
            )
        };
        if cr_prop != CR_SUCCESS || (buf_size as usize) < std::mem::size_of::<CM_POWER_DATA>() {
            return false;
        }

        // SAFETY: `buf_size` verified >= size of `CM_POWER_DATA`.
        let power_data = unsafe { buf.as_ptr().cast::<CM_POWER_DATA>().read_unaligned() };
        is_d3_power_state(power_data.PD_MostRecentPowerState)
    }

    fn load_nvml() -> Option<&'static NvmlApi> {
        NVML_API
            .get_or_init(|| {
                let candidates = [
                    "nvml.dll".to_string(),
                    format!(
                        r"{}\NVIDIA Corporation\NVSMI\nvml.dll",
                        std::env::var("ProgramFiles")
                            .unwrap_or_else(|_| r"C:\Program Files".to_string())
                    ),
                ];

                let mut loaded: HMODULE = null_mut();
                for path in candidates {
                    let wide = to_wide_null(&path);
                    // SAFETY: `wide` is NUL-terminated UTF-16 DLL path.
                    let hmod = unsafe { LoadLibraryW(wide.as_ptr()) };
                    if !hmod.is_null() {
                        loaded = hmod;
                        break;
                    }
                }
                if loaded.is_null() {
                    return None;
                }

                struct TempModule(HMODULE);
                impl Drop for TempModule {
                    fn drop(&mut self) {
                        if !self.0.is_null() {
                            // SAFETY: Releases `loaded` if symbol resolution or `nvmlInit_v2` fails.
                            unsafe {
                                let _ = FreeLibrary(self.0);
                            }
                        }
                    }
                }
                let loaded_guard = TempModule(loaded);

                // SAFETY: Resolving documented NVML C ABI exports from a valid loaded `nvml.dll`.
                unsafe {
                    let init_ptr = GetProcAddress(loaded, c"nvmlInit_v2".as_ptr().cast())?;
                    let init_fn: NvmlInitFn = std::mem::transmute(init_ptr);
                    if init_fn() != NVML_SUCCESS {
                        return None;
                    }

                    let get_handle: NvmlGetHandleFn = std::mem::transmute(GetProcAddress(
                        loaded,
                        c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast(),
                    )?);
                    let get_name: NvmlGetNameFn = std::mem::transmute(GetProcAddress(
                        loaded,
                        c"nvmlDeviceGetName".as_ptr().cast(),
                    )?);
                    let get_temp: NvmlGetTempFn = std::mem::transmute(GetProcAddress(
                        loaded,
                        c"nvmlDeviceGetTemperature".as_ptr().cast(),
                    )?);
                    let get_enforced_pl =
                        GetProcAddress(loaded, c"nvmlDeviceGetEnforcedPowerLimit".as_ptr().cast())
                            .map(|p| std::mem::transmute::<_, NvmlGetU32Fn>(p));
                    let get_pl =
                        GetProcAddress(loaded, c"nvmlDeviceGetPowerManagementLimit".as_ptr().cast())
                            .map(|p| std::mem::transmute::<_, NvmlGetU32Fn>(p));
                    let get_default_pl = GetProcAddress(
                        loaded,
                        c"nvmlDeviceGetPowerManagementDefaultLimit".as_ptr().cast(),
                    )
                    .map(|p| std::mem::transmute::<_, NvmlGetU32Fn>(p));
                    let get_pl_constraints = GetProcAddress(
                        loaded,
                        c"nvmlDeviceGetPowerManagementLimitConstraints".as_ptr().cast(),
                    )
                    .map(|p| std::mem::transmute::<_, NvmlGetConstraintsFn>(p));
                    let get_clock = GetProcAddress(loaded, c"nvmlDeviceGetClockInfo".as_ptr().cast())
                        .map(|p| std::mem::transmute::<_, NvmlGetClockFn>(p));

                    // Keep the module loaded for process lifetime alongside resolved function pointers.
                    std::mem::forget(loaded_guard);

                    Some(NvmlApi {
                        _module: loaded,
                        get_handle,
                        get_name,
                        get_temp,
                        get_enforced_pl,
                        get_pl,
                        get_default_pl,
                        get_pl_constraints,
                        get_clock,
                    })
                }
            })
            .as_ref()
    }

    fn query_via_nvml(api: &NvmlApi) -> Result<GpuInfo> {
        let mut device: NvmlDevice = null_mut();
        // SAFETY: `device` receives the opaque handle for GPU index 0.
        if unsafe { (api.get_handle)(0, &raw mut device) } != NVML_SUCCESS || device.is_null() {
            return Err(MechrevoError::HardwareInterface(
                "nvmlDeviceGetHandleByIndex_v2(0) failed".to_string(),
            ));
        }

        let mut name_buf = [0u8; 128];
        // SAFETY: Writing NUL-terminated ASCII name into `name_buf`.
        let name = if unsafe {
            (api.get_name)(
                device,
                name_buf.as_mut_ptr().cast::<c_char>(),
                u32::try_from(name_buf.len()).unwrap_or(128),
            )
        } == NVML_SUCCESS
        {
            CStr::from_bytes_until_nul(&name_buf)
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "NVIDIA Discrete GPU".to_string())
        } else {
            "NVIDIA Discrete GPU".to_string()
        };

        let mut temp_c: c_uint = 0;
        // SAFETY: Querying GPU die temperature in Celsius.
        let temperature_c = if unsafe {
            (api.get_temp)(device, NVML_TEMPERATURE_GPU, &raw mut temp_c)
        } == NVML_SUCCESS
        {
            i32::try_from(temp_c).unwrap_or(0)
        } else {
            0
        };

        let read_mw_as_w = |func: Option<NvmlGetU32Fn>| -> f64 {
            let Some(f) = func else {
                return 0.0;
            };
            let mut mw: c_uint = 0;
            // SAFETY: Valid NVML device handle and output pointer.
            if unsafe { f(device, &raw mut mw) } == NVML_SUCCESS {
                f64::from(mw) / 1000.0
            } else {
                0.0
            }
        };

        let requested_pl = read_mw_as_w(api.get_pl);
        let enforced_pl = read_mw_as_w(api.get_enforced_pl);
        let default_pl = read_mw_as_w(api.get_default_pl);
        let max_pl = if let Some(f) = api.get_pl_constraints {
            let mut min_mw: c_uint = 0;
            let mut max_mw: c_uint = 0;
            // SAFETY: Valid NVML device handle and output pointers.
            if unsafe { f(device, &raw mut min_mw, &raw mut max_mw) } == NVML_SUCCESS && max_mw > 0 {
                f64::from(max_mw) / 1000.0
            } else {
                140.0
            }
        } else {
            140.0
        };

        let current_pl = if requested_pl > 0.0 {
            requested_pl
        } else if enforced_pl > 0.0 {
            enforced_pl
        } else if default_pl > 0.0 {
            default_pl
        } else {
            max_pl
        };

        update_cached_meta(&name, max_pl);

        Ok(GpuInfo {
            name,
            current_power_limit_w: current_pl,
            max_power_limit_w: max_pl,
            temperature_c,
            is_suspended: false,
            dynamic_boost_active: None,
        })
    }

    /// Queries GPU telemetry with kernel D3cold zero-wakeup protection and in-process NVML.
    /// Falls back to a single `nvidia-smi` call only if `nvml.dll` is unavailable.
    pub fn query_windows_gpu_info() -> Result<GpuInfo> {
        if is_nvidia_gpu_d3_suspended() {
            let (name, max_pl) = cached_meta();
            return Ok(GpuInfo {
                name,
                current_power_limit_w: 0.0,
                max_power_limit_w: max_pl,
                temperature_c: 0,
                is_suspended: true,
                dynamic_boost_active: None,
            });
        }

        if let Some(api) = load_nvml() {
            if let Ok(info) = query_via_nvml(api) {
                return Ok(info);
            }
        }

        NvidiaSmiDriver::default().get_gpu_info()
    }

    /// Queries NVIDIA graphics and memory clocks via in-process NVML without waking D3cold GPUs.
    pub fn query_windows_gpu_clocks() -> Option<(u32, u32)> {
        if is_nvidia_gpu_d3_suspended() {
            return None;
        }
        let api = load_nvml()?;
        let get_clock = api.get_clock?;
        let mut device: NvmlDevice = null_mut();
        // SAFETY: `device` receives handle for GPU index 0.
        if unsafe { (api.get_handle)(0, &raw mut device) } != NVML_SUCCESS || device.is_null() {
            return None;
        }
        let mut core_mhz: c_uint = 0;
        let mut mem_mhz: c_uint = 0;
        // SAFETY: Querying graphics and memory clocks via NVML.
        let ok_core = unsafe { get_clock(device, NVML_CLOCK_GRAPHICS, &raw mut core_mhz) } == NVML_SUCCESS;
        let ok_mem = unsafe { get_clock(device, NVML_CLOCK_MEM, &raw mut mem_mhz) } == NVML_SUCCESS;
        if ok_core && ok_mem {
            Some((core_mhz, mem_mhz))
        } else {
            None
        }
    }
}

#[cfg(windows)]
pub use win_nvml::{query_windows_gpu_clocks, query_windows_gpu_info};

#[cfg(not(windows))]
pub fn query_windows_gpu_info() -> Result<GpuInfo> {
    Err(crate::error::MechrevoError::HardwareInterface(
        "Windows NVML backend is only supported on Windows".to_string(),
    ))
}

#[cfg(not(windows))]
pub fn query_windows_gpu_clocks() -> Option<(u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nvml_d3_power_state_and_pci_id_filter() {
        assert!(!is_d3_power_state(1)); // PowerDeviceD0
        assert!(!is_d3_power_state(2)); // PowerDeviceD1
        assert!(!is_d3_power_state(3)); // PowerDeviceD2
        assert!(is_d3_power_state(4)); // PowerDeviceD3

        assert!(is_nvidia_display_instance(
            r"PCI\VEN_10DE&DEV_28E0&SUBSYS_139A1D05&REV_A1\4&1234&0&0008"
        ));
        assert!(is_nvidia_display_instance(r"pci\ven_10de&dev_28e0\1"));
        assert!(!is_nvidia_display_instance(r"PCI\VEN_8086&DEV_A788\3&1"));
        assert!(!is_nvidia_display_instance("ROOT\\BASICDISPLAY\\0000"));
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_nvml_live_readonly_smoke() {
        // Must execute cleanly without panicking (either suspended D3cold, live NVML, or Err if no GPU).
        let _ = query_windows_gpu_info();
    }
}
