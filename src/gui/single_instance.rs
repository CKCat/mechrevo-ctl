//! Single-instance guard and existing-window activation signaling for `mechrevo-gui`.

pub const DEFAULT_LOCK_NAME: &str = "Local\\MechrevoControlCenterGuiSingleInstance";
pub const DEFAULT_ACTIVATE_EVENT_NAME: &str = "Local\\MechrevoControlCenterGuiActivate";

/// Returns whether launching a duplicate GUI instance should activate the running window.
pub const fn should_activate_existing_instance(start_minimized: bool) -> bool {
    !start_minimized
}

/// Result of attempting to acquire the GUI single-instance lock.
pub enum AcquireOutcome {
    Acquired(SingleInstanceGuard),
    AlreadyRunning,
}

#[cfg(windows)]
mod platform {
    use std::ptr::null;
    use std::thread::{self, JoinHandle};

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForMultipleObjects,
        EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, FindWindowW, IsIconic, SetForegroundWindow,
        ShowWindowAsync, ASFW_ANY, SW_RESTORE, SW_SHOW,
    };

    use super::AcquireOutcome;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[derive(Clone, Copy)]
    struct SendHandle(usize);

    impl SendHandle {
        fn new(handle: HANDLE) -> Self {
            Self(handle as usize)
        }

        fn as_raw(self) -> HANDLE {
            self.0 as HANDLE
        }

        fn close(self) {
            if self.0 != 0 {
                // SAFETY: `self.0` wraps a valid Win32 kernel object handle owned by this guard.
                unsafe {
                    let _ = CloseHandle(self.as_raw());
                }
            }
        }
    }

    pub struct SingleInstanceGuard {
        mutex_handle: SendHandle,
        activate_event: Option<SendHandle>,
        stop_event: Option<SendHandle>,
        listener_thread: Option<JoinHandle<()>>,
    }

    impl SingleInstanceGuard {
        pub fn acquire(
            lock_name: &str,
            activate_event_name: &str,
        ) -> Result<AcquireOutcome, String> {
            let wide_lock = to_wide_null(lock_name);
            // SAFETY: Passing a valid null-terminated UTF-16 mutex name; `bInitialOwner = 0` avoids
            // thread-affinity requirements on cleanup while `ERROR_ALREADY_EXISTS` still detects duplicates.
            let mutex = unsafe { CreateMutexW(null(), 0, wide_lock.as_ptr()) };
            if mutex.is_null() {
                return Err(format!(
                    "CreateMutexW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            // SAFETY: Immediately reading Win32 thread-local last-error code after `CreateMutexW`.
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                // SAFETY: `mutex` is a non-null Win32 handle we must release before exiting.
                unsafe {
                    let _ = CloseHandle(mutex);
                }
                return Ok(AcquireOutcome::AlreadyRunning);
            }

            let activate_event = if activate_event_name.is_empty() {
                None
            } else {
                let wide_event = to_wide_null(activate_event_name);
                // SAFETY: Creating a named auto-reset Win32 event for duplicate-instance activation.
                let ev = unsafe { CreateEventW(null(), 0, 0, wide_event.as_ptr()) };
                if ev.is_null() {
                    None
                } else {
                    Some(SendHandle::new(ev))
                }
            };

            Ok(AcquireOutcome::Acquired(Self {
                mutex_handle: SendHandle::new(mutex),
                activate_event,
                stop_event: None,
                listener_thread: None,
            }))
        }

        pub fn start_activation_listener(&mut self, on_activate: Box<dyn Fn() + Send + 'static>) {
            let Some(activate_handle) = self.activate_event else {
                return;
            };
            if self.listener_thread.is_some() {
                return;
            }
            // SAFETY: Creating an unnamed manual-reset Win32 event used purely to stop the listener on Drop.
            let stop_raw = unsafe { CreateEventW(null(), 1, 0, null()) };
            if stop_raw.is_null() {
                return;
            }
            let stop_handle = SendHandle::new(stop_raw);
            self.stop_event = Some(stop_handle);

            let handle = thread::Builder::new()
                .name("mechrevo-win-activate".to_string())
                .spawn(move || {
                    let handles = [activate_handle.as_raw(), stop_handle.as_raw()];
                    loop {
                        // SAFETY: Both `HANDLE`s remain valid until `Drop` signals `stop_handle` and joins this thread.
                        let wait_res =
                            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                        if wait_res == WAIT_OBJECT_0 {
                            on_activate();
                        } else {
                            break;
                        }
                    }
                });

            match handle {
                Ok(jh) => {
                    self.listener_thread = Some(jh);
                }
                Err(_) => {
                    if let Some(sh) = self.stop_event.take() {
                        sh.close();
                    }
                }
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if let Some(stop_handle) = self.stop_event {
                // SAFETY: `stop_handle` is a valid manual-reset event handle waking `WaitForMultipleObjects`.
                unsafe {
                    let _ = SetEvent(stop_handle.as_raw());
                }
            }
            if let Some(jh) = self.listener_thread.take() {
                let _ = jh.join();
            }
            if let Some(stop_handle) = self.stop_event.take() {
                stop_handle.close();
            }
            if let Some(activate_handle) = self.activate_event.take() {
                activate_handle.close();
            }
            self.mutex_handle.close();
        }
    }

    pub fn notify_existing_instance(
        activate_event_name: &str,
        fallback_window_title: Option<&str>,
    ) -> bool {
        // SAFETY: Grants foreground activation rights to the running GUI process before waking it.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }

        if !activate_event_name.is_empty() {
            let wide_event = to_wide_null(activate_event_name);
            // SAFETY: Valid null-terminated UTF-16 event name.
            let ev = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wide_event.as_ptr()) };
            if !ev.is_null() {
                // SAFETY: `ev` is a non-null event handle opened with `EVENT_MODIFY_STATE`.
                unsafe {
                    let ok = SetEvent(ev) != 0;
                    let _ = CloseHandle(ev);
                    if ok {
                        return true;
                    }
                }
            }
        }

        if let Some(title) = fallback_window_title.filter(|t| !t.is_empty()) {
            let wide_title = to_wide_null(title);
            // SAFETY: Standard Win32 top-level window lookup by title.
            let hwnd = unsafe { FindWindowW(null(), wide_title.as_ptr()) };
            if !hwnd.is_null() {
                // SAFETY: `hwnd` is a non-null HWND returned by `FindWindowW`.
                unsafe {
                    let show_cmd = if IsIconic(hwnd) != 0 {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    };
                    let _ = ShowWindowAsync(hwnd, show_cmd);
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                }
                return true;
            }
        }

        false
    }
}

