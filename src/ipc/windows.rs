//! Windows Named Pipe IPC client and overlapped server transport.

use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    FALSE, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    TRUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};

use crate::daemon::{IpcRequest, IpcResponse, MechrevoDaemon};

const MAX_CONCURRENT_CLIENTS: usize = 16;
const PIPE_BUFFER_BYTES: u32 = 8192;
const MAX_FRAME_BYTES: usize = 64 * 1024;
// SYSTEM: Full, Administrators: Full, Authenticated Users: Read/Write
const PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)";

struct OwnedHandle(HANDLE);

// SAFETY: Win32 pipe/event handles owned by `OwnedHandle` are transferred cleanly across worker threads.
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
        // SAFETY: `self.0` was validated non-null and not INVALID_HANDLE_VALUE on construction.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn create_manual_event() -> io::Result<OwnedHandle> {
    // SAFETY: Creating an unnamed manual-reset nonsignaled event; wrapped in `OwnedHandle`.
    let raw = unsafe { CreateEventW(null(), TRUE, FALSE, null()) };
    OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)
}

/// Event-driven shutdown signal for the Windows Named Pipe server (zero idle polling).
#[derive(Clone)]
pub struct PipeShutdownSignal {
    running: Arc<AtomicBool>,
    stop_event: Arc<OwnedHandle>,
}

// SAFETY: `OwnedHandle` wraps a manual-reset Win32 event safe to share across threads for `SetEvent`/`WaitForMultipleObjects`.
unsafe impl Sync for OwnedHandle {}

impl PipeShutdownSignal {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            running: Arc::new(AtomicBool::new(true)),
            stop_event: Arc::new(create_manual_event()?),
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn trigger(&self) {
        self.running.store(false, Ordering::SeqCst);
        // SAFETY: `self.stop_event` is a valid manual-reset Win32 event handle.
        unsafe {
            let _ = SetEvent(self.stop_event.raw());
        }
    }

    fn event_raw(&self) -> HANDLE {
        self.stop_event.raw()
    }
}

fn build_pipe_security_descriptor() -> io::Result<OwnedSecurityDescriptor> {
    let sddl_w = to_wide_null(PIPE_SDDL);
    let mut psd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `sddl_w` is null-terminated UTF-16; `psd` is freed via `OwnedSecurityDescriptor`.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            1, // SDDL_REVISION_1
            &raw mut psd,
            null_mut(),
        )
    };
    if ok == FALSE || psd.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(OwnedSecurityDescriptor(psd))
}

fn create_pipe_instance_cached(
    pipe_w: &[u16],
    sd: &OwnedSecurityDescriptor,
) -> io::Result<OwnedHandle> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: FALSE,
    };

    // SAFETY: `pipe_w` is null-terminated UTF-16 and `sa` points to a valid cached security descriptor.
    let raw = unsafe {
        CreateNamedPipeW(
            pipe_w.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            &raw const sa,
        )
    };
    OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)
}

fn read_overlapped(handle: HANDLE, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
    let ev = create_manual_event()?;
    // SAFETY: Zero-initialized `OVERLAPPED` with valid manual-reset `hEvent`.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = ev.raw();

    let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    let mut immediate_bytes: u32 = 0;
    // SAFETY: `handle` is an overlapped pipe handle; `buf` and `ov` stay alive until completion or `CancelIoEx`.
    let ok = unsafe {
        ReadFile(
            handle,
            buf.as_mut_ptr(),
            len,
            &raw mut immediate_bytes,
            &raw mut ov,
        )
    };
    if ok != FALSE {
        let mut transferred: u32 = 0;
        // SAFETY: Retrieving byte count for the completed overlapped operation above.
        if unsafe { GetOverlappedResult(handle, &raw const ov, &raw mut transferred, FALSE) }
            != FALSE
        {
            return Ok(transferred as usize);
        }
        return Ok(immediate_bytes as usize);
    }

    // SAFETY: `GetLastError` retrieves failure code for `ReadFile`.
    let err = unsafe { GetLastError() };
    if err == ERROR_BROKEN_PIPE {
        return Ok(0);
    }
    if err != ERROR_IO_PENDING {
        return Err(io::Error::from_raw_os_error(err as i32));
    }

    let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: `ev.raw()` is a valid event handle bound to `ov`.
    let wait = unsafe { WaitForSingleObject(ev.raw(), timeout_ms) };
    if wait == WAIT_OBJECT_0 {
        let mut transferred: u32 = 0;
        // SAFETY: Operation has signaled `ev`; retrieve exact transferred byte count.
        let res = unsafe { GetOverlappedResult(handle, &raw const ov, &raw mut transferred, FALSE) };
        if res == FALSE {
            // SAFETY: `GetLastError` retrieves completion error.
            let comp_err = unsafe { GetLastError() };
            if comp_err == ERROR_BROKEN_PIPE {
                return Ok(0);
            }
            return Err(io::Error::from_raw_os_error(comp_err as i32));
        }
        return Ok(transferred as usize);
    }

    // SAFETY: Canceling pending I/O and waiting for cancellation to settle before `ov`/`buf` drop.
    unsafe {
        CancelIoEx(handle, &raw const ov);
        let mut dummy: u32 = 0;
        GetOverlappedResult(handle, &raw const ov, &raw mut dummy, TRUE);
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "Named pipe read timed out"))
}

