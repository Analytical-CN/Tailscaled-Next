#![allow(dead_code)]

use std::path::PathBuf;

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

pub fn mod_dir() -> PathBuf {
    PathBuf::from(env_or("NEXT_MODDIR", "/data/adb/modules/tailscaled-next"))
}

pub fn data_dir() -> PathBuf {
    PathBuf::from(env_or("NEXT_DATA_DIR", "/data/adb/tailscaled-next"))
}

pub fn cfg_dir() -> PathBuf {
    data_dir().join("config")
}

pub fn run_dir() -> PathBuf {
    data_dir().join("run")
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn engines_dir() -> PathBuf {
    data_dir().join("engines")
}

pub fn state_file() -> PathBuf {
    data_dir().join("tailscaled.state")
}

pub fn socket_file() -> PathBuf {
    run_dir().join("tailscaled.sock")
}

pub fn control_sock() -> PathBuf {
    run_dir().join("nextd.sock")
}

pub fn nextd_pid_file() -> PathBuf {
    run_dir().join("nextd.pid")
}

pub fn lock_file() -> PathBuf {
    run_dir().join("nextd.lock")
}

pub fn wanted_file() -> PathBuf {
    run_dir().join("wanted")
}

pub fn runtime_file() -> PathBuf {
    run_dir().join("runtime.json")
}

pub fn adb_proxy_stats_file() -> PathBuf {
    run_dir().join("adb-proxy.json")
}

/// ADB public-key authorization records (once/long grants, redacted fingerprints).
pub fn adb_grants_file() -> PathBuf {
    run_dir().join("adb-grants.json")
}

/// Cross-process flock shared by daemon and the `_adb-proxy` child.
pub fn adb_grants_lock() -> PathBuf {
    run_dir().join("adb-grants.lock")
}

/// TTL cache shared by short-lived `nextd status` probes (WebUI polling).
pub fn probe_cache_file() -> PathBuf {
    run_dir().join("probe-cache.json")
}

pub fn auth_file() -> PathBuf {
    run_dir().join("auth.json")
}

pub fn auth_url_file() -> PathBuf {
    run_dir().join("auth-url")
}

pub fn lan_override_file() -> PathBuf {
    cfg_dir().join("lan-mode")
}

pub fn settings_file() -> PathBuf {
    cfg_dir().join("next-settings.json")
}

pub fn engine_current() -> PathBuf {
    data_dir().join("engine-current")
}

pub fn engine_ready() -> PathBuf {
    data_dir().join("engine-ready")
}

pub fn engine_offer() -> PathBuf {
    data_dir().join("engine-offer")
}

pub fn legacy_state_file() -> PathBuf {
    PathBuf::from("/data/adb/kernelsu-tailscaled/tailscaled.state")
}

pub fn module_version() -> String {
    let text = std::fs::read_to_string(mod_dir().join("module.prop")).unwrap_or_default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("version=") {
            return v.trim().to_string();
        }
    }
    "beta1004".to_string()
}

pub fn ensure_dirs() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for dir in [data_dir(), run_dir(), log_dir(), cfg_dir(), engines_dir()] {
        std::fs::create_dir_all(&dir)?;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}
