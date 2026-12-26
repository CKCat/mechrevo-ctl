//! System tray integration (`ksni` on Linux, `tray-icon` + `muda` on Windows).

use std::sync::atomic::{AtomicBool, AtomicIsize};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use eframe::egui;

use super::worker::IpcAction;

#[derive(Clone, Debug)]
pub enum TrayCommand {
    ToggleWindow,
    ShowWindow,
    #[allow(dead_code)]
    HideWindow,
    SetProfile(String),
    SetFanBoost(bool),
    SetBattery(u32),
    Quit,
}

/// Win32 HWND preparation action required before posting `WM_CLOSE` on quit so that
/// eframe/winit actually runs one frame (hidden windows never receive `WM_PAINT`,
/// and minimized windows skip redraws in eframe).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinQuitWakeAction {
    None,
    ShowNoActivate,
    Restore,
}

/// Computes the target visibility for a Windows tray left-click toggle, preferring the live
/// Win32 HWND visibility (`!is_iconic && is_visible`) and falling back to `cached_visible`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn decide_win_toggle_visibility(
    win32_shown_and_not_iconic: Option<bool>,
    cached_visible: bool,
) -> bool {
    !win32_shown_and_not_iconic.unwrap_or(cached_visible)
}

/// Determines how a Windows HWND must be woken before `WM_CLOSE` can run through eframe.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn decide_win_quit_wake_action(is_visible: bool, is_iconic: bool) -> WinQuitWakeAction {
    if is_iconic {
        WinQuitWakeAction::Restore
    } else if !is_visible {
        WinQuitWakeAction::ShowNoActivate
    } else {
        WinQuitWakeAction::None
    }
}

/// Ordered Win32 `ShowWindow` steps required when hiding the window to the system tray.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinHideStep {
    Minimize,
    Hide,
}

/// Returns the ordered hide sequence (`Minimize` before `Hide`) so Win32 keeps `IsIconic=true`.
#[cfg_attr(not(windows), allow(dead_code))]
pub const fn win_hide_sequence() -> [WinHideStep; 2] {
    [WinHideStep::Minimize, WinHideStep::Hide]
}

/// Returns whether tray actions should wake the egui context for repainting.
#[cfg_attr(not(windows), allow(dead_code))]
pub const fn should_request_tray_repaint(window_visible: bool) -> bool {
    window_visible
}

#[derive(Clone)]
pub struct MechrevoTray {
    pub active_profile: String,
    pub fan_boost: bool,
    pub cpu_temp: Option<i32>,
    pub gpu_temp: Option<i32>,
    pub gpu_d3cold: bool,
    pub battery_th: Option<u32>,
    pub ac_online: bool,
    pub tray_tx: Sender<TrayCommand>,
    pub action_tx: Sender<IpcAction>,
    pub is_window_visible: Arc<AtomicBool>,
    pub force_quit: Arc<AtomicBool>,
    pub main_hwnd: Arc<AtomicIsize>,
    pub ctx: egui::Context,
}

/// Formats the system tray tooltip strings.
/// Explicitly reports PCIe RTD3 D3cold deep sleep state (0W) instead of misleading "--".
pub fn format_tray_tooltip(
    active_profile: &str,
    cpu_temp: Option<i32>,
    gpu_temp: Option<i32>,
    gpu_d3cold: bool,
    ac_online: bool,
    fan_boost: bool,
) -> (String, String) {
    let prof_name = match active_profile {
        "turbo" => "狂暴满血 (105W/140W)",
        "office" => "办公静音 (45W/0W)",
        _ => "日常平衡 (75W/115W)",
    };
    let cpu_str = cpu_temp
        .map(|t| format!("{}°C", t))
        .unwrap_or_else(|| "--".to_string());
    let gpu_str = if gpu_d3cold {
        "深度休眠 (0W)".to_string()
    } else if let Some(t) = gpu_temp {
        format!("{}°C", t)
    } else {
        "离线".to_string()
    };
    let pwr_str = if ac_online { "AC 适配器供电" } else { "电池供电" };
    let boost_str = if fan_boost { " | 强冷开启" } else { "" };

    (
        format!("机械革命控制中心 - {}", prof_name),
        format!("CPU: {} | GPU: {} | {}{}", cpu_str, gpu_str, pwr_str, boost_str),
    )
}

/// Generates a 32x32 RGBA8 tray icon badge tinted by the active performance profile.
pub fn generate_tray_icon_rgba(profile: &str) -> Vec<u8> {
    const SIZE: usize = 32;
    let accent: [u8; 4] = match profile {
        "turbo" => [244, 63, 94, 255],    // Crimson/Rose accent
        "office" => [34, 197, 94, 255],   // Emerald green accent
        _ => [0, 210, 184, 255],          // Mechrevo cyan accent
    };
    let bg: [u8; 4] = [18, 22, 28, 255];

    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let center = 15.5_f32;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * SIZE + x) * 4;

            if dist <= 14.5 {
                let is_ring = (11.5..=14.5).contains(&dist);
                // Crisp 15px-tall stylized 'M' glyph centered in the badge
                let in_left_bar = (8..=10).contains(&x) && (9..=22).contains(&y);
                let in_right_bar = (21..=23).contains(&x) && (9..=22).contains(&y);
                let in_left_diag = (11..=15).contains(&x) && {
                    let expected_y = 9 + (x - 10) * 2;
                    y >= expected_y && y <= expected_y + 2 && y <= 19
                };
                let in_right_diag = (16..=20).contains(&x) && {
                    let expected_y = 9 + (21 - x) * 2;
                    y >= expected_y && y <= expected_y + 2 && y <= 19
                };

                let pixel = if is_ring || in_left_bar || in_right_bar || in_left_diag || in_right_diag
                {
                    accent
                } else {
                    bg
                };
                rgba[idx..idx + 4].copy_from_slice(&pixel);
            }
        }
    }
    rgba
}

