//! Application state and eframe::App implementation with event-driven Zero-CPU Idle scheduling.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Margin, RichText, Stroke, Vec2};
use crate::backend::windows::color::{self, DisplayColorSettings, IccProfileEntry};
use crate::backend::windows::display::{DisplayPrefs, DisplayRefreshInfo, RefreshPolicy};
use crate::backend::{HardwareSwitchesState, MuxMode, SystemHardwareInfo};
use crate::daemon::SystemInfoReport;

use super::autostart::is_autostart_enabled;
use super::components::battery::render_battery_section;
use super::components::cooling::render_cooling_section;
use super::components::display_color::render_display_color_tab;
use super::components::general::render_general_tab;
use super::components::keyboard::render_keyboard_section;
use super::components::profile_cards::render_profile_section;
use super::components::render_pill_button;
use super::components::status_bar::render_status_bar;
use super::components::sysinfo::render_sysinfo_tab;
use super::components::telemetry::render_telemetry_section;
use super::fonts::setup_custom_fonts;
use super::icons;
use super::theme;
use super::tray::{MechrevoTray, TrayCommand, TrayServiceHandle};
use super::worker::{spawn_worker, IpcAction, IpcResult, WorkerChannels};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuiTab {
    Performance,
    General,
    DisplayColor,
    SysInfo,
}

pub struct MechrevoGuiApp {
    info: Option<SystemInfoReport>,
    action_tx: Sender<IpcAction>,
    result_rx: Receiver<IpcResult>,
    is_window_visible: Arc<AtomicBool>,
    auto_refresh_active: Arc<AtomicBool>,
    status_message: Option<(String, bool, Instant)>,
    auto_refresh: bool,
    custom_battery_th: u32,
    custom_kbd_br: u32,
    is_loading: bool,
    active_tab: GuiTab,
    phase2_loaded_once: bool,
    color_loaded_once: bool,
    mux_mode: Option<MuxMode>,
    mux_error: Option<String>,
    switches: HardwareSwitchesState,
    display_info: Option<DisplayRefreshInfo>,
    display_prefs: DisplayPrefs,
    color_settings: DisplayColorSettings,
    active_icc: Option<String>,
    icc_profiles: Vec<IccProfileEntry>,
    selected_icc_idx: usize,
    detailed_sysinfo: Option<SystemHardwareInfo>,
    sysinfo_loading: bool,
    last_ac_online: Option<bool>,
    tray_handle: Arc<Mutex<Option<TrayServiceHandle>>>,
    tray_rx: Receiver<TrayCommand>,
    force_quit: Arc<AtomicBool>,
    // Read on Windows by `update()` for Win32 HWND caching/focusing; held on Linux only to satisfy `MechrevoTray`.
    #[cfg_attr(not(windows), allow(dead_code))]
    main_hwnd: Arc<AtomicIsize>,
    brand_logo: Option<egui::TextureHandle>,
    pub window_visible: bool,
    minimize_to_tray: bool,
    autostart: bool,
}

impl MechrevoGuiApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_minimized: bool) -> Self {
        // Install egui_extras image and SVG loaders
        egui_extras::install_image_loaders(&cc.egui_ctx);

        // Setup CJK fallback font
        setup_custom_fonts(&cc.egui_ctx);

        // Configure visual design tokens from rust-egui-design
        theme::configure_visuals(&cc.egui_ctx);

        let (tray_tx, tray_rx) = channel::<TrayCommand>();
        let shared_tray = Arc::new(Mutex::new(None));

        // Spawn non-blocking background IPC worker first so Windows tray events can dispatch directly.
        let WorkerChannels {
            action_tx,
            result_rx,
            is_window_visible,
            auto_refresh_active,
        } = spawn_worker(cc.egui_ctx.clone(), shared_tray.clone());

        is_window_visible.store(!start_minimized, Ordering::Relaxed);
        let force_quit = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let initial_hwnd = super::tray::find_main_window_hwnd(super::MAIN_WINDOW_TITLE);
        #[cfg(not(windows))]
        let initial_hwnd = 0_isize;
        let main_hwnd = Arc::new(AtomicIsize::new(initial_hwnd));

        let tray = MechrevoTray {
            active_profile: "balanced".to_string(),
            fan_boost: false,
            cpu_temp: None,
            gpu_temp: None,
            gpu_d3cold: false,
            battery_th: Some(80),
            ac_online: true,
            tray_tx,
            action_tx: action_tx.clone(),
            is_window_visible: is_window_visible.clone(),
            force_quit: force_quit.clone(),
            main_hwnd: main_hwnd.clone(),
            ctx: cc.egui_ctx.clone(),
        };

