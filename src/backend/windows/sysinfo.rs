//! On-demand system hardware inventory collector (CPU, GPU, RAM, and NVMe/SSD SMART).
//! Never called from background polling loops; invoked only when requested by CLI or GUI.

#[cfg(not(windows))]
use crate::backend::SystemHardwareInfo;
#[cfg(not(windows))]
use crate::error::Result;

/// Parses 512-byte NVMe SMART / Health Information log page (LID 0x02) for
/// Power Cycles (bytes 112..128) and Power On Hours (bytes 128..144).
pub fn parse_nvme_smart_log(log: &[u8]) -> Option<(u64, u64)> {
    if log.len() < 144 {
        return None;
    }
    let cycles_bytes: [u8; 16] = log[112..128].try_into().ok()?;
    let hours_bytes: [u8; 16] = log[128..144].try_into().ok()?;

    let power_cycles_u128 = u128::from_le_bytes(cycles_bytes);
    let power_on_hours_u128 = u128::from_le_bytes(hours_bytes);

    let cycles = u64::try_from(power_cycles_u128).unwrap_or(u64::MAX);
    let hours = u64::try_from(power_on_hours_u128).unwrap_or(u64::MAX);
    Some((cycles, hours))
}

/// Formats total power-on hours as `"<days> 日 <hours> 时"`.
pub fn format_power_on_hours(total_hours: u64) -> String {
    let days = total_hours / 24;
    let rem = total_hours % 24;
    format!("{days} 日 {rem} 时")
}

/// Parses `nvidia-smi --query-gpu=clocks.gr,clocks.mem --format=csv,noheader,nounits`.
pub fn parse_nvidia_clocks(stdout: &str) -> Option<(u32, u32)> {
    let line = stdout.lines().next()?.trim();
    let mut parts = line.split(',');
    let core = parts.next()?.trim().parse::<u32>().ok()?;
    let mem = parts.next()?.trim().parse::<u32>().ok()?;
    Some((core, mem))
}

/// Maps Windows `STORAGE_BUS_TYPE` integer codes to human-readable bus strings.
pub fn bus_type_label(bus_type: i32) -> &'static str {
    match bus_type {
        17 => "NVM Express",
        11 => "SATA",
        10 => "SAS",
        7 => "USB",
        1 => "SCSI",
        3 => "ATA",
        8 => "RAID",
        _ => "Storage",
    }
}

