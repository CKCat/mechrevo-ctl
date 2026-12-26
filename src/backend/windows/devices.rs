//! Windows OS device toggles (WiFi, Bluetooth, Camera PnP, and Session-1 NumLock).

use crate::error::{MechrevoError, Result};

/// Abstracts OS-level WiFi, Bluetooth, and Camera PnP operations for unit-testable `WindowsBackend`.
pub trait WinDeviceOps: Send + Sync {
    fn get_wifi_enabled(&self) -> Option<bool>;
    fn set_wifi_enabled(&self, enable: bool) -> Result<()>;
    fn get_bluetooth_enabled(&self) -> Option<bool>;
    fn set_bluetooth_enabled(&self, enable: bool) -> Result<()>;
    fn sync_camera_pnp(&self, enable: bool) -> Result<()>;
}

/// No-op device controller used when no live Win32 device controller is attached.
#[derive(Default)]
pub struct UnavailableWinDeviceOps;

impl WinDeviceOps for UnavailableWinDeviceOps {
    fn get_wifi_enabled(&self) -> Option<bool> {
        None
    }

    fn set_wifi_enabled(&self, _enable: bool) -> Result<()> {
        Err(MechrevoError::HardwareInterface(
            "WiFi controller is not attached".to_string(),
        ))
    }

    fn get_bluetooth_enabled(&self) -> Option<bool> {
        None
    }

    fn set_bluetooth_enabled(&self, _enable: bool) -> Result<()> {
        Err(MechrevoError::HardwareInterface(
            "Bluetooth controller is not attached".to_string(),
        ))
    }

    fn sync_camera_pnp(&self, _enable: bool) -> Result<()> {
        Ok(())
    }
}

/// Parses a Windows `MULTI_SZ` UTF-16 buffer (single-NUL separated, double-NUL terminated).
pub fn parse_multi_sz_utf16(buf: &[u16]) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, &ch) in buf.iter().enumerate() {
        if ch == 0 {
            if idx == start {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[start..idx]));
            start = idx + 1;
        }
    }
    if start < buf.len() {
        let rem = &buf[start..];
        if let Some(pos) = rem.iter().position(|&c| c == 0) {
            if pos > 0 {
                out.push(String::from_utf16_lossy(&rem[..pos]));
            }
        } else if !rem.is_empty() {
            out.push(String::from_utf16_lossy(rem));
        }
    }
    out
}

/// Filters Bluetooth class device IDs down to physical host radio adapters (excluding `BTH\`/`BTHENUM\` children).
pub fn is_bluetooth_host_adapter(instance_id: &str) -> bool {
    let upper = instance_id.trim().to_ascii_uppercase();
    !upper.is_empty() && !upper.starts_with("BTH\\") && !upper.starts_with("BTHENUM\\")
}

