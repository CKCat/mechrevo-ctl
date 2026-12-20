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
use super::components::battery::render_battery_row;
use super::components::cooling::render_cooling_row;
use super::components::display_color::render_display_color_tab;
use super::components::general::render_general_tab;
use super::components::keyboard::render_keyboard_row;
use super::components::profile_cards::render_profile_section;
use super::components::status_bar::render_status_bar;
use super::components::sysinfo::render_sysinfo_tab;
use super::components::telemetry::{classify_cpu_temp_for, classify_gpu_temp_for, render_telemetry_section};
use super::components::{render_secondary_button, render_section_surface};
use super::fonts::setup_custom_fonts;
use super::icons;
#[cfg(windows)]
use super::single_instance::{
    NamedEventWatcher, DEFAULT_PANEL_CLOSE_EVENT_NAME, DEFAULT_QUIT_EVENT_NAME,
};
use super::single_instance::{trim_current_process_working_set, SingleInstanceGuard};
use super::theme;
use super::tray::{MechrevoTray, TrayCommand, TrayServiceHandle};
use super::tray_host::{decide_panel_close_action, PanelCloseAction};
use super::worker::{spawn_worker, IpcAction, IpcResult, WorkerChannels};

const STATUS_MESSAGE_TTL: Duration = Duration::from_secs(5);

fn status_dismiss_repaint_delay(window_visible: bool, elapsed: Duration) -> Option<Duration> {
    if !window_visible || elapsed >= STATUS_MESSAGE_TTL {
        None
    } else {
        Some(STATUS_MESSAGE_TTL - elapsed)
    }
}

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
    last_hw_battery_th: Option<u32>,
    last_hw_kbd_br: Option<u32>,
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
    startup_refresh_applied: bool,
    tray_handle: Arc<Mutex<Option<TrayServiceHandle>>>,
    tray_rx: Receiver<TrayCommand>,
    force_quit: Arc<AtomicBool>,
    // Read on Windows by `update()` for Win32 HWND caching/focusing; held on Linux only to satisfy `MechrevoTray`.
    #[cfg_attr(not(windows), allow(dead_code))]
    main_hwnd: Arc<AtomicIsize>,
    brand_logo: Option<egui::TextureHandle>,
    single_instance: Option<SingleInstanceGuard>,
    #[cfg(windows)]
    panel_close_watcher: Option<NamedEventWatcher>,
    panel_close_from_host: Arc<AtomicBool>,
    hosted_by_tray: bool,
    theme_pref: theme::ThemePreference,
    resolved_theme: theme::ResolvedTheme,
    last_system_theme_check: Instant,
    pub window_visible: bool,
    minimize_to_tray: bool,
    autostart: bool,
}

