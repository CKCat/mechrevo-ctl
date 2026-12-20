//! Pure Win32 lightweight resident tray host and on-demand GUI panel process lifecycle.
//!
//! Keeps idle tray RAM minimal (~3–8 MB) by avoiding `eframe`/`egui`/OpenGL initialization
//! until the user explicitly opens the control panel (`--panel`).

/// Action to take when the GUI panel window receives a close request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelCloseAction {
    ClosePanelOnly,
    QuitHostAndPanel,
}

/// Determines whether closing the `--panel` child window should only exit the panel process
/// (releasing OpenGL/driver memory while keeping the Tray Host alive) or shut down everything.
pub const fn decide_panel_close_action(
    hosted_by_tray: bool,
    minimize_to_tray: bool,
    force_quit: bool,
) -> PanelCloseAction {
    if hosted_by_tray && (force_quit || !minimize_to_tray) {
        PanelCloseAction::QuitHostAndPanel
    } else {
        PanelCloseAction::ClosePanelOnly
    }
}

#[cfg(windows)]
mod win_host {
    use std::ptr::null_mut;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, DispatchMessageW, GetMessageW, PostThreadMessageW,
        TranslateMessage, ASFW_ANY, MSG, WM_APP,
    };

    use crate::backend::windows::color::{self, DisplayColorSettings};
    use crate::backend::windows::display::{self, DisplayPrefs, RefreshPolicy};
    use crate::daemon::{IpcRequest, SystemInfoReport};
    use crate::gui::icons;
    use crate::gui::single_instance::{
        notify_existing_instance, signal_named_event, trim_current_process_working_set,
        NamedEventWatcher, SingleInstanceGuard, DEFAULT_COLOR_SYNC_EVENT_NAME,
        DEFAULT_PANEL_ACTIVATE_EVENT_NAME, DEFAULT_PANEL_CLOSE_EVENT_NAME, DEFAULT_QUIT_EVENT_NAME,
    };
    use crate::gui::tray::{format_tray_tooltip, map_tray_menu_id, TrayCommand};
    use crate::gui::worker::{fetch_system_info, send_ipc_payload};
    use crate::gui::MAIN_WINDOW_TITLE;

    const WM_APP_HOST_CMD: u32 = WM_APP + 2;
    const HOST_POLL_INTERVAL: Duration = Duration::from_secs(10);

    enum HostMsg {
        Telemetry(Box<SystemInfoReport>),
        RollbackMenuState {
            active_profile: String,
            fan_boost: bool,
            battery_th: Option<u32>,
        },
        MenuClicked(String),
        TogglePanel,
        OpenOrFocusPanel,
        Quit,
    }

    enum HostWorkerCmd {
        SetProfile {
            mode: String,
            prev_profile: String,
            prev_fan_boost: bool,
            prev_battery_th: Option<u32>,
        },
        SetFanBoost {
            enable: bool,
            prev_profile: String,
            prev_fan_boost: bool,
            prev_battery_th: Option<u32>,
        },
        SetBattery {
            threshold: u32,
            prev_profile: String,
            prev_fan_boost: bool,
            prev_battery_th: Option<u32>,
        },
        ReloadColor,
        Shutdown,
    }

    struct HostTrayState {
        active_profile: String,
        fan_boost: bool,
        cpu_temp: Option<i32>,
        gpu_temp: Option<i32>,
        gpu_d3cold: bool,
        battery_th: Option<u32>,
        ac_online: bool,
        last_tooltip: String,
        last_menu_state: (String, bool, u8),
        panel_child: Option<std::process::Child>,
    }

    impl Default for HostTrayState {
        fn default() -> Self {
            Self {
                active_profile: "balanced".to_string(),
                fan_boost: false,
                cpu_temp: None,
                gpu_temp: None,
                gpu_d3cold: false,
                battery_th: Some(80),
                ac_online: true,
                last_tooltip: String::new(),
                last_menu_state: ("balanced".to_string(), false, 1),
                panel_child: None,
            }
        }
    }

    fn battery_bucket(th: Option<u32>) -> u8 {
        let v = th.unwrap_or(80);
        if v <= 65 {
            0
        } else if v <= 85 {
            1
        } else {
            2
        }
    }

    struct HostMenuItems {
        turbo: CheckMenuItem,
        balanced: CheckMenuItem,
        office: CheckMenuItem,
        fan_boost: CheckMenuItem,
        bat_80: CheckMenuItem,
        bat_100: CheckMenuItem,
        bat_60: CheckMenuItem,
    }

    impl HostMenuItems {
        fn sync(&self, state: &HostTrayState) {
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

    fn build_icon(profile: &str) -> Result<Icon, String> {
        let (rgba, width, height) = icons::load_tray_icon_rgba(profile);
        Icon::from_rgba(rgba, width, height)
            .map_err(|e| format!("Failed to build tray icon: {e}"))
    }

    fn sync_host_tray_ui(
        tray_icon: &TrayIcon,
        items: &HostMenuItems,
        state: &mut HostTrayState,
        profile_changed: bool,
    ) {
        let next_menu_state = (
            state.active_profile.clone(),
            state.fan_boost,
            battery_bucket(state.battery_th),
        );
        if next_menu_state != state.last_menu_state {
            items.sync(state);
            state.last_menu_state = next_menu_state;
        }
        let (title, desc) = format_tray_tooltip(
            &state.active_profile,
            state.cpu_temp,
            state.gpu_temp,
            state.gpu_d3cold,
            state.ac_online,
            state.fan_boost,
        );
        let next_tooltip = format!("{title}\n{desc}");
        if next_tooltip != state.last_tooltip {
            let _ = tray_icon.set_tooltip(Some(next_tooltip.clone()));
            state.last_tooltip = next_tooltip;
        }
        if profile_changed {
            if let Ok(icon) = build_icon(&state.active_profile) {
                let _ = tray_icon.set_icon(Some(icon));
            }
        }
    }

    fn is_panel_alive(slot: &mut Option<std::process::Child>) -> bool {
        let Some(child) = slot.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            _ => {
                *slot = None;
                trim_current_process_working_set();
                false
            }
        }
    }

    fn open_or_focus_panel(slot: &mut Option<std::process::Child>) {
        // SAFETY: Grants foreground activation rights so the `--panel` child can take focus cleanly.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        if is_panel_alive(slot) {
            let _ = notify_existing_instance(
                DEFAULT_PANEL_ACTIVATE_EVENT_NAME,
                Some(MAIN_WINDOW_TITLE),
            );
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            tracing::warn!("Failed to resolve current executable for --panel launch");
            return;
        };
        match std::process::Command::new(exe).arg("--panel").spawn() {
            Ok(child) => *slot = Some(child),
            Err(e) => tracing::warn!("Failed to spawn GUI panel child: {e}"),
        }
    }

    fn close_panel(slot: &mut Option<std::process::Child>, wait_for_exit: bool) {
        if !is_panel_alive(slot) {
            return;
        }
        let _ = signal_named_event(DEFAULT_PANEL_CLOSE_EVENT_NAME);
        if !wait_for_exit {
            return;
        }
        if let Some(mut child) = slot.take() {
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn post_host_msg(tx: &Sender<HostMsg>, thread_id: u32, msg: HostMsg) {
        if tx.send(msg).is_ok() {
            // SAFETY: `thread_id` is the live Win32 tray host loop thread.
            unsafe {
                let _ = PostThreadMessageW(thread_id, WM_APP_HOST_CMD, 0, 0);
            }
        }
    }

    fn spawn_host_worker(
        host_tx: Sender<HostMsg>,
        host_tid: u32,
        worker_rx: Receiver<HostWorkerCmd>,
    ) -> JoinHandle<()> {
        thread::Builder::new()
            .name("mechrevo-tray-worker".to_string())
            .spawn(move || {
                color::restore_saved_display_color_and_icc();

                let mut display_prefs = DisplayPrefs::load_default();
                let mut cached_display =
                    if display_prefs.auto_refresh_dc || display_prefs.preferred_ac_hz.is_some() {
                        display::query_primary_display_refresh().ok()
                    } else {
                        None
                    };
                let mut last_ac_online: Option<bool> = None;

                let handle_telemetry = |info: SystemInfoReport,
                                        last_ac: &mut Option<bool>,
                                        prefs: &mut DisplayPrefs,
                                        disp_opt: &mut Option<display::DisplayRefreshInfo>| {
                    if prefs.auto_refresh_dc
                        || (last_ac.is_none() && prefs.preferred_ac_hz.is_some())
                    {
                        let ac_changed = *last_ac != Some(info.ac_online);
                        if disp_opt.is_none() || (ac_changed && prefs.auto_refresh_dc) {
                            *disp_opt = display::query_primary_display_refresh().ok();
                        }
                        if let Some(ref mut disp) = *disp_opt {
                            let target = if last_ac.is_none() {
                                RefreshPolicy::evaluate_startup_target(info.ac_online, prefs, disp)
                            } else if prefs.auto_refresh_dc {
                                RefreshPolicy::evaluate_ac_transition(
                                    *last_ac,
                                    info.ac_online,
                                    prefs,
                                    disp,
                                )
                            } else {
                                None
                            };
                            if let Some(target_hz) = target {
                                if prefs.auto_refresh_dc {
                                    let _ = prefs.save_default();
                                }
                                if display::set_primary_display_refresh(target_hz).is_ok() {
                                    disp.current_hz = target_hz;
                                }
                            }
                        }
                    }
                    *last_ac = Some(info.ac_online);
                    post_host_msg(&host_tx, host_tid, HostMsg::Telemetry(Box::new(info)));
                };

                if let Ok(info) = fetch_system_info() {
                    handle_telemetry(
                        info,
                        &mut last_ac_online,
                        &mut display_prefs,
                        &mut cached_display,
                    );
                }

                let send_rollback =
                    |active_profile: String, fan_boost: bool, battery_th: Option<u32>| {
                        post_host_msg(
                            &host_tx,
                            host_tid,
                            HostMsg::RollbackMenuState {
                                active_profile,
                                fan_boost,
                                battery_th,
                            },
                        );
                    };

                loop {
                    match worker_rx.recv_timeout(HOST_POLL_INTERVAL) {
                        Ok(HostWorkerCmd::SetProfile {
                            mode,
                            prev_profile,
                            prev_fan_boost,
                            prev_battery_th,
                        }) => {
                            let ok = matches!(
                                send_ipc_payload(&IpcRequest::Profile { mode }),
                                Ok(ref r) if r.success
                            );
                            if let Ok(info) = fetch_system_info() {
                                handle_telemetry(
                                    info,
                                    &mut last_ac_online,
                                    &mut display_prefs,
                                    &mut cached_display,
                                );
                            } else if !ok {
                                send_rollback(prev_profile, prev_fan_boost, prev_battery_th);
                            }
                        }
                        Ok(HostWorkerCmd::SetFanBoost {
                            enable,
                            prev_profile,
                            prev_fan_boost,
                            prev_battery_th,
                        }) => {
                            let ok = matches!(
                                send_ipc_payload(&IpcRequest::FanBoost { enable }),
                                Ok(ref r) if r.success
                            );
                            if let Ok(info) = fetch_system_info() {
                                handle_telemetry(
                                    info,
                                    &mut last_ac_online,
                                    &mut display_prefs,
                                    &mut cached_display,
                                );
                            } else if !ok {
                                send_rollback(prev_profile, prev_fan_boost, prev_battery_th);
                            }
                        }
                        Ok(HostWorkerCmd::SetBattery {
                            threshold,
                            prev_profile,
                            prev_fan_boost,
                            prev_battery_th,
                        }) => {
                            let ok = matches!(
                                send_ipc_payload(&IpcRequest::Battery { threshold }),
                                Ok(ref r) if r.success
                            );
                            if let Ok(info) = fetch_system_info() {
                                handle_telemetry(
                                    info,
                                    &mut last_ac_online,
                                    &mut display_prefs,
                                    &mut cached_display,
                                );
                            } else if !ok {
                                send_rollback(prev_profile, prev_fan_boost, prev_battery_th);
                            }
                        }
                        Ok(HostWorkerCmd::ReloadColor) => {
                            let updated = DisplayColorSettings::load_default();
                            if let Err(e) = color::apply_display_color(&updated) {
                                tracing::warn!("Failed to reload display color settings: {e}");
                            }
                        }
                        Ok(HostWorkerCmd::Shutdown)
                        | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            display_prefs = DisplayPrefs::load_default();
                            if let Ok(info) = fetch_system_info() {
                                handle_telemetry(
                                    info,
                                    &mut last_ac_online,
                                    &mut display_prefs,
                                    &mut cached_display,
                                );
                            }
                        }
                    }
                }
            })
            .expect("Failed to spawn Windows tray host worker thread")
    }

    fn drain_host_msgs(
        tray_icon: &TrayIcon,
        items: &HostMenuItems,
        state: &mut HostTrayState,
        host_rx: &Receiver<HostMsg>,
        worker_tx: &Sender<HostWorkerCmd>,
    ) -> bool {
        while let Ok(msg) = host_rx.try_recv() {
            match msg {
                HostMsg::Telemetry(info) => {
                    let prev_profile = state.active_profile.clone();
                    state.active_profile = info.active_profile;
                    state.fan_boost = info.fan_boost.unwrap_or(state.fan_boost);
                    state.cpu_temp = info.cpu_temp_c;
                    state.gpu_temp = info.gpu_temp_c;
                    state.gpu_d3cold = info.gpu_d3cold;
                    state.ac_online = info.ac_online;
                    if let Some(th) = info.battery_threshold {
                        state.battery_th = Some(th);
                    }
                    sync_host_tray_ui(
                        tray_icon,
                        items,
                        state,
                        prev_profile != state.active_profile,
                    );
                }
                HostMsg::RollbackMenuState {
                    active_profile,
                    fan_boost,
                    battery_th,
                } => {
                    let changed = state.active_profile != active_profile;
                    state.active_profile = active_profile;
                    state.fan_boost = fan_boost;
                    state.battery_th = battery_th;
                    sync_host_tray_ui(tray_icon, items, state, changed);
                }
                HostMsg::MenuClicked(id) => {
                    if let Some(cmd) = map_tray_menu_id(&id, state.fan_boost) {
                        match cmd {
                            TrayCommand::SetProfile(profile) => {
                                let prev_profile = state.active_profile.clone();
                                let prev_fan_boost = state.fan_boost;
                                let prev_battery_th = state.battery_th;
                                let changed = state.active_profile != profile;
                                state.active_profile = profile.clone();
                                sync_host_tray_ui(tray_icon, items, state, changed);
                                let _ = worker_tx.send(HostWorkerCmd::SetProfile {
                                    mode: profile,
                                    prev_profile,
                                    prev_fan_boost,
                                    prev_battery_th,
                                });
                            }
                            TrayCommand::SetFanBoost(enable) => {
                                let prev_profile = state.active_profile.clone();
                                let prev_fan_boost = state.fan_boost;
                                let prev_battery_th = state.battery_th;
                                state.fan_boost = enable;
                                sync_host_tray_ui(tray_icon, items, state, false);
                                let _ = worker_tx.send(HostWorkerCmd::SetFanBoost {
                                    enable,
                                    prev_profile,
                                    prev_fan_boost,
                                    prev_battery_th,
                                });
                            }
                            TrayCommand::SetBattery(threshold) => {
                                let prev_profile = state.active_profile.clone();
                                let prev_fan_boost = state.fan_boost;
                                let prev_battery_th = state.battery_th;
                                state.battery_th = Some(threshold);
                                sync_host_tray_ui(tray_icon, items, state, false);
                                let _ = worker_tx.send(HostWorkerCmd::SetBattery {
                                    threshold,
                                    prev_profile,
                                    prev_fan_boost,
                                    prev_battery_th,
                                });
                            }
                            TrayCommand::ShowWindow => {
                                open_or_focus_panel(&mut state.panel_child);
                            }
                            TrayCommand::Quit => {
                                return true;
                            }
                            TrayCommand::ToggleWindow | TrayCommand::HideWindow => {}
                        }
                    } else {
                        items.sync(state);
                    }
                }
                HostMsg::TogglePanel => {
                    if is_panel_alive(&mut state.panel_child) {
                        close_panel(&mut state.panel_child, false);
                    } else {
                        open_or_focus_panel(&mut state.panel_child);
                    }
                }
                HostMsg::OpenOrFocusPanel => {
                    open_or_focus_panel(&mut state.panel_child);
                }
                HostMsg::Quit => {
                    return true;
                }
            }
        }
        false
    }

    pub fn run_tray_host(
        mut single_instance: SingleInstanceGuard,
        open_panel_immediately: bool,
    ) -> Result<(), String> {
        let mut state = HostTrayState::default();

        let menu = Menu::new();
        let turbo = CheckMenuItem::with_id(
            "profile_turbo",
            "狂暴满血 (Turbo 105W/140W)",
            true,
            false,
            None,
        );
        let balanced = CheckMenuItem::with_id(
            "profile_balanced",
            "日常平衡 (Balanced 75W/115W)",
            true,
            true,
            None,
        );
        let office = CheckMenuItem::with_id(
            "profile_office",
            "办公静音 (Office 45W/0W)",
            true,
            false,
            None,
        );
        let fan_boost = CheckMenuItem::with_id(
            "fan_boost",
            "双风扇 100% 极限强冷 (Fan Boost)",
            true,
            false,
            None,
        );

        let bat_80 = CheckMenuItem::with_id("bat_80", "80% 常年插电养护 (推荐)", true, true, None);
        let bat_100 = CheckMenuItem::with_id("bat_100", "100% 满电出行备战", true, false, None);
        let bat_60 = CheckMenuItem::with_id("bat_60", "60% 深度存放养护", true, false, None);

        let bat_submenu = Submenu::new("电池健康与充电养护", true);
        bat_submenu
            .append_items(&[&bat_80, &bat_100, &bat_60])
            .map_err(|e| format!("Failed to build battery submenu: {e}"))?;

        let show_window = MenuItem::with_id("show_window", "打开控制中心主界面", true, None);
        let quit_item = MenuItem::with_id("quit", "彻底退出", true, None);
        let sep1 = PredefinedMenuItem::separator();
        let sep2 = PredefinedMenuItem::separator();
        let sep3 = PredefinedMenuItem::separator();

        menu.append_items(&[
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
        ])
        .map_err(|e| format!("Failed to build tray menu: {e}"))?;

        let items = HostMenuItems {
            turbo,
            balanced,
            office,
            fan_boost,
            bat_80,
            bat_100,
            bat_60,
        };

        let icon = build_icon(&state.active_profile)?;
        let (title, desc) = format_tray_tooltip(
            &state.active_profile,
            state.cpu_temp,
            state.gpu_temp,
            state.gpu_d3cold,
            state.ac_online,
            state.fan_boost,
        );
        let initial_tooltip = format!("{title}\n{desc}");
        state.last_tooltip = initial_tooltip.clone();

        let tray_icon = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(initial_tooltip)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| format!("Failed to create Windows TrayIcon: {e}"))?;

        // SAFETY: Querying current Win32 thread ID for our message loop.
        let tid = unsafe { GetCurrentThreadId() };
        let (host_tx, host_rx) = mpsc::channel::<HostMsg>();
        let (worker_tx, worker_rx) = mpsc::channel::<HostWorkerCmd>();

        let click_tx = host_tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                post_host_msg(&click_tx, tid, HostMsg::TogglePanel);
            }
        }));

        let menu_tx = host_tx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            post_host_msg(
                &menu_tx,
                tid,
                HostMsg::MenuClicked(event.id.as_ref().to_string()),
            );
        })));

        let activate_tx = host_tx.clone();
        single_instance.start_activation_listener(Box::new(move || {
            post_host_msg(&activate_tx, tid, HostMsg::OpenOrFocusPanel);
        }));

        let event_host_tx = host_tx.clone();
        let event_worker_tx = worker_tx.clone();
        let event_watcher = NamedEventWatcher::spawn(
            &[DEFAULT_QUIT_EVENT_NAME, DEFAULT_COLOR_SYNC_EVENT_NAME],
            Box::new(move |idx| match idx {
                0 => post_host_msg(&event_host_tx, tid, HostMsg::Quit),
                1 => {
                    let _ = event_worker_tx.send(HostWorkerCmd::ReloadColor);
                }
                _ => {}
            }),
        )
        .ok();

        let worker_handle = spawn_host_worker(host_tx, tid, worker_rx);

        if open_panel_immediately {
            open_or_focus_panel(&mut state.panel_child);
        }
        trim_current_process_working_set();

        // SAFETY: `MSG` is a POD struct initialized before `GetMessageW`.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: Standard Win32 blocking message loop (0% idle CPU, zero OpenGL loaded).
        while unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) } > 0 {
            if msg.message == WM_APP_HOST_CMD
                && drain_host_msgs(&tray_icon, &items, &mut state, &host_rx, &worker_tx)
            {
                break;
            }
            // SAFETY: Translating and dispatching Win32 messages for tray & popup menu windows.
            unsafe {
                TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
            if drain_host_msgs(&tray_icon, &items, &mut state, &host_rx, &worker_tx) {
                break;
            }
        }

        close_panel(&mut state.panel_child, true);
        drop(event_watcher);
        let _ = worker_tx.send(HostWorkerCmd::Shutdown);
        let _ = worker_handle.join();
        color::shutdown_display_color_effects();
        drop(tray_icon);
        drop(single_instance);
        Ok(())
    }
}

#[cfg(windows)]
pub use win_host::run_tray_host;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decide_panel_close_action_matrix() {
        assert_eq!(
            decide_panel_close_action(true, true, false),
            PanelCloseAction::ClosePanelOnly
        );
        assert_eq!(
            decide_panel_close_action(true, false, false),
            PanelCloseAction::QuitHostAndPanel
        );
        assert_eq!(
            decide_panel_close_action(true, true, true),
            PanelCloseAction::QuitHostAndPanel
        );
        assert_eq!(
            decide_panel_close_action(false, true, false),
            PanelCloseAction::ClosePanelOnly
        );
    }
}
