//! Command-line interface for mechrevo-ctl.

use std::time::Duration;

use clap::{Parser, Subcommand};
#[cfg(windows)]
use mechrevo::backend::HardwareBackend;
use mechrevo::backend::{HardwareSwitch, HardwareSwitchesState, MuxMode, SystemHardwareInfo};
use mechrevo::daemon::{IpcRequest, IpcResponse};
use mechrevo::error::{MechrevoError, Result};
use mechrevo::hal::SysfsContext;
use mechrevo::ipc::{send_request, send_request_with_retry};

#[cfg(not(windows))]
use mechrevo::core::battery::BatteryDriver;
#[cfg(not(windows))]
use mechrevo::core::cpu::IntelRaplDriver;
#[cfg(not(windows))]
use mechrevo::core::gpu::NvidiaSmiDriver;
#[cfg(not(windows))]
use mechrevo::core::keyboard::KeyboardDriver;
#[cfg(not(windows))]
use mechrevo::core::platform::{AcpiPlatformDriver, FanDriver, ProfileManager};

#[derive(Parser, Debug)]
#[command(name = "mechrevo-ctl")]
#[command(about = "MECHREVO Laptop Hardware Control Utility for Linux (Rust Native)")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Show current hardware status and power limits
    Status,
    /// Switch performance release profile
    Profile {
        /// Target mode: office, balanced, turbo
        #[arg(value_parser = ["office", "balanced", "turbo"])]
        mode: String,
    },
    /// Manage battery charge conservation threshold
    Battery {
        /// Battery charge limit percentage (e.g. 60, 80, 100)
        threshold: u32,
    },
    /// Control keyboard backlight
    Keyboard {
        /// Brightness percentage (0 to 100)
        #[arg(long, short)]
        brightness: u32,
    },
    /// Control maximum cooling fan boost
    FanBoost {
        /// Target state: on, off, 1, 0
        #[arg(value_parser = ["on", "off", "1", "0"])]
        state: String,
    },
    /// Reload and re-apply current performance profile
    ReloadProfile,
    /// Launch the MECHREVO Control Center GUI
    Gui,
    /// Probe read-only hardware diagnostic probe (Windows Phase 0 verification)
    Probe {
        /// Also scan keyboard backlight candidate EC registers (0x0766..0x076E, 0x078C, 0x1800..0x180F)
        #[arg(long)]
        kbd_scan: bool,
    },
    /// Query or switch display MUX mode via UEFI NVRAM (Windows; requires reboot)
    Mux {
        /// Optional target mode: igpu, dgpu, hybrid
        #[arg(value_parser = ["igpu", "dgpu", "hybrid"])]
        mode: Option<String>,
    },
    /// Query or set primary display refresh rate in Hz (Windows Session 1)
    Refresh {
        /// Optional target refresh rate in Hz (e.g. 60, 165)
        #[arg(value_name = "HZ")]
        hz: Option<u32>,
    },
    /// Query or control fast hardware switches and Windows device toggles
    Switch {
        /// Switch name: win-lock, fn-lock, num-lock, usb-charger, ac-recovery, touchpad, camera, wifi, bluetooth
        name: Option<String>,
        /// Target state: on, off, 1, 0
        #[arg(value_parser = ["on", "off", "1", "0"])]
        state: Option<String>,
    },
    /// Show detailed hardware inventory (CPU, GPU clocks, RAM, SSD SMART)
    Sysinfo,
    /// Manage display color enhancement presets and WCS ICC monitor calibration (Windows Session 1)
    Color {
        /// Sub-action: status, preset, reset, icc
        action: Option<String>,
        /// Value (e.g. vivid/gaming/movie/reading, or ICC profile name/path/clear)
        value: Option<String>,
    },
}

fn send_ipc_command(req: &IpcRequest) -> Option<IpcResponse> {
    send_request(req, Duration::from_secs(2)).ok()
}

fn send_ipc_command_with_retry(req: &IpcRequest, max_retries: usize) -> Option<IpcResponse> {
    send_request_with_retry(req, Duration::from_secs(2), max_retries)
}


