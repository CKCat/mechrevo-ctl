//! Power profile definitions and hardware presets.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{MechrevoError, Result};

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Atomically writes bytes to `path` via a unique sibling temporary file and rename.
pub fn atomic_write_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let pid = std::process::id();
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_else(|| "file".into());
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp-{pid}-{seq}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(content)?;
        let _ = file.sync_all();
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// Represents a hardware performance and thermal release profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerProfile {
    pub name: String,
    pub display_name: String,
    pub cpu_pl1_w: f64,
    pub cpu_pl2_w: f64,
    pub gpu_tgp_w: f64,
    pub platform_profile: String,
    pub fan_policy: String,
}

/// Default hardware profiles grounded in reverse-engineered Uniwill/Tongfang GM6 SMAPCTable
/// and Intel Turbo Boost 2.0 (Tau) dual-step power release physics:
///
/// - Office (Mode 2): Official OEM sets PL1 45W / PL2 45W, Fan M2T1 (max 50% duty), TccOffset 20 (85°C).
///   Here configured as PL1 45W / PL2 65W to provide burst responsiveness while keeping long-term thermals silent.
/// - Balanced (Mode 1): Official OEM sets PL1 75W / PL2 75W, Fan M1T1 (max 90% duty), TccOffset 5 (100°C), GPU 115W.
///   Here configured as PL1 75W / PL2 90W for optimal daily productivity.
/// - Turbo (Mode 3): Official OEM single-load PL1 130W / PL2 130W, combined load CPU 105W + GPU 140W (115W base + 25W Dynamic Boost),
///   Fan M3T1 (max 95% duty), TccOffset 5.
///   Here configured as CPU PL1 105W / PL2 135W, GPU 140W, providing balanced thermal headroom during dual-load stress.
pub fn get_default_profiles() -> Vec<PowerProfile> {
    vec![
        PowerProfile {
            name: "office".to_string(),
            display_name: "办公节能模式".to_string(),
            cpu_pl1_w: 45.0,
            cpu_pl2_w: 65.0,
            gpu_tgp_w: 60.0,
            platform_profile: "low-power".to_string(),
            fan_policy: "quiet".to_string(),
        },
        PowerProfile {
            name: "balanced".to_string(),
            display_name: "日常平衡模式".to_string(),
            cpu_pl1_w: 75.0,
            cpu_pl2_w: 90.0,
            gpu_tgp_w: 115.0,
            platform_profile: "balanced".to_string(),
            fan_policy: "balanced".to_string(),
        },
        PowerProfile {
            name: "turbo".to_string(),
            display_name: "满血狂暴模式".to_string(),
            cpu_pl1_w: 105.0,
            cpu_pl2_w: 135.0,
            gpu_tgp_w: 140.0,
            platform_profile: "performance".to_string(),
            fan_policy: "turbo".to_string(),
        },
    ]
}

/// Retrieves a power profile by its identifier (office, balanced, turbo).
pub fn get_profile_by_name(name: &str) -> Result<PowerProfile> {
    let normalized = name.trim().to_lowercase();
    get_default_profiles()
        .into_iter()
        .find(|p| p.name == normalized)
        .ok_or_else(|| MechrevoError::UnsupportedProfile(name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_atomic_write_file_creates_and_overwrites_cleanly() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("nested").join("state.json");

        atomic_write_file(&target, br#"{"a":1}"#).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"a":1}"#);

        atomic_write_file(&target, br#"{"a":2,"b":3}"#).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"a":2,"b":3}"#);

        let leftover: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftover.is_empty(), "No temp files should remain: {leftover:?}");
    }
}

