//! Cross-platform local IPC transport (`UnixStream` on Unix, Named Pipe on Windows).

use std::time::Duration;

use crate::daemon::{IpcRequest, IpcResponse};

#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;

#[cfg(unix)]
pub const DEFAULT_IPC_ENDPOINT: &str = crate::daemon::DEFAULT_SOCKET_PATH;
#[cfg(windows)]
pub const DEFAULT_IPC_ENDPOINT: &str = r"\\.\pipe\mechrevo-ctl";

/// Sends a single JSON IPC request to the specified platform endpoint.
pub fn send_request_to(
    endpoint: &str,
    req: &IpcRequest,
    timeout: Duration,
) -> std::result::Result<IpcResponse, String> {
    #[cfg(unix)]
    {
        unix::send_request_to(endpoint, req, timeout)
    }
    #[cfg(windows)]
    {
        windows::send_request_to(endpoint, req, timeout)
    }
}

/// Sends a single JSON IPC request to the default platform endpoint.
pub fn send_request(
    req: &IpcRequest,
    timeout: Duration,
) -> std::result::Result<IpcResponse, String> {
    send_request_to(DEFAULT_IPC_ENDPOINT, req, timeout)
}

/// Sends an IPC request with bounded retries for daemon startup/resume races.
pub fn send_request_with_retry(
    req: &IpcRequest,
    timeout: Duration,
    max_retries: usize,
) -> Option<IpcResponse> {
    for attempt in 0..max_retries {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
        if let Ok(resp) = send_request(req, timeout) {
            return Some(resp);
        }
    }
    None
}