#[cfg(windows)]
mod win_sysinfo {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, FALSE, GENERIC_READ, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW, EnumDisplayDevicesW,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, PropertyStandardQuery, ProtocolTypeNvme,
        STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY, STORAGE_PROTOCOL_DATA_DESCRIPTOR,
        STORAGE_PROTOCOL_SPECIFIC_DATA, StorageAdapterProtocolSpecificProperty,
        StorageDeviceProperty, StorageDeviceProtocolSpecificProperty,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_SZ, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    };
    use windows_sys::Win32::System::SystemInformation::{
        GROUP_AFFINITY, GetLogicalProcessorInformationEx, GlobalMemoryStatusEx, MEMORYSTATUSEX,
        RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };

    use crate::backend::{CpuHardwareInfo, StorageDiskInfo, SystemHardwareInfo};
    use crate::error::Result;

    use super::{bus_type_label, parse_nvidia_clocks, parse_nvme_smart_log};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const NVME_LOG_PAGE_HEALTH_INFO: u32 = 0x02;
    const NVME_HEALTH_LOG_BYTES: usize = 512;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn utf16_slice_to_string(slice: &[u16]) -> String {
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..end]).trim().to_string()
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` was opened via `CreateFileW`.
                unsafe {
                    CloseHandle(self.0);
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

    fn read_cpu_registry_info() -> (String, Option<u32>) {
        let subkey = to_wide_null(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let mut hkey: HKEY = null_mut();
        // SAFETY: `subkey` is NUL-terminated UTF-16; `hkey` receives the opened key.
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &raw mut hkey,
            )
        };
        if rc != 0 || hkey.is_null() {
            return ("Unknown CPU".to_string(), None);
        }
        let _guard = OwnedHkey(hkey);

        let name = read_reg_sz(hkey, "ProcessorNameString")
            .unwrap_or_else(|| "Unknown CPU".to_string());
        let base_mhz = read_reg_dword(hkey, "~MHz");
        (name, base_mhz)
    }

    fn read_reg_sz(hkey: HKEY, name: &str) -> Option<String> {
        let val_w = to_wide_null(name);
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        // SAFETY: Querying string byte size from an open `HKEY`.
        let q1 = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                null_mut(),
                &raw mut ty,
                null_mut(),
                &raw mut len,
            )
        };
        if q1 != 0 || ty != REG_SZ || len == 0 || len > 1024 {
            return None;
        }
        let words = usize::try_from(len).ok()?.div_ceil(2);
        let mut buf = vec![0u16; words];
        // SAFETY: Reading UTF-16 registry string into `buf` of size `len` bytes.
        let q2 = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                null_mut(),
                &raw mut ty,
                buf.as_mut_ptr().cast::<u8>(),
                &raw mut len,
            )
        };
        if q2 != 0 {
            return None;
        }
        let s = utf16_slice_to_string(&buf);
        if s.is_empty() { None } else { Some(s) }
    }

    fn read_reg_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let val_w = to_wide_null(name);
        let mut ty: u32 = 0;
        let mut val: u32 = 0;
        let mut len = u32::try_from(std::mem::size_of::<u32>()).ok()?;
        // SAFETY: Reading a 4-byte `REG_DWORD` into `val`.
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                null_mut(),
                &raw mut ty,
                (&raw mut val).cast::<u8>(),
                &raw mut len,
            )
        };
        if rc == 0 && ty == REG_DWORD {
            Some(val)
        } else {
            None
        }
    }

    fn query_cpu_topology() -> (u32, u32) {
        let mut len: u32 = 0;
        // SAFETY: First call queries required byte size for `RelationProcessorCore`.
        unsafe {
            GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &raw mut len);
        }
        // SAFETY: Reading `GetLastError` after length probe.
        if len == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            let logical = std::thread::available_parallelism()
                .map(|n| u32::try_from(n.get()).unwrap_or(1))
                .unwrap_or(1);
            return (logical, logical);
        }

        let mut buf = vec![0u8; len as usize];
        // SAFETY: `buf` holds `len` bytes matching the preceding size query.
        let ok = unsafe {
            GetLogicalProcessorInformationEx(
                RelationProcessorCore,
                buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>(),
                &raw mut len,
            )
        };
        if ok == FALSE {
            let logical = std::thread::available_parallelism()
                .map(|n| u32::try_from(n.get()).unwrap_or(1))
                .unwrap_or(1);
            return (logical, logical);
        }

        let valid_len = (len as usize).min(buf.len());
        let mut offset = 0usize;
        let mut physical_cores = 0u32;
        let mut logical_processors = 0u32;

        // Loop only requires the 8-byte header (`Relationship` + `Size`) because variable-length
        // `RelationProcessorCore` records (48 bytes) are smaller than the full union size.
        while offset + 8 <= valid_len {
            let relationship = i32::from_ne_bytes(
                buf[offset..offset + 4].try_into().unwrap_or([0; 4]),
            );
            let entry_size = u32::from_ne_bytes(
                buf[offset + 4..offset + 8].try_into().unwrap_or([0; 4]),
            ) as usize;
            if entry_size < 40 || offset + entry_size > valid_len {
                break;
            }
            if relationship == RelationProcessorCore {
                physical_cores = physical_cores.saturating_add(1);
                let group_count = u16::from_ne_bytes(
                    buf[offset + 30..offset + 32].try_into().unwrap_or([0; 2]),
                );
                let groups = usize::from(group_count);
                let base_mask_offset = offset + 32; // Header (8B) + Flags/EfficiencyClass/Reserved(22B) + GroupCount(2B)
                let ga_stride = std::mem::size_of::<GROUP_AFFINITY>();
                let mask_len = std::mem::size_of::<usize>();
                for g in 0..groups {
                    let mask_pos = base_mask_offset + g * ga_stride;
                    if mask_pos + mask_len <= offset + entry_size {
                        let mask = usize::from_ne_bytes(
                            buf[mask_pos..mask_pos + mask_len]
                                .try_into()
                                .unwrap_or([0; std::mem::size_of::<usize>()]),
                        );
                        logical_processors = logical_processors.saturating_add(mask.count_ones());
                    }
                }
            }
            offset += entry_size;
        }

        if physical_cores == 0 {
            let logical = std::thread::available_parallelism()
                .map(|n| u32::try_from(n.get()).unwrap_or(1))
                .unwrap_or(1);
            return (logical, logical);
        }
        (physical_cores, logical_processors.max(physical_cores))
    }

    fn collect_cpu_info() -> CpuHardwareInfo {
        let (name, base_mhz) = read_cpu_registry_info();
        let (physical_cores, logical_processors) = query_cpu_topology();
        CpuHardwareInfo {
            name,
            base_mhz,
            physical_cores,
            logical_processors,
        }
    }

    pub fn collect_display_adapters() -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut adapters = Vec::new();
        let mut idx: u32 = 0;

        loop {
            // SAFETY: `DISPLAY_DEVICEW` is a plain C struct of integers and `[u16; N]`.
            let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            dd.cb = u32::try_from(std::mem::size_of::<DISPLAY_DEVICEW>())
                .expect("DISPLAY_DEVICEW size fits in u32");
            // SAFETY: `dd.cb` is initialized and passed to `EnumDisplayDevicesW`.
            let ok = unsafe { EnumDisplayDevicesW(null(), idx, &raw mut dd, 0) };
            if ok == FALSE {
                break;
            }
            idx = idx.saturating_add(1);
            if (dd.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER) != 0 {
                continue;
            }
            let name = utf16_slice_to_string(&dd.DeviceString);
            if !name.is_empty() && seen.insert(name.clone()) {
                adapters.push(name);
            }
        }
        adapters
    }

    fn query_nvidia_clocks() -> Option<(u32, u32)> {
        if let Some(clocks) = crate::backend::windows::nvml::query_windows_gpu_clocks() {
            return Some(clocks);
        }
        let output = Command::new("nvidia-smi")
            .args([
                "--query-gpu=clocks.gr,clocks.mem",
                "--format=csv,noheader,nounits",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_nvidia_clocks(&stdout)
    }

    fn collect_memory_info() -> (u64, u64, u32) {
        // SAFETY: `MEMORYSTATUSEX` is a plain C struct of integers.
        let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        mem.dwLength = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>())
            .expect("MEMORYSTATUSEX size fits in u32");
        // SAFETY: `mem.dwLength` is initialized before calling `GlobalMemoryStatusEx`.
        let ok = unsafe { GlobalMemoryStatusEx(&raw mut mem) };
        if ok == FALSE {
            return (0, 0, 0);
        }
        let used = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys);
        (mem.ullTotalPhys, used, mem.dwMemoryLoad)
    }

    fn open_physical_drive(index: u32) -> Option<(OwnedHandle, bool)> {
        let path_w = to_wide_null(&format!(r"\\.\PhysicalDrive{index}"));
        // First try GENERIC_READ so NVMe SMART log queries can succeed when elevated/LocalSystem.
        // SAFETY: `path_w` is NUL-terminated UTF-16.
        let h_rw = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h_rw != INVALID_HANDLE_VALUE && !h_rw.is_null() {
            return Some((OwnedHandle(h_rw), true));
        }

        // Fall back to metadata-only handle (0 desired access): works unprivileged for model & bus type.
        // SAFETY: `path_w` is NUL-terminated UTF-16.
        let h_meta = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h_meta != INVALID_HANDLE_VALUE && !h_meta.is_null() {
            return Some((OwnedHandle(h_meta), false));
        }
        None
    }

    fn read_cstr_at(buf: &[u8], offset: u32) -> Option<String> {
        let off = usize::try_from(offset).ok()?;
        if off == 0 || off >= buf.len() {
            return None;
        }
        let slice = &buf[off..];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let s = String::from_utf8_lossy(&slice[..end]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    fn query_storage_descriptor(handle: HANDLE) -> Option<(String, i32)> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut out_buf = [0u8; 1024];
        let mut bytes_ret: u32 = 0;
        let query_sz = u32::try_from(std::mem::size_of::<STORAGE_PROPERTY_QUERY>())
            .expect("STORAGE_PROPERTY_QUERY size fits in u32");
        let out_sz = u32::try_from(out_buf.len()).expect("buffer size fits in u32");

        // SAFETY: Valid drive handle and initialized query/output buffers.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                (&raw const query).cast::<c_void>(),
                query_sz,
                out_buf.as_mut_ptr().cast::<c_void>(),
                out_sz,
                &raw mut bytes_ret,
                null_mut(),
            )
        };
        if ok == FALSE || (bytes_ret as usize) < std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
            return None;
        }

        // SAFETY: `bytes_ret` verified >= size of `STORAGE_DEVICE_DESCRIPTOR`.
        let desc = unsafe {
            out_buf
                .as_ptr()
                .cast::<STORAGE_DEVICE_DESCRIPTOR>()
                .read_unaligned()
        };
        let valid = &out_buf[..(bytes_ret as usize).min(out_buf.len())];
        let vendor = read_cstr_at(valid, desc.VendorIdOffset);
        let product = read_cstr_at(valid, desc.ProductIdOffset);
        let model = match (vendor, product) {
            (Some(v), Some(p)) if !p.starts_with(&v) => format!("{v} {p}"),
            (_, Some(p)) => p,
            (Some(v), None) => v,
            (None, None) => "Unknown Storage Device".to_string(),
        };
        Some((model, desc.BusType))
    }

    fn query_nvme_health_counters(handle: HANDLE, property_id: i32) -> Option<(u64, u64)> {
        const QUERY_HEADER_LEN: usize = 8; // PropertyId (4B) + QueryType (4B), before AdditionalParameters
        let proto_sz = std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        let total_len = QUERY_HEADER_LEN + proto_sz + NVME_HEALTH_LOG_BYTES;
        let mut buf = vec![0u8; total_len];

        buf[0..4].copy_from_slice(&property_id.to_ne_bytes());
        buf[4..8].copy_from_slice(&PropertyStandardQuery.to_ne_bytes());

        let proto = STORAGE_PROTOCOL_SPECIFIC_DATA {
            ProtocolType: ProtocolTypeNvme,
            DataType: u32::try_from(NVMeDataTypeLogPage).unwrap_or(2),
            ProtocolDataRequestValue: NVME_LOG_PAGE_HEALTH_INFO,
            ProtocolDataRequestSubValue: 0,
            ProtocolDataOffset: u32::try_from(proto_sz).expect("proto_sz fits in u32"),
            ProtocolDataLength: u32::try_from(NVME_HEALTH_LOG_BYTES)
                .expect("log bytes fit in u32"),
            FixedProtocolReturnData: 0,
            ProtocolDataRequestSubValue2: 0,
            ProtocolDataRequestSubValue3: 0,
            ProtocolDataRequestSubValue4: 0,
        };
        // SAFETY: Writing `STORAGE_PROTOCOL_SPECIFIC_DATA` into aligned/sized slice at offset 8.
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&raw const proto).cast::<u8>(),
                buf.as_mut_ptr().add(QUERY_HEADER_LEN),
                proto_sz,
            );
        }

        let buf_len_u32 = u32::try_from(buf.len()).expect("buf len fits in u32");
        let mut bytes_ret: u32 = 0;
        // SAFETY: `buf` serves as both input query and output `STORAGE_PROTOCOL_DATA_DESCRIPTOR` buffer.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                buf.as_ptr().cast::<c_void>(),
                buf_len_u32,
                buf.as_mut_ptr().cast::<c_void>(),
                buf_len_u32,
                &raw mut bytes_ret,
                null_mut(),
            )
        };
        if ok == FALSE
            || (bytes_ret as usize) < std::mem::size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>()
        {
            return None;
        }

        // SAFETY: `bytes_ret` verified >= size of `STORAGE_PROTOCOL_DATA_DESCRIPTOR`.
        let desc = unsafe {
            buf.as_ptr()
                .cast::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>()
                .read_unaligned()
        };
        let proto_out = desc.ProtocolSpecificData;
        if proto_out.ProtocolDataOffset == 0 || proto_out.ProtocolDataLength < 144 {
            return None;
        }
        // Offset is relative to `desc.ProtocolSpecificData` (which begins at byte 8).
        let data_start = 8usize + usize::try_from(proto_out.ProtocolDataOffset).ok()?;
        let data_end = data_start.checked_add(usize::try_from(proto_out.ProtocolDataLength).ok()?)?;
        let valid_end = (bytes_ret as usize).min(buf.len());
        if data_end > valid_end {
            return None;
        }
        parse_nvme_smart_log(&buf[data_start..data_end])
    }

    fn collect_storage_disks() -> Vec<StorageDiskInfo> {
        let mut disks = Vec::new();
        for idx in 0..8u32 {
            let Some((handle, has_read_access)) = open_physical_drive(idx) else {
                continue;
            };
            let Some((model, bus_type)) = query_storage_descriptor(handle.0) else {
                continue;
            };
            let (power_cycles, power_on_hours) = if bus_type == 17 && has_read_access {
                match query_nvme_health_counters(handle.0, StorageAdapterProtocolSpecificProperty)
                    .or_else(|| {
                        query_nvme_health_counters(handle.0, StorageDeviceProtocolSpecificProperty)
                    }) {
                    Some((cycles, hours)) => (Some(cycles), Some(hours)),
                    None => (None, None),
                }
            } else {
                (None, None)
            };

            disks.push(StorageDiskInfo {
                model,
                interface: bus_type_label(bus_type).to_string(),
                power_cycles,
                power_on_hours,
            });
        }
        disks
    }

    pub fn collect_system_hardware_info() -> Result<SystemHardwareInfo> {
        let cpu = collect_cpu_info();
        let gpus = collect_display_adapters();
        let (gpu_core_clock_mhz, gpu_mem_clock_mhz) = match query_nvidia_clocks() {
            Some((core, mem)) => (Some(core), Some(mem)),
            None => (None, None),
        };
        let (ram_total_bytes, ram_used_bytes, ram_load_percent) = collect_memory_info();
        let disks = collect_storage_disks();

        Ok(SystemHardwareInfo {
            cpu,
            gpus,
            gpu_core_clock_mhz,
            gpu_mem_clock_mhz,
            ram_total_bytes,
            ram_used_bytes,
            ram_load_percent,
            disks,
        })
    }
}

#[cfg(windows)]
pub use win_sysinfo::{collect_display_adapters, collect_system_hardware_info};

#[cfg(not(windows))]
pub fn collect_system_hardware_info() -> Result<SystemHardwareInfo> {
    Err(crate::error::MechrevoError::HardwareInterface(
        "Windows hardware inventory collector is only supported on Windows".to_string(),
    ))
}

#[cfg(not(windows))]
pub fn collect_display_adapters() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_nvme_smart_log_extracts_cycles_and_hours() {
        let mut log = vec![0u8; 512];
        // Power Cycles = 641 (16-byte LE at 112..128)
        log[112..128].copy_from_slice(&641u128.to_le_bytes());
        // Power On Hours = 10300 hours => 429 days 4 hours (16-byte LE at 128..144)
        log[128..144].copy_from_slice(&10300u128.to_le_bytes());

        let (cycles, hours) = parse_nvme_smart_log(&log).unwrap();
        assert_eq!(cycles, 641);
        assert_eq!(hours, 10300);
        assert_eq!(format_power_on_hours(hours), "429 日 4 时");

        assert!(parse_nvme_smart_log(&log[..100]).is_none());
    }

    #[test]
    fn test_parse_nvidia_clocks() {
        assert_eq!(parse_nvidia_clocks("210, 405\n"), Some((210, 405)));
        assert_eq!(parse_nvidia_clocks("2505, 8001\r\n"), Some((2505, 8001)));
        assert!(parse_nvidia_clocks("[N/A], [N/A]").is_none());
        assert!(parse_nvidia_clocks("").is_none());
    }
}