fn cmd_status(ctx: &SysfsContext) -> Result<()> {
    // 优先通过 root 守护进程 IPC 获取完整硬件状态 (规避 CVE-2020-8694 PLATYPUS 对非 root 读取 0600 powercap 的拦截)
    if let Some(resp) = send_ipc_command(&IpcRequest::Status) {
        if resp.success {
            if let Some(report) = resp.message {
                println!("{}", report);
                return Ok(());
            }
        }
    }

    // 本地回退：Windows 下直接通过只读后端读取，Linux 下直接扫描 sysfs 节点
    #[cfg(windows)]
    {
        let _ = ctx;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        println!("{}", backend.get_system_status_summary("balanced"));
        Ok(())
    }
    #[cfg(not(windows))]
    {
    println!("==================================================");
    println!("      MECHREVO Control Center - System Status");
    println!("==================================================");

    // 0. Hardware Chassis
    let platform_drv = AcpiPlatformDriver::new(ctx.clone());
    if let Some(chassis) = platform_drv.get_dmi_product_name() {
        println!("[*] Hardware Chassis: {}", chassis);
    }

    // 1. CPU
    let cpu_drv = IntelRaplDriver::new(ctx.clone());
    let fan_drv = FanDriver::new(ctx.clone());
    let hwmon = fan_drv.get_hwmon_snapshot();
    match cpu_drv.get_power_limits() {
        Ok(limits) => {
            let temp_str = hwmon
                .cpu_temp_c
                .map(|t| format!(" | Temp: {}°C", t))
                .unwrap_or_default();
            println!(
                "[*] Intel RAPL (CPU): PL1 = {:.0}W | PL2 = {:.0}W{}",
                limits.pl1_w, limits.pl2_w, temp_str
            );
        }
        Err(e) => {
            let temp_str = hwmon
                .cpu_temp_c
                .map(|t| format!(" (Temp: {}°C)", t))
                .unwrap_or_default();
            println!("[-] Intel RAPL (CPU): Unavailable ({}){}", e, temp_str);
        }
    }
    let epp_nodes = cpu_drv.find_epp_nodes();
    if let Some(first_epp) = epp_nodes.first() {
        if let Ok(curr_epp) = ctx.read_text(first_epp) {
            println!("    Energy Perf Preference (EPP): {}", curr_epp);
        }
    }

    // 2. GPU
    let gpu_drv = NvidiaSmiDriver::default().with_ctx(ctx.clone());
    if gpu_drv.is_available() {
        match gpu_drv.get_gpu_info() {
            Ok(info) if info.is_suspended => {
                println!("[*] NVIDIA dGPU: {}", info.name);
                println!("    Power State: Suspended (PCIe RTD3 D3cold - Zero Wakeup)");
            }
            Ok(info) => {
                println!("[*] NVIDIA dGPU: {}", info.name);
                println!(
                    "    TGP Limit: {:.0}W (Max: {:.0}W)",
                    info.current_power_limit_w, info.max_power_limit_w
                );
                println!("    Temperature: {}°C", info.temperature_c);
            }
            Err(e) => println!("[-] NVIDIA dGPU: Query error ({})", e),
        }
    } else {
        println!("[-] NVIDIA dGPU: Not available or driver not loaded");
    }

    // 3. ACPI Platform Profile
    let platform_drv = AcpiPlatformDriver::new(ctx.clone());
    match platform_drv.get_current_profile() {
        Ok(profile) => println!("[*] ACPI Platform Profile: {}", profile),
        Err(_) => println!(
            "[-] ACPI Platform Profile: Not available in kernel (managed via native Intel RAPL & EPP; install tuxedo-drivers for EC thermal curve link)"
        ),
    }

    // 4. Battery
    let bat_drv = BatteryDriver::new(ctx.clone());
    match bat_drv.get_battery_status() {
        Ok(status) => println!(
            "[*] Battery: {}% ({}) | Threshold Limit: {}%",
            status.capacity_percent, status.status, status.charge_threshold
        ),
        Err(e) => println!("[-] Battery: Unavailable ({})", e),
    }

    // 5. Keyboard
    let kbd_drv = KeyboardDriver::new(ctx.clone());
    match kbd_drv.get_brightness_percent() {
        Ok(brightness) => println!("[*] Keyboard Backlight: {}%", brightness),
        Err(e) => println!("[-] Keyboard Backlight: Unavailable ({})", e),
    }

    // 6. Cooling & Fans (hwmon + Fan Boost)
    let boost_str = match fan_drv.get_fan_boost() {
        Some(true) => "Boost: ON",
        Some(false) => "Boost: OFF",
        None => "Boost: N/A",
    };
    let fan_rpm_str = match (hwmon.fan1_rpm, hwmon.fan2_rpm) {
        (Some(f1), Some(f2)) => format!("Fan 1: {} RPM | Fan 2: {} RPM", f1, f2),
        (Some(f1), None) => format!("Fan 1: {} RPM", f1),
        (None, Some(f2)) => format!("Fan 2: {} RPM", f2),
        (None, None) => "Managed by EC firmware".to_string(),
    };
    println!("[*] Cooling (Fans): {} ({})", fan_rpm_str, boost_str);

    println!("==================================================");
    Ok(())
    }
}