fn write_overlapped_all(handle: HANDLE, mut data: &[u8], timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    while !data.is_empty() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Named pipe write timed out",
            ));
        }

        let ev = create_manual_event()?;
        // SAFETY: Zero-initialized `OVERLAPPED` with valid manual-reset `hEvent`.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.raw();

        let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
        let mut immediate_bytes: u32 = 0;
        // SAFETY: `handle` is an overlapped pipe handle; `data` and `ov` outlive the operation.
        let ok = unsafe {
            WriteFile(
                handle,
                data.as_ptr(),
                len,
                &raw mut immediate_bytes,
                &raw mut ov,
            )
        };
        let written = if ok != FALSE {
            let mut transferred: u32 = 0;
            // SAFETY: Retrieving byte count for completed overlapped write.
            if unsafe { GetOverlappedResult(handle, &raw const ov, &raw mut transferred, FALSE) }
                != FALSE
            {
                transferred as usize
            } else {
                immediate_bytes as usize
            }
        } else {
            // SAFETY: `GetLastError` retrieves failure code for `WriteFile`.
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            let wait_ms = u32::try_from(rem.as_millis()).unwrap_or(u32::MAX);
            // SAFETY: `ev.raw()` is bound to `ov`.
            let wait = unsafe { WaitForSingleObject(ev.raw(), wait_ms) };
            if wait != WAIT_OBJECT_0 {
                // SAFETY: Cancel pending write and wait before `ov` drops.
                unsafe {
                    CancelIoEx(handle, &raw const ov);
                    let mut dummy: u32 = 0;
                    GetOverlappedResult(handle, &raw const ov, &raw mut dummy, TRUE);
                }
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Named pipe write timed out",
                ));
            }
            let mut transferred: u32 = 0;
            // SAFETY: `ev` signaled completion of `ov`.
            let res =
                unsafe { GetOverlappedResult(handle, &raw const ov, &raw mut transferred, FALSE) };
            if res == FALSE {
                return Err(io::Error::last_os_error());
            }
            transferred as usize
        };

        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "Named pipe wrote 0 bytes",
            ));
        }
        data = &data[written..];
    }
    Ok(())
}

fn read_newline_frame(handle: HANDLE, timeout: Duration) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut acc = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];

    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Timed out waiting for IPC frame",
            ));
        }
        let n = read_overlapped(handle, &mut chunk, rem)?;
        if n == 0 {
            break;
        }
        if let Some(pos) = chunk[..n].iter().position(|&b| b == b'\n') {
            acc.extend_from_slice(&chunk[..pos]);
            break;
        }
        if acc.len() + n > MAX_FRAME_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "IPC frame exceeded 64 KB limit",
            ));
        }
        acc.extend_from_slice(&chunk[..n]);
    }
    Ok(acc)
}

