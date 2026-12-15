//! Unix domain socket IPC client transport.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::daemon::{IpcRequest, IpcResponse};

/// Sends an `IpcRequest` over a Unix domain socket and reads the JSON `IpcResponse`.
pub fn send_request_to(
    socket_path: &str,
    req: &IpcRequest,
    timeout: Duration,
) -> std::result::Result<IpcResponse, String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|e| format!("无法连接后台守护进程 ({socket_path}): {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;

    let payload = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    stream.write_all(&payload).map_err(|e| e.to_string())?;
    let _ = stream.shutdown(std::net::Shutdown::Write);

    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.is_empty() {
        return Err("后台守护进程未返回响应".to_string());
    }
    serde_json::from_slice::<IpcResponse>(&buf).map_err(|e| e.to_string())
}