#[cfg(unix)]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::os::unix::io::AsRawFd;
    use std::path::PathBuf;

    use super::AcquireOutcome;

    pub struct SingleInstanceGuard {
        _lock_file: File,
    }

    fn resolve_unix_lock_path(lock_name: &str) -> PathBuf {
        if lock_name.contains('/') {
            return PathBuf::from(lock_name);
        }
        let sanitized: String = lock_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
            if !runtime_dir.is_empty() {
                return PathBuf::from(runtime_dir).join(format!("{sanitized}.lock"));
            }
        }
        // SAFETY: `getuid()` is always thread-safe and infallible on POSIX systems.
        let uid = unsafe { libc::getuid() };
        std::env::temp_dir().join(format!("{sanitized}-{uid}.lock"))
    }

    impl SingleInstanceGuard {
        pub fn acquire(
            lock_name: &str,
            _activate_event_name: &str,
        ) -> Result<AcquireOutcome, String> {
            let lock_path = resolve_unix_lock_path(lock_name);
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)
                .map_err(|e| format!("Failed to open lock file {}: {e}", lock_path.display()))?;

            // SAFETY: `file.as_raw_fd()` is an open descriptor owned by `file`.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                if matches!(err.raw_os_error(), Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN)
                {
                    return Ok(AcquireOutcome::AlreadyRunning);
                }
                return Err(format!("flock({}) failed: {err}", lock_path.display()));
            }

            Ok(AcquireOutcome::Acquired(Self { _lock_file: file }))
        }

        pub fn start_activation_listener(&mut self, _on_activate: Box<dyn Fn() + Send + 'static>) {}
    }

    pub fn notify_existing_instance(
        _activate_event_name: &str,
        _fallback_window_title: Option<&str>,
    ) -> bool {
        false
    }
}