impl MechrevoGuiApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        start_minimized: bool,
        mut single_instance: Option<SingleInstanceGuard>,
        hosted_by_tray: bool,
    ) -> Self {
        // Install egui_extras image and SVG loaders
        egui_extras::install_image_loaders(&cc.egui_ctx);

        // Setup CJK fallback font
        setup_custom_fonts(&cc.egui_ctx);

        // Resolve and apply initial theme & UI preferences
        let ui_prefs = theme::UiThemePrefs::load_default();
        let theme_pref = ui_prefs.theme;
        let resolved_theme = theme::resolve_theme(
            theme_pref,
            theme::detect_system_is_dark(cc.integration_info.system_theme),
        );
        theme::configure_visuals(&cc.egui_ctx, resolved_theme);

        let (tray_tx, tray_rx) = channel::<TrayCommand>();
        let shared_tray = Arc::new(Mutex::new(None));

        // Spawn non-blocking background IPC worker first so Windows tray events can dispatch directly.
        let WorkerChannels {
            action_tx,
            result_rx,
            is_window_visible,
            auto_refresh_active,
        } = spawn_worker(
            cc.egui_ctx.clone(),
            shared_tray.clone(),
            !start_minimized,
            hosted_by_tray,
        );
        auto_refresh_active.store(ui_prefs.auto_refresh, Ordering::Relaxed);

        let force_quit = Arc::new(AtomicBool::new(false));
        let panel_close_from_host = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let initial_hwnd = super::tray::find_main_window_hwnd(super::MAIN_WINDOW_TITLE);
        #[cfg(windows)]
        if start_minimized && initial_hwnd != 0 {
            super::tray::hide_hwnd_to_tray(initial_hwnd);
        }
        #[cfg(not(windows))]
        let initial_hwnd = 0_isize;
        let main_hwnd = Arc::new(AtomicIsize::new(initial_hwnd));

        if !hosted_by_tray {
            let tray = MechrevoTray {
                active_profile: "balanced".to_string(),
                fan_boost: false,
                cpu_temp: None,
                gpu_temp: None,
                gpu_d3cold: false,
                battery_th: Some(80),
                ac_online: true,
                tray_tx: tray_tx.clone(),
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
        }

        if let Some(ref mut guard) = single_instance {
            let tray_for_activate = shared_tray.clone();
            let visible_for_activate = is_window_visible.clone();
            let hwnd_for_activate = main_hwnd.clone();
            let tray_tx_for_activate = tray_tx.clone();
            let ctx_for_activate = cc.egui_ctx.clone();
            guard.start_activation_listener(Box::new(move || {
                if !hosted_by_tray {
                    if let Ok(tray_guard) = tray_for_activate.lock() {
                        if let Some(ref handle) = *tray_guard {
                            handle.request_show_window();
                            return;
                        }
                    }
                }
                visible_for_activate.store(true, Ordering::Relaxed);
                #[cfg(windows)]
                super::tray::bring_hwnd_to_front(hwnd_for_activate.load(Ordering::Relaxed));
                #[cfg(not(windows))]
                let _ = &hwnd_for_activate;
                ctx_for_activate.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx_for_activate.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx_for_activate.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx_for_activate.request_repaint();
                let _ = tray_tx_for_activate.send(TrayCommand::ShowWindow);
            }));
        }

        #[cfg(windows)]
        let panel_close_watcher = if hosted_by_tray {
            let close_from_host = panel_close_from_host.clone();
            let close_hwnd = main_hwnd.clone();
            let close_ctx = cc.egui_ctx.clone();
            NamedEventWatcher::spawn(
                &[DEFAULT_PANEL_CLOSE_EVENT_NAME],
                Box::new(move |_| {
                    close_from_host.store(true, Ordering::Relaxed);
                    close_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    close_ctx.request_repaint();
                    let raw = close_hwnd.load(Ordering::Relaxed);
                    if raw != 0 {
                        use windows_sys::Win32::Foundation::HWND;
                        use windows_sys::Win32::UI::WindowsAndMessaging::{
                            IsIconic, IsWindow, IsWindowVisible, PostMessageW, ShowWindowAsync,
                            SW_RESTORE, SW_SHOWNOACTIVATE, WM_CLOSE,
                        };
                        let hwnd = raw as HWND;
                        // SAFETY: Validating cached `HWND` with `IsWindow` before posting `WM_CLOSE`.
                        unsafe {
                            if IsWindow(hwnd) != 0 {
                                if IsIconic(hwnd) != 0 {
                                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                                } else if IsWindowVisible(hwnd) == 0 {
                                    let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                                }
                                let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
                            }
                        }
                    }
                }),
            )
            .ok()
        } else {
            None
        };

        let display_prefs = DisplayPrefs::load_default();
        if !hosted_by_tray && (display_prefs.auto_refresh_dc || display_prefs.preferred_ac_hz.is_some())
        {
            let _ = action_tx.send(IpcAction::FetchPhase2State);
        }

        let color_settings = DisplayColorSettings::load_default();
        if !hosted_by_tray {
            let _ = action_tx.send(IpcAction::RestoreStartupColor);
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
            auto_refresh: ui_prefs.auto_refresh,
            custom_battery_th: 80,
            custom_kbd_br: 50,
            last_hw_battery_th: None,
            last_hw_kbd_br: None,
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
            startup_refresh_applied: false,
            tray_handle: shared_tray,
            tray_rx,
            force_quit,
            main_hwnd,
            brand_logo,
            single_instance,
            #[cfg(windows)]
            panel_close_watcher,
            panel_close_from_host,
            hosted_by_tray,
            theme_pref,
            resolved_theme,
            last_system_theme_check: Instant::now(),
            window_visible: !start_minimized,
            minimize_to_tray: ui_prefs.minimize_to_tray,
            autostart: is_autostart_enabled(),
        }
    }

    fn save_ui_prefs(&self) {
        let _ = (theme::UiThemePrefs {
            theme: self.theme_pref,
            auto_refresh: self.auto_refresh,
            minimize_to_tray: self.minimize_to_tray,
        })
        .save_default();
    }

    fn set_window_visibility(&mut self, ctx: &egui::Context, visible: bool) {
        self.window_visible = visible;
        self.is_window_visible.store(visible, Ordering::Relaxed);
        if visible {
            #[cfg(windows)]
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if self.auto_refresh {
                let _ = self.action_tx.send(IpcAction::Refresh);
            }
        } else {
            #[cfg(windows)]
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            trim_current_process_working_set();
        }
    }

    fn shutdown_tray(&self) {
        if self.hosted_by_tray {
            return;
        }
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

    fn switch_tab(&mut self, tab: GuiTab) {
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

fn render_nav_item(
    ui: &mut egui::Ui,
    label: &str,
    icon_name: &'static str,
    icon_svg: &'static str,
    is_active: bool,
) -> bool {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, label));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let p = theme::of(ui);
        let bg = if is_active {
            p.nav_active_bg
        } else if response.hovered() {
            p.btn_hovered_bg
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect, theme::ROUNDING_CONTROL, bg);
        }

        if is_active {
            let bar = egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + 7.0),
                egui::pos2(rect.left() + 3.0, rect.bottom() - 7.0),
            );
            ui.painter().rect_filled(bar, 1.5_f32, p.accent_cyan);
        }

        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                theme::ROUNDING_CONTROL,
                Stroke::new(1.5_f32, p.accent_text),
            );
        }

        let fg = if is_active || response.hovered() {
            p.text_primary
        } else {
            p.text_secondary
        };
        let icon_tint = if is_active { p.accent_text } else { fg };

        // Paint SVG icon and text directly via painter (zero competing child widgets that can steal clicks).
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 10.0 + 7.5, rect.center().y),
            Vec2::splat(15.0),
        );
        let _ = icon_name;
        egui::Image::from_bytes(icons::canonical_svg_uri(icon_svg), icon_svg.as_bytes())
            .tint(icon_tint)
            .paint_at(ui, icon_rect);

        let text = if is_active {
            RichText::new(label).color(fg).strong().size(13.0)
        } else {
            RichText::new(label).color(fg).size(13.0)
        };
        let wrap_width = (rect.width() - 40.0).max(20.0);
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(false),
            wrap_width,
            egui::TextStyle::Body,
        );
        let text_pos = egui::pos2(
            rect.left() + 33.0,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }

    response.clicked()
}