#[cfg(windows)]
mod win_dev {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Disable_DevNode, CM_Enable_DevNode, CM_GETIDLIST_FILTER_CLASS, CM_Get_DevNode_Status,
        CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_LOCATE_DEVNODE_PHANTOM,
        CM_Locate_DevNodeW, CM_PROB_DISABLED, CM_PROB_DISABLED_SERVICE, CR_ACCESS_DENIED,
        CR_SUCCESS, DN_HAS_PROBLEM,
    };
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::NetworkManagement::WiFi::{
        WLAN_INTERFACE_INFO_LIST, WLAN_PHY_RADIO_STATE, WLAN_RADIO_STATE, WlanCloseHandle,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface, WlanSetInterface,
        dot11_radio_state_off, dot11_radio_state_on, dot11_radio_state_unknown,
        wlan_intf_opcode_radio_state,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VK_NUMLOCK,
    };

    use crate::error::{MechrevoError, Result};

    use super::{WinDeviceOps, is_bluetooth_host_adapter, parse_multi_sz_utf16};

    const CLASS_GUID_BLUETOOTH: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
    const CLASS_GUID_CAMERA: &str = "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}";

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedWlanHandle(HANDLE);

    impl Drop for OwnedWlanHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was opened via `WlanOpenHandle`.
                unsafe {
                    WlanCloseHandle(self.0, null());
                }
            }
        }
    }

    struct OwnedWlanMem(*const c_void);

    impl Drop for OwnedWlanMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a `Wlan*` API and must be freed via `WlanFreeMemory`.
                unsafe {
                    WlanFreeMemory(self.0);
                }
            }
        }
    }

    fn open_wlan() -> Result<OwnedWlanHandle> {
        let mut negotiated_ver: u32 = 0;
        let mut handle: HANDLE = null_mut();
        // SAFETY: `negotiated_ver` and `handle` point to valid stack outputs.
        let status = unsafe { WlanOpenHandle(2, null(), &raw mut negotiated_ver, &raw mut handle) };
        if status != ERROR_SUCCESS || handle.is_null() {
            return Err(MechrevoError::HardwareInterface(format!(
                "WlanOpenHandle failed (Win32 error {status})"
            )));
        }
        Ok(OwnedWlanHandle(handle))
    }

    fn enum_class_device_ids(class_guid: &str) -> Result<Vec<String>> {
        let guid_w = to_wide_null(class_guid);
        let mut list_len: u32 = 0;
        // SAFETY: Querying UTF-16 character count for device IDs in `class_guid`.
        let cr_size = unsafe {
            CM_Get_Device_ID_List_SizeW(
                &raw mut list_len,
                guid_w.as_ptr(),
                CM_GETIDLIST_FILTER_CLASS,
            )
        };
        if cr_size != CR_SUCCESS {
            return Err(MechrevoError::HardwareInterface(format!(
                "CM_Get_Device_ID_List_SizeW failed (CONFIGRET 0x{cr_size:X})"
            )));
        }
        if list_len <= 1 {
            return Ok(Vec::new());
        }

        let mut buf = vec![0u16; list_len as usize];
        // SAFETY: `buf` holds `list_len` UTF-16 code units as reported by `CM_Get_Device_ID_List_SizeW`.
        let cr_list = unsafe {
            CM_Get_Device_ID_ListW(
                guid_w.as_ptr(),
                buf.as_mut_ptr(),
                list_len,
                CM_GETIDLIST_FILTER_CLASS,
            )
        };
        if cr_list != CR_SUCCESS {
            return Err(MechrevoError::HardwareInterface(format!(
                "CM_Get_Device_ID_ListW failed (CONFIGRET 0x{cr_list:X})"
            )));
        }
        Ok(parse_multi_sz_utf16(&buf))
    }

    fn is_devnode_enabled(instance_id: &str) -> Option<bool> {
        let id_w = to_wide_null(instance_id);
        let mut devinst: u32 = 0;
        // SAFETY: `id_w` is NUL-terminated UTF-16; `devinst` receives device instance handle.
        let cr_loc = unsafe {
            CM_Locate_DevNodeW(&raw mut devinst, id_w.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM)
        };
        if cr_loc != CR_SUCCESS {
            return None;
        }
        let mut status: u32 = 0;
        let mut problem: u32 = 0;
        // SAFETY: `status` and `problem` receive devnode flags for located `devinst`.
        let cr_st = unsafe { CM_Get_DevNode_Status(&raw mut status, &raw mut problem, devinst, 0) };
        if cr_st != CR_SUCCESS {
            return None;
        }
        let disabled = (status & DN_HAS_PROBLEM) != 0
            && (problem == CM_PROB_DISABLED || problem == CM_PROB_DISABLED_SERVICE);
        Some(!disabled)
    }

    fn set_devnode_enabled(instance_id: &str, enable: bool) -> Result<()> {
        let id_w = to_wide_null(instance_id);
        let mut devinst: u32 = 0;
        // SAFETY: `id_w` is NUL-terminated UTF-16; `devinst` receives device instance handle.
        let cr_loc = unsafe {
            CM_Locate_DevNodeW(&raw mut devinst, id_w.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM)
        };
        if cr_loc != CR_SUCCESS {
            return Err(MechrevoError::HardwareInterface(format!(
                "CM_Locate_DevNodeW({instance_id}) failed (CONFIGRET 0x{cr_loc:X})"
            )));
        }
        // SAFETY: `devinst` is a valid device instance handle returned by `CM_Locate_DevNodeW`.
        let cr_op = unsafe {
            if enable {
                CM_Enable_DevNode(devinst, 0)
            } else {
                CM_Disable_DevNode(devinst, 0)
            }
        };
        if cr_op == CR_SUCCESS {
            Ok(())
        } else if cr_op == CR_ACCESS_DENIED {
            Err(MechrevoError::PermissionDenied)
        } else {
            Err(MechrevoError::HardwareInterface(format!(
                "CfgMgr32 devnode toggle for '{instance_id}' failed (CONFIGRET 0x{cr_op:X})"
            )))
        }
    }

    /// Production Win32 implementation of `WinDeviceOps`.
    pub struct LiveWinDeviceOps;

    impl WinDeviceOps for LiveWinDeviceOps {
        fn get_wifi_enabled(&self) -> Option<bool> {
            let wlan = open_wlan().ok()?;
            let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
            // SAFETY: `wlan.0` is an open handle; `list_ptr` receives allocated interface list.
            let status = unsafe { WlanEnumInterfaces(wlan.0, null(), &raw mut list_ptr) };
            if status != ERROR_SUCCESS || list_ptr.is_null() {
                return None;
            }
            let _list_guard = OwnedWlanMem(list_ptr.cast::<c_void>());

            // SAFETY: `list_ptr` was validated non-null and initialized by `WlanEnumInterfaces`.
            let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
            if count == 0 {
                return None;
            }
            // SAFETY: `InterfaceInfo` starts an array of `count` `WLAN_INTERFACE_INFO` entries.
            let ifaces = unsafe {
                std::slice::from_raw_parts((*list_ptr).InterfaceInfo.as_ptr(), count.min(32))
            };

            let mut any_queried = false;
            for iface in ifaces {
                let mut data_size: u32 = 0;
                let mut data_ptr: *mut c_void = null_mut();
                // SAFETY: Querying software radio state on a valid interface GUID.
                let q = unsafe {
                    WlanQueryInterface(
                        wlan.0,
                        &raw const iface.InterfaceGuid,
                        wlan_intf_opcode_radio_state,
                        null(),
                        &raw mut data_size,
                        &raw mut data_ptr,
                        null_mut(),
                    )
                };
                if q == ERROR_SUCCESS && !data_ptr.is_null() {
                    let _data_guard = OwnedWlanMem(data_ptr);
                    if data_size as usize >= std::mem::size_of::<WLAN_RADIO_STATE>() {
                        // SAFETY: `data_size` covers `WLAN_RADIO_STATE`.
                        let state = unsafe { &*data_ptr.cast::<WLAN_RADIO_STATE>() };
                        any_queried = true;
                        let phys = (state.dwNumberOfPhys as usize).min(64);
                        for phy in &state.PhyRadioState[..phys] {
                            if phy.dot11SoftwareRadioState == dot11_radio_state_on
                                && phy.dot11HardwareRadioState != dot11_radio_state_off
                            {
                                return Some(true);
                            }
                        }
                    }
                }
            }

            if any_queried { Some(false) } else { None }
        }

        fn set_wifi_enabled(&self, enable: bool) -> Result<()> {
            let wlan = open_wlan()?;
            let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
            // SAFETY: `wlan.0` is an open handle; `list_ptr` receives allocated interface list.
            let status = unsafe { WlanEnumInterfaces(wlan.0, null(), &raw mut list_ptr) };
            if status != ERROR_SUCCESS || list_ptr.is_null() {
                return Err(MechrevoError::HardwareInterface(format!(
                    "WlanEnumInterfaces failed (Win32 error {status})"
                )));
            }
            let _list_guard = OwnedWlanMem(list_ptr.cast::<c_void>());

            // SAFETY: `list_ptr` is initialized and non-null.
            let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
            if count == 0 {
                return Err(MechrevoError::HardwareInterface(
                    "No WLAN interfaces found".to_string(),
                ));
            }
            // SAFETY: `InterfaceInfo` holds `count` elements.
            let ifaces = unsafe {
                std::slice::from_raw_parts((*list_ptr).InterfaceInfo.as_ptr(), count.min(32))
            };

            let target_state = if enable {
                dot11_radio_state_on
            } else {
                dot11_radio_state_off
            };

            let mut applied = 0usize;
            let mut last_err: Option<u32> = None;

            for iface in ifaces {
                let mut data_size: u32 = 0;
                let mut data_ptr: *mut c_void = null_mut();
                // SAFETY: Querying radio PHY count before calling `WlanSetInterface`.
                let q = unsafe {
                    WlanQueryInterface(
                        wlan.0,
                        &raw const iface.InterfaceGuid,
                        wlan_intf_opcode_radio_state,
                        null(),
                        &raw mut data_size,
                        &raw mut data_ptr,
                        null_mut(),
                    )
                };
                let phy_count = if q == ERROR_SUCCESS
                    && !data_ptr.is_null()
                    && data_size as usize >= std::mem::size_of::<WLAN_RADIO_STATE>()
                {
                    let _data_guard = OwnedWlanMem(data_ptr);
                    // SAFETY: `data_size` covers `WLAN_RADIO_STATE`.
                    let st = unsafe { &*data_ptr.cast::<WLAN_RADIO_STATE>() };
                    (st.dwNumberOfPhys).clamp(1, 64)
                } else {
                    1
                };

                for phy_idx in 0..phy_count {
                    let req = WLAN_PHY_RADIO_STATE {
                        dwPhyIndex: phy_idx,
                        dot11SoftwareRadioState: target_state,
                        dot11HardwareRadioState: dot11_radio_state_unknown,
                    };
                    let req_size = u32::try_from(std::mem::size_of::<WLAN_PHY_RADIO_STATE>())
                        .expect("WLAN_PHY_RADIO_STATE size fits in u32");
                    // SAFETY: `req` is an initialized `WLAN_PHY_RADIO_STATE` with exact `req_size`.
                    let set_rc = unsafe {
                        WlanSetInterface(
                            wlan.0,
                            &raw const iface.InterfaceGuid,
                            wlan_intf_opcode_radio_state,
                            req_size,
                            (&raw const req).cast::<c_void>(),
                            null(),
                        )
                    };
                    if set_rc == ERROR_SUCCESS {
                        applied += 1;
                    } else {
                        last_err = Some(set_rc);
                    }
                }
            }

            if applied > 0 {
                Ok(())
            } else if last_err == Some(ERROR_ACCESS_DENIED) {
                Err(MechrevoError::PermissionDenied)
            } else {
                Err(MechrevoError::HardwareInterface(format!(
                    "WlanSetInterface failed (Win32 error {})",
                    last_err.unwrap_or(0)
                )))
            }
        }

        fn get_bluetooth_enabled(&self) -> Option<bool> {
            let ids = enum_class_device_ids(CLASS_GUID_BLUETOOTH).ok()?;
            for id in ids {
                if is_bluetooth_host_adapter(&id) {
                    if let Some(enabled) = is_devnode_enabled(&id) {
                        return Some(enabled);
                    }
                }
            }
            None
        }

        fn set_bluetooth_enabled(&self, enable: bool) -> Result<()> {
            let ids = enum_class_device_ids(CLASS_GUID_BLUETOOTH)?;
            let hosts: Vec<String> = ids
                .into_iter()
                .filter(|id| is_bluetooth_host_adapter(id))
                .collect();
            if hosts.is_empty() {
                return Err(MechrevoError::HardwareInterface(
                    "No Bluetooth host adapter device node found".to_string(),
                ));
            }
            for host in hosts {
                set_devnode_enabled(&host, enable)?;
            }
            Ok(())
        }

        fn sync_camera_pnp(&self, enable: bool) -> Result<()> {
            let ids = enum_class_device_ids(CLASS_GUID_CAMERA)?;
            if ids.is_empty() {
                return Ok(());
            }
            let mut applied = 0usize;
            let mut last_err = None;
            for id in ids {
                match set_devnode_enabled(&id, enable) {
                    Ok(()) => applied += 1,
                    Err(e) => {
                        tracing::debug!("Skipping camera devnode '{id}': {e}");
                        last_err = Some(e);
                    }
                }
            }
            if applied > 0 {
                Ok(())
            } else if let Some(err) = last_err {
                Err(err)
            } else {
                Ok(())
            }
        }
    }

    /// Reads the Session-1 keyboard NumLock toggle state (`GetKeyState(VK_NUMLOCK) & 1`).
    pub fn get_num_lock_state() -> Option<bool> {
        // SAFETY: `GetKeyState` reads the calling thread/session virtual key toggle state safely.
        let state = unsafe { GetKeyState(i32::from(VK_NUMLOCK)) };
        Some((state & 1) != 0)
    }

    /// Toggles `VK_NUMLOCK` via Win32 `SendInput` if the current Session-1 state differs from `enable`.
    pub fn set_num_lock_state(enable: bool) -> Result<()> {
        if get_num_lock_state() == Some(enable) {
            return Ok(());
        }
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_NUMLOCK,
                        wScan: 0x45,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_NUMLOCK,
                        wScan: 0x45,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        let struct_size =
            i32::try_from(std::mem::size_of::<INPUT>()).expect("INPUT size fits in i32");
        // SAFETY: `inputs` contains 2 initialized `INPUT` structs with exact `struct_size`.
        let sent = unsafe { SendInput(2, inputs.as_ptr(), struct_size) };
        if sent != 2 {
            return Err(MechrevoError::HardwareInterface(format!(
                "SendInput(VK_NUMLOCK) injected {sent}/2 events"
            )));
        }
        Ok(())
    }
}

