//! Windows EC RAM and SMAPCTable transport abstraction.

use crate::error::Result;

pub const IOCTL_GPD_ACPI_ECREAD: u32 = 0x9C40_A488;
pub const IOCTL_GPD_ACPI_ECWRITE: u32 = 0x9C40_A48C;
pub const IOCTL_GPD_ACPI_SMAPCTABLE: u32 = 0x9C40_A500;

/// Serialized transport for reading/writing Uniwill EC RAM and reading SMAPCTable.
pub trait EcTransport: Send + Sync {
    fn read_ec(&self, addr: u16) -> Result<u8>;
    fn write_ec(&self, addr: u16, value: u8) -> Result<()>;
    fn read_smapc_table(&self) -> Result<[u8; 12]>;

    /// Reads only PL1 (offset 0) and PL2 (offset 1) from SMAPCTable.
    /// Transports with per-byte IOCTL cost can override this to avoid reading 10 unused bytes.
    fn read_smapc_power_limits(&self) -> Result<(u8, u8)> {
        let table = self.read_smapc_table()?;
        Ok((table[0], table[1]))
    }
}

#[cfg(windows)]
mod win_acpi {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_PRIVILEGE_NOT_HELD,
        FALSE, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    use crate::error::{MechrevoError, Result};

    use super::{
        EcTransport, IOCTL_GPD_ACPI_ECREAD, IOCTL_GPD_ACPI_ECWRITE, IOCTL_GPD_ACPI_SMAPCTABLE,
    };

    const EC_IOCTL_DELAY: Duration = Duration::from_millis(10);

    struct OwnedHandle(HANDLE);

    // SAFETY: Win32 device handle to `\\.\ACPIDriver` is serialized under `Mutex` and safe to transfer across threads.
    unsafe impl Send for OwnedHandle {}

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

    struct UwAcpiInner {
        handle: OwnedHandle,
        last_op: Option<Instant>,
    }

    impl UwAcpiInner {
        fn throttle(&mut self) {
            if let Some(prev) = self.last_op {
                let elapsed = prev.elapsed();
                if elapsed < EC_IOCTL_DELAY {
                    thread::sleep(EC_IOCTL_DELAY - elapsed);
                }
            }
        }

        fn mark_done(&mut self) {
            self.last_op = Some(Instant::now());
        }
    }

    /// Thread-safe, rate-limited `\\.\ACPIDriver` (`UWACPIDriver.sys`) EC transport.
    pub struct UwAcpiTransport {
        inner: Mutex<UwAcpiInner>,
    }