        if let Ok(mut guard) = shared_tray.lock() {
            match TrayServiceHandle::spawn(tray) {
                Ok(handle) => *guard = Some(handle),
                Err(e) => {
                    tracing::warn!("启动系统托盘服务失败 (非致命警告): {}", e);
                }
            }
        }

        let display_prefs = DisplayPrefs::load_default();
        if display_prefs.auto_refresh_dc {
            let _ = action_tx.send(IpcAction::FetchPhase2State);
        }

        let color_settings = DisplayColorSettings::load_default();
        if color_settings.enabled {
            let _ = action_tx.send(IpcAction::ApplyDisplayColor(color_settings.clone()));
        }

        let brand_logo = icons::load_app_logo_rgba().and_then(|(rgba, w, h)| {
            let w_usize = usize::try_from(w).ok()?;
            let h_usize = usize::try_from(h).ok()?;
            let img = egui::ColorImage::from_rgba_unmultiplied([w_usize, h_usize], &rgba);
            Some(cc.egui_ctx.load_texture(
                "mechrevo_brand_logo",
                img,
                egui::TextureOptions::LINEAR,
            ))
        });

        Self {
            info: None,
            action_tx,
            result_rx,
            is_window_visible,
            auto_refresh_active,
            status_message: None,
            auto_refresh: true,
            custom_battery_th: 80,
            custom_kbd_br: 50,
            is_loading: false,
            active_tab: GuiTab::Performance,
            phase2_loaded_once: false,
            color_loaded_once: false,
            mux_mode: None,
            mux_error: None,
            switches: HardwareSwitchesState::default(),
            display_info: None,
            display_prefs,
            color_settings,
            active_icc: None,
            icc_profiles: Vec::new(),
            selected_icc_idx: 0,
            detailed_sysinfo: None,
            sysinfo_loading: false,
            last_ac_online: None,
            tray_handle: shared_tray,
            tray_rx,
            force_quit,
            main_hwnd,
            brand_logo,
            window_visible: !start_minimized,
            minimize_to_tray: true,
            autostart: is_autostart_enabled(),
        }
    }

    fn set_window_visibility(&mut self, ctx: &egui::Context, visible: bool) {
        self.window_visible = visible;
        self.is_window_visible.store(visible, Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn shutdown_tray(&self) {
        color::shutdown_display_color_effects();
        if let Ok(mut guard) = self.tray_handle.lock() {
            if let Some(handle) = guard.take() {
                handle.shutdown();
            }
        }
    }

    fn has_tray(&self) -> bool {
        self.tray_handle.lock().map(|g| g.is_some()).unwrap_or(false)
    }
}

impl eframe::App for MechrevoGuiApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown_tray();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if self.main_hwnd.load(Ordering::Relaxed) == 0 {
            let found = super::tray::find_main_window_hwnd(super::MAIN_WINDOW_TITLE);
            if found != 0 {
                self.main_hwnd.store(found, Ordering::Relaxed);
            }
        }

        // Keep window_visible aligned with atomic updates initiated by the Windows tray thread.
        self.window_visible = self.is_window_visible.load(Ordering::Relaxed);

        // Process incoming commands from system tray
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::ToggleWindow => {
                    #[cfg(windows)]
                    {
                        self.window_visible = self.is_window_visible.load(Ordering::Relaxed);
                    }
                    #[cfg(not(windows))]
                    {
                        let next = !self.window_visible;
                        self.set_window_visibility(ctx, next);
                    }
                }
                TrayCommand::ShowWindow => {
                    #[cfg(windows)]
                    {
                        self.window_visible = true;
                        super::tray::bring_hwnd_to_front(self.main_hwnd.load(Ordering::Relaxed));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    #[cfg(not(windows))]
                    {
                        self.set_window_visibility(ctx, true);
                    }
                }
                TrayCommand::HideWindow => {
                    #[cfg(windows)]
                    {
                        self.window_visible = false;
                    }
                    #[cfg(not(windows))]
                    {
                        self.set_window_visibility(ctx, false);
                    }
                }
                TrayCommand::SetProfile(profile) => {
                    let _ = self.action_tx.send(IpcAction::SetProfile(profile));
                }
                TrayCommand::SetFanBoost(enabled) => {
                    let _ = self.action_tx.send(IpcAction::SetFanBoost(enabled));
                }
                TrayCommand::SetBattery(threshold) => {
                    let _ = self.action_tx.send(IpcAction::SetBattery(threshold));
                }
                TrayCommand::Quit => {
                    self.force_quit.store(true, Ordering::Relaxed);
                    self.shutdown_tray();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        // Intercept window close request to minimize to tray unless force-quit was requested from tray/shortcut.
        if ctx.input(|i| i.viewport().close_requested()) {
            if !self.force_quit.load(Ordering::Relaxed) && self.minimize_to_tray && self.has_tray() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.set_window_visibility(ctx, false);
            } else {
                self.shutdown_tray();
            }
        }

        // Global Ctrl+Q shortcut to cleanly exit application
        if ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(egui::Key::Q)) {
            self.force_quit.store(true, Ordering::Relaxed);
            self.shutdown_tray();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // Poll incoming responses from background worker
        while let Ok(res) = self.result_rx.try_recv() {
            self.is_loading = false;
            match res {
                IpcResult::Info(info) => {
                    self.custom_battery_th = info.battery_threshold.unwrap_or(self.custom_battery_th);
                    self.custom_kbd_br = info.keyboard_brightness.unwrap_or(self.custom_kbd_br);
                    if let Some(ref disp) = self.display_info {
                        if let Some(target_hz) = RefreshPolicy::evaluate_ac_transition(
                            self.last_ac_online,
                            info.ac_online,
                            &mut self.display_prefs,
                            disp,
                        ) {
                            let _ = self.display_prefs.save_default();
                            let _ = self.action_tx.send(IpcAction::SetRefreshRate(target_hz));
                        }
                    }
                    self.last_ac_online = Some(info.ac_online);
                    self.info = Some(*info);
                }
                IpcResult::Phase2State {
                    mux,
                    mux_error,
                    switches,
                    display,
                } => {
                    self.phase2_loaded_once = true;
                    self.mux_mode = mux;
                    self.mux_error = mux_error;
                    self.switches = switches;
                    self.display_info = display;
                }
                IpcResult::DetailedSysInfo(hw) => {
                    self.sysinfo_loading = false;
                    self.detailed_sysinfo = Some(*hw);
                }
                IpcResult::ColorState {
                    active_icc,
                    icc_profiles,
                } => {
                    self.color_loaded_once = true;
                    if let Some(ref cur) = active_icc {
                        if let Some(pos) = icc_profiles
                            .iter()
                            .position(|p| p.name.eq_ignore_ascii_case(cur))
                        {
                            self.selected_icc_idx = pos;
                        }
                    }
                    self.active_icc = active_icc;
                    self.icc_profiles = icc_profiles;
                }
                IpcResult::ActionResponse { success, message } => {
                    self.status_message = Some((message, !success, Instant::now()));
                }
                IpcResult::Error(err) => {
                    self.sysinfo_loading = false;
                    self.status_message = Some((err, true, Instant::now()));
                }
            }
        }

        // Keyboard shortcuts
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("turbo".to_string()));
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Num2)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("balanced".to_string()));
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Num3)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("office".to_string()));
            }
            if ctx.input(|i| i.key_pressed(egui::Key::B)) {
                let current_boost = self.info.as_ref().and_then(|i| i.fan_boost).unwrap_or(false);
                let _ = self.action_tx.send(IpcAction::SetFanBoost(!current_boost));
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F5) || (i.modifiers.ctrl && i.key_pressed(egui::Key::R))) {
                self.is_loading = true;
                let _ = self.action_tx.send(IpcAction::Refresh);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.status_message = None;
            }
        }

        // Zero-CPU Idle Scheduling:
        // Only schedule repaint if a transient status message needs to be auto-dismissed
        if let Some((_, _, time)) = self.status_message {
            let elapsed = time.elapsed();
            if elapsed >= Duration::from_secs(5) {
                self.status_message = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(5) - elapsed);
            }
        }

        // 1. Bottom Status Bar (0-CLS Stabilized)
        let chassis = self.info.as_ref().map(|i| i.chassis.as_str()).unwrap_or("MECHREVO Laptop");
        render_status_bar(
            ctx,
            &mut self.status_message,
            chassis,
            &mut self.minimize_to_tray,
            &mut self.autostart,
            &self.action_tx,
        );

        // 2. Top Navigation Bar
        egui::TopBottomPanel::top("top_panel")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(theme::MARGIN_PANEL),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref tex) = self.brand_logo {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(22.0)));
                        ui.add_space(4.0);
                    }
                    ui.label(
                        RichText::new("MECHREVO")
                            .color(theme::ACCENT_CYAN)
                            .strong()
                            .size(16.5),
                    );
                    ui.label(
                        RichText::new("控制中心")
                            .color(Color32::WHITE)
                            .strong()
                            .size(16.5),
                    );
                    ui.label(
                        RichText::new("v0.2.0")
                            .color(theme::TEXT_MUTED)
                            .size(11.0),
                    );

                    if let Some(ref info) = self.info {
                        ui.label(
                            RichText::new(format!("• {}", info.chassis))
                                .color(theme::TEXT_SECONDARY)
                                .size(11.5),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let refresh_btn = icons::render_icon_button(
                            ui,
                            if self.is_loading { "刷新中..." } else { "刷新" },
                            "refresh",
                            icons::SVG_REFRESH,
                            Vec2::splat(12.0),
                            Color32::WHITE,
                            false,
                        );
                        if refresh_btn.clicked() {
                            self.is_loading = true;
                            let _ = self.action_tx.send(IpcAction::Refresh);
                        }

                        let auto_resp = ui.checkbox(&mut self.auto_refresh, "自动遥测 (2s)");
                        if auto_resp.changed() {
                            self.auto_refresh_active
                                .store(self.auto_refresh, Ordering::Relaxed);
                        }

                        if let Some(ref info) = self.info {
                            if info.ac_online {
                                icons::render_badge(
                                    ui,
                                    "AC 适配器供电",
                                    Color32::from_rgb(20, 83, 45),
                                    Color32::from_rgb(187, 247, 208),
                                    Some(("ac_online", icons::SVG_AC_PLUG)),
                                );
                            } else {
                                icons::render_badge(
                                    ui,
                                    "正在使用电池",
                                    Color32::from_rgb(124, 45, 18),
                                    Color32::from_rgb(254, 215, 170),
                                    Some(("bat_online", icons::SVG_BATTERY)),
                                );
                            }
                        }
                    });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
                    let tabs = [
                        (GuiTab::Performance, "性能与散热"),
                        (GuiTab::General, "常规与设备"),
                        (GuiTab::DisplayColor, "显示色彩"),
                        (GuiTab::SysInfo, "系统信息"),
                    ];
                    for (tab, label) in tabs {
                        if render_pill_button(
                            ui,
                            label,
                            self.active_tab == tab,
                            theme::ACCENT_CYAN,
                        ) {
                            self.active_tab = tab;
                            match tab {
                                GuiTab::Performance => {}
                                GuiTab::General => {
                                    if !self.phase2_loaded_once {
                                        let _ = self.action_tx.send(IpcAction::FetchPhase2State);
                                    }
                                }
                                GuiTab::DisplayColor => {
                                    if !self.color_loaded_once {
                                        let _ = self.action_tx.send(IpcAction::FetchColorState);
                                    }
                                }
                                GuiTab::SysInfo => {
                                    if self.detailed_sysinfo.is_none() && !self.sysinfo_loading {
                                        self.sysinfo_loading = true;
                                        let _ = self.action_tx.send(IpcAction::FetchDetailedSysInfo);
                                    }
                                }
                            }
                        }
                    }
                });
            });

        // 3. Central Scrollable Content
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .inner_margin(Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.active_tab {
                            GuiTab::Performance => {
                                let active_profile = self.info.as_ref().map(|i| i.active_profile.as_str()).unwrap_or("balanced");
                                let is_boost = self.info.as_ref().and_then(|i| i.fan_boost).unwrap_or(false);
                                let (bat_pct, bat_status, bat_th) = self.info.as_ref()
                                    .map(|i| (
                                        i.battery_percent.unwrap_or(100),
                                        i.battery_status.as_deref().unwrap_or("Full"),
                                        i.battery_threshold.unwrap_or(80),
                                    ))
                                    .unwrap_or((100, "Full", 80));
                                let kbd_br = self.info.as_ref().and_then(|i| i.keyboard_brightness).unwrap_or(50);

                                render_profile_section(ui, active_profile, &self.action_tx);
                                ui.add_space(theme::SPACING_SECTION);

                                render_cooling_section(ui, is_boost, &self.action_tx);
                                ui.add_space(theme::SPACING_SECTION);

                                render_battery_section(
                                    ui,
                                    bat_pct,
                                    bat_status,
                                    bat_th,
                                    &mut self.custom_battery_th,
                                    &self.action_tx,
                                );
                                ui.add_space(theme::SPACING_SECTION);

                                render_keyboard_section(
                                    ui,
                                    kbd_br,
                                    &mut self.custom_kbd_br,
                                    &self.action_tx,
                                );
                                ui.add_space(theme::SPACING_SECTION);

                                render_telemetry_section(ui, self.info.as_ref());
                            }
                            GuiTab::General => {
                                render_general_tab(
                                    ui,
                                    self.mux_mode,
                                    self.mux_error.as_deref(),
                                    &self.switches,
                                    self.display_info.as_ref(),
                                    &mut self.display_prefs,
                                    &self.action_tx,
                                );
                            }
                            GuiTab::DisplayColor => {
                                render_display_color_tab(
                                    ui,
                                    &mut self.color_settings,
                                    self.active_icc.as_deref(),
                                    &self.icc_profiles,
                                    &mut self.selected_icc_idx,
                                    &self.action_tx,
                                );
                            }
                            GuiTab::SysInfo => {
                                render_sysinfo_tab(
                                    ui,
                                    self.detailed_sysinfo.as_ref(),
                                    &mut self.sysinfo_loading,
                                    &self.action_tx,
                                );
                            }
                        }
                        ui.add_space(12.0);
                    });
            });
    }
}
