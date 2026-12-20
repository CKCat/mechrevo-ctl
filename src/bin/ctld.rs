//! Background daemon binary for MECHREVO hardware control.

#[cfg(not(windows))]
use mechrevo::daemon::MechrevoDaemon;
#[cfg(not(windows))]
use mechrevo::hal::SysfsContext;

#[cfg(unix)]
fn run_daemon() -> std::io::Result<()> {
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, RwLock};
    use std::time::Duration;
    use mechrevo::daemon::DEFAULT_SOCKET_PATH;

    const MAX_CONCURRENT_CLIENTS: usize = 16;
    const MAX_FRAME_BYTES: usize = 64 * 1024;
    let active_clients = Arc::new(AtomicUsize::new(0));

    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();

    // Setup signal handler for clean graceful shutdown
    let _ = ctrlc::set_handler(move || {
        r.store(false, Ordering::SeqCst);
    });

    let socket_path = DEFAULT_SOCKET_PATH;
    let path = Path::new(socket_path);
    if path.exists() {
        let _ = fs::remove_file(path);
    }

    let listener = match UnixListener::bind(socket_path) {
        Ok(l) => {
            // Set 0666 permissions so desktop users can adjust hardware without sudo
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o666));
            tracing::info!("IPC UNIX socket bound: {}", socket_path);
            Some(l)
        }
        Err(e) => {
            tracing::warn!("Failed to bind UNIX socket {}: {}", socket_path, e);
            None
        }
    };

    if let Some(ref l) = listener {
        l.set_nonblocking(true)?;
    }

    // Initialize Linux Netlink KObject UEvent socket for zero-polling hardware event wakeups
    #[cfg(target_os = "linux")]
    let netlink_fd: Option<i32> = {
        const NETLINK_KOBJECT_UEVENT: i32 = 15;
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                NETLINK_KOBJECT_UEVENT,
            )
        };
        if fd >= 0 {
            let mut sa: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            sa.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            sa.nl_groups = 1; // Multicast group 1: kernel uevents

            let bind_res = unsafe {
                libc::bind(
                    fd,
                    &sa as *const _ as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
                )
            };
            if bind_res == 0 {
                tracing::info!("Kernel Netlink UEvent listener: ENABLED (zero-polling energy saving)");
                Some(fd)
            } else {
                tracing::warn!("Failed to bind Netlink socket: errno {}", unsafe { *libc::__errno_location() });
                unsafe { libc::close(fd) };
                None
            }
        } else {
            None
        }
    };

    #[cfg(not(target_os = "linux"))]
    let netlink_fd: Option<i32> = None;

    let ctx = SysfsContext::new();
    let daemon = Arc::new(RwLock::new(MechrevoDaemon::new(
        ctx,
        Some(socket_path.to_string()),
    )));

    tracing::info!("MECHREVO control daemon running (Rust native event-driven engine).");
    {
        let mut d = daemon.write().expect("daemon rwlock poisoned");
        d.evaluate_ac_state();
    }

    while running.load(Ordering::SeqCst) {
        let mut poll_fds: Vec<libc::pollfd> = Vec::with_capacity(2);

        if let Some(ref l) = listener {
            poll_fds.push(libc::pollfd {
                fd: l.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }

        if let Some(n_fd) = netlink_fd {
            poll_fds.push(libc::pollfd {
                fd: n_fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }

        if poll_fds.is_empty() {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }

        // Sleep in poll() until a real hardware uevent occurs or an IPC client connects.
        // 60s timeout acts as an ultra-low-frequency fallback sanity check.
        // Zero busy-looping -> CPU stays in C8/C10 deep package sleep.
        let poll_ret = unsafe {
            libc::poll(
                poll_fds.as_mut_ptr(),
                poll_fds.len() as libc::nfds_t,
                60_000,
            )
        };

        if poll_ret < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            tracing::warn!("poll() failed with non-EINTR error: {err}; backing off 200ms");
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }

        let mut trigger_ac_eval = false;

        // Check Netlink UEvent events
        if let Some(n_fd) = netlink_fd {
            if let Some(pfd) = poll_fds.iter().find(|p| p.fd == n_fd) {
                if (pfd.revents & libc::POLLIN) != 0 {
                    let mut buf = [0u8; 4096];
                    loop {
                        let bytes_read = unsafe {
                            libc::recv(
                                n_fd,
                                buf.as_mut_ptr() as *mut libc::c_void,
                                buf.len(),
                                0,
                            )
                        };
                        if bytes_read <= 0 {
                            break;
                        }
                        let slice = &buf[..bytes_read as usize];
                        if slice.windows(12).any(|w| w == b"power_supply") {
                            trigger_ac_eval = true;
                        }
                    }
                }
            }
        }

        // Check UNIX IPC incoming connections
        if let Some(ref l) = listener {
            let l_fd = l.as_raw_fd();
            if let Some(pfd) = poll_fds.iter().find(|p| p.fd == l_fd) {
                if (pfd.revents & libc::POLLIN) != 0 {
                    while let Ok((mut stream, _)) = l.accept() {
                        let current_clients = active_clients.load(Ordering::Relaxed);
                        if current_clients >= MAX_CONCURRENT_CLIENTS {
                            tracing::warn!(
                                "Max concurrent IPC clients ({}) reached, dropping connection.",
                                MAX_CONCURRENT_CLIENTS
                            );
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            continue;
                        }

                        active_clients.fetch_add(1, Ordering::SeqCst);
                        let clients_counter = active_clients.clone();
                        let daemon_clone = daemon.clone();
                        // Spawn isolated worker thread with 1.0s timeout to prevent Slowloris DoS
                        std::thread::spawn(move || {
                            struct ClientGuard(Arc<AtomicUsize>);
                            impl Drop for ClientGuard {
                                fn drop(&mut self) {
                                    self.0.fetch_sub(1, Ordering::SeqCst);
                                }
                            }
                            let _guard = ClientGuard(clients_counter);

                            // 显式切为阻塞模式，确保 1.0s 超时在所有 Unix 平台与内核版本均 100% 生效
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));

                            let mut buf = Vec::with_capacity(512);
                            let mut chunk = [0u8; 1024];
                            loop {
                                match stream.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        if buf.len() + n > MAX_FRAME_BYTES {
                                            tracing::warn!("UNIX IPC frame exceeded 64 KB limit");
                                            buf.clear();
                                            break;
                                        }
                                        buf.extend_from_slice(&chunk[..n]);
                                    }
                                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {
                                        continue;
                                    }
                                    Err(_) => break,
                                }
                            }
                            if !buf.is_empty() {
                                let payload = String::from_utf8_lossy(&buf);
                                let read_resp = daemon_clone
                                    .read()
                                    .expect("daemon rwlock poisoned")
                                    .handle_ipc_read_only(&payload);
                                let response_str = match read_resp {
                                    Some(resp) => resp,
                                    None => daemon_clone
                                        .write()
                                        .expect("daemon rwlock poisoned")
                                        .handle_ipc_request(&payload),
                                };
                                let _ = stream.write_all(response_str.as_bytes());
                                let _ = stream.shutdown(std::net::Shutdown::Write);
                            }
                        });
                    }
                }
            }
        }

        // Trigger AC state check if netlink detected power change or poll timed out
        if trigger_ac_eval || poll_ret == 0 {
            let mut d = daemon.write().expect("daemon rwlock poisoned");
            d.evaluate_ac_state();
        }
    }

    if let Some(n_fd) = netlink_fd {
        unsafe { libc::close(n_fd) };
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    tracing::info!("MECHREVO control daemon stopped.");
    Ok(())
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DaemonControlEvent {
    PowerStatusChanged,
    SystemResumed,
    Shutdown,
}

#[cfg(windows)]
fn dispatch_daemon_event(
    daemon: &mut mechrevo::daemon::MechrevoDaemon,
    event: DaemonControlEvent,
) -> bool {
    match event {
        DaemonControlEvent::PowerStatusChanged => {
            daemon.evaluate_ac_state();
            true
        }
        DaemonControlEvent::SystemResumed => {
            tracing::info!("System resumed -> triggering reload_profile self-healing");
            let _ = daemon.handle_ipc_request(r#"{"action":"reload_profile"}"#);
            true
        }
        DaemonControlEvent::Shutdown => false,
    }
}

#[cfg(windows)]
mod win_service {
    use std::ffi::OsString;
    use std::sync::{mpsc, Arc, RwLock};
    use std::time::Duration;

    use mechrevo::backend::windows::power::is_gcu_bridge_running;
    use mechrevo::backend::windows::WindowsBackend;
    use mechrevo::daemon::{default_state_file_path, MechrevoDaemon};
    use mechrevo::ipc::{
        windows::{run_pipe_server, PipeShutdownSignal},
        DEFAULT_IPC_ENDPOINT,
    };
    use windows_service::define_windows_service;
    use windows_service::service::{
        PowerEventParam, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
        ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{
        self, ServiceControlHandlerResult, ServiceStatusHandle,
    };
    use windows_service::service_dispatcher;

    use super::{dispatch_daemon_event, DaemonControlEvent};

    pub const SERVICE_NAME: &str = "MechrevoCtld";
    pub const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: i32 = 1063;

    define_windows_service!(ffi_service_main, service_main);

    pub fn start_dispatcher() -> windows_service::Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main)
    }

    fn update_status(
        handle: &ServiceStatusHandle,
        current_state: ServiceState,
        controls_accepted: ServiceControlAccept,
        exit_code: ServiceExitCode,
        wait_hint: Duration,
    ) {
        let status = ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state,
            controls_accepted,
            exit_code,
            checkpoint: 0,
            wait_hint,
            process_id: None,
        };
        if let Err(e) = handle.set_service_status(status) {
            tracing::warn!("Failed to update SCM service status: {}", e);
        }
    }

    fn service_main(_arguments: Vec<OsString>) {
        if let Err(e) = run_service() {
            tracing::error!("Windows service exited with error: {}", e);
        }
    }

    fn run_service() -> windows_service::Result<()> {
        let shutdown = PipeShutdownSignal::new().map_err(windows_service::Error::Winapi)?;
        let (event_tx, event_rx) = mpsc::channel::<DaemonControlEvent>();

        let handler_shutdown = shutdown.clone();
        let handler_tx = event_tx.clone();
        let status_handle = service_control_handler::register(SERVICE_NAME, move |control_event| {
            match control_event {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    handler_shutdown.trigger();
                    let _ = handler_tx.send(DaemonControlEvent::Shutdown);
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::PowerEvent(power_event) => match power_event {
                    PowerEventParam::PowerStatusChange => {
                        let _ = handler_tx.send(DaemonControlEvent::PowerStatusChanged);
                        ServiceControlHandlerResult::NoError
                    }
                    PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend => {
                        let _ = handler_tx.send(DaemonControlEvent::SystemResumed);
                        ServiceControlHandlerResult::NoError
                    }
                    _ => ServiceControlHandlerResult::NoError,
                },
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            }
        })?;

        update_status(
            &status_handle,
            ServiceState::StartPending,
            ServiceControlAccept::empty(),
            ServiceExitCode::NO_ERROR,
            Duration::from_secs(5),
        );

        if is_gcu_bridge_running() {
            tracing::error!(
                "检测到官方服务 GCUBridge 正在运行。为防止双服务并发写 EC，MechrevoCtld 服务已拒绝启动。"
            );
            update_status(
                &status_handle,
                ServiceState::Stopped,
                ServiceControlAccept::empty(),
                ServiceExitCode::ServiceSpecific(1),
                Duration::default(),
            );
            return Ok(());
        }

        let backend = match WindowsBackend::open() {
            Ok(b) => b,
            Err(e) => {
                tracing::error!("Failed to open Windows hardware backend: {}", e);
                update_status(
                    &status_handle,
                    ServiceState::Stopped,
                    ServiceControlAccept::empty(),
                    ServiceExitCode::ServiceSpecific(2),
                    Duration::default(),
                );
                return Ok(());
            }
        };

        let daemon = Arc::new(RwLock::new(MechrevoDaemon::with_backend(
            Box::new(backend),
            DEFAULT_IPC_ENDPOINT,
            Some(default_state_file_path()),
        )));
        {
            let mut d = daemon.write().expect("daemon rwlock poisoned");
            d.evaluate_ac_state();
        }

        let event_daemon = daemon.clone();
        let event_shutdown = shutdown.clone();
        let event_thread = std::thread::spawn(move || {
            while event_shutdown.is_running() {
                match event_rx.recv_timeout(Duration::from_secs(60)) {
                    Ok(ev) => {
                        let mut d = event_daemon.write().expect("daemon rwlock poisoned");
                        if !dispatch_daemon_event(&mut d, ev) {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let mut d = event_daemon.write().expect("daemon rwlock poisoned");
                        d.evaluate_ac_state();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        update_status(
            &status_handle,
            ServiceState::Running,
            ServiceControlAccept::STOP
                | ServiceControlAccept::SHUTDOWN
                | ServiceControlAccept::POWER_EVENT,
            ServiceExitCode::NO_ERROR,
            Duration::default(),
        );
        tracing::info!("MECHREVO Windows Service running (event-driven PowerEvent engine).");

        let pipe_res = run_pipe_server(DEFAULT_IPC_ENDPOINT, daemon, shutdown.clone());
        shutdown.trigger();
        let _ = event_tx.send(DaemonControlEvent::Shutdown);
        let _ = event_thread.join();

        let exit_code = match pipe_res {
            Ok(()) => ServiceExitCode::NO_ERROR,
            Err(e) => {
                tracing::error!("Named Pipe server exited with error: {}", e);
                ServiceExitCode::ServiceSpecific(3)
            }
        };
        update_status(
            &status_handle,
            ServiceState::Stopped,
            ServiceControlAccept::empty(),
            exit_code,
            Duration::default(),
        );
        tracing::info!("MECHREVO Windows Service stopped.");
        Ok(())
    }
}

#[cfg(windows)]
fn run_console_daemon() -> std::io::Result<()> {
    use std::sync::{mpsc, Arc, RwLock};
    use std::time::Duration;

    use mechrevo::backend::windows::power::is_gcu_bridge_running;
    use mechrevo::backend::windows::WindowsBackend;
    use mechrevo::daemon::{default_state_file_path, MechrevoDaemon};
    use mechrevo::ipc::{
        windows::{run_pipe_server, PipeShutdownSignal},
        DEFAULT_IPC_ENDPOINT,
    };

    if is_gcu_bridge_running() {
        let msg = "检测到官方服务 GCUBridge 正在运行。为防止双服务并发写入 EC 寄存器引发硬件异常，mechrevo-ctld 已拒绝启动。请先停止并禁用 GCUBridge 服务后再运行。";
        tracing::error!("{}", msg);
        eprintln!("[!] Error: {msg}");
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, msg));
    }

    let backend = WindowsBackend::open().map_err(|e| {
        std::io::Error::other(format!("Failed to open Windows hardware backend: {e}"))
    })?;

    let state_path = default_state_file_path();
    let daemon = Arc::new(RwLock::new(MechrevoDaemon::with_backend(
        Box::new(backend),
        DEFAULT_IPC_ENDPOINT,
        Some(state_path),
    )));

    {
        let mut d = daemon.write().expect("daemon rwlock poisoned");
        d.evaluate_ac_state();
    }

    let shutdown = PipeShutdownSignal::new()?;
    let (event_tx, event_rx) = mpsc::channel::<DaemonControlEvent>();

    let signal_shutdown = shutdown.clone();
    let signal_tx = event_tx.clone();
    if let Err(e) = ctrlc::set_handler(move || {
        signal_shutdown.trigger();
        let _ = signal_tx.send(DaemonControlEvent::Shutdown);
    }) {
        tracing::warn!("Failed to install Ctrl-C handler: {}", e);
    }

    let monitor_shutdown = shutdown.clone();
    let monitor_daemon = daemon.clone();
    let monitor_handle = std::thread::spawn(move || {
        while monitor_shutdown.is_running() {
            match event_rx.recv_timeout(Duration::from_secs(60)) {
                Ok(ev) => {
                    let mut d = monitor_daemon.write().expect("daemon rwlock poisoned");
                    if !dispatch_daemon_event(&mut d, ev) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let mut d = monitor_daemon.write().expect("daemon rwlock poisoned");
                    d.evaluate_ac_state();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    tracing::info!("MECHREVO Windows control daemon running in console mode.");
    let server_res = run_pipe_server(DEFAULT_IPC_ENDPOINT, daemon, shutdown.clone());
    shutdown.trigger();
    let _ = event_tx.send(DaemonControlEvent::Shutdown);
    let _ = monitor_handle.join();
    tracing::info!("MECHREVO control daemon stopped.");
    server_res
}

#[cfg(windows)]
fn run_daemon() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--console") {
        return run_console_daemon();
    }
    if args.iter().any(|a| a == "--service") {
        return win_service::start_dispatcher().map_err(std::io::Error::other);
    }

    match win_service::start_dispatcher() {
        Ok(()) => Ok(()),
        Err(windows_service::Error::Winapi(ref io_err))
            if io_err.raw_os_error()
                == Some(win_service::ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) =>
        {
            run_console_daemon()
        }
        Err(err) => Err(std::io::Error::other(err)),
    }
}

#[cfg(all(not(unix), not(windows)))]
fn run_daemon() -> std::io::Result<()> {
    let ctx = SysfsContext::new();
    let mut daemon = MechrevoDaemon::new(ctx, None);
    tracing::info!("MECHREVO control daemon running in stub mode.");
    daemon.evaluate_ac_state();
    Ok(())
}

fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    run_daemon()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use mechrevo::daemon::{MechrevoDaemon, AC_ONLINE_NODE};
    use mechrevo::hal::SysfsContext;
    use tempfile::tempdir;

    #[test]
    fn test_dispatch_daemon_event_power_and_resume() {
        let dir = tempdir().unwrap();
        let ctx = SysfsContext::with_root(dir.path());

        let ac_node = ctx.resolve(AC_ONLINE_NODE);
        std::fs::create_dir_all(ac_node.parent().unwrap()).unwrap();
        std::fs::write(&ac_node, "1\n").unwrap();

        let bat_base = ctx.resolve("/sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&bat_base).unwrap();
        std::fs::write(bat_base.join("capacity"), "80\n").unwrap();
        std::fs::write(bat_base.join("status"), "Charging\n").unwrap();
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();

        let mut daemon = MechrevoDaemon::new(ctx.clone(), None);
        assert!(dispatch_daemon_event(&mut daemon, DaemonControlEvent::PowerStatusChanged));
        assert_eq!(daemon.last_active_profile, "balanced");

        // Configure 80% battery limit & turbo lock while on AC
        daemon.handle_ipc_request(r#"{"action":"battery","threshold":80}"#);
        daemon.handle_ipc_request(r#"{"action":"profile","mode":"turbo"}"#);
        assert_eq!(daemon.last_active_profile, "turbo");

        // Simulate AC unplugged -> PowerStatusChanged must switch to office
        std::fs::write(&ac_node, "0\n").unwrap();
        assert!(dispatch_daemon_event(&mut daemon, DaemonControlEvent::PowerStatusChanged));
        assert_eq!(daemon.last_active_profile, "office");

        // Simulate volatile EC reset during suspend + wake on battery -> SystemResumed must force office & re-arm 80%
        std::fs::write(bat_base.join("charge_control_end_threshold"), "100\n").unwrap();
        assert!(dispatch_daemon_event(&mut daemon, DaemonControlEvent::SystemResumed));
        assert_eq!(daemon.last_active_profile, "office");
        assert_eq!(
            std::fs::read_to_string(bat_base.join("charge_control_end_threshold"))
                .unwrap()
                .trim(),
            "80"
        );

        // Shutdown returns false
        assert!(!dispatch_daemon_event(&mut daemon, DaemonControlEvent::Shutdown));
    }
}