#[cfg(windows)]
fn ensure_direct_ec_write_safe() -> Result<()> {
    if mechrevo::backend::windows::power::is_gcu_bridge_running() {
        return Err(MechrevoError::HardwareInterface(
            "官方服务 GCUBridge 正在运行且 mechrevo-ctld 未启动；为防止 EC 并发写竞争已拒绝直接写入。请先停止 GCUBridge 或启动 mechrevo-ctld。".to_string(),
        ));
    }
    Ok(())
}

fn cmd_profile(ctx: &SysfsContext, mode: &str) -> Result<()> {
    if let Some(resp) = send_ipc_command(&IpcRequest::Profile {
        mode: mode.to_string(),
    }) {
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let _ = ctx;
        ensure_direct_ec_write_safe()?;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        let res = backend.apply_profile(mode)?;
        let state_file = mechrevo::daemon::default_state_file_path();
        if let Some(parent) = state_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existing_state: mechrevo::daemon::DaemonState = if state_file.exists() {
            std::fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            mechrevo::daemon::DaemonState::default()
        };
        let updated_state = mechrevo::daemon::DaemonState {
            charge_threshold: existing_state.charge_threshold,
            manual_profile: Some(mode.to_string()),
        };
        if let Ok(json) = serde_json::to_string_pretty(&updated_state) {
            let _ = std::fs::write(&state_file, json);
        }
        println!("[+] {}", res.message);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        // Fallback to local root execution
        let cpu = IntelRaplDriver::new(ctx.clone());
        let gpu = NvidiaSmiDriver::default().with_ctx(ctx.clone());
        let platform = AcpiPlatformDriver::new(ctx.clone());
        let fan = FanDriver::new(ctx.clone());
        let mgr = ProfileManager::new(cpu, gpu, platform, fan);

        let res = mgr.apply_profile(mode)?;

        // 若无守护进程在运行 (本地 root 执行模式)，持久化 Profile 锁定状态至磁盘
        let state_file = ctx.resolve(mechrevo::daemon::DEFAULT_STATE_FILE_PATH);
        if let Some(parent) = state_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existing_state: mechrevo::daemon::DaemonState = if state_file.exists() {
            std::fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            mechrevo::daemon::DaemonState::default()
        };
        let updated_state = mechrevo::daemon::DaemonState {
            charge_threshold: existing_state.charge_threshold,
            manual_profile: Some(mode.to_string()),
        };
        if let Ok(json) = serde_json::to_string_pretty(&updated_state) {
            let _ = std::fs::write(&state_file, json);
        }

        println!(
            "[+] Successfully switched to [{}]: {}",
            res.applied_profile.name, res.applied_profile.display_name
        );
        println!(
            "    CPU PL1/PL2: {:.0}W / {:.0}W",
            res.applied_profile.cpu_pl1_w, res.applied_profile.cpu_pl2_w
        );
        println!("    GPU TGP: {:.0}W", res.applied_profile.gpu_tgp_w);
        Ok(())
    }
}

fn cmd_battery(ctx: &SysfsContext, threshold: u32) -> Result<()> {
    if let Some(resp) = send_ipc_command(&IpcRequest::Battery { threshold }) {
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let _ = ctx;
        ensure_direct_ec_write_safe()?;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        backend.set_charge_threshold(threshold)?;
        let state_file = mechrevo::daemon::default_state_file_path();
        if let Some(parent) = state_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existing_state: mechrevo::daemon::DaemonState = if state_file.exists() {
            std::fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            mechrevo::daemon::DaemonState::default()
        };
        let updated_state = mechrevo::daemon::DaemonState {
            charge_threshold: Some(threshold),
            manual_profile: existing_state.manual_profile,
        };
        if let Ok(json) = serde_json::to_string_pretty(&updated_state) {
            let _ = std::fs::write(&state_file, json);
        }
        println!("[+] Battery charge threshold set to {}%", threshold);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let bat_drv = BatteryDriver::new(ctx.clone());
        bat_drv.set_charge_threshold(threshold)?;

        // 若无守护进程在运行 (本地 root 执行模式)，持久化电池阈值至磁盘
        let state_file = ctx.resolve(mechrevo::daemon::DEFAULT_STATE_FILE_PATH);
        if let Some(parent) = state_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existing_state: mechrevo::daemon::DaemonState = if state_file.exists() {
            std::fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            mechrevo::daemon::DaemonState::default()
        };
        let updated_state = mechrevo::daemon::DaemonState {
            charge_threshold: Some(threshold),
            manual_profile: existing_state.manual_profile,
        };
        if let Ok(json) = serde_json::to_string_pretty(&updated_state) {
            let _ = std::fs::write(&state_file, json);
        }

        println!(
            "[+] Battery charge threshold set to {}% (Note: If battery continues charging past limit, toggle conservation mode once in BIOS/Windows to initialize EC register 0x087F)",
            threshold
        );
        Ok(())
    }
}

