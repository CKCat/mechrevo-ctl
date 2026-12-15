//! UEFI `UniWillVariable` NVRAM Read-Modify-Write controller with factory backup protection.

use std::path::{Path, PathBuf};

use crate::backend::MuxMode;
use crate::error::{MechrevoError, Result};
use crate::probe::NVRAM_EXPECTED_SIZE;

pub const NVRAM_MIN_SIZE: usize = 112;
pub const NVRAM_OFFSET_OEM_DISPLAY_MODE: usize = 0x0062;
pub const NVRAM_OFFSET_FN_KEY_STATUS: usize = 0x0067;

/// Abstracts UEFI firmware variable storage and CPU platform detection for unit testing.
pub trait NvramStore: Send + Sync {
    fn read_variable(&self) -> Result<Vec<u8>>;
    fn write_variable(&self, data: &[u8]) -> Result<()>;
    fn is_amd_platform(&self) -> bool;
}

impl<T: NvramStore + ?Sized> NvramStore for &T {
    fn read_variable(&self) -> Result<Vec<u8>> {
        (**self).read_variable()
    }

    fn write_variable(&self, data: &[u8]) -> Result<()> {
        (**self).write_variable(data)
    }

    fn is_amd_platform(&self) -> bool {
        (**self).is_amd_platform()
    }
}

/// Returns the default factory NVRAM backup path (`%ProgramData%\mechrevo\nvram_backup.bin`).
pub fn default_nvram_backup_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("mechrevo").join("nvram_backup.bin")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/lib/mechrevo/nvram_backup.bin")
    }
}

/// Manages safe Read-Modify-Write operations on UEFI `UniWillVariable`.
pub struct UefiMuxController<S: NvramStore> {
    store: S,
    backup_path: PathBuf,
}

impl<S: NvramStore> UefiMuxController<S> {
    pub fn new(store: S, backup_path: PathBuf) -> Self {
        Self { store, backup_path }
    }

    pub fn with_default_backup(store: S) -> Self {
        Self::new(store, default_nvram_backup_path())
    }

    pub fn get_mux_mode(&self) -> Result<MuxMode> {
        let raw = self.store.read_variable()?;
        if raw.len() < NVRAM_MIN_SIZE {
            return Err(MechrevoError::HardwareInterface(format!(
                "UniWillVariable payload too short: {} bytes (expected at least {})",
                raw.len(),
                NVRAM_MIN_SIZE
            )));
        }

        let val = raw[NVRAM_OFFSET_OEM_DISPLAY_MODE];
        if val == 0xFF {
            return Err(MechrevoError::HardwareInterface(
                "Firmware reports OemDisplayMode=0xFF (MUX switch not supported in BIOS)"
                    .to_string(),
            ));
        }

        let is_amd = self.store.is_amd_platform();
        MuxMode::from_nvram_byte(val, is_amd).ok_or_else(|| {
            MechrevoError::HardwareInterface(format!(
                "Unrecognized UniWillVariable OemDisplayMode byte: 0x{val:02X} (amd={is_amd})"
            ))
        })
    }

    pub fn set_mux_mode(&self, mode: MuxMode) -> Result<()> {
        let mut raw = self.store.read_variable()?;
        validate_nvram_buffer(&raw)?;

        let is_amd = self.store.is_amd_platform();
        let target_byte = mode.to_nvram_byte(is_amd);
        if raw[NVRAM_OFFSET_OEM_DISPLAY_MODE] == target_byte {
            return Ok(());
        }

        ensure_one_time_backup(&self.backup_path, &raw)?;
        raw[NVRAM_OFFSET_OEM_DISPLAY_MODE] = target_byte;
        self.store.write_variable(&raw)?;

        // Read back to confirm UEFI variable persistence before reporting success.
        let verify = self.store.read_variable()?;
        if verify.get(NVRAM_OFFSET_OEM_DISPLAY_MODE).copied() != Some(target_byte) {
            return Err(MechrevoError::HardwareInterface(format!(
                "UEFI OemDisplayMode verification failed after write (expected 0x{target_byte:02X}, got {:?})",
                verify.get(NVRAM_OFFSET_OEM_DISPLAY_MODE)
            )));
        }
        Ok(())
    }

