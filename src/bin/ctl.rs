//! Command-line interface for mechrevo-ctl.

use std::time::Duration;

use clap::{Parser, Subcommand};
#[cfg(windows)]
use mechrevo::backend::HardwareBackend;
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
    /// Read-only hardware diagnostic probe (Windows Phase 0 verification)
    Probe {
        /// Also scan keyboard backlight candidate EC registers (0x0766..0x076E, 0x078C, 0x1800..0x180F)
        #[arg(long)]
        kbd_scan: bool,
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