/// Maps a native tray menu item identifier into a `TrayCommand`.
pub fn map_tray_menu_id(id: &str, current_fan_boost: bool) -> Option<TrayCommand> {
    match id {
        "profile_turbo" => Some(TrayCommand::SetProfile("turbo".to_string())),
        "profile_balanced" => Some(TrayCommand::SetProfile("balanced".to_string())),
        "profile_office" => Some(TrayCommand::SetProfile("office".to_string())),
        "fan_boost" => Some(TrayCommand::SetFanBoost(!current_fan_boost)),
        "bat_80" => Some(TrayCommand::SetBattery(80)),
        "bat_100" => Some(TrayCommand::SetBattery(100)),
        "bat_60" => Some(TrayCommand::SetBattery(60)),
        "show_window" => Some(TrayCommand::ShowWindow),
        "quit" => Some(TrayCommand::Quit),
        _ => None,
    }
}

/// Applies a hardware selection `TrayCommand` onto `MechrevoTray` state immediately,
/// returning `true` if `active_profile` changed (so callers can refresh the tray icon badge).
pub fn apply_tray_menu_selection(state: &mut MechrevoTray, cmd: &TrayCommand) -> bool {
    match cmd {
        TrayCommand::SetProfile(profile) => {
            let changed = state.active_profile != *profile;
            state.active_profile = profile.clone();
            changed
        }
        TrayCommand::SetFanBoost(enable) => {
            state.fan_boost = *enable;
            false
        }
        TrayCommand::SetBattery(threshold) => {
            state.battery_th = Some(*threshold);
            false
        }
        TrayCommand::ToggleWindow
        | TrayCommand::ShowWindow
        | TrayCommand::HideWindow
        | TrayCommand::Quit => false,
    }
}

/// Cross-platform system tray handle abstraction.
pub struct TrayServiceHandle {
    #[cfg(target_os = "linux")]
    inner: ksni::blocking::Handle<MechrevoTray>,
    #[cfg(windows)]
    inner: win_tray::WinTrayHandle,
}

impl TrayServiceHandle {
    #[cfg(target_os = "linux")]
    pub fn spawn(tray: MechrevoTray) -> Result<Self, String> {
        use ksni::blocking::TrayMethods;
        tray.spawn()
            .map(|inner| Self { inner })
            .map_err(|e| e.to_string())
    }

    #[cfg(windows)]
    pub fn spawn(tray: MechrevoTray) -> Result<Self, String> {
        win_tray::WinTrayHandle::spawn(tray).map(|inner| Self { inner })
    }

    #[cfg(all(not(target_os = "linux"), not(windows)))]
    pub fn spawn(_tray: MechrevoTray) -> Result<Self, String> {
        Err("System tray is not supported on this platform".to_string())
    }

    #[cfg(target_os = "linux")]
    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut MechrevoTray) + Send + 'static,
    {
        let _ = self.inner.update(f);
    }

    #[cfg(windows)]
    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut MechrevoTray) + Send + 'static,
    {
        self.inner.update(f);
    }

    #[cfg(all(not(target_os = "linux"), not(windows)))]
    pub fn update<F>(&self, _f: F)
    where
        F: FnOnce(&mut MechrevoTray) + Send + 'static,
    {
    }

    #[cfg(target_os = "linux")]
    pub fn shutdown(self) {
        let _ = self.inner.shutdown();
    }

    #[cfg(windows)]
    pub fn shutdown(self) {
        self.inner.shutdown();
    }

    #[cfg(all(not(target_os = "linux"), not(windows)))]
    pub fn shutdown(self) {}

    #[cfg(windows)]
    pub fn request_show_window(&self) {
        self.inner.request_show_window();
    }

    #[cfg(not(windows))]
    pub fn request_show_window(&self) {}
}