    pub fn sync_fn_key_status(&self, locked: bool) -> Result<()> {
        let mut raw = self.store.read_variable()?;
        if raw.len() < NVRAM_MIN_SIZE {
            return Err(MechrevoError::HardwareInterface(format!(
                "UniWillVariable payload too short: {} bytes",
                raw.len()
            )));
        }

        let target_byte = u8::from(locked);
        if raw[NVRAM_OFFSET_FN_KEY_STATUS] == target_byte {
            return Ok(());
        }

        ensure_one_time_backup(&self.backup_path, &raw)?;
        raw[NVRAM_OFFSET_FN_KEY_STATUS] = target_byte;
        self.store.write_variable(&raw)
    }
}

fn validate_nvram_buffer(raw: &[u8]) -> Result<()> {
    if raw.len() < NVRAM_MIN_SIZE {
        return Err(MechrevoError::HardwareInterface(format!(
            "Refusing UEFI NVRAM write: payload size {} < {} bytes",
            raw.len(),
            NVRAM_MIN_SIZE
        )));
    }
    if raw.len() != NVRAM_EXPECTED_SIZE {
        tracing::warn!(
            "UniWillVariable size {} differs from expected {} bytes; preserving exact firmware length",
            raw.len(),
            NVRAM_EXPECTED_SIZE
        );
    }
    if raw[NVRAM_OFFSET_OEM_DISPLAY_MODE] == 0xFF {
        return Err(MechrevoError::HardwareInterface(
            "Refusing UEFI NVRAM write: OemDisplayMode is 0xFF (BIOS MUX disabled)".to_string(),
        ));
    }
    Ok(())
}

fn ensure_one_time_backup(backup_path: &Path, raw: &[u8]) -> Result<()> {
    if backup_path.exists() {
        return Ok(());
    }
    if let Some(parent) = backup_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            MechrevoError::HardwareInterface(format!(
                "Failed to create NVRAM backup directory {}: {e}",
                parent.display()
            ))
        })?;
    }

    let tmp_path = backup_path.with_extension("bin.tmp");
    std::fs::write(&tmp_path, raw).map_err(|e| {
        MechrevoError::HardwareInterface(format!(
            "Failed to write temporary NVRAM backup {}: {e}",
            tmp_path.display()
        ))
    })?;
    std::fs::rename(&tmp_path, backup_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        MechrevoError::HardwareInterface(format!(
            "Failed to finalize NVRAM backup {}: {e}",
            backup_path.display()
        ))
    })?;
    tracing::info!(
        "Saved one-time factory UniWillVariable backup ({} bytes) to {}",
        raw.len(),
        backup_path.display()
    );
    Ok(())
}

/// No-op NVRAM store used by default in mock unit tests when UEFI is not under test.
#[derive(Default)]
pub struct UnavailableNvramStore;

impl NvramStore for UnavailableNvramStore {
    fn read_variable(&self) -> Result<Vec<u8>> {
        Err(MechrevoError::HardwareInterface(
            "UEFI NVRAM store is not attached".to_string(),
        ))
    }

    fn write_variable(&self, _data: &[u8]) -> Result<()> {
        Err(MechrevoError::HardwareInterface(
            "UEFI NVRAM store is not attached".to_string(),
        ))
    }

    fn is_amd_platform(&self) -> bool {
        false
    }
}