fn handle_pipe_client(pipe: OwnedHandle, daemon: Arc<RwLock<MechrevoDaemon>>) {
    let timeout = Duration::from_secs(2);
    if let Ok(frame) = read_newline_frame(pipe.raw(), timeout) {
        if !frame.is_empty() {
            let payload = String::from_utf8_lossy(&frame);
            let trimmed = payload.trim();
            let read_resp = daemon
                .read()
                .expect("daemon rwlock poisoned")
                .handle_ipc_read_only(trimmed);
            let mut resp_bytes = match read_resp {
                Some(resp) => resp.into_bytes(),
                None => daemon
                    .write()
                    .expect("daemon rwlock poisoned")
                    .handle_ipc_request(trimmed)
                    .into_bytes(),
            };
            resp_bytes.push(b'\n');
            if write_overlapped_all(pipe.raw(), &resp_bytes, timeout).is_ok() {
                // Bounded drain wait replaces blocking `FlushFileBuffers` so a stalled client
                // cannot pin a worker thread indefinitely while normal clients exit on broken pipe.
                let mut drain = [0u8; 1];
                let _ = read_overlapped(pipe.raw(), &mut drain, Duration::from_millis(500));
            }
        }
    }
    // SAFETY: Disconnecting the server pipe instance cleanly before `OwnedHandle` closes it.
    unsafe {
        DisconnectNamedPipe(pipe.raw());
    }
}

/// Runs the event-driven, zero-polling Named Pipe server loop until `shutdown.trigger()` is called.
pub fn run_pipe_server(
    pipe_name: &str,
    daemon: Arc<RwLock<MechrevoDaemon>>,
    shutdown: PipeShutdownSignal,
) -> io::Result<()> {
    let active_clients = Arc::new(AtomicUsize::new(0));
    let pipe_w = to_wide_null(pipe_name);
    let sd = build_pipe_security_descriptor()?;
    let ev = create_manual_event()?;
    // Pre-create the initial pipe instance so at least one listener always exists.
    let mut current_pipe = create_pipe_instance_cached(&pipe_w, &sd)?;

    tracing::info!("IPC Named Pipe server listening on: {}", pipe_name);

    while shutdown.is_running() {
        // SAFETY: `ev` is a valid manual-reset event reused across overlapped connects; reset before issuing the next call.
        unsafe {
            ResetEvent(ev.raw());
        }
        // SAFETY: Zero-initialized `OVERLAPPED` with manual-reset event handle.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.raw();

        // SAFETY: `current_pipe.raw()` is a freshly created overlapped pipe instance.
        let connect_ok = unsafe { ConnectNamedPipe(current_pipe.raw(), &raw mut ov) };
        let connected = if connect_ok != FALSE {
            true
        } else {
            // SAFETY: `GetLastError` reads status from `ConnectNamedPipe`.
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_CONNECTED {
                true
            } else if err == ERROR_IO_PENDING {
                let handles = [ev.raw(), shutdown.event_raw()];
                // SAFETY: Block with INFINITE timeout (0 idle wakeups) until connect or shutdown event fires.
                let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), FALSE, INFINITE) };
                if wait == WAIT_OBJECT_0 {
                    let mut dummy: u32 = 0;
                    // SAFETY: `ev` signaled connection completion.
                    unsafe {
                        GetOverlappedResult(current_pipe.raw(), &raw const ov, &raw mut dummy, FALSE)
                            != FALSE
                    }
                } else {
                    // SAFETY: Shutdown or wait error; cancel pending `ConnectNamedPipe` before `ov` drops.
                    unsafe {
                        CancelIoEx(current_pipe.raw(), &raw const ov);
                        let mut dummy: u32 = 0;
                        GetOverlappedResult(current_pipe.raw(), &raw const ov, &raw mut dummy, TRUE);
                    }
                    if !shutdown.is_running() || wait == WAIT_OBJECT_0 + 1 {
                        return Ok(());
                    }
                    false
                }
            } else {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
        };

        if !connected {
            current_pipe = create_pipe_instance_cached(&pipe_w, &sd)?;
            continue;
        }

        // Create the next listener BEFORE dispatching the connected handle to eliminate
        // the transient 0-instance ERROR_FILE_NOT_FOUND window for concurrent clients.
        let next_pipe = create_pipe_instance_cached(&pipe_w, &sd)?;
        let accepted = std::mem::replace(&mut current_pipe, next_pipe);

        if active_clients.load(Ordering::Relaxed) >= MAX_CONCURRENT_CLIENTS {
            tracing::warn!(
                "Max concurrent IPC clients ({}) reached, dropping Named Pipe client.",
                MAX_CONCURRENT_CLIENTS
            );
            // SAFETY: `accepted.raw()` is connected; disconnect before closing.
            unsafe {
                DisconnectNamedPipe(accepted.raw());
            }
            continue;
        }

        active_clients.fetch_add(1, Ordering::SeqCst);
        let clients_counter = active_clients.clone();
        let daemon_clone = daemon.clone();
        thread::spawn(move || {
            struct ClientGuard(Arc<AtomicUsize>);
            impl Drop for ClientGuard {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let _guard = ClientGuard(clients_counter);
            handle_pipe_client(accepted, daemon_clone);
        });
    }

    Ok(())
}

