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
pub mod worker;

pub use app::MechrevoGuiApp;

use std::sync::Arc;
use eframe::egui::{self, Vec2};

pub const MAIN_WINDOW_TITLE: &str = "机械革命控制中心 - MECHREVO Control Center";

/// Runs the native MECHREVO Control Center GUI desktop application.
pub fn run() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "--tray");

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
        ..Default::default()
    };

    eframe::run_native(
        "mechrevo-gui",
        native_options,
        Box::new(move |cc| Box::new(MechrevoGuiApp::new(cc, start_minimized, single_instance))),
    )
}

