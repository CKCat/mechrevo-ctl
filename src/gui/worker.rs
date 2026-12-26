//! Non-blocking background worker thread for IPC hardware communication
//! and precise event-driven UI repaint scheduling.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use eframe::egui;
use crate::backend::windows::color::{self, DisplayColorSettings, IccProfileEntry};
use crate::backend::windows::devices;
use crate::backend::windows::display::{self, DisplayRefreshInfo};
use crate::backend::windows::sysinfo;
use crate::backend::{HardwareSwitch, HardwareSwitchesState, MuxMode, SystemHardwareInfo};
use crate::daemon::{IpcRequest, IpcResponse, SystemInfoReport};

use super::autostart::set_autostart;
use super::tray::TrayServiceHandle;

#[derive(Clone, Debug)]
pub enum IpcAction {
    SetProfile(String),
    SetBattery(u32),
    SetKeyboard(u32),
    SetFanBoost(bool),
    SetAutostart(bool),
    Refresh,
    FetchPhase2State,
    SetMux(MuxMode),
    SetSwitch(HardwareSwitch, bool),
    SetRefreshRate(u32),
    FetchDetailedSysInfo,
    FetchColorState,
    RestoreStartupColor,
    ApplyDisplayColor(DisplayColorSettings),
    ApplyIccProfile(String),
    ClearIccProfile(String),
}

#[derive(Clone, Debug)]
pub enum IpcResult {
    Info(Box<SystemInfoReport>),
    Phase2State {
        mux: Option<MuxMode>,
        mux_error: Option<String>,
        switches: HardwareSwitchesState,
        display: Option<DisplayRefreshInfo>,
    },
    DetailedSysInfo(Box<SystemHardwareInfo>),
    ColorState {
        active_icc: Option<String>,
        icc_profiles: Vec<IccProfileEntry>,
    },
    ActionResponse { success: bool, message: String },
    AutostartResult { success: bool, message: String },
    Error(String),
}