fn render_sidebar_summary(ui: &mut egui::Ui, info_opt: Option<&SystemInfoReport>) {
    let p = theme::of(ui);
    egui::Frame::none()
        .fill(p.bg_card_subtle)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(theme::ROUNDING_CARD)
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            let p = theme::of(ui);
            ui.set_min_width(ui.available_width());
            let Some(info) = info_opt else {
                ui.label(
                    RichText::new("正在读取硬件状态...")
                        .color(p.text_muted)
                        .size(11.0),
                );
                return;
            };

            let bat_pct = info.battery_percent.unwrap_or(100);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot_color, pwr_text) = if info.ac_online {
                    (p.accent_green, format!("AC 供电 · {bat_pct}%"))
                } else {
                    (p.accent_orange, format!("电池供电 · {bat_pct}%"))
                };
                icons::render_status_dot(ui, dot_color, 3.0);
                ui.label(RichText::new(pwr_text).color(p.text_primary).size(11.0));
            });

            ui.add_space(4.0);
            let (_, cpu_color) = classify_cpu_temp_for(info.cpu_temp_c, p);
            let cpu_temp = info
                .cpu_temp_c
                .map(|t| format!("{t}°C"))
                .unwrap_or_else(|| "--°C".to_string());
            let cpu_pl = info
                .cpu_pl1_w
                .map(|w| format!("{w:.0}W"))
                .unwrap_or_else(|| "--W".to_string());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("CPU").color(p.text_muted).size(10.5));
                ui.label(
                    RichText::new(cpu_temp)
                        .color(cpu_color)
                        .monospace()
                        .strong()
                        .size(11.0),
                );
                ui.label(
                    RichText::new(format!("· {cpu_pl}"))
                        .color(p.text_secondary)
                        .monospace()
                        .size(10.5),
                );
            });

            let gpu_line = if info.gpu_d3cold {
                ("休眠 0W".to_string(), p.accent_green)
            } else {
                let (_, gpu_color) = classify_gpu_temp_for(info.gpu_temp_c, p);
                let g_t = info
                    .gpu_temp_c
                    .map(|t| format!("{t}°C"))
                    .unwrap_or_else(|| "--°C".to_string());
                let g_w = info
                    .gpu_power_w
                    .filter(|w| *w > 0.0)
                    .map(|w| format!(" · {w:.0}W"))
                    .unwrap_or_default();
                (format!("{g_t}{g_w}"), gpu_color)
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("GPU").color(p.text_muted).size(10.5));
                ui.label(
                    RichText::new(gpu_line.0)
                        .color(gpu_line.1)
                        .monospace()
                        .size(11.0),
                );
            });

            let fan_txt = match (info.fan1_rpm, info.fan2_rpm) {
                (Some(f1), Some(f2)) => format!("{f1} / {f2}"),
                (Some(f1), None) => format!("{f1} RPM"),
                (None, Some(f2)) => format!("{f2} RPM"),
                _ if info.fan_boost == Some(true) => "100% 强冷".to_string(),
                _ => "自动调速".to_string(),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("风扇").color(p.text_muted).size(10.5));
                ui.label(
                    RichText::new(fan_txt)
                        .color(p.text_secondary)
                        .monospace()
                        .size(10.5),
                );
            });
        });
}