#[cfg(windows)]
mod win_nvram {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_PRIVILEGE_NOT_HELD,
        FALSE, GetLastError, HANDLE, LUID,
    };
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::System::WindowsProgramming::{
        GetFirmwareEnvironmentVariableW, SetFirmwareEnvironmentVariableW,
    };

    use crate::error::{MechrevoError, Result};
    use crate::probe::{UNIWILL_NVRAM_GUID, UNIWILL_NVRAM_NAME};

    use super::NvramStore;

    const SE_SYSTEM_ENVIRONMENT_NAME: &str = "SeSystemEnvironmentPrivilege";

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was opened via `OpenProcessToken`.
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

    fn enable_system_environment_privilege() -> Result<()> {
        let mut token: HANDLE = null_mut();
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle; `token` receives the opened handle.
        let ok = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &raw mut token,
            )
        };
        if ok == FALSE {
            // SAFETY: `GetLastError` reads error code from `OpenProcessToken`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_nvram_error("OpenProcessToken", err));
        }
        let _token_guard = OwnedHandle(token);

        let priv_w = to_wide_null(SE_SYSTEM_ENVIRONMENT_NAME);
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        // SAFETY: `priv_w` is NUL-terminated UTF-16; `luid` is valid stack storage.
        let ok_lookup = unsafe {
            LookupPrivilegeValueW(std::ptr::null(), priv_w.as_ptr(), &raw mut luid)
        };
        if ok_lookup == FALSE {
            // SAFETY: `GetLastError` reads error code from `LookupPrivilegeValueW`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_nvram_error("LookupPrivilegeValueW", err));
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        // SAFETY: `token` is a valid process token opened with `TOKEN_ADJUST_PRIVILEGES`; `tp` is initialized.
        let ok_adj = unsafe {
            AdjustTokenPrivileges(token, FALSE, &raw const tp, 0, null_mut(), null_mut())
        };
        if ok_adj == FALSE {
            // SAFETY: `GetLastError` reads error code from `AdjustTokenPrivileges`.
            let err = unsafe { GetLastError() };
            return Err(map_win32_nvram_error("AdjustTokenPrivileges", err));
        }

        // `AdjustTokenPrivileges` can return TRUE while setting ERROR_NOT_ALL_ASSIGNED (1300) when unprivileged.
        // SAFETY: `GetLastError` reflects whether the privilege was actually assigned.
        let post_err = unsafe { GetLastError() };
        if post_err == ERROR_PRIVILEGE_NOT_HELD || post_err == 1300 {
            return Err(MechrevoError::PermissionDenied);
        }
        Ok(())
    }

    fn map_win32_nvram_error(op: &str, err: u32) -> MechrevoError {
        if err == ERROR_PRIVILEGE_NOT_HELD || err == ERROR_ACCESS_DENIED || err == 1300 {
            MechrevoError::PermissionDenied
        } else {
            MechrevoError::HardwareInterface(format!("{op} failed (Win32 error {err})"))
        }
    }

    /// Production Win32 UEFI firmware variable store.
    pub struct LiveNvramStore;

    impl NvramStore for LiveNvramStore {
        fn read_variable(&self) -> Result<Vec<u8>> {
            enable_system_environment_privilege()?;

            let name_w = to_wide_null(UNIWILL_NVRAM_NAME);
            let guid_w = to_wide_null(UNIWILL_NVRAM_GUID);
            let mut cap = 512usize;

            for _ in 0..3 {
                let mut buf = vec![0u8; cap];
                let cap_u32 = u32::try_from(buf.len()).map_err(|_| {
                    MechrevoError::HardwareInterface("NVRAM buffer size overflow".to_string())
                })?;
                // SAFETY: `name_w` and `guid_w` are NUL-terminated UTF-16; `buf` holds `cap_u32` writable bytes.
                let read_bytes = unsafe {
                    GetFirmwareEnvironmentVariableW(
                        name_w.as_ptr(),
                        guid_w.as_ptr(),
                        buf.as_mut_ptr().cast::<c_void>(),
                        cap_u32,
                    )
                };
                if read_bytes > 0 {
                    buf.truncate(read_bytes as usize);
                    return Ok(buf);
                }

                // SAFETY: `GetLastError` retrieves error from `GetFirmwareEnvironmentVariableW`.
                let err = unsafe { GetLastError() };
                if err == ERROR_INSUFFICIENT_BUFFER {
                    cap *= 2;
                    continue;
                }
                return Err(map_win32_nvram_error("GetFirmwareEnvironmentVariableW", err));
            }

            Err(MechrevoError::HardwareInterface(
                "UniWillVariable exceeded maximum read buffer size".to_string(),
            ))
        }

        fn write_variable(&self, data: &[u8]) -> Result<()> {
            enable_system_environment_privilege()?;

            let name_w = to_wide_null(UNIWILL_NVRAM_NAME);
            let guid_w = to_wide_null(UNIWILL_NVRAM_GUID);
            let len_u32 = u32::try_from(data.len()).map_err(|_| {
                MechrevoError::InvalidParameter("NVRAM payload too large".to_string())
            })?;

            // SAFETY: `name_w` and `guid_w` are NUL-terminated UTF-16; `data` points to `len_u32` readable bytes.
            let ok = unsafe {
                SetFirmwareEnvironmentVariableW(
                    name_w.as_ptr(),
                    guid_w.as_ptr(),
                    data.as_ptr().cast::<c_void>(),
                    len_u32,
                )
            };
            if ok == FALSE {
                // SAFETY: `GetLastError` retrieves error from `SetFirmwareEnvironmentVariableW`.
                let err = unsafe { GetLastError() };
                return Err(map_win32_nvram_error("SetFirmwareEnvironmentVariableW", err));
            }
            Ok(())
        }

        fn is_amd_platform(&self) -> bool {
            let subkey = to_wide_null(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
            let value_name = to_wide_null("VendorIdentifier");
            let mut hkey: HKEY = null_mut();
            // SAFETY: `subkey` is NUL-terminated UTF-16 and `hkey` receives the opened registry key.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    subkey.as_ptr(),
                    0,
                    KEY_READ,
                    &raw mut hkey,
                )
            };
            if status != 0 || hkey.is_null() {
                return false;
            }
            let _guard = OwnedHkey(hkey);

            let mut reg_type: u32 = 0;
            let mut byte_len: u32 = 0;
            // SAFETY: Querying byte length for `VendorIdentifier`.
            let q1 = unsafe {
                RegQueryValueExW(
                    hkey,
                    value_name.as_ptr(),
                    null_mut(),
                    &raw mut reg_type,
                    null_mut(),
                    &raw mut byte_len,
                )
            };
            if q1 != 0 || reg_type != REG_SZ || byte_len == 0 || byte_len > 256 {
                return false;
            }

            let word_len = usize::try_from(byte_len).unwrap_or(0).div_ceil(2);
            let mut buf = vec![0u16; word_len];
            // SAFETY: `buf` has space for `byte_len` bytes from `RegQueryValueExW`.
            let q2 = unsafe {
                RegQueryValueExW(
                    hkey,
                    value_name.as_ptr(),
                    null_mut(),
                    &raw mut reg_type,
                    buf.as_mut_ptr().cast::<u8>(),
                    &raw mut byte_len,
                )
            };
            if q2 != 0 {
                return false;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..end])
                .trim()
                .eq_ignore_ascii_case("AuthenticAMD")
        }
    }
}