fn cmd_keyboard(ctx: &SysfsContext, brightness: u32) -> Result<()> {
    if let Some(resp) = send_ipc_command(&IpcRequest::Keyboard { brightness }) {
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let _ = ctx;
        ensure_direct_ec_write_safe()?;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        backend.set_keyboard_brightness(brightness)?;
        println!("[+] Keyboard brightness set to {}%", brightness);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let kbd_drv = KeyboardDriver::new(ctx.clone());
        kbd_drv.set_brightness_percent(brightness)?;
        println!("[+] Keyboard brightness set to {}%", brightness);
        Ok(())
    }
}

fn cmd_fan_boost(ctx: &SysfsContext, state: &str) -> Result<()> {
    let enable = state == "on" || state == "1";
    if let Some(resp) = send_ipc_command(&IpcRequest::FanBoost { enable }) {
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let _ = ctx;
        ensure_direct_ec_write_safe()?;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        backend.set_fan_boost(enable)?;
    }

    #[cfg(not(windows))]
    {
        let fan_drv = FanDriver::new(ctx.clone());
        fan_drv.set_fan_boost(enable)?;
    }
    let state_msg = if enable {
        "enabled (maximum cooling)"
    } else {
        "disabled (automatic thermal curve)"
    };
    println!("[+] Fan boost {}", state_msg);
    Ok(())
}

fn cmd_reload_profile(ctx: &SysfsContext) -> Result<()> {
    if let Some(resp) = send_ipc_command_with_retry(&IpcRequest::ReloadProfile, 4) {
        if resp.success {
            println!(
                "[+] {}",
                resp.message
                    .unwrap_or_else(|| "Profile reloaded successfully.".to_string())
            );
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let _ = ctx;
        ensure_direct_ec_write_safe()?;
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        let mut daemon = mechrevo::daemon::MechrevoDaemon::with_backend(
            Box::new(backend),
            mechrevo::ipc::DEFAULT_IPC_ENDPOINT,
            Some(mechrevo::daemon::default_state_file_path()),
        );
        let resp_str = daemon.handle_ipc_request(r#"{"action":"reload_profile"}"#);
        let resp: IpcResponse = serde_json::from_str(&resp_str)
            .map_err(|e| MechrevoError::Ipc(e.to_string()))?;
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            Ok(())
        } else {
            Err(MechrevoError::HardwareInterface(
                resp.error.unwrap_or_else(|| "Reload profile failed".to_string()),
            ))
        }
    }

    #[cfg(not(windows))]
    {
        eprintln!("[!] Warning: Daemon IPC unreachable during resume. Performing power-aware hardware state self-healing...");
        let daemon = mechrevo::daemon::MechrevoDaemon::new(ctx.clone(), None);
        let fallback_mode = if daemon.is_ac_online() {
            "balanced"
        } else {
            "office"
        };
        let target_mode = daemon.manual_profile_override.as_deref().unwrap_or(fallback_mode);

        let cpu = IntelRaplDriver::new(ctx.clone());
        let gpu = NvidiaSmiDriver::default().with_ctx(ctx.clone());
        let platform = AcpiPlatformDriver::new(ctx.clone());
        let fan = FanDriver::new(ctx.clone());
        let mgr = ProfileManager::new(cpu, gpu, platform, fan);
        let res = mgr.apply_profile(target_mode)?;
        println!(
            "[+] Hardware state self-healed: Applied [{}] profile ({})",
            res.applied_profile.name, res.applied_profile.display_name
        );
        Ok(())
    }
}


fn cmd_gui() -> Result<()> {
    let exe_name = if cfg!(windows) {
        "mechrevo-gui.exe"
    } else {
        "mechrevo-gui"
    };

    let mut candidate_paths = if cfg!(windows) {
        vec![
            format!("./target/release/{exe_name}"),
            format!("./target/debug/{exe_name}"),
        ]
    } else {
        vec![
            "/usr/local/bin/mechrevo-gui".to_string(),
            "/usr/bin/mechrevo-gui".to_string(),
            "./target/release/mechrevo-gui".to_string(),
            "./target/debug/mechrevo-gui".to_string(),
        ]
    };

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(parent) = current_exe.parent() {
            let sibling = parent.join(exe_name);
            if sibling.exists() {
                candidate_paths.insert(0, sibling.to_string_lossy().to_string());
            }
        }
    }

    let gui_cmd = candidate_paths
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .cloned();

    let mut command = if let Some(path) = gui_cmd {
        std::process::Command::new(path)
    } else {
        std::process::Command::new(exe_name)
    };

    println!("[*] Launching MECHREVO Control Center GUI...");
    match command.spawn() {
        Ok(mut child) => {
            let status = child.wait().map_err(MechrevoError::Io)?;
            if !status.success() {
                if let Some(code) = status.code() {
                    std::process::exit(code);
                }
            }
            Ok(())
        }
        Err(e) => {
            eprintln!("[!] Failed to launch mechrevo-gui: {}", e);
            eprintln!("[!] Hint: Make sure mechrevo-gui is installed or run 'sudo ./install.sh'.");
            std::process::exit(1);
        }
    }
}

