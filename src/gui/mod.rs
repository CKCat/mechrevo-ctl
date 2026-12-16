//! Modern native GUI for MECHREVO Control Center.
//! Adhering to the `rust-egui-design` desktop design system.

pub mod app;
pub mod autostart;
pub mod components;
pub mod fonts;
pub mod icons;
pub mod single_instance;
pub mod theme;
pub mod tray;
pub mod tray_host;
pub mod worker;

pub use app::MechrevoGuiApp;

use std::sync::Arc;
use eframe::egui::{self, Vec2};

pub const MAIN_WINDOW_TITLE: &str = "机械革命控制中心 - MECHREVO Control Center";

/// Launch mode for `mechrevo-gui`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    HostAndOpenPanel,
    HostMinimized,
    PanelChild,
}

/// Parses CLI arguments to determine whether `mechrevo-gui` should run as the resident
/// Tray Host (optionally opening the panel) or as the on-demand `--panel` child UI.
pub fn parse_launch_mode<I, S>(args: I) -> LaunchMode
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut is_panel = false;
    let mut is_minimized = false;
    for arg in args {
        match arg.as_ref() {
            "--panel" => is_panel = true,
            "--minimized" | "--tray" => is_minimized = true,
            _ => {}
        }
    }
    if is_panel {
        LaunchMode::PanelChild
    } else if is_minimized {
        LaunchMode::HostMinimized
    } else {
        LaunchMode::HostAndOpenPanel
    }
}

/// Runs the native MECHREVO Control Center GUI desktop application.
pub fn run() -> eframe::Result<()> {
    let mode = parse_launch_mode(std::env::args());

    #[cfg(windows)]
    {
        match mode {
            LaunchMode::HostMinimized | LaunchMode::HostAndOpenPanel => {
                let open_panel = mode == LaunchMode::HostAndOpenPanel;
                match single_instance::SingleInstanceGuard::acquire_default() {
                    Ok(single_instance::AcquireOutcome::Acquired(guard)) => {
                        if let Err(e) = tray_host::run_tray_host(guard, open_panel) {
                            tracing::error!("Windows tray host exited with error: {e}");
                        }
                        Ok(())
                    }
                    Ok(single_instance::AcquireOutcome::AlreadyRunning) => {
                        tracing::info!("MECHREVO Control Center host is already running; exiting duplicate instance.");
                        if open_panel {
                            let _ = single_instance::notify_existing_instance_default(
                                MAIN_WINDOW_TITLE,
                            );
                        }
                        Ok(())
                    }
                    Err(e) => {
                        tracing::warn!("Failed to initialize host single-instance lock (continuing standalone): {e}");
                        run_eframe_panel(mode == LaunchMode::HostMinimized, None, false)
                    }
                }
            }
            LaunchMode::PanelChild => {
                match single_instance::SingleInstanceGuard::acquire(
                    single_instance::DEFAULT_PANEL_LOCK_NAME,
                    single_instance::DEFAULT_PANEL_ACTIVATE_EVENT_NAME,
                ) {
                    Ok(single_instance::AcquireOutcome::Acquired(guard)) => {
                        run_eframe_panel(false, Some(guard), true)
                    }
                    Ok(single_instance::AcquireOutcome::AlreadyRunning) => {
                        let _ = single_instance::notify_existing_instance(
                            single_instance::DEFAULT_PANEL_ACTIVATE_EVENT_NAME,
                            Some(MAIN_WINDOW_TITLE),
                        );
                        Ok(())
                    }
                    Err(e) => {
                        tracing::warn!("Failed to initialize panel single-instance lock (continuing): {e}");
                        run_eframe_panel(false, None, true)
                    }
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        let start_minimized = matches!(mode, LaunchMode::HostMinimized);
        let single_instance = match single_instance::SingleInstanceGuard::acquire_default() {
            Ok(single_instance::AcquireOutcome::Acquired(guard)) => Some(guard),
            Ok(single_instance::AcquireOutcome::AlreadyRunning) => {
                tracing::info!("MECHREVO Control Center is already running; exiting duplicate instance.");
                if single_instance::should_activate_existing_instance(start_minimized) {
                    let _ = single_instance::notify_existing_instance_default(MAIN_WINDOW_TITLE);
                }
                return Ok(());
            }
            Err(e) => {
                tracing::warn!("Failed to initialize single-instance lock (continuing): {e}");
                None
            }
        };

        run_eframe_panel(start_minimized, single_instance, false)
    }
}

fn run_eframe_panel(
    start_minimized: bool,
    single_instance: Option<single_instance::SingleInstanceGuard>,
    hosted_by_tray: bool,
) -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(Vec2::new(980.0, 680.0))
        .with_min_inner_size(Vec2::new(800.0, 600.0))
        .with_title(MAIN_WINDOW_TITLE)
        .with_visible(!start_minimized);

    if let Some((rgba, width, height)) = icons::load_app_logo_rgba() {
        viewport = viewport.with_icon(Arc::new(egui::IconData {
            rgba,
            width,
            height,
        }));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        depth_buffer: 0,
        stencil_buffer: 0,
        multisampling: 0,
        follow_system_theme: true,
        ..Default::default()
    };

    eframe::run_native(
        "mechrevo-gui",
        native_options,
        Box::new(move |cc| {
            Box::new(MechrevoGuiApp::new(
                cc,
                start_minimized,
                single_instance,
                hosted_by_tray,
            ))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_launch_mode_variants() {
        assert_eq!(
            parse_launch_mode(["mechrevo-gui.exe"]),
            LaunchMode::HostAndOpenPanel
        );
        assert_eq!(
            parse_launch_mode(["mechrevo-gui.exe", "--minimized"]),
            LaunchMode::HostMinimized
        );
        assert_eq!(
            parse_launch_mode(["mechrevo-gui.exe", "--tray"]),
            LaunchMode::HostMinimized
        );
        assert_eq!(
            parse_launch_mode(["mechrevo-gui.exe", "--panel"]),
            LaunchMode::PanelChild
        );
        assert_eq!(
            parse_launch_mode(["mechrevo-gui.exe", "--minimized", "--panel"]),
            LaunchMode::PanelChild
        );
    }
}