#[cfg(windows)]
pub use win_nvram::LiveNvramStore;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tempfile::tempdir;

    use super::*;

    struct MockNvramStore {
        data: Mutex<Vec<u8>>,
        is_amd: bool,
    }

    impl MockNvramStore {
        fn gm6iq0c_sample() -> Self {
            // Exact 180-byte GM6IQ0C layout from Phase 0 live probe:
            // offset 0x0062 = 0x04 (Intel Hybrid), offset 0x0067 = 0x00 (FnKey unlocked),
            // offset 0x0068..0x006C = 87 1F F1 14 (AudioCodecID 0x14F11F87).
            let mut raw = vec![0xFFu8; 180];
            raw[0..4].copy_from_slice(&[0x05, 0x1D, 0x9A, 0x13]);
            raw[0x0006] = 16; // ProjectID
            raw[0x0043] = 23; // APVersionCheck
            raw[0x0062] = 0x04; // OemDisplayMode = Hybrid
            raw[0x0067] = 0x00; // FnKeyStatus = unlocked
            raw[0x0068..0x006C].copy_from_slice(&[0x87, 0x1F, 0xF1, 0x14]);
            raw[179] = 0x6B;
            Self {
                data: Mutex::new(raw),
                is_amd: false,
            }
        }
    }

    impl NvramStore for MockNvramStore {
        fn read_variable(&self) -> Result<Vec<u8>> {
            Ok(self.data.lock().unwrap().clone())
        }

        fn write_variable(&self, data: &[u8]) -> Result<()> {
            *self.data.lock().unwrap() = data.to_vec();
            Ok(())
        }

        fn is_amd_platform(&self) -> bool {
            self.is_amd
        }
    }

    #[test]
    fn test_uefi_mux_intel_read_write_and_one_time_backup() {
        let dir = tempdir().unwrap();
        let backup = dir.path().join("nvram_backup.bin");
        let store = MockNvramStore::gm6iq0c_sample();
        let ctrl = UefiMuxController::new(store, backup.clone());

        assert_eq!(ctrl.get_mux_mode().unwrap(), MuxMode::Hybrid);
        assert!(!backup.exists());

        // First write -> switches to DgpuOnly (0x02) and saves initial Hybrid (0x04) backup.
        ctrl.set_mux_mode(MuxMode::DgpuOnly).unwrap();
        assert_eq!(ctrl.get_mux_mode().unwrap(), MuxMode::DgpuOnly);
        assert!(backup.exists());
        let saved_backup = std::fs::read(&backup).unwrap();
        assert_eq!(saved_backup.len(), 180);
        assert_eq!(saved_backup[NVRAM_OFFSET_OEM_DISPLAY_MODE], 0x04);

        // Second write -> switches to IgpuOnly (0x01); factory backup MUST remain Hybrid (0x04).
        ctrl.set_mux_mode(MuxMode::IgpuOnly).unwrap();
        assert_eq!(ctrl.get_mux_mode().unwrap(), MuxMode::IgpuOnly);
        let saved_backup_after = std::fs::read(&backup).unwrap();
        assert_eq!(saved_backup_after[NVRAM_OFFSET_OEM_DISPLAY_MODE], 0x04);

        // Unrelated offsets must remain untouched.
        let current = ctrl.store.read_variable().unwrap();
        assert_eq!(current.len(), 180);
        assert_eq!(&current[0x0068..0x006C], &[0x87, 0x1F, 0xF1, 0x14]);
        assert_eq!(current[179], 0x6B);
    }

    #[test]
    fn test_uefi_mux_amd_encoding() {
        let dir = tempdir().unwrap();
        let mut store = MockNvramStore::gm6iq0c_sample();
        store.is_amd = true;
        store.data.lock().unwrap()[NVRAM_OFFSET_OEM_DISPLAY_MODE] = 0x00; // AMD Hybrid
        let ctrl = UefiMuxController::new(store, dir.path().join("bk.bin"));

        assert_eq!(ctrl.get_mux_mode().unwrap(), MuxMode::Hybrid);
        ctrl.set_mux_mode(MuxMode::IgpuOnly).unwrap();
        assert_eq!(
            ctrl.store.read_variable().unwrap()[NVRAM_OFFSET_OEM_DISPLAY_MODE],
            0x02
        );
        ctrl.set_mux_mode(MuxMode::DgpuOnly).unwrap();
        assert_eq!(
            ctrl.store.read_variable().unwrap()[NVRAM_OFFSET_OEM_DISPLAY_MODE],
            0x01
        );
    }

    #[test]
    fn test_uefi_mux_rejects_short_or_unsupported_nvram() {
        let dir = tempdir().unwrap();
        let short_store = MockNvramStore {
            data: Mutex::new(vec![0u8; 64]),
            is_amd: false,
        };
        let short_ctrl = UefiMuxController::new(short_store, dir.path().join("short.bin"));
        assert!(short_ctrl.get_mux_mode().is_err());
        assert!(short_ctrl.set_mux_mode(MuxMode::DgpuOnly).is_err());

        let ff_store = MockNvramStore {
            data: Mutex::new(vec![0xFFu8; 180]),
            is_amd: false,
        };
        let ff_ctrl = UefiMuxController::new(ff_store, dir.path().join("ff.bin"));
        assert!(ff_ctrl.get_mux_mode().is_err());
        assert!(ff_ctrl.set_mux_mode(MuxMode::DgpuOnly).is_err());
    }
}
