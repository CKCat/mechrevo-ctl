//! MECHREVO Linux Control Center library.

pub mod backend;
pub mod config;
pub mod core;
pub mod daemon;
pub mod error;
pub mod gui;
pub mod hal;
pub mod ipc;
pub mod probe;

pub use config::{get_default_profiles, get_profile_by_name, PowerProfile};
pub use error::{MechrevoError, Result};
pub use hal::SysfsContext;