fn cmd_mux(mode: Option<&str>) -> Result<()> {
    match mode {
        None => {
            if let Some(resp) = send_ipc_command(&IpcRequest::GetMux) {
                if resp.success {
                    if let Some(ref json) = resp.message {
                        let current: MuxMode = serde_json::from_str(json)
                            .map_err(|e| MechrevoError::Ipc(e.to_string()))?;
                        println!("[*] Current Display MUX Mode: {}", current);
                        return Ok(());
                    }
                } else {
                    eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
                    std::process::exit(1);
                }
            }

            #[cfg(windows)]
            {
                let backend = mechrevo::backend::windows::WindowsBackend::open()?;
                let current = backend.get_mux_mode()?;
                println!("[*] Current Display MUX Mode: {}", current);
                Ok(())
            }
            #[cfg(not(windows))]
            {
                Err(MechrevoError::HardwareInterface(
                    "Display MUX control is only supported on Windows UEFI systems".to_string(),
                ))
            }
        }
        Some(target_str) => {
            let target: MuxMode = target_str.parse()?;
            if let Some(resp) = send_ipc_command(&IpcRequest::SetMux { mode: target }) {
                if resp.success {
                    println!("[+] {}", resp.message.unwrap_or_default());
                    return Ok(());
                } else {
                    eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
                    std::process::exit(1);
                }
            }

            #[cfg(windows)]
            {
                ensure_direct_ec_write_safe()?;
                let backend = mechrevo::backend::windows::WindowsBackend::open()?;
                backend.set_mux_mode(target)?;
                println!(
                    "[+] Display MUX mode set to {} (已写入 UEFI 变量，请重启电脑生效)",
                    target
                );
                Ok(())
            }
            #[cfg(not(windows))]
            {
                let _ = target;
                Err(MechrevoError::HardwareInterface(
                    "Display MUX control is only supported on Windows UEFI systems".to_string(),
                ))
            }
        }
    }
}