    impl UwAcpiTransport {
        pub fn open() -> Result<Self> {
            let dev_path: Vec<u16> = r"\\.\ACPIDriver"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `dev_path` is null-terminated UTF-16; handle is validated and wrapped in `OwnedHandle`.
            // IOCTL_GPD_ACPI_ECREAD/ECWRITE encode FILE_WRITE_ACCESS, requiring GENERIC_READ | GENERIC_WRITE.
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
                Some(handle) => Ok(Self {
                    inner: Mutex::new(UwAcpiInner {
                        handle,
                        last_op: None,
                    }),
                }),
                None => {
                    // SAFETY: `GetLastError` reads thread-local error code set by `CreateFileW`.
                    let err = unsafe { GetLastError() };
                    Err(map_win32_error(err, r"Failed to open \\.\ACPIDriver"))
                }
            }
        }
    }

    impl EcTransport for UwAcpiTransport {
        fn read_ec(&self, addr: u16) -> Result<u8> {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| MechrevoError::HardwareInterface("EC transport mutex poisoned".to_string()))?;
            guard.throttle();

            let in_addr = u32::from(addr);
            let mut out_val: u32 = 0;
            let mut returned: u32 = 0;
            // SAFETY: `guard.handle` is a valid device handle; `in_addr` (4B) and `out_val` (4B) match driver ABI.
            let ok = unsafe {
                DeviceIoControl(
                    guard.handle.raw(),
                    IOCTL_GPD_ACPI_ECREAD,
                    (&raw const in_addr).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                    (&raw mut out_val).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                    &raw mut returned,
                    null_mut(),
                )
            };
            guard.mark_done();

            if ok == FALSE {
                // SAFETY: `GetLastError` retrieves failure code for the `DeviceIoControl` call above.
                let err = unsafe { GetLastError() };
                return Err(map_win32_error(err, &format!("EC read failed at 0x{addr:04X}")));
            }
            u8::try_from(out_val & 0xFF).map_err(|_| {
                MechrevoError::HardwareInterface(format!("Invalid EC byte read at 0x{addr:04X}"))
            })
        }

        fn write_ec(&self, addr: u16, value: u8) -> Result<()> {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| MechrevoError::HardwareInterface("EC transport mutex poisoned".to_string()))?;
            guard.throttle();

            let in_buf = [u32::from(addr), u32::from(value)];
            let mut out_val: u32 = 0;
            let mut returned: u32 = 0;
            // SAFETY: `guard.handle` is a valid device handle; `in_buf` (8B: addr, val) and `out_val` (4B) match driver ABI.
            let ok = unsafe {
                DeviceIoControl(
                    guard.handle.raw(),
                    IOCTL_GPD_ACPI_ECWRITE,
                    in_buf.as_ptr().cast::<c_void>(),
                    std::mem::size_of_val(&in_buf) as u32,
                    (&raw mut out_val).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                    &raw mut returned,
                    null_mut(),
                )
            };
            guard.mark_done();

            if ok == FALSE {
                // SAFETY: `GetLastError` retrieves failure code for the `DeviceIoControl` call above.
                let err = unsafe { GetLastError() };
                return Err(map_win32_error(
                    err,
                    &format!("EC write failed at 0x{addr:04X} = 0x{value:02X}"),
                ));
            }
            Ok(())
        }

        fn read_smapc_table(&self) -> Result<[u8; 12]> {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| MechrevoError::HardwareInterface("EC transport mutex poisoned".to_string()))?;
            let mut table = [0u8; 12];
            for (offset, slot) in table.iter_mut().enumerate() {
                *slot = Self::read_smapc_byte_locked(&mut guard, offset)?;
            }
            Ok(table)
        }

        fn read_smapc_power_limits(&self) -> Result<(u8, u8)> {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| MechrevoError::HardwareInterface("EC transport mutex poisoned".to_string()))?;
            let pl1 = Self::read_smapc_byte_locked(&mut guard, 0)?;
            let pl2 = Self::read_smapc_byte_locked(&mut guard, 1)?;
            Ok((pl1, pl2))
        }
    }

    impl UwAcpiTransport {
        fn read_smapc_byte_locked(guard: &mut UwAcpiInner, offset: usize) -> Result<u8> {
            guard.throttle();
            let offset_u8 = u8::try_from(offset).map_err(|_| {
                MechrevoError::InvalidParameter("SMAPCTable offset overflow".to_string())
            })?;
            let in_buf = [0xBBu8, offset_u8];
            let mut out_buf = [0xFFu8; 4];
            let mut returned: u32 = 0;
            // SAFETY: `guard.handle` is valid; `in_buf` (2B) and `out_buf` (4B) match `ReadSmartApcTableByKey`.
            let ok = unsafe {
                DeviceIoControl(
                    guard.handle.raw(),
                    IOCTL_GPD_ACPI_SMAPCTABLE,
                    in_buf.as_ptr().cast::<c_void>(),
                    in_buf.len() as u32,
                    out_buf.as_mut_ptr().cast::<c_void>(),
                    out_buf.len() as u32,
                    &raw mut returned,
                    null_mut(),
                )
            };
            guard.mark_done();
            if ok == FALSE {
                // SAFETY: `GetLastError` retrieves failure code for the `DeviceIoControl` call above.
                let err = unsafe { GetLastError() };
                return Err(map_win32_error(
                    err,
                    &format!("SMAPCTable read failed at offset {offset}"),
                ));
            }
            Ok(out_buf[0])
        }
    }
}

#[cfg(windows)]
pub use win_acpi::UwAcpiTransport;