#[cfg(windows)]
/// Finds the top-level Win32 `HWND` owned by the current process matching `title` verbatim.
/// Returns `0` if not found yet.
pub fn find_main_window_hwnd(title: &str) -> isize {
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    if title.is_empty() {
        return 0;
    }

    struct FindWindowCtx {
        target_pid: u32,
        target_title_utf16: Vec<u16>,
        found: HWND,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if lparam == 0 {
            return 1;
        }
        // SAFETY: `lparam` points to the live stack-allocated `FindWindowCtx` for the duration of `EnumWindows`.
        let ctx = unsafe { &mut *(lparam as *mut FindWindowCtx) };
        let mut pid: u32 = 0;
        // SAFETY: Standard Win32 query on a valid `HWND` provided by `EnumWindows`.
        unsafe {
            GetWindowThreadProcessId(hwnd, &raw mut pid);
        }
        if pid != ctx.target_pid {
            return 1;
        }
        let mut buf = [0u16; 512];
        // SAFETY: `buf` has capacity 512 UTF-16 code units.
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), 512) };
        if len > 0 {
            let slice = &buf[..usize::try_from(len).unwrap_or(0)];
            if slice == ctx.target_title_utf16.as_slice() {
                ctx.found = hwnd;
                return 0;
            }
        }
        1
    }

    let mut ctx = FindWindowCtx {
        // SAFETY: Querying current process ID is always safe.
        target_pid: unsafe { GetCurrentProcessId() },
        target_title_utf16: title.encode_utf16().collect(),
        found: null_mut(),
    };
    // SAFETY: `EnumWindows` synchronously invokes `enum_windows_proc` before returning.
    unsafe {
        EnumWindows(Some(enum_windows_proc), (&raw mut ctx) as LPARAM);
    }
    ctx.found as isize
}

#[cfg(windows)]
/// Brings an existing Win32 window handle to the foreground if still valid.
pub fn bring_hwnd_to_front(hwnd_raw: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, IsWindow, SetForegroundWindow,
    };

    if hwnd_raw == 0 {
        return;
    }
    let hwnd = hwnd_raw as HWND;
    // SAFETY: Validated non-null `HWND` via `IsWindow` before invoking Win32 z-order calls.
    unsafe {
        if IsWindow(hwnd) != 0 {
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(windows)]
/// Minimizes and hides an existing Win32 window handle to the system tray so `eframe`
/// recognizes `IsIconic() == true` and drops repaints cleanly (0% idle CPU) without
/// leaving a taskbar button visible.
pub fn hide_hwnd_to_tray(hwnd_raw: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindow, ShowWindowAsync, SW_HIDE, SW_MINIMIZE,
    };

    if hwnd_raw == 0 {
        return;
    }
    let hwnd = hwnd_raw as HWND;
    // SAFETY: Validated non-null `HWND` via `IsWindow` before issuing async show transitions.
    unsafe {
        if IsWindow(hwnd) != 0 {
            for step in win_hide_sequence() {
                let cmd = match step {
                    WinHideStep::Minimize => SW_MINIMIZE,
                    WinHideStep::Hide => SW_HIDE,
                };
                let _ = ShowWindowAsync(hwnd, cmd);
            }
        }
    }
}