fn cmd_refresh(hz: Option<u32>) -> Result<()> {
    #[cfg(windows)]
    {
        use mechrevo::backend::windows::display::{
            query_primary_display_refresh, set_primary_display_refresh,
        };
        match hz {
            None => {
                let info = query_primary_display_refresh()?;
                let rates: Vec<String> = info.supported_hz.iter().map(|r| format!("{r} Hz")).collect();
                println!(
                    "[*] Primary Display: {}x{} @ {} Hz",
                    info.width, info.height, info.current_hz
                );
                println!("    Supported Rates: {}", rates.join(", "));
                Ok(())
            }
            Some(target_hz) => {
                set_primary_display_refresh(target_hz)?;
                println!("[+] Primary display refresh rate set to {} Hz", target_hz);
                Ok(())
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = hz;
        Err(MechrevoError::HardwareInterface(
            "Refresh rate CLI switching is only supported on Windows".to_string(),
        ))
    }
}

fn format_switch_state(val: Option<bool>) -> &'static str {
    match val {
        Some(true) => "ON",
        Some(false) => "OFF",
        None => "N/A",
    }
}

fn read_all_switches() -> Result<HardwareSwitchesState> {
    let state = if let Some(resp) = send_ipc_command(&IpcRequest::GetSwitches) {
        if resp.success {
            if let Some(ref json) = resp.message {
                serde_json::from_str::<HardwareSwitchesState>(json)
                    .map_err(|e| MechrevoError::Ipc(e.to_string()))?
            } else {
                HardwareSwitchesState::default()
            }
        } else {
            return Err(MechrevoError::HardwareInterface(
                resp.error.unwrap_or_else(|| "Failed to query switches".to_string()),
            ));
        }
    } else {
        #[cfg(windows)]
        {
            mechrevo::backend::windows::WindowsBackend::open()?.get_switches()
        }
        #[cfg(not(windows))]
        {
            return Err(MechrevoError::HardwareInterface(
                "Hardware switch controls are only supported on Windows".to_string(),
            ));
        }
    };

    #[cfg(windows)]
    let state = {
        let mut s = state;
        if s.num_lock.is_none() {
            s.num_lock = mechrevo::backend::windows::devices::get_num_lock_state();
        }
        s
    };
    Ok(state)
}

fn print_switches_table(state: &HardwareSwitchesState) {
    let rows = [
        (HardwareSwitch::WinLock, state.win_lock),
        (HardwareSwitch::FnLock, state.fn_lock),
        (HardwareSwitch::NumLock, state.num_lock),
        (HardwareSwitch::UsbCharger, state.usb_charger),
        (HardwareSwitch::AcRecovery, state.ac_recovery),
        (HardwareSwitch::Touchpad, state.touchpad),
        (HardwareSwitch::Camera, state.camera),
        (HardwareSwitch::Wifi, state.wifi),
        (HardwareSwitch::Bluetooth, state.bluetooth),
    ];
    println!("==================================================");
    println!("   MECHREVO Hardware Switches & Device Toggles");
    println!("==================================================");
    for (sw, val) in rows {
        println!(
            "  {:<13} {:<5} ({})",
            sw.as_slug(),
            format!("[{}]", format_switch_state(val)),
            sw.display_zh()
        );
    }
    println!("==================================================");
}

fn cmd_switch(name: Option<&str>, state: Option<&str>) -> Result<()> {
    let Some(name_str) = name else {
        let all = read_all_switches()?;
        print_switches_table(&all);
        return Ok(());
    };

    let sw: HardwareSwitch = name_str.parse()?;
    let Some(state_str) = state else {
        let all = read_all_switches()?;
        let val = match sw {
            HardwareSwitch::WinLock => all.win_lock,
            HardwareSwitch::FnLock => all.fn_lock,
            HardwareSwitch::NumLock => all.num_lock,
            HardwareSwitch::UsbCharger => all.usb_charger,
            HardwareSwitch::AcRecovery => all.ac_recovery,
            HardwareSwitch::Touchpad => all.touchpad,
            HardwareSwitch::Camera => all.camera,
            HardwareSwitch::Wifi => all.wifi,
            HardwareSwitch::Bluetooth => all.bluetooth,
        };
        println!("[*] {} ({}): {}", sw.as_slug(), sw.display_zh(), format_switch_state(val));
        return Ok(());
    };

    let enable = state_str == "on" || state_str == "1";

    if sw.is_session_local() {
        #[cfg(windows)]
        {
            mechrevo::backend::windows::devices::set_num_lock_state(enable)?;
            println!("[+] {} set to {}", sw.as_slug(), if enable { "on" } else { "off" });
            return Ok(());
        }
        #[cfg(not(windows))]
        {
            let _ = enable;
            return Err(MechrevoError::HardwareInterface(
                "NumLock control is only supported on Windows".to_string(),
            ));
        }
    }

    if let Some(resp) = send_ipc_command(&IpcRequest::SetSwitch {
        switch: sw,
        enable,
    }) {
        if resp.success {
            println!("[+] {}", resp.message.unwrap_or_default());
            return Ok(());
        } else {
            eprintln!("[!] Error: {}", resp.error.unwrap_or_default());
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        if !matches!(sw, HardwareSwitch::Wifi | HardwareSwitch::Bluetooth) {
            ensure_direct_ec_write_safe()?;
        }
        let backend = mechrevo::backend::windows::WindowsBackend::open()?;
        backend.set_switch(sw, enable)?;
        println!("[+] {} set to {}", sw.as_slug(), if enable { "on" } else { "off" });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (sw, enable);
        Err(MechrevoError::HardwareInterface(
            "Hardware switch controls are only supported on Windows".to_string(),
        ))
    }
}

fn format_gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

fn cmd_sysinfo() -> Result<()> {
    let info: SystemHardwareInfo = if let Some(resp) = send_ipc_command(&IpcRequest::GetDetailedSysInfo) {
        if resp.success {
            if let Some(ref json) = resp.message {
                serde_json::from_str(json).map_err(|e| MechrevoError::Ipc(e.to_string()))?
            } else {
                return Err(MechrevoError::Ipc("Empty sysinfo IPC response".to_string()));
            }
        } else {
            return Err(MechrevoError::HardwareInterface(
                resp.error.unwrap_or_else(|| "Failed to query sysinfo".to_string()),
            ));
        }
    } else {
        #[cfg(windows)]
        {
            mechrevo::backend::windows::sysinfo::collect_system_hardware_info()?
        }
        #[cfg(not(windows))]
        {
            return Err(MechrevoError::HardwareInterface(
                "Detailed Windows sysinfo inventory is only supported on Windows".to_string(),
            ));
        }
    };

    println!("==================================================");
    println!("   MECHREVO Hardware Inventory (On-Demand)");
    println!("==================================================");
    let mhz_str = info
        .cpu
        .base_mhz
        .map(|m| format!(", {m} MHz"))
        .unwrap_or_default();
    println!("[*] CPU: {}{}", info.cpu.name, mhz_str);
    println!(
        "    Topology: {} Core(s), {} Logical Processor(s)",
        info.cpu.physical_cores, info.cpu.logical_processors
    );

    println!("[*] GPUs:");
    if info.gpus.is_empty() {
        println!("    (None detected)");
    } else {
        for gpu in &info.gpus {
            println!("    - {}", gpu);
        }
    }
    if let (Some(core), Some(mem)) = (info.gpu_core_clock_mhz, info.gpu_mem_clock_mhz) {
        println!("    NVIDIA Clocks: Core {} MHz | Memory {} MHz", core, mem);
    }

    println!(
        "[*] Memory: {:.1} GB / {:.1} GB ({}%)",
        format_gb(info.ram_used_bytes),
        format_gb(info.ram_total_bytes),
        info.ram_load_percent
    );

    println!("[*] Storage Devices:");
    if info.disks.is_empty() {
        println!("    (None detected)");
    } else {
        for disk in &info.disks {
            println!("    - {} ({})", disk.model, disk.interface);
            match (disk.power_cycles, disk.power_on_hours) {
                (Some(cycles), Some(hours)) => {
                    let days = hours / 24;
                    let rem = hours % 24;
                    println!("      SMART: 通电 {} 次 | 使用时间 {} 日 {} 时", cycles, days, rem);
                }
                _ => {
                    println!("      SMART: 需要管理员权限或 mechrevo-ctld 服务读取健康日志");
                }
            }
        }
    }
    println!("==================================================");
    Ok(())
}

fn cmd_color(action: Option<&str>, value: Option<&str>) -> Result<()> {
    use mechrevo::backend::windows::color::{
        ColorPreset, DisplayColorSettings, apply_display_color, apply_icc_profile,
        clear_icc_profile, discover_icc_profiles, get_active_monitor_icc_profile,
    };

    let act = action.unwrap_or("status").trim().to_ascii_lowercase();
    match act.as_str() {
        "status" => {
            let s = DisplayColorSettings::load_default();
            let active_icc = get_active_monitor_icc_profile();
            let profiles = discover_icc_profiles();
            println!("==================================================");
            println!("   MECHREVO Display Color & ICC Calibration");
            println!("==================================================");
            println!(
                "[*] Color Enhancement: {} ({})",
                if s.enabled { "ON" } else { "OFF" },
                s.preset
            );
            println!(
                "    Brightness: {:+} | Temp: {}K | Saturation: {}% | Gamma: {:.2}",
                s.brightness, s.color_temp_k, s.saturation_percent, s.gamma
            );
            println!(
                "    RGB Gains: R={}%, G={}%, B={}%",
                s.red_percent, s.green_percent, s.blue_percent
            );
            println!(
                "[*] Active Monitor ICC: {}",
                active_icc.as_deref().unwrap_or("(System Default / None)")
            );
            println!("[*] Discovered ICC/ICM Profiles ({}):", profiles.len());
            for p in profiles {
                println!("    - {} ({} B) -> {}", p.name, p.size_bytes, p.path);
            }
            println!("==================================================");
            Ok(())
        }
        "preset" => {
            let preset_name = value.ok_or_else(|| {
                MechrevoError::InvalidParameter(
                    "Expected preset name: standard, vivid, gaming, movie, or reading".to_string(),
                )
            })?;
            let preset: ColorPreset = preset_name.parse()?;
            let mut s = DisplayColorSettings::load_default();
            s.apply_preset(preset);
            apply_display_color(&s)?;
            s.save_default()?;
            println!("[+] Applied color preset: {}", preset);
            Ok(())
        }
        "reset" => {
            let mut s = DisplayColorSettings::default();
            s.apply_preset(ColorPreset::Standard);
            apply_display_color(&s)?;
            s.save_default()?;
            println!("[+] Display color enhancement reset to neutral");
            Ok(())
        }
        "icc" => {
            let target = value.unwrap_or("list").trim();
            if target.eq_ignore_ascii_case("list") {
                let active_icc = get_active_monitor_icc_profile();
                let profiles = discover_icc_profiles();
                println!(
                    "[*] Active Monitor ICC: {}",
                    active_icc.as_deref().unwrap_or("(System Default / None)")
                );
                for p in profiles {
                    println!("  - {} ({} B): {}", p.name, p.size_bytes, p.path);
                }
                return Ok(());
            }
            if target.eq_ignore_ascii_case("clear") {
                let active = get_active_monitor_icc_profile().ok_or_else(|| {
                    MechrevoError::InvalidParameter(
                        "No active ICC profile currently associated with primary monitor".to_string(),
                    )
                })?;
                clear_icc_profile(&active)?;
                println!("[+] Disassociated monitor ICC profile: {}", active);
                return Ok(());
            }

            let resolved_path = if std::path::Path::new(target).exists() {
                std::path::PathBuf::from(target)
            } else {
                discover_icc_profiles()
                    .into_iter()
                    .find(|p| p.name.eq_ignore_ascii_case(target))
                    .map(|p| std::path::PathBuf::from(p.path))
                    .ok_or_else(|| {
                        MechrevoError::InvalidParameter(format!(
                            "ICC profile '{target}' not found (run 'mechrevo-ctl color icc list' to inspect)"
                        ))
                    })?
            };
            let applied = apply_icc_profile(&resolved_path)?;
            println!("[+] Applied monitor ICC calibration profile: {}", applied);
            Ok(())
        }
        other => Err(MechrevoError::InvalidParameter(format!(
            "Unknown color action '{other}': expected status, preset, reset, or icc"
        ))),
    }
}

fn main() {
    let cli = Cli::parse();
    let ctx = SysfsContext::new();

    let result = match cli.command {
        Commands::Status => cmd_status(&ctx),
        Commands::Profile { mode } => cmd_profile(&ctx, &mode),
        Commands::Battery { threshold } => cmd_battery(&ctx, threshold),
        Commands::Keyboard { brightness } => cmd_keyboard(&ctx, brightness),
        Commands::FanBoost { state } => cmd_fan_boost(&ctx, &state),
        Commands::ReloadProfile => cmd_reload_profile(&ctx),
        Commands::Gui => cmd_gui(),
        Commands::Probe { kbd_scan } => {
            println!("{}", mechrevo::probe::run_probe(kbd_scan));
            Ok(())
        }
        Commands::Mux { mode } => cmd_mux(mode.as_deref()),
        Commands::Refresh { hz } => cmd_refresh(hz),
        Commands::Switch { name, state } => cmd_switch(name.as_deref(), state.as_deref()),
        Commands::Sysinfo => cmd_sysinfo(),
        Commands::Color { action, value } => cmd_color(action.as_deref(), value.as_deref()),
    };

    if let Err(e) = result {
        match e {
            MechrevoError::PermissionDenied => {
                eprintln!("[!] Error: Permission denied.");
                if cfg!(windows) {
                    eprintln!("[!] Hint: Run as Administrator or start mechrevo-ctld service.");
                } else {
                    eprintln!("[!] Hint: Please run this command with 'sudo'.");
                }
                std::process::exit(13);
            }
            MechrevoError::InvalidParameter(msg) => {
                eprintln!("[!] Invalid parameter: {}", msg);
                std::process::exit(2);
            }
            err => {
                eprintln!("[!] Error: {}", err);
                std::process::exit(1);
            }
        }
    }
}