/// Parses `xset q` stdout to determine the X11 keyboard Num Lock indicator state.
pub(crate) fn parse_xset_num_lock(stdout: &str) -> Option<bool> {
    for line in stdout.lines() {
        if let Some(pos) = line.find("Num Lock:") {
            let rest = line[pos + "Num Lock:".len()..].trim_start();
            let state_tok = rest.split_whitespace().next()?;
            return match state_tok.to_ascii_lowercase().as_str() {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            };
        }
    }
    None
}

#[cfg(target_os = "linux")]
mod linux_dev {
    use std::process::Command;

    use crate::error::{MechrevoError, Result};

    use super::parse_xset_num_lock;

    pub fn get_num_lock_state() -> Option<bool> {
        let out = Command::new("xset").arg("q").output().ok()?;
        if !out.status.success() {
            return None;
        }
        parse_xset_num_lock(&String::from_utf8_lossy(&out.stdout))
    }

    pub fn set_num_lock_state(enable: bool) -> Result<()> {
        let arg = if enable { "on" } else { "off" };
        let out = Command::new("numlockx").arg(arg).output().map_err(|e| {
            MechrevoError::HardwareInterface(format!(
                "Failed to execute numlockx (install package 'numlockx' to toggle NumLock on Linux X11): {e}"
            ))
        })?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(MechrevoError::HardwareInterface(format!(
                "numlockx {arg} failed: {}",
                err.trim()
            )));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use win_dev::{LiveWinDeviceOps, get_num_lock_state, set_num_lock_state};

#[cfg(target_os = "linux")]
pub use linux_dev::{get_num_lock_state, set_num_lock_state};

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn get_num_lock_state() -> Option<bool> {
    None
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn set_num_lock_state(_enable: bool) -> Result<()> {
    Err(MechrevoError::HardwareInterface(
        "NumLock toggling is not supported on this platform".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_bluetooth_host_adapter_filter() {
        assert!(is_bluetooth_host_adapter(
            r"USB\VID_8087&PID_0026\5&551BC54&0&14"
        ));
        assert!(is_bluetooth_host_adapter(
            r"pci\ven_8086&dev_0001\1"
        ));
        assert!(!is_bluetooth_host_adapter(
            r"BTH\MS_BTHBRB\6&2C81A21E&0&1"
        ));
        assert!(!is_bluetooth_host_adapter(
            r"BTHENUM\DEV_84AC60323F53\7&18F8BC1D&3&BLUETOOTHDEVICE_84AC60323F53"
        ));
        assert!(!is_bluetooth_host_adapter(""));
    }

    #[test]
    fn test_parse_multi_sz_utf16() {
        let mut raw: Vec<u16> = "USB\\VID_1\0BTH\\CHILD\0\0".encode_utf16().collect();
        assert_eq!(
            parse_multi_sz_utf16(&raw),
            vec!["USB\\VID_1".to_string(), "BTH\\CHILD".to_string()]
        );

        raw = vec![0, 0];
        assert!(parse_multi_sz_utf16(&raw).is_empty());
    }

    #[test]
    fn test_parse_xset_num_lock() {
        let on_line = "    00: Caps Lock:   off    01: Num Lock:    on     02: Scroll Lock: off\n";
        assert_eq!(parse_xset_num_lock(on_line), Some(true));

        let off_line = "    00: Caps Lock:   off    01: Num Lock:    off    02: Scroll Lock: off\n";
        assert_eq!(parse_xset_num_lock(off_line), Some(false));

        assert_eq!(parse_xset_num_lock("unrelated output"), None);
    }
}