/// Pure parser converting daemon textual status output into a structured report.
/// 100% free of side-effects or synchronous sysfs I/O.
pub fn parse_status_text(text: &str) -> SystemInfoReport {
    let mut chassis = "MECHREVO Laptop".to_string();
    let mut active_profile = "balanced".to_string();
    let acpi_profile = None;
    let mut cpu_pl1_w = None;
    let mut cpu_pl2_w = None;
    let mut cpu_temp_c = None;
    let mut cpu_epp = None;
    let mut gpu_name = None;
    let mut gpu_power_w = None;
    let mut gpu_temp_c = None;
    let mut gpu_d3cold = false;
    let gpu_dynamic_boost = None;
    let mut battery_percent = None;
    let mut battery_status = None;
    let mut battery_threshold = None;
    let mut keyboard_brightness = None;
    let mut fan_boost = None;
    let fan1_rpm = None;
    let fan2_rpm = None;
    let mut ac_online = true;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("[*] Hardware Chassis:") {
            chassis = rest.trim().to_string();
        } else if trimmed.contains("Intel RAPL (CPU):") {
            for part in trimmed.split('|') {
                if let Some(pos) = part.find("PL1 = ") {
                    if let Some(num) = part[pos + 6..].split('W').next() {
                        cpu_pl1_w = num.trim().parse::<f64>().ok();
                    }
                }
                if let Some(pos) = part.find("PL2 = ") {
                    if let Some(num) = part[pos + 6..].split('W').next() {
                        cpu_pl2_w = num.trim().parse::<f64>().ok();
                    }
                }
                if let Some(pos) = part.find("Temp: ") {
                    if let Some(num) = part[pos + 6..].split("°C").next() {
                        cpu_temp_c = num.trim().parse::<i32>().ok();
                    }
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("Energy Perf Preference (EPP):") {
            cpu_epp = Some(rest.trim().to_string());
        } else if trimmed.contains("PCIe RTD3 D3cold") {
            gpu_d3cold = true;
            gpu_name = Some("NVIDIA RTX 4060 (D3cold)".to_string());
        } else if let Some(rest) = trimmed.strip_prefix("[*] NVIDIA dGPU:") {
            gpu_name = Some(rest.trim().to_string());
        } else if trimmed.contains("TGP Limit:") {
            if let Some(num) = trimmed.split("TGP Limit:").nth(1).and_then(|s| s.split('W').next()) {
                gpu_power_w = num.trim().parse::<f64>().ok();
            }
            if let Some(num) = trimmed.split("Temperature:").nth(1).and_then(|s| s.split("°C").next()) {
                gpu_temp_c = num.trim().parse::<i32>().ok();
            }
        } else if trimmed.contains("Temperature:") {
            if let Some(num) = trimmed.split("Temperature:").nth(1).and_then(|s| s.split("°C").next()) {
                gpu_temp_c = num.trim().parse::<i32>().ok();
            }
        } else if trimmed.contains("Active software profile: '") {
            if let Some(prof) = trimmed.split("Active software profile: '").nth(1).and_then(|s| s.split('\'').next()) {
                active_profile = prof.to_string();
            }
        } else if let Some(rest) = trimmed.strip_prefix("[*] Battery:") {
            let parts: Vec<&str> = rest.split('|').collect();
            if let Some(first) = parts.first() {
                if let Some(p_str) = first.split('%').next() {
                    battery_percent = p_str.trim().parse::<u32>().ok();
                }
                if let Some(status_str) = first.split('(').nth(1).and_then(|s| s.split(')').next()) {
                    let st = status_str.trim();
                    battery_status = Some(st.to_string());
                    if st.eq_ignore_ascii_case("discharging") {
                        ac_online = false;
                    }
                }
            }
            if let Some(second) = parts.get(1) {
                if let Some(th_str) = second.split("Threshold Limit:").nth(1).and_then(|s| s.split('%').next()) {
                    battery_threshold = th_str.trim().parse::<u32>().ok();
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("[*] Keyboard Backlight:") {
            if let Some(br_str) = rest.split('%').next() {
                keyboard_brightness = br_str.trim().parse::<u32>().ok();
            }
        } else if trimmed.contains("Boost: ON") {
            fan_boost = Some(true);
        } else if trimmed.contains("Boost: OFF") {
            fan_boost = Some(false);
        }
    }

    SystemInfoReport {
        chassis,
        active_profile,
        acpi_profile,
        cpu_pl1_w,
        cpu_pl2_w,
        cpu_temp_c,
        cpu_epp,
        gpu_name,
        gpu_power_w,
        gpu_temp_c,
        gpu_d3cold,
        gpu_dynamic_boost,
        battery_percent,
        battery_status,
        battery_threshold,
        keyboard_brightness,
        fan_boost,
        fan1_rpm,
        fan2_rpm,
        ac_online,
    }
}

pub fn send_ipc_payload(req: &IpcRequest) -> Result<IpcResponse, String> {
    crate::ipc::send_request(req, Duration::from_secs(2))
}

pub fn fetch_system_info() -> Result<SystemInfoReport, String> {
    match send_ipc_payload(&IpcRequest::GetInfo) {
        Ok(resp) if resp.success => {
            if let Some(ref msg) = resp.message {
                if let Ok(report) = serde_json::from_str::<SystemInfoReport>(msg) {
                    return Ok(report);
                }
            }
            Err("后台返回的系统信息格式无效".to_string())
        }
        // Only fall back to legacy `Status` when the daemon responded cleanly with !success
        // (e.g. older daemon without `get_info`). Never double-issue a slow query on timeout/disconnect.
        Ok(_) => {
            let resp = send_ipc_payload(&IpcRequest::Status)?;
            if resp.success {
                if let Some(ref msg) = resp.message {
                    return Ok(parse_status_text(msg));
                }
            }
            Err(resp.error.unwrap_or_else(|| "获取硬件数据失败".to_string()))
        }
        Err(e) => Err(e),
    }
}

fn collect_phase2_state() -> IpcResult {
    let (mux, mux_error) = match send_ipc_payload(&IpcRequest::GetMux) {
        Ok(resp) if resp.success => {
            let parsed = resp
                .message
                .as_deref()
                .and_then(|s| serde_json::from_str::<MuxMode>(s).ok());
            (parsed, None)
        }
        Ok(resp) => (None, resp.error),
        Err(e) => (None, Some(e)),
    };

    let mut switches = match send_ipc_payload(&IpcRequest::GetSwitches) {
        Ok(resp) if resp.success => resp
            .message
            .as_deref()
            .and_then(|s| serde_json::from_str::<HardwareSwitchesState>(s).ok())
            .unwrap_or_default(),
        _ => HardwareSwitchesState::default(),
    };
    if switches.num_lock.is_none() {
        switches.num_lock = devices::get_num_lock_state();
    }

    let display = display::query_primary_display_refresh().ok();

    IpcResult::Phase2State {
        mux,
        mux_error,
        switches,
        display,
    }
}

pub(crate) fn merge_display_adapters(
    info: &mut SystemHardwareInfo,
    session_adapters: Vec<String>,
) {
    if info.gpus.is_empty() && !session_adapters.is_empty() {
        info.gpus = session_adapters;
    }
}

fn fetch_detailed_sysinfo() -> Result<SystemHardwareInfo, String> {
    if let Ok(resp) = send_ipc_payload(&IpcRequest::GetDetailedSysInfo) {
        if resp.success {
            if let Some(ref json) = resp.message {
                if let Ok(mut info) = serde_json::from_str::<SystemHardwareInfo>(json) {
                    if info.gpus.is_empty() {
                        merge_display_adapters(&mut info, sysinfo::collect_display_adapters());
                    }
                    return Ok(info);
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        crate::backend::linux::collect_linux_system_hardware_info(&crate::hal::SysfsContext::new())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut info = sysinfo::collect_system_hardware_info().map_err(|e| e.to_string())?;
        if info.gpus.is_empty() {
            merge_display_adapters(&mut info, sysinfo::collect_display_adapters());
        }
        Ok(info)
    }
}

fn collect_color_state() -> IpcResult {
    IpcResult::ColorState {
        active_icc: color::get_active_monitor_icc_profile(),
        icc_profiles: color::discover_icc_profiles(),
    }
}

pub const TELEMETRY_POLL_VISIBLE: Duration = Duration::from_secs(2);
pub const TELEMETRY_POLL_HIDDEN: Duration = Duration::from_secs(10);

/// Returns the background telemetry polling interval based on whether the GUI window is visible.
pub fn telemetry_poll_interval(window_visible: bool) -> Duration {
    if window_visible {
        TELEMETRY_POLL_VISIBLE
    } else {
        TELEMETRY_POLL_HIDDEN
    }
}

pub struct WorkerChannels {
    pub action_tx: Sender<IpcAction>,
    pub result_rx: Receiver<IpcResult>,
    pub is_window_visible: Arc<AtomicBool>,
    pub auto_refresh_active: Arc<AtomicBool>,
}

/// Spawns the background worker thread.
/// Takes `egui::Context` to provide precise wakeup calls without any busy-polling.
/// Shares `tray_handle` so the tray can be updated in real time even while the UI is deep sleeping.
pub fn spawn_worker(
    ctx: egui::Context,
    tray_handle: Arc<Mutex<Option<TrayServiceHandle>>>,
    initial_visible: bool,
    hosted_by_tray: bool,
) -> WorkerChannels {
    let (action_tx, action_rx) = channel::<IpcAction>();
    let (result_tx, result_rx) = channel::<IpcResult>();
    let is_window_visible = Arc::new(AtomicBool::new(initial_visible));
    let auto_refresh_active = Arc::new(AtomicBool::new(true));

    let is_visible_clone = is_window_visible.clone();
    let auto_refresh_clone = auto_refresh_active.clone();

    thread::spawn(move || {
        let wake_ui = {
            let ctx = ctx.clone();
            let is_visible = is_visible_clone.clone();
            move || {
                if is_visible.load(Ordering::Relaxed) {
                    ctx.request_repaint();
                }
            }
        };

        let update_tray = {
            let tray_handle = tray_handle.clone();
            move |info: &SystemInfoReport| {
                if let Ok(guard) = tray_handle.lock() {
                    if let Some(ref handle) = *guard {
                        let prof = info.active_profile.clone();
                        let boost = info.fan_boost.unwrap_or(false);
                        let cpu_t = info.cpu_temp_c;
                        let gpu_t = info.gpu_temp_c;
                        let gpu_d3 = info.gpu_d3cold;
                        let ac = info.ac_online;
                        let bat_th = info.battery_threshold;
                        handle.update(move |t| {
                            t.active_profile = prof;
                            t.fan_boost = boost;
                            t.cpu_temp = cpu_t;
                            t.gpu_temp = gpu_t;
                            t.gpu_d3cold = gpu_d3;
                            t.ac_online = ac;
                            t.battery_th = bat_th;
                        });
                    }
                }
            }
        };

        // Initial hardware snapshot
        if let Ok(info) = fetch_system_info() {
            update_tray(&info);
            let _ = result_tx.send(IpcResult::Info(Box::new(info)));
            wake_ui();
        }

        loop {
            let poll_interval = telemetry_poll_interval(is_visible_clone.load(Ordering::Relaxed));
            // Wait for next action with a dynamic interval (2s visible, 10s hidden in tray)
            let action_opt = match action_rx.recv_timeout(poll_interval) {
                Ok(action) => Some(action),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if auto_refresh_clone.load(Ordering::Relaxed) {
                        Some(IpcAction::Refresh)
                    } else {
                        None
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            };

            if let Some(action) = action_opt {
                match action {
                    IpcAction::Refresh => match fetch_system_info() {
                        Ok(info) => {
                            update_tray(&info);
                            let _ = result_tx.send(IpcResult::Info(Box::new(info)));
                            wake_ui();
                        }
                        Err(e) => {
                            let _ = result_tx.send(IpcResult::Error(e));
                            wake_ui();
                        }
                    },
                    IpcAction::SetProfile(profile) => {
                        let resp = send_ipc_payload(&IpcRequest::Profile { mode: profile });
                        match resp {
                            Ok(r) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: r.success,
                                    message: r.message.or(r.error).unwrap_or_default(),
                                });
                                if let Ok(info) = fetch_system_info() {
                                    update_tray(&info);
                                    let _ = result_tx.send(IpcResult::Info(Box::new(info)));
                                }
                                wake_ui();
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                                wake_ui();
                            }
                        }
                    }
                    IpcAction::SetBattery(threshold) => {
                        let resp = send_ipc_payload(&IpcRequest::Battery { threshold });
                        match resp {
                            Ok(r) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: r.success,
                                    message: r.message.or(r.error).unwrap_or_default(),
                                });
                                if let Ok(info) = fetch_system_info() {
                                    update_tray(&info);
                                    let _ = result_tx.send(IpcResult::Info(Box::new(info)));
                                }
                                wake_ui();
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                                wake_ui();
                            }
                        }
                    }
                    IpcAction::SetKeyboard(brightness) => {
                        let resp = send_ipc_payload(&IpcRequest::Keyboard { brightness });
                        match resp {
                            Ok(r) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: r.success,
                                    message: r.message.or(r.error).unwrap_or_default(),
                                });
                                if let Ok(info) = fetch_system_info() {
                                    update_tray(&info);
                                    let _ = result_tx.send(IpcResult::Info(Box::new(info)));
                                }
                                wake_ui();
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                                wake_ui();
                            }
                        }
                    }
                    IpcAction::SetFanBoost(enabled) => {
                        let resp = send_ipc_payload(&IpcRequest::FanBoost { enable: enabled });
                        match resp {
                            Ok(r) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: r.success,
                                    message: r.message.or(r.error).unwrap_or_default(),
                                });
                                if let Ok(info) = fetch_system_info() {
                                    update_tray(&info);
                                    let _ = result_tx.send(IpcResult::Info(Box::new(info)));
                                }
                                wake_ui();
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                                wake_ui();
                            }
                        }
                    }
                    IpcAction::SetAutostart(enabled) => {
                        match set_autostart(enabled) {
                            Ok(()) => {
                                let msg = if enabled {
                                    "已开启开机静默自启 (登录后后台托盘启动)".to_string()
                                } else {
                                    "已关闭开机自启".to_string()
                                };
                                let _ = result_tx.send(IpcResult::AutostartResult {
                                    success: true,
                                    message: msg,
                                });
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::AutostartResult {
                                    success: false,
                                    message: format!("配置开机自启失败: {e}"),
                                });
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::FetchPhase2State => {
                        let _ = result_tx.send(collect_phase2_state());
                        wake_ui();
                    }
                    IpcAction::SetMux(mode) => {
                        match send_ipc_payload(&IpcRequest::SetMux { mode }) {
                            Ok(r) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: r.success,
                                    message: r.message.or(r.error).unwrap_or_default(),
                                });
                                let _ = result_tx.send(collect_phase2_state());
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::SetSwitch(switch, enable) => {
                        if switch.is_session_local() {
                            match devices::set_num_lock_state(enable) {
                                Ok(()) => {
                                    let _ = result_tx.send(IpcResult::ActionResponse {
                                        success: true,
                                        message: format!(
                                            "Switch {} set to {}",
                                            switch,
                                            if enable { "on" } else { "off" }
                                        ),
                                    });
                                    let _ = result_tx.send(collect_phase2_state());
                                }
                                Err(e) => {
                                    let _ = result_tx.send(IpcResult::Error(e.to_string()));
                                }
                            }
                        } else {
                            match send_ipc_payload(&IpcRequest::SetSwitch { switch, enable }) {
                                Ok(r) => {
                                    let _ = result_tx.send(IpcResult::ActionResponse {
                                        success: r.success,
                                        message: r.message.or(r.error).unwrap_or_default(),
                                    });
                                    let _ = result_tx.send(collect_phase2_state());
                                }
                                Err(e) => {
                                    let _ = result_tx.send(IpcResult::Error(e));
                                }
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::SetRefreshRate(hz) => {
                        match display::set_primary_display_refresh(hz) {
                            Ok(()) => {
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: true,
                                    message: format!("Refresh rate set to {} Hz", hz),
                                });
                                let _ = result_tx.send(collect_phase2_state());
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e.to_string()));
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::FetchDetailedSysInfo => {
                        match fetch_detailed_sysinfo() {
                            Ok(info) => {
                                let _ = result_tx
                                    .send(IpcResult::DetailedSysInfo(Box::new(info)));
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e));
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::FetchColorState => {
                        let _ = result_tx.send(collect_color_state());
                        wake_ui();
                    }
                    IpcAction::RestoreStartupColor => {
                        color::restore_saved_display_color_and_icc();
                    }
                    IpcAction::ApplyDisplayColor(mut settings) => {
                        if settings.icc_profile_path.is_none() {
                            settings.icc_profile_path =
                                DisplayColorSettings::load_default().icc_profile_path;
                        }
                        let applied = if hosted_by_tray && cfg!(windows) {
                            match settings.save_default() {
                                Ok(()) => {
                                    if super::single_instance::signal_named_event(
                                        super::single_instance::DEFAULT_COLOR_SYNC_EVENT_NAME,
                                    ) {
                                        Ok(())
                                    } else {
                                        color::apply_display_color(&settings)
                                    }
                                }
                                Err(e) => Err(e),
                            }
                        } else {
                            let res = color::apply_display_color(&settings);
                            if res.is_ok() {
                                let _ = settings.save_default();
                            }
                            res
                        };

                        match applied {
                            Ok(()) => {
                                let msg = if settings.enabled {
                                    format!("Display color applied: {}", settings.preset)
                                } else {
                                    "Display color enhancement disabled".to_string()
                                };
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: true,
                                    message: msg,
                                });
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e.to_string()));
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::ApplyIccProfile(path_str) => {
                        match color::apply_icc_profile(std::path::Path::new(&path_str)) {
                            Ok(name) => {
                                let mut saved = DisplayColorSettings::load_default();
                                saved.icc_profile_path = Some(path_str);
                                let _ = saved.save_default();
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: true,
                                    message: format!("ICC profile applied: {name}"),
                                });
                                let _ = result_tx.send(collect_color_state());
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e.to_string()));
                            }
                        }
                        wake_ui();
                    }
                    IpcAction::ClearIccProfile(name) => {
                        match color::clear_icc_profile(&name) {
                            Ok(()) => {
                                let mut saved = DisplayColorSettings::load_default();
                                saved.icc_profile_path = None;
                                let _ = saved.save_default();
                                let _ = result_tx.send(IpcResult::ActionResponse {
                                    success: true,
                                    message: format!("ICC profile removed: {name}"),
                                });
                                let _ = result_tx.send(collect_color_state());
                            }
                            Err(e) => {
                                let _ = result_tx.send(IpcResult::Error(e.to_string()));
                            }
                        }
                        wake_ui();
                    }
                }
            }
        }
    });

    WorkerChannels {
        action_tx,
        result_rx,
        is_window_visible,
        auto_refresh_active,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_status_text_fallback() {
        let sample = "==================================================\n\
                      MECHREVO Control Center - System Status\n\
                      ==================================================\n\
                      [*] Hardware Chassis: JiguangX Series GM6IQ0C\n\
                      [*] Intel RAPL (CPU): PL1 = 75W | PL2 = 90W | Temp: 75°C\n\
                          Energy Perf Preference (EPP): balance_performance\n\
                      [*] NVIDIA dGPU: NVIDIA GeForce RTX 4060 Laptop GPU\n\
                          TGP Limit: 0W (Base TGP; 25W Dynamic Boost inactive, run 'systemctl start nvidia-powerd')\n\
                          Temperature: 51°C\n\
                      [-] ACPI Platform Profile: Not available in kernel (Active software profile: 'balanced', managed via native Intel RAPL & EPP; Note: EC fan curve not synchronized, consider fan-boost or tuxedo-drivers-dkms under heavy load)\n\
                      [*] Battery: 100% (Full) | Threshold Limit: 80%\n\
                      [*] Keyboard Backlight: 50%\n\
                      [*] Cooling (Fans): Managed by EC firmware (Boost: OFF)\n\
                      ==================================================";

        let info = parse_status_text(sample);
        assert_eq!(info.chassis, "JiguangX Series GM6IQ0C");
        assert_eq!(info.cpu_pl1_w, Some(75.0));
        assert_eq!(info.cpu_pl2_w, Some(90.0));
        assert_eq!(info.cpu_temp_c, Some(75));
        assert_eq!(info.cpu_epp.as_deref(), Some("balance_performance"));
        assert_eq!(info.active_profile, "balanced");
        assert_eq!(info.gpu_power_w, Some(0.0));
        assert_eq!(info.gpu_temp_c, Some(51));
        assert!(!info.gpu_d3cold);
        assert_eq!(info.battery_percent, Some(100));
        assert_eq!(info.battery_status.as_deref(), Some("Full"));
        assert_eq!(info.battery_threshold, Some(80));
        assert_eq!(info.keyboard_brightness, Some(50));
        assert_eq!(info.fan_boost, Some(false));
    }

    #[test]
    fn test_merge_display_adapters_fills_empty_session0_list() {
        let mut info = SystemHardwareInfo {
            cpu: crate::backend::CpuHardwareInfo {
                name: "i7-14650HX".to_string(),
                base_mhz: Some(2200),
                physical_cores: 16,
                logical_processors: 24,
            },
            gpus: Vec::new(),
            gpu_core_clock_mhz: Some(570),
            gpu_mem_clock_mhz: Some(810),
            ram_total_bytes: 64 * 1024 * 1024 * 1024,
            ram_used_bytes: 32 * 1024 * 1024 * 1024,
            ram_load_percent: 50,
            disks: Vec::new(),
        };

        merge_display_adapters(
            &mut info,
            vec![
                "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                "Intel(R) UHD Graphics".to_string(),
            ],
        );
        assert_eq!(
            info.gpus,
            vec![
                "NVIDIA GeForce RTX 4060 Laptop GPU",
                "Intel(R) UHD Graphics"
            ]
        );

        // Existing non-empty Session 0 list must not be overwritten.
        merge_display_adapters(&mut info, vec!["Should Not Overwrite".to_string()]);
        assert_eq!(info.gpus.len(), 2);
    }

    #[test]
    fn test_telemetry_poll_interval_throttles_when_hidden() {
        assert_eq!(telemetry_poll_interval(true), Duration::from_secs(2));
        assert_eq!(telemetry_poll_interval(false), Duration::from_secs(10));
    }
}