/// Sends an `IpcRequest` over a Windows Named Pipe and parses the JSON `IpcResponse`.
pub fn send_request_to(
    pipe_name: &str,
    req: &IpcRequest,
    timeout: Duration,
) -> std::result::Result<IpcResponse, String> {
    let pipe_w = to_wide_null(pipe_name);
    let deadline = Instant::now() + timeout;

    let pipe = loop {
        // SAFETY: `pipe_w` is null-terminated UTF-16; returned handle is validated by `OwnedHandle`.
        let raw = unsafe {
            CreateFileW(
                pipe_w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if let Some(handle) = OwnedHandle::new(raw) {
            break handle;
        }

        // SAFETY: `GetLastError` reads error code from `CreateFileW`.
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_BUSY {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(format!("连接后台守护进程管道超时 ({pipe_name})"));
            }
            let wait_ms = u32::try_from(rem.as_millis().min(500))
                .unwrap_or(500)
                .max(1);
            // SAFETY: `pipe_w` is null-terminated UTF-16; waits briefly for a server pipe instance.
            unsafe {
                WaitNamedPipeW(pipe_w.as_ptr(), wait_ms);
            }
            continue;
        }
        return Err(format!(
            "无法连接后台守护进程 ({pipe_name}): Win32 error {err}"
        ));
    };

    let mut payload = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    payload.push(b'\n');

    let write_rem = deadline.saturating_duration_since(Instant::now());
    if write_rem.is_zero() {
        return Err(format!("发送 IPC 请求超时 ({pipe_name})"));
    }
    write_overlapped_all(pipe.raw(), &payload, write_rem).map_err(|e| e.to_string())?;

    let read_rem = deadline.saturating_duration_since(Instant::now());
    if read_rem.is_zero() {
        return Err(format!("等待 IPC 响应超时 ({pipe_name})"));
    }
    let resp_bytes = read_newline_frame(pipe.raw(), read_rem).map_err(|e| e.to_string())?;
    if resp_bytes.is_empty() {
        return Err("后台守护进程未返回响应".to_string());
    }
    serde_json::from_slice::<IpcResponse>(&resp_bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex, RwLock};

    use crate::backend::windows::ec_transport::EcTransport;
    use crate::backend::windows::power::{WinPlatformOps, WinPowerSnapshot};
    use crate::backend::windows::WindowsBackend;
    use crate::core::gpu::GpuInfo;
    use crate::daemon::{MechrevoDaemon, SystemInfoReport};
    use crate::error::Result;
    use crate::probe::{
        EC_ADDR_BAT_LIMIT_DOWN, EC_ADDR_BAT_LIMIT_UP, EC_ADDR_BAT_RSOC, EC_ADDR_CPU_FAN_RPM_HI,
        EC_ADDR_CPU_FAN_RPM_LO, EC_ADDR_FAN_CTRL, EC_ADDR_FAN_L_DUTY, EC_ADDR_FAN_R_DUTY,
        EC_ADDR_GPU_FAN_RPM_HI, EC_ADDR_GPU_FAN_RPM_LO, EC_ADDR_OEM_BYTE3, EC_ADDR_OEM_BYTE4,
        EC_ADDR_OEM_BYTE9, EC_ADDR_SINGLE_KBL,
    };

    use super::*;

    struct PipeMockEc(Mutex<BTreeMap<u16, u8>>);

    impl PipeMockEc {
        fn new() -> Self {
            let mut regs = BTreeMap::new();
            regs.insert(EC_ADDR_CPU_FAN_RPM_HI, 0x0B);
            regs.insert(EC_ADDR_CPU_FAN_RPM_LO, 0xB8);
            regs.insert(EC_ADDR_GPU_FAN_RPM_HI, 0x0C);
            regs.insert(EC_ADDR_GPU_FAN_RPM_LO, 0x1C);
            regs.insert(EC_ADDR_FAN_CTRL, 0x00);
            regs.insert(EC_ADDR_OEM_BYTE9, 0x00);
            regs.insert(EC_ADDR_OEM_BYTE3, 0x01);
            regs.insert(EC_ADDR_OEM_BYTE4, 0x20);
            regs.insert(EC_ADDR_BAT_LIMIT_UP, 0x00);
            regs.insert(EC_ADDR_BAT_LIMIT_DOWN, 0x00);
            regs.insert(EC_ADDR_BAT_RSOC, 90);
            regs.insert(EC_ADDR_FAN_L_DUTY, 100);
            regs.insert(EC_ADDR_FAN_R_DUTY, 100);
            regs.insert(EC_ADDR_SINGLE_KBL, 0x50);
            Self(Mutex::new(regs))
        }
    }

    impl EcTransport for PipeMockEc {
        fn read_ec(&self, addr: u16) -> Result<u8> {
            Ok(*self.0.lock().unwrap().get(&addr).unwrap_or(&0))
        }

        fn write_ec(&self, addr: u16, value: u8) -> Result<()> {
            self.0.lock().unwrap().insert(addr, value);
            Ok(())
        }

        fn read_smapc_table(&self) -> Result<[u8; 12]> {
            Ok([140, 165, 250, 5, 0, 25, 87, 115, 45, 0, 0, 0])
        }
    }

    struct PipeMockOps;

    impl WinPlatformOps for PipeMockOps {
        fn power_status(&self) -> Result<WinPowerSnapshot> {
            Ok(WinPowerSnapshot {
                ac_online: true,
                battery_percent: Some(90),
                battery_status: "Charging".to_string(),
            })
        }

        fn set_power_overlay(&self, _mode: &str) -> Result<()> {
            Ok(())
        }

        fn cpu_temp_c(&self) -> Option<i32> {
            Some(62)
        }

        fn chassis_name(&self) -> String {
            "JiguangX Series GM6IQ0C".to_string()
        }

        fn gpu_info(&self) -> Result<GpuInfo> {
            Ok(GpuInfo {
                name: "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                current_power_limit_w: 115.0,
                max_power_limit_w: 140.0,
                temperature_c: 55,
                is_suspended: false,
                dynamic_boost_active: None,
            })
        }
    }

    #[test]
    fn test_windows_named_pipe_roundtrip() {
        let pipe_name = format!(r"\\.\pipe\mechrevo-ctl-test-{}", std::process::id());
        let backend = Box::new(WindowsBackend::new(PipeMockEc::new(), PipeMockOps));
        let daemon = Arc::new(RwLock::new(MechrevoDaemon::with_backend(
            backend,
            &pipe_name,
            None,
        )));
        let shutdown = PipeShutdownSignal::new().expect("create shutdown signal");

        let server_pipe = pipe_name.clone();
        let server_daemon = daemon.clone();
        let server_shutdown = shutdown.clone();
        let handle = thread::spawn(move || {
            run_pipe_server(&server_pipe, server_daemon, server_shutdown).unwrap();
        });

        // Wait briefly for server to create initial pipe instance.
        let mut info_resp = None;
        for _ in 0..20 {
            if let Ok(r) = send_request_to(&pipe_name, &IpcRequest::GetInfo, Duration::from_secs(2)) {
                info_resp = Some(r);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let info_resp = info_resp.expect("Named Pipe client should connect and receive GetInfo");
        assert!(info_resp.success);
        let report: SystemInfoReport =
            serde_json::from_str(info_resp.message.as_deref().unwrap()).unwrap();
        assert_eq!(report.chassis, "JiguangX Series GM6IQ0C");

        let prof_resp = send_request_to(
            &pipe_name,
            &IpcRequest::Profile {
                mode: "turbo".to_string(),
            },
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(prof_resp.success);

        let bat_resp = send_request_to(
            &pipe_name,
            &IpcRequest::Battery { threshold: 80 },
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(bat_resp.success);

        let fan_resp = send_request_to(
            &pipe_name,
            &IpcRequest::FanBoost { enable: true },
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(fan_resp.success);

        let stop_start = Instant::now();
        shutdown.trigger();
        handle.join().expect("Named Pipe server must exit cleanly");
        assert!(
            stop_start.elapsed() < Duration::from_millis(200),
            "Event-driven shutdown must wake immediately, took {:?}",
            stop_start.elapsed()
        );
    }
}