fn page_header_meta(tab: GuiTab) -> (&'static str, &'static str) {
    match tab {
        GuiTab::Performance => (
            "性能与散热",
            "管理性能释放策略、实时温控仪表与散热供电设置",
        ),
        GuiTab::General => (
            "设备与显示",
            "配置双显三模输出、屏幕刷新率与快速硬件开关",
        ),
        GuiTab::DisplayColor => (
            "屏幕色彩",
            "调节实时色彩增益与管理系统 ICC 校色配置文件",
        ),
        GuiTab::SysInfo => (
            "系统硬件",
            "按需读取处理器、显卡、内存与存储设备健康状态",
        ),
    }
}

impl eframe::App for MechrevoGuiApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.single_instance.take();
        #[cfg(windows)]
        {
            self.panel_close_watcher.take();
        }
        self.shutdown_tray();
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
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
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        if self.auto_refresh {
                            let _ = self.action_tx.send(IpcAction::Refresh);
                        }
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
            if self.hosted_by_tray {
                let initiated_from_panel = !self.panel_close_from_host.load(Ordering::Relaxed);
                match decide_panel_close_action(
                    initiated_from_panel,
                    self.minimize_to_tray,
                    self.force_quit.load(Ordering::Relaxed),
                ) {
                    PanelCloseAction::ClosePanelOnly => {}
                    PanelCloseAction::QuitHostAndPanel => {
                        #[cfg(windows)]
                        let _ = super::single_instance::signal_named_event(DEFAULT_QUIT_EVENT_NAME);
                    }
                }
            } else if !self.force_quit.load(Ordering::Relaxed)
                && self.minimize_to_tray
                && self.has_tray()
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.set_window_visibility(ctx, false);
            } else {
                self.shutdown_tray();
            }
        }

        // Global Ctrl+Q shortcut to cleanly exit application
        if ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(egui::Key::Q)) {
            self.force_quit.store(true, Ordering::Relaxed);
            if self.hosted_by_tray {
                #[cfg(windows)]
                let _ = super::single_instance::signal_named_event(DEFAULT_QUIT_EVENT_NAME);
            } else {
                self.shutdown_tray();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // Poll incoming responses from background worker
        while let Ok(res) = self.result_rx.try_recv() {
            self.is_loading = false;
            match res {
                IpcResult::Info(info) => {
                    // Only sync sliders when the hardware value itself changes, so background
                    // telemetry polls do not overwrite an in-progress user drag.
                    if let Some(th) = info.battery_threshold {
                        if self.last_hw_battery_th != Some(th) {
                            self.custom_battery_th = th;
                            self.last_hw_battery_th = Some(th);
                        }
                    }
                    if let Some(br) = info.keyboard_brightness {
                        if self.last_hw_kbd_br != Some(br) {
                            self.custom_kbd_br = br;
                            self.last_hw_kbd_br = Some(br);
                        }
                    }
                    if !self.hosted_by_tray {
                        if let Some(ref mut disp) = self.display_info {
                            let target = if !self.startup_refresh_applied {
                                self.startup_refresh_applied = true;
                                RefreshPolicy::evaluate_startup_target(
                                    info.ac_online,
                                    &mut self.display_prefs,
                                    disp,
                                )
                            } else {
                                RefreshPolicy::evaluate_ac_transition(
                                    self.last_ac_online,
                                    info.ac_online,
                                    &mut self.display_prefs,
                                    disp,
                                )
                            };
                            if let Some(target_hz) = target {
                                if self.display_prefs.auto_refresh_dc {
                                    let _ = self.display_prefs.save_default();
                                }
                                disp.current_hz = target_hz;
                                let _ = self.action_tx.send(IpcAction::SetRefreshRate(target_hz));
                            }
                        }
                    }
                    self.last_ac_online = Some(info.ac_online);
                    self.info = Some(*info);
                }
                IpcResult::Phase2State {
                    mux,
                    mux_error,
                    switches,
                    mut display,
                } => {
                    self.phase2_loaded_once = true;
                    self.mux_mode = mux;
                    self.mux_error = mux_error;
                    self.switches = switches;
                    if !self.hosted_by_tray && !self.startup_refresh_applied {
                        if let (Some(ac_online), Some(ref mut disp)) =
                            (self.last_ac_online, &mut display)
                        {
                            self.startup_refresh_applied = true;
                            if let Some(target_hz) = RefreshPolicy::evaluate_startup_target(
                                ac_online,
                                &mut self.display_prefs,
                                disp,
                            ) {
                                if self.display_prefs.auto_refresh_dc {
                                    let _ = self.display_prefs.save_default();
                                }
                                disp.current_hz = target_hz;
                                let _ = self.action_tx.send(IpcAction::SetRefreshRate(target_hz));
                            }
                        }
                    }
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
                    self.color_settings.icc_profile_path =
                        DisplayColorSettings::load_default().icc_profile_path;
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
                IpcResult::AutostartResult { success, message } => {
                    if !success {
                        self.autostart = is_autostart_enabled();
                    }
                    self.status_message = Some((message, !success, Instant::now()));
                }
                IpcResult::Error(err) => {
                    self.sysinfo_loading = false;
                    self.status_message = Some((err, true, Instant::now()));
                }
            }
        }

        // Keyboard shortcuts (require empty modifiers for bare keys so Ctrl+B / Alt+1 do not collide).
        if !ctx.wants_keyboard_input() {
            let no_mods = ctx.input(|i| i.modifiers.is_none());
            if no_mods && ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("turbo".to_string()));
            }
            if no_mods && ctx.input(|i| i.key_pressed(egui::Key::Num2)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("balanced".to_string()));
            }
            if no_mods && ctx.input(|i| i.key_pressed(egui::Key::Num3)) {
                let _ = self.action_tx.send(IpcAction::SetProfile("office".to_string()));
            }
            if no_mods && ctx.input(|i| i.key_pressed(egui::Key::B)) {
                let current_boost = self.info.as_ref().and_then(|i| i.fan_boost).unwrap_or(false);
                let _ = self.action_tx.send(IpcAction::SetFanBoost(!current_boost));
            }
            if ctx.input(|i| {
                (i.modifiers.is_none() && i.key_pressed(egui::Key::F5))
                    || (i.modifiers.ctrl && i.key_pressed(egui::Key::R))
            }) {
                self.is_loading = true;
                let _ = self.action_tx.send(IpcAction::Refresh);
            }
            if no_mods && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.status_message = None;
            }
        }

        // Zero-CPU Idle Scheduling:
        // Only schedule repaint if a transient status message needs to be auto-dismissed while visible.
        if let Some((_, _, time)) = self.status_message {
            let elapsed = time.elapsed();
            if elapsed >= STATUS_MESSAGE_TTL {
                self.status_message = None;
            } else if let Some(delay) = status_dismiss_repaint_delay(self.window_visible, elapsed) {
                ctx.request_repaint_after(delay);
            }
        }

        // Live system theme tracking when ThemePreference::System is active.
        let frame_system_theme = frame.info().system_theme;
        if self.theme_pref == theme::ThemePreference::System
            && self.last_system_theme_check.elapsed() >= Duration::from_secs(5)
        {
            self.last_system_theme_check = Instant::now();
            let next_resolved =
                theme::resolve_theme(self.theme_pref, theme::detect_system_is_dark(frame_system_theme));
            if next_resolved != self.resolved_theme {
                self.resolved_theme = next_resolved;
                theme::configure_visuals(ctx, next_resolved);
            }
        }

        // 1. Bottom Status Bar (0-CLS Stabilized)
        render_status_bar(ctx, &mut self.status_message);

        let p = theme::palette(ctx);

        // 2. Left Navigation Sidebar
        egui::SidePanel::left("nav_sidebar")
            .exact_width(theme::SIDEBAR_WIDTH)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(p.bg_panel)
                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                    .inner_margin(theme::MARGIN_PANEL),
            )
            .show(ctx, |ui| {
                let p = theme::of(ui);
                // Brand block
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(ref tex) = self.brand_logo {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(24.0)));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new("机械革命")
                                .color(p.text_primary)
                                .strong()
                                .size(14.5),
                        );
                        ui.label(
                            RichText::new("控制中心 · v0.2.0")
                                .color(p.text_muted)
                                .size(10.5),
                        );
                    });
                });
                if let Some(ref info) = self.info {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&info.chassis)
                                .color(p.text_secondary)
                                .size(11.0),
                        )
                        .truncate(true),
                    )
                    .on_hover_text(&info.chassis);
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                // Navigation items
                let nav_items = [
                    (GuiTab::Performance, "性能与散热", "nav_perf", icons::SVG_SPEEDOMETER),
                    (GuiTab::General, "设备与显示", "nav_dev", icons::SVG_SLIDERS),
                    (GuiTab::DisplayColor, "屏幕色彩", "nav_color", icons::SVG_PALETTE),
                    (GuiTab::SysInfo, "系统硬件", "nav_sys", icons::SVG_INFO),
                ];
                for (tab, label, icon_name, icon_svg) in nav_items {
                    if render_nav_item(ui, label, icon_name, icon_svg, self.active_tab == tab) {
                        self.switch_tab(tab);
                    }
                    ui.add_space(3.0);
                }

                // Bottom anchored live hardware summary + persistent preferences
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.separator();
                        ui.add_space(2.0);
                        render_sidebar_summary(ui, self.info.as_ref());
                        ui.add_space(4.0);

                        let mut next_pref = self.theme_pref;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("主题外观")
                                    .color(p.text_secondary)
                                    .size(11.5),
                            );
                            egui::ComboBox::from_id_source("sidebar_theme_selector")
                                .selected_text(next_pref.display_zh())
                                .width(102.0)
                                .show_ui(ui, |ui| {
                                    for opt in [
                                        theme::ThemePreference::System,
                                        theme::ThemePreference::Dark,
                                        theme::ThemePreference::Light,
                                    ] {
                                        if ui
                                            .selectable_label(next_pref == opt, opt.display_zh())
                                            .clicked()
                                        {
                                            next_pref = opt;
                                        }
                                    }
                                });
                        });
                        if next_pref != self.theme_pref {
                            self.theme_pref = next_pref;
                            self.save_ui_prefs();
                            self.resolved_theme = theme::resolve_theme(
                                next_pref,
                                theme::detect_system_is_dark(frame_system_theme),
                            );
                            theme::configure_visuals(ui.ctx(), self.resolved_theme);
                        }

                        let auto_resp = ui
                            .checkbox(&mut self.auto_refresh, "自动遥测 (2s)")
                            .on_hover_text("开启后每 2 秒自动刷新温度、功耗与风扇转速");
                        if auto_resp.changed() {
                            self.auto_refresh_active
                                .store(self.auto_refresh, Ordering::Relaxed);
                            self.save_ui_prefs();
                        }

                        let minimize_resp = ui
                            .checkbox(&mut self.minimize_to_tray, "关闭最小化到托盘")
                            .on_hover_text("点击关闭窗口按钮时最小化到系统托盘，而非退出程序");
                        if minimize_resp.changed() {
                            self.save_ui_prefs();
                        }

                        let autostart_resp = ui
                            .checkbox(&mut self.autostart, "开机静默自启")
                            .on_hover_text("开机登录桌面后自动静默启动并常驻系统托盘");
                        if autostart_resp.changed() {
                            let _ = self.action_tx.send(IpcAction::SetAutostart(self.autostart));
                        }
                    });
                });
            });

        // 3. Central Scrollable & Centered Max-Width Content
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg_base))
            .show(ctx, |ui| {
                let p = theme::of(ui);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail_w = ui.available_width();
                        let content_w = avail_w.min(theme::CONTENT_MAX_WIDTH);
                        let side_pad = ((avail_w - content_w) * 0.5).max(0.0);
                        let inner_w = (content_w - 36.0).max(320.0);

                        egui::Frame::none()
                            .inner_margin(Margin {
                                left: side_pad + 18.0,
                                right: side_pad + 18.0,
                                top: 18.0,
                                bottom: 20.0,
                            })
                            .show(ui, |ui| {
                                ui.set_width(inner_w);

                                // Clean Page Header
                                let (title, subtitle) = page_header_meta(self.active_tab);
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.label(
                                            RichText::new(title)
                                                .color(p.text_primary)
                                                .strong()
                                                .size(18.0),
                                        );
                                        ui.label(
                                            RichText::new(subtitle)
                                                .color(p.text_muted)
                                                .size(11.5),
                                        );
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| match self.active_tab {
                                            GuiTab::Performance => {
                                                let btn = icons::render_icon_button(
                                                    ui,
                                                    if self.is_loading { "刷新中..." } else { "刷新" },
                                                    "refresh_hdr",
                                                    icons::SVG_REFRESH,
                                                    Vec2::splat(12.0),
                                                    p.text_primary,
                                                    false,
                                                );
                                                if btn.clicked() {
                                                    self.is_loading = true;
                                                    let _ = self.action_tx.send(IpcAction::Refresh);
                                                }
                                            }
                                            GuiTab::General => {
                                                if render_secondary_button(ui, "刷新状态").clicked() {
                                                    let _ = self
                                                        .action_tx
                                                        .send(IpcAction::FetchPhase2State);
                                                }
                                            }
                                            GuiTab::DisplayColor => {
                                                if render_secondary_button(ui, "重新扫描 ICC")
                                                    .clicked()
                                                {
                                                    let _ = self
                                                        .action_tx
                                                        .send(IpcAction::FetchColorState);
                                                }
                                            }
                                            GuiTab::SysInfo => {
                                                let label = if self.sysinfo_loading {
                                                    "正在检测..."
                                                } else {
                                                    "重新检测硬件"
                                                };
                                                if render_secondary_button(ui, label).clicked()
                                                    && !self.sysinfo_loading
                                                {
                                                    self.sysinfo_loading = true;
                                                    let _ = self
                                                        .action_tx
                                                        .send(IpcAction::FetchDetailedSysInfo);
                                                }
                                            }
                                        },
                                    );
                                });
                                ui.add_space(14.0);

                                match self.active_tab {
                                    GuiTab::Performance => {
                                        let active_profile = self
                                            .info
                                            .as_ref()
                                            .map(|i| i.active_profile.as_str())
                                            .unwrap_or("balanced");
                                        let is_boost = self
                                            .info
                                            .as_ref()
                                            .and_then(|i| i.fan_boost)
                                            .unwrap_or(false);
                                        let (bat_pct, bat_status, bat_th) = self
                                            .info
                                            .as_ref()
                                            .map(|i| {
                                                (
                                                    i.battery_percent.unwrap_or(100),
                                                    i.battery_status.as_deref().unwrap_or("Full"),
                                                    i.battery_threshold.unwrap_or(80),
                                                )
                                            })
                                            .unwrap_or((100, "Full", 80));
                                        let kbd_br = self
                                            .info
                                            .as_ref()
                                            .and_then(|i| i.keyboard_brightness)
                                            .unwrap_or(50);

                                        render_profile_section(ui, active_profile, &self.action_tx);
                                        ui.add_space(theme::SPACING_SECTION);

                                        render_telemetry_section(ui, self.info.as_ref());
                                        ui.add_space(theme::SPACING_SECTION);

                                        render_section_surface(
                                            ui,
                                            "散热、供电与背光",
                                            |_| {},
                                            |ui| {
                                                render_cooling_row(ui, is_boost, &self.action_tx);
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);

                                                render_battery_row(
                                                    ui,
                                                    bat_pct,
                                                    bat_status,
                                                    bat_th,
                                                    &mut self.custom_battery_th,
                                                    &self.action_tx,
                                                );
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);

                                                render_keyboard_row(
                                                    ui,
                                                    kbd_br,
                                                    &mut self.custom_kbd_br,
                                                    &self.action_tx,
                                                );
                                            },
                                        );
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
                            });
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_nav_item_clicks_on_text_area() {
        let ctx = egui::Context::default();
        let mut nav_rect = egui::Rect::NOTHING;

        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_width(180.0);
                let _ = render_nav_item(ui, "Display", "nav_perf", icons::SVG_SPEEDOMETER, false);
                nav_rect = ui.min_rect();
                nav_rect.max.x = nav_rect.min.x + 180.0;
                nav_rect.max.y = nav_rect.min.y + 34.0;
            });
        });

        let text_pos = egui::pos2(nav_rect.left() + 45.0, nav_rect.center().y);
        let mut clicked_on_text = false;

        let press_input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(text_pos),
                egui::Event::PointerButton {
                    pos: text_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_width(180.0);
                clicked_on_text |=
                    render_nav_item(ui, "Display", "nav_perf", icons::SVG_SPEEDOMETER, false);
            });
        });

        let release_input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(text_pos),
                egui::Event::PointerButton {
                    pos: text_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(release_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_width(180.0);
                clicked_on_text |=
                    render_nav_item(ui, "Display", "nav_perf", icons::SVG_SPEEDOMETER, false);
            });
        });

        assert!(
            clicked_on_text,
            "Clicking directly over the nav label text (pos={text_pos:?}, rect={nav_rect:?}) must trigger navigation"
        );
    }

    #[test]
    fn test_status_dismiss_repaint_suppressed_when_hidden() {
        assert_eq!(
            status_dismiss_repaint_delay(true, Duration::from_secs(2)),
            Some(Duration::from_secs(3))
        );
        assert_eq!(
            status_dismiss_repaint_delay(true, Duration::from_secs(5)),
            None
        );
        assert_eq!(
            status_dismiss_repaint_delay(false, Duration::from_secs(1)),
            None
        );
    }
}