#[cfg(all(not(windows), not(unix)))]
mod platform {
    use super::AcquireOutcome;

    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub fn acquire(
            _lock_name: &str,
            _activate_event_name: &str,
        ) -> Result<AcquireOutcome, String> {
            Ok(AcquireOutcome::Acquired(Self))
        }

        pub fn start_activation_listener(&mut self, _on_activate: Box<dyn Fn() + Send + 'static>) {}
    }

    pub fn notify_existing_instance(
        _activate_event_name: &str,
        _fallback_window_title: Option<&str>,
    ) -> bool {
        false
    }
}

pub use platform::SingleInstanceGuard;

impl SingleInstanceGuard {
    /// Acquires the default desktop-session single-instance lock for `mechrevo-gui`.
    pub fn acquire_default() -> Result<AcquireOutcome, String> {
        Self::acquire(DEFAULT_LOCK_NAME, DEFAULT_ACTIVATE_EVENT_NAME)
    }
}

/// Signals an already-running GUI instance to restore/focus its window if supported.
pub fn notify_existing_instance(
    activate_event_name: &str,
    fallback_window_title: Option<&str>,
) -> bool {
    platform::notify_existing_instance(activate_event_name, fallback_window_title)
}

/// Signals the default `mechrevo-gui` instance to restore and foreground its main window.
pub fn notify_existing_instance_default(fallback_window_title: &str) -> bool {
    notify_existing_instance(DEFAULT_ACTIVATE_EVENT_NAME, Some(fallback_window_title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn unique_test_names() -> (String, String) {
        let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        #[cfg(windows)]
        {
            (
                format!("Local\\MechrevoTestLock_{pid}_{seq}"),
                format!("Local\\MechrevoTestActivate_{pid}_{seq}"),
            )
        }
        #[cfg(unix)]
        {
            let tmp = std::env::temp_dir();
            (
                tmp.join(format!("mechrevo-test-lock-{pid}-{seq}.lock"))
                    .to_string_lossy()
                    .into_owned(),
                format!("mechrevo-test-activate-{pid}-{seq}"),
            )
        }
    }

    #[test]
    fn test_should_activate_existing_instance_policy() {
        assert!(should_activate_existing_instance(false));
        assert!(!should_activate_existing_instance(true));
    }

    #[test]
    fn test_single_instance_blocks_second_acquire_and_releases_on_drop() {
        let (lock_name, event_name) = unique_test_names();

        let first = SingleInstanceGuard::acquire(&lock_name, &event_name)
            .expect("first acquire should succeed");
        let guard = match first {
            AcquireOutcome::Acquired(g) => g,
            AcquireOutcome::AlreadyRunning => panic!("first acquire must succeed"),
        };

        let second = SingleInstanceGuard::acquire(&lock_name, &event_name)
            .expect("second acquire should not error");
        assert!(
            matches!(second, AcquireOutcome::AlreadyRunning),
            "second acquire while guard is alive must return AlreadyRunning"
        );

        drop(guard);

        let third = SingleInstanceGuard::acquire(&lock_name, &event_name)
            .expect("third acquire after drop should not error");
        assert!(
            matches!(third, AcquireOutcome::Acquired(_)),
            "acquire after guard drop must succeed"
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_activation_event_wakes_listener_callback() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        let (lock_name, event_name) = unique_test_names();
        let outcome = SingleInstanceGuard::acquire(&lock_name, &event_name)
            .expect("acquire for activation listener test should succeed");
        let mut guard = match outcome {
            AcquireOutcome::Acquired(g) => g,
            AcquireOutcome::AlreadyRunning => panic!("expected Acquired"),
        };

        let hits = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let hits_cb = Arc::clone(&hits);
        guard.start_activation_listener(Box::new(move || {
            hits_cb.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(());
        }));

        assert!(
            notify_existing_instance(&event_name, None),
            "notify_existing_instance must signal the named event"
        );

        rx.recv_timeout(Duration::from_secs(2))
            .expect("activation listener must fire within 2 seconds");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        drop(guard);
    }
}