#[cfg(windows)]
mod win_tray {
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};

    use eframe::egui;
    use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, DispatchMessageW, GetMessageW, IsIconic, IsWindow, IsWindowVisible, MSG,
        PostMessageW, PostThreadMessageW, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
        SetForegroundWindow, ShowWindowAsync, TranslateMessage, WM_APP, WM_CLOSE, WM_QUIT,
    };

    use super::{
        apply_tray_menu_selection, decide_win_quit_wake_action, decide_win_toggle_visibility,
        format_tray_tooltip, hide_hwnd_to_tray, map_tray_menu_id,
        should_request_tray_repaint, IpcAction, MechrevoTray, TrayCommand, WinQuitWakeAction,
    };
    use crate::gui::icons;

    const WM_APP_TRAY_CMD: u32 = WM_APP + 1;

    enum WinTrayMsg {
        Update(Box<dyn FnOnce(&mut MechrevoTray) + Send>),
        MenuClicked(String),
        ToggleWindow,
        ShowWindow,
        Shutdown,
    }

    struct WinMenuItems {
        turbo: CheckMenuItem,
        balanced: CheckMenuItem,
        office: CheckMenuItem,
        fan_boost: CheckMenuItem,
        bat_80: CheckMenuItem,
        bat_100: CheckMenuItem,
        bat_60: CheckMenuItem,
    }

    impl WinMenuItems {
        fn sync(&self, state: &MechrevoTray) {
            self.turbo.set_checked(state.active_profile == "turbo");
            self.balanced.set_checked(state.active_profile == "balanced");
            self.office.set_checked(state.active_profile == "office");
            self.fan_boost.set_checked(state.fan_boost);

            let th = state.battery_th.unwrap_or(80);
            self.bat_60.set_checked(th <= 65);
            self.bat_80.set_checked((66..=85).contains(&th));
            self.bat_100.set_checked(th > 85);
        }
    }

    pub struct WinTrayHandle {
        cmd_tx: Sender<WinTrayMsg>,
        thread_id: u32,
        join_handle: Option<JoinHandle<()>>,
    }

    impl WinTrayHandle {
        pub fn spawn(initial: MechrevoTray) -> Result<Self, String> {
            let (cmd_tx, cmd_rx) = mpsc::channel::<WinTrayMsg>();
            let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();

            let loop_tx = cmd_tx.clone();
            let handle = thread::Builder::new()
                .name("mechrevo-win-tray".to_string())
                .spawn(move || {
                    run_tray_loop(initial, loop_tx, cmd_rx, ready_tx);
                })
                .map_err(|e| format!("Failed to spawn Windows tray thread: {e}"))?;

            let thread_id = ready_rx
                .recv()
                .map_err(|_| "Windows tray thread exited before initialization".to_string())??;

            Ok(Self {
                cmd_tx,
                thread_id,
                join_handle: Some(handle),
            })
        }

        pub fn update<F>(&self, f: F)
        where
            F: FnOnce(&mut MechrevoTray) + Send + 'static,
        {
            if self.cmd_tx.send(WinTrayMsg::Update(Box::new(f))).is_ok() {
                // SAFETY: `self.thread_id` is a live Win32 thread running a message loop.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_APP_TRAY_CMD, 0, 0);
                }
            }
        }

        pub fn shutdown(mut self) {
            let _ = self.cmd_tx.send(WinTrayMsg::Shutdown);
            // SAFETY: Posting `WM_QUIT` terminates `GetMessageW` on the tray message-loop thread.
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(handle) = self.join_handle.take() {
                let _ = handle.join();
            }
        }

        pub fn request_show_window(&self) {
            if self.cmd_tx.send(WinTrayMsg::ShowWindow).is_ok() {
                // SAFETY: `self.thread_id` is a live Win32 thread running a message loop.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_APP_TRAY_CMD, 0, 0);
                }
            }
        }
    }

    fn build_icon(profile: &str) -> Result<Icon, String> {
        let (rgba, width, height) = icons::load_tray_icon_rgba(profile);
        Icon::from_rgba(rgba, width, height)
            .map_err(|e| format!("Failed to build tray icon: {e}"))
    }

    fn sync_tray_ui(
        tray_icon: &TrayIcon,
        items: &WinMenuItems,
        state: &MechrevoTray,
        profile_changed: bool,
    ) {
        items.sync(state);
        let (title, desc) = format_tray_tooltip(
            &state.active_profile,
            state.cpu_temp,
            state.gpu_temp,
            state.gpu_d3cold,
            state.ac_online,
            state.fan_boost,
        );
        let _ = tray_icon.set_tooltip(Some(format!("{title}\n{desc}")));
        if profile_changed {
            if let Ok(icon) = build_icon(&state.active_profile) {
                let _ = tray_icon.set_icon(Some(icon));
            }
        }
    }

    fn run_tray_loop(
        mut state: MechrevoTray,
        cmd_tx: Sender<WinTrayMsg>,
        cmd_rx: mpsc::Receiver<WinTrayMsg>,
        ready_tx: mpsc::Sender<Result<u32, String>>,
    ) {
        let menu = Menu::new();
        let turbo = CheckMenuItem::with_id(
            "profile_turbo",
            "狂暴满血 (Turbo 105W/140W)",
            true,
            state.active_profile == "turbo",
            None,
        );
        let balanced = CheckMenuItem::with_id(
            "profile_balanced",
            "日常平衡 (Balanced 75W/115W)",
            true,
            state.active_profile == "balanced",
            None,
        );
        let office = CheckMenuItem::with_id(
            "profile_office",
            "办公静音 (Office 45W/0W)",
            true,
            state.active_profile == "office",
            None,
        );
        let fan_boost = CheckMenuItem::with_id(
            "fan_boost",
            "双风扇 100% 极限强冷 (Fan Boost)",
            true,
            state.fan_boost,
            None,
        );

        let th = state.battery_th.unwrap_or(80);
        let bat_80 = CheckMenuItem::with_id(
            "bat_80",
            "80% 常年插电养护 (推荐)",
            true,
            (66..=85).contains(&th),
            None,
        );
        let bat_100 =
            CheckMenuItem::with_id("bat_100", "100% 满电出行备战", true, th > 85, None);
        let bat_60 = CheckMenuItem::with_id("bat_60", "60% 深度存放养护", true, th <= 65, None);

        let bat_submenu = Submenu::new("电池健康与充电养护", true);
        if let Err(e) = bat_submenu.append_items(&[&bat_80, &bat_100, &bat_60]) {
            let _ = ready_tx.send(Err(format!("Failed to build battery submenu: {e}")));
            return;
        }

        let show_window = MenuItem::with_id("show_window", "打开控制中心主界面", true, None);
        let quit_item = MenuItem::with_id("quit", "彻底退出", true, None);
        let sep1 = PredefinedMenuItem::separator();
        let sep2 = PredefinedMenuItem::separator();
        let sep3 = PredefinedMenuItem::separator();

        if let Err(e) = menu.append_items(&[
            &turbo,
            &balanced,
            &office,
            &sep1,
            &fan_boost,
            &sep2,
            &bat_submenu,
            &sep3,
            &show_window,
            &quit_item,
        ]) {
            let _ = ready_tx.send(Err(format!("Failed to build tray menu: {e}")));
            return;
        }

        let items = WinMenuItems {
            turbo,
            balanced,
            office,
            fan_boost,
            bat_80,
            bat_100,
            bat_60,
        };

        let icon = match build_icon(&state.active_profile) {
            Ok(i) => i,
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };

        let (title, desc) = format_tray_tooltip(
            &state.active_profile,
            state.cpu_temp,
            state.gpu_temp,
            state.gpu_d3cold,
            state.ac_online,
            state.fan_boost,
        );

        let tray_icon = match TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(format!("{title}\n{desc}"))
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
        {
            Ok(t) => t,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("Failed to create Windows TrayIcon: {e}")));
                return;
            }
        };

        // SAFETY: `GetCurrentThreadId` returns the Win32 thread ID of the message loop thread.
        let tid = unsafe { GetCurrentThreadId() };

        let click_tx = cmd_tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) && click_tx.send(WinTrayMsg::ToggleWindow).is_ok()
            {
                // SAFETY: `tid` is the live tray message-loop thread ID.
                unsafe {
                    PostThreadMessageW(tid, WM_APP_TRAY_CMD, 0, 0);
                }
            }
        }));

        let menu_tx = cmd_tx;
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if menu_tx
                .send(WinTrayMsg::MenuClicked(event.id.as_ref().to_string()))
                .is_ok()
            {
                // SAFETY: `tid` is the live tray message-loop thread ID.
                unsafe {
                    PostThreadMessageW(tid, WM_APP_TRAY_CMD, 0, 0);
                }
            }
        })));

        let _ = ready_tx.send(Ok(tid));

        // SAFETY: `MSG` is a POD Win32 struct filled by `GetMessageW`.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: Standard Win32 blocking message loop on the tray owner thread (0% idle CPU).
        while unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) } > 0 {
            if msg.message == WM_APP_TRAY_CMD
                && drain_tray_cmds(&tray_icon, &items, &mut state, &cmd_rx)
            {
                break;
            }
            // SAFETY: Translating and dispatching messages belonging to this thread's hidden tray/menu windows.
            unsafe {
                TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
            // Drain again immediately after `DispatchMessageW` (which may have just exited a modal `TrackPopupMenu`).
            if drain_tray_cmds(&tray_icon, &items, &mut state, &cmd_rx) {
                break;
            }
        }

        drop(tray_icon);
    }

    /// Processes all queued tray updates and menu clicks, returning `true` on shutdown.
    fn drain_tray_cmds(
        tray_icon: &TrayIcon,
        items: &WinMenuItems,
        state: &mut MechrevoTray,
        cmd_rx: &mpsc::Receiver<WinTrayMsg>,
    ) -> bool {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WinTrayMsg::Update(f) => {
                    let prev_profile = state.active_profile.clone();
                    f(state);
                    sync_tray_ui(
                        tray_icon,
                        items,
                        state,
                        prev_profile != state.active_profile,
                    );
                }
                WinTrayMsg::MenuClicked(id) => {
                    if let Some(tray_cmd) = map_tray_menu_id(&id, state.fan_boost) {
                        if handle_tray_command(tray_icon, items, state, tray_cmd) {
                            return true;
                        }
                    } else {
                        // Re-sync in case a stray menu item toggled its visual checkmark.
                        items.sync(state);
                    }
                }
                WinTrayMsg::ToggleWindow => {
                    if handle_tray_command(tray_icon, items, state, TrayCommand::ToggleWindow) {
                        return true;
                    }
                }
                WinTrayMsg::ShowWindow => {
                    if handle_tray_command(tray_icon, items, state, TrayCommand::ShowWindow) {
                        return true;
                    }
                }
                WinTrayMsg::Shutdown => {
                    return true;
                }
            }
        }
        false
    }

    fn resolve_main_hwnd(slot: &AtomicIsize) -> Option<HWND> {
        let cached = slot.load(Ordering::Relaxed);
        if cached != 0 {
            let hwnd = cached as HWND;
            // SAFETY: Validating cached handle with `IsWindow` before returning.
            if unsafe { IsWindow(hwnd) } != 0 {
                return Some(hwnd);
            }
        }
        let found = super::find_main_window_hwnd(crate::gui::MAIN_WINDOW_TITLE);
        if found != 0 {
            slot.store(found, Ordering::Relaxed);
            return Some(found as HWND);
        }
        None
    }

    fn set_viewport_visibility(state: &MechrevoTray, visible: bool) {
        state.is_window_visible.store(visible, Ordering::Relaxed);
        let resolved_hwnd = resolve_main_hwnd(&state.main_hwnd);
        if visible {
            if let Some(hwnd) = resolved_hwnd {
                // Directly restore/show the hidden Win32 HWND first because Windows does not
                // dispatch `WM_PAINT` to `SW_HIDE` windows and eframe skips minimized redraws.
                // SAFETY: `hwnd` was validated by `resolve_main_hwnd` (`IsWindow` != 0).
                unsafe {
                    let show_cmd = if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW };
                    let _ = ShowWindowAsync(hwnd, show_cmd);
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            state
                .ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            state
                .ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            state.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            state.ctx.request_repaint();
        } else if let Some(hwnd) = resolved_hwnd {
            // Minimize before hiding via Win32 directly; do NOT queue hide ViewportCommands or
            // request_repaint() so eframe drops pending redraws immediately (0% idle CPU).
            hide_hwnd_to_tray(hwnd as isize);
        } else {
            state
                .ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            state
                .ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    fn handle_tray_command(
        tray_icon: &TrayIcon,
        items: &WinMenuItems,
        state: &mut MechrevoTray,
        cmd: TrayCommand,
    ) -> bool {
        match cmd {
            TrayCommand::SetProfile(ref profile) => {
                let profile_changed = apply_tray_menu_selection(state, &cmd);
                sync_tray_ui(tray_icon, items, state, profile_changed);
                let _ = state.action_tx.send(IpcAction::SetProfile(profile.clone()));
                if should_request_tray_repaint(state.is_window_visible.load(Ordering::Relaxed)) {
                    state.ctx.request_repaint();
                }
                false
            }
            TrayCommand::SetFanBoost(enable) => {
                apply_tray_menu_selection(state, &cmd);
                sync_tray_ui(tray_icon, items, state, false);
                let _ = state.action_tx.send(IpcAction::SetFanBoost(enable));
                if should_request_tray_repaint(state.is_window_visible.load(Ordering::Relaxed)) {
                    state.ctx.request_repaint();
                }
                false
            }
            TrayCommand::SetBattery(threshold) => {
                apply_tray_menu_selection(state, &cmd);
                sync_tray_ui(tray_icon, items, state, false);
                let _ = state.action_tx.send(IpcAction::SetBattery(threshold));
                if should_request_tray_repaint(state.is_window_visible.load(Ordering::Relaxed)) {
                    state.ctx.request_repaint();
                }
                false
            }
            TrayCommand::ToggleWindow => {
                let win32_shown = resolve_main_hwnd(&state.main_hwnd)
                    // SAFETY: `h` is a validated live `HWND`.
                    .map(|h| unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 });
                let next_visible = decide_win_toggle_visibility(
                    win32_shown,
                    state.is_window_visible.load(Ordering::Relaxed),
                );
                let resolved = if next_visible {
                    TrayCommand::ShowWindow
                } else {
                    TrayCommand::HideWindow
                };
                handle_tray_command(tray_icon, items, state, resolved)
            }
            TrayCommand::ShowWindow => {
                set_viewport_visibility(state, true);
                let _ = state.tray_tx.send(TrayCommand::ShowWindow);
                false
            }
            TrayCommand::HideWindow => {
                set_viewport_visibility(state, false);
                let _ = state.tray_tx.send(TrayCommand::HideWindow);
                false
            }
            TrayCommand::Quit => {
                state.force_quit.store(true, Ordering::Relaxed);
                let _ = state.tray_tx.send(TrayCommand::Quit);
                state.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                state.ctx.request_repaint();
                if let Some(hwnd) = resolve_main_hwnd(&state.main_hwnd) {
                    // SAFETY: `hwnd` was validated by `resolve_main_hwnd`. Wake hidden/minimized
                    // windows before posting `WM_CLOSE` so `eframe` executes `update()` and exits.
                    unsafe {
                        let is_visible = IsWindowVisible(hwnd) != 0;
                        let is_iconic = IsIconic(hwnd) != 0;
                        match decide_win_quit_wake_action(is_visible, is_iconic) {
                            WinQuitWakeAction::Restore => {
                                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                            }
                            WinQuitWakeAction::ShowNoActivate => {
                                let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                            }
                            WinQuitWakeAction::None => {}
                        }
                        let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                }
                true
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for MechrevoTray {
    fn id(&self) -> String {
        "mechrevo-control-center".to_string()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Hardware
    }

    fn title(&self) -> String {
        "机械革命控制中心".to_string()
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let (rgba, width, height) = crate::gui::icons::load_tray_icon_rgba(&self.active_profile);
        let Ok(w) = i32::try_from(width) else {
            return Vec::new();
        };
        let Ok(h) = i32::try_from(height) else {
            return Vec::new();
        };
        vec![ksni::Icon {
            width: w,
            height: h,
            data: crate::gui::icons::rgba_to_argb32_network_order(&rgba),
        }]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let (title, description) = format_tray_tooltip(
            &self.active_profile,
            self.cpu_temp,
            self.gpu_temp,
            self.gpu_d3cold,
            self.ac_online,
            self.fan_boost,
        );

        ksni::ToolTip {
            title,
            description,
            icon_name: "mechrevo-control-center".to_string(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        use std::sync::atomic::Ordering;
        let currently_visible = self.is_window_visible.load(Ordering::Relaxed);
        if currently_visible {
            self.is_window_visible.store(false, Ordering::Relaxed);
            let _ = self.tray_tx.send(TrayCommand::HideWindow);
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.ctx.request_repaint();
        } else {
            self.is_window_visible.store(true, Ordering::Relaxed);
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            let _ = self.tray_tx.send(TrayCommand::ShowWindow);
            self.ctx.request_repaint();
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        use std::sync::atomic::Ordering;

        let tx = self.tray_tx.clone();
        let action_tx = self.action_tx.clone();
        let ctx = self.ctx.clone();
        let is_visible = self.is_window_visible.clone();
        let force_quit = self.force_quit.clone();

        let action_tx_prof = action_tx.clone();
        let ctx_prof = ctx.clone();
        let visible_prof = is_visible.clone();
        let current_prof = self.active_profile.clone();

        let action_tx_bat = action_tx.clone();
        let ctx_bat = ctx.clone();
        let visible_bat = is_visible.clone();
        let current_th = self.battery_th.unwrap_or(80);

        let current_boost = self.fan_boost;
        let action_tx_boost = action_tx.clone();
        let ctx_boost = ctx.clone();
        let visible_boost = is_visible.clone();

        let tx_show = tx.clone();
        let ctx_show = ctx.clone();
        let visible_show = is_visible.clone();

        let tx_quit = tx;
        let ctx_quit = ctx;

        let selected_prof = match current_prof.as_str() {
            "turbo" => 0,
            "balanced" => 1,
            "office" => 2,
            _ => 1,
        };

        let selected_bat = match current_th {
            th if th <= 65 => 2, // 60%
            th if th <= 85 => 0, // 80%
            _ => 1,              // 100%
        };

        vec![
            RadioGroup {
                selected: selected_prof,
                select: Box::new(move |tray: &mut Self, index: usize| {
                    let prof = match index {
                        0 => "turbo",
                        1 => "balanced",
                        2 => "office",
                        _ => "balanced",
                    };
                    tray.active_profile = prof.to_string();
                    let _ = action_tx_prof.send(IpcAction::SetProfile(prof.to_string()));
                    if should_request_tray_repaint(visible_prof.load(Ordering::Relaxed)) {
                        ctx_prof.request_repaint();
                    }
                }),
                options: vec![
                    RadioItem {
                        label: "狂暴满血 (Turbo 105W/140W)".to_string(),
                        ..Default::default()
                    },
                    RadioItem {
                        label: "日常平衡 (Balanced 75W/115W)".to_string(),
                        ..Default::default()
                    },
                    RadioItem {
                        label: "办公静音 (Office 45W/0W)".to_string(),
                        ..Default::default()
                    },
                ],
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "双风扇 100% 极限强冷 (Fan Boost)".to_string(),
                enabled: true,
                visible: true,
                checked: current_boost,
                activate: Box::new(move |tray: &mut Self| {
                    let next = !current_boost;
                    tray.fan_boost = next;
                    let _ = action_tx_boost.send(IpcAction::SetFanBoost(next));
                    if should_request_tray_repaint(visible_boost.load(Ordering::Relaxed)) {
                        ctx_boost.request_repaint();
                    }
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            SubMenu {
                label: "电池健康与充电养护".to_string(),
                enabled: true,
                visible: true,
                submenu: vec![
                    RadioGroup {
                        selected: selected_bat,
                        select: Box::new(move |tray: &mut Self, index: usize| {
                            let th = match index {
                                0 => 80,
                                1 => 100,
                                2 => 60,
                                _ => 80,
                            };
                            tray.battery_th = Some(th);
                            let _ = action_tx_bat.send(IpcAction::SetBattery(th));
                            if should_request_tray_repaint(visible_bat.load(Ordering::Relaxed)) {
                                ctx_bat.request_repaint();
                            }
                        }),
                        options: vec![
                            RadioItem {
                                label: "80% 常年插电养护 (推荐)".to_string(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: "100% 满电出行备战".to_string(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: "60% 深度存放养护".to_string(),
                                ..Default::default()
                            },
                        ],
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "打开控制中心主界面".to_string(),
                enabled: true,
                visible: true,
                activate: Box::new(move |_: &mut Self| {
                    visible_show.store(true, Ordering::Relaxed);
                    ctx_show.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx_show.send_viewport_cmd(egui::ViewportCommand::Focus);
                    let _ = tx_show.send(TrayCommand::ShowWindow);
                    ctx_show.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "彻底退出".to_string(),
                enabled: true,
                visible: true,
                activate: Box::new(move |_: &mut Self| {
                    force_quit.store(true, Ordering::Relaxed);
                    let _ = tx_quit.send(TrayCommand::Quit);
                    ctx_quit.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx_quit.send_viewport_cmd(egui::ViewportCommand::Close);
                    ctx_quit.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_tray_tooltip() {
        let (title, desc) = format_tray_tooltip("office", Some(56), None, true, true, false);
        assert_eq!(title, "机械革命控制中心 - 办公静音 (45W/0W)");
        assert_eq!(desc, "CPU: 56°C | GPU: 深度休眠 (0W) | AC 适配器供电");

        let (title, desc) = format_tray_tooltip("turbo", Some(78), Some(65), false, true, true);
        assert_eq!(title, "机械革命控制中心 - 狂暴满血 (105W/140W)");
        assert_eq!(desc, "CPU: 78°C | GPU: 65°C | AC 适配器供电 | 强冷开启");

        let (title, desc) = format_tray_tooltip("balanced", Some(48), None, false, false, false);
        assert_eq!(title, "机械革命控制中心 - 日常平衡 (75W/115W)");
        assert_eq!(desc, "CPU: 48°C | GPU: 离线 | 电池供电");
    }

    #[test]
    fn test_generate_tray_icon_rgba() {
        let balanced = generate_tray_icon_rgba("balanced");
        let turbo = generate_tray_icon_rgba("turbo");
        let office = generate_tray_icon_rgba("office");

        assert_eq!(balanced.len(), 32 * 32 * 4);
        assert_eq!(turbo.len(), 32 * 32 * 4);
        assert_eq!(office.len(), 32 * 32 * 4);
        assert_ne!(balanced, turbo, "Turbo icon must have distinct accent tint");
        assert_ne!(balanced, office, "Office icon must have distinct accent tint");
        assert!(
            balanced.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "Icon must have visible pixels"
        );
    }

    #[test]
    fn test_map_tray_menu_id() {
        assert!(matches!(
            map_tray_menu_id("profile_turbo", false),
            Some(TrayCommand::SetProfile(ref p)) if p == "turbo"
        ));
        assert!(matches!(
            map_tray_menu_id("profile_balanced", false),
            Some(TrayCommand::SetProfile(ref p)) if p == "balanced"
        ));
        assert!(matches!(
            map_tray_menu_id("profile_office", false),
            Some(TrayCommand::SetProfile(ref p)) if p == "office"
        ));
        assert!(matches!(
            map_tray_menu_id("fan_boost", false),
            Some(TrayCommand::SetFanBoost(true))
        ));
        assert!(matches!(
            map_tray_menu_id("fan_boost", true),
            Some(TrayCommand::SetFanBoost(false))
        ));
        assert!(matches!(
            map_tray_menu_id("bat_80", false),
            Some(TrayCommand::SetBattery(80))
        ));
        assert!(matches!(
            map_tray_menu_id("bat_100", false),
            Some(TrayCommand::SetBattery(100))
        ));
        assert!(matches!(
            map_tray_menu_id("bat_60", false),
            Some(TrayCommand::SetBattery(60))
        ));
        assert!(matches!(
            map_tray_menu_id("show_window", false),
            Some(TrayCommand::ShowWindow)
        ));
        assert!(matches!(
            map_tray_menu_id("quit", false),
            Some(TrayCommand::Quit)
        ));
        assert!(map_tray_menu_id("unknown", false).is_none());
    }

    #[test]
    fn test_apply_tray_menu_selection_keeps_exclusive_state() {
        let (tray_tx, _) = std::sync::mpsc::channel();
        let (action_tx, _) = std::sync::mpsc::channel();
        let mut tray = MechrevoTray {
            active_profile: "balanced".to_string(),
            fan_boost: false,
            cpu_temp: None,
            gpu_temp: None,
            gpu_d3cold: false,
            battery_th: Some(80),
            ac_online: true,
            tray_tx,
            action_tx,
            is_window_visible: Arc::new(AtomicBool::new(true)),
            force_quit: Arc::new(AtomicBool::new(false)),
            main_hwnd: Arc::new(AtomicIsize::new(0)),
            ctx: egui::Context::default(),
        };

        assert!(apply_tray_menu_selection(
            &mut tray,
            &TrayCommand::SetProfile("turbo".to_string())
        ));
        assert_eq!(tray.active_profile, "turbo");

        // Re-clicking active profile keeps it selected instead of toggling off.
        assert!(!apply_tray_menu_selection(
            &mut tray,
            &TrayCommand::SetProfile("turbo".to_string())
        ));
        assert_eq!(tray.active_profile, "turbo");

        apply_tray_menu_selection(&mut tray, &TrayCommand::SetFanBoost(true));
        assert!(tray.fan_boost);

        apply_tray_menu_selection(&mut tray, &TrayCommand::SetBattery(60));
        assert_eq!(tray.battery_th, Some(60));
    }

    #[test]
    fn test_decide_win_toggle_visibility() {
        assert!(decide_win_toggle_visibility(Some(false), true));
        assert!(!decide_win_toggle_visibility(Some(true), false));
        assert!(decide_win_toggle_visibility(None, false));
        assert!(!decide_win_toggle_visibility(None, true));
    }

    #[test]
    fn test_decide_win_quit_wake_action() {
        assert_eq!(
            decide_win_quit_wake_action(true, false),
            WinQuitWakeAction::None
        );
        assert_eq!(
            decide_win_quit_wake_action(false, false),
            WinQuitWakeAction::ShowNoActivate
        );
        assert_eq!(
            decide_win_quit_wake_action(true, true),
            WinQuitWakeAction::Restore
        );
        assert_eq!(
            decide_win_quit_wake_action(false, true),
            WinQuitWakeAction::Restore
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_find_main_window_hwnd_missing_returns_zero() {
        assert_eq!(
            find_main_window_hwnd("__mechrevo_nonexistent_window_title__"),
            0
        );
    }

    #[test]
    fn test_should_request_tray_repaint_only_when_visible() {
        assert!(should_request_tray_repaint(true));
        assert!(!should_request_tray_repaint(false));
    }

    #[test]
    fn test_win_hide_sequence_minimizes_before_hiding() {
        assert_eq!(win_hide_sequence(), [WinHideStep::Minimize, WinHideStep::Hide]);
    }
}

