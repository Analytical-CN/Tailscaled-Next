use serde_json::{json, Value};
use std::fs;

use crate::paths;

pub const DEFAULT_AUTH_PACKAGE: &str = "com.analyticalcn.tailscalednext";
/// adbd maintenance defaults: off by default (TCP adbd listens on all
/// interfaces); port matches the project device's adb-over-TCP port.
pub const DEFAULT_ADBD_PORT: u16 = 5354;
pub const ADBD_MIN_PORT: u16 = 1024;
pub const ADBD_MAX_PORT: u16 = 65535;

pub fn parse_adb_silent(raw: &str) -> Result<String, String> {
    match raw.trim() {
        "off" | "privileged" | "all" => Ok(raw.trim().to_string()),
        _ => Err("静默调试模式无效：仅支持 off / privileged / all".into()),
    }
}

pub fn parse_adbd_port(raw: &str) -> Result<u16, String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 5
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return Err("ADB 端口无效：需为 1024–65535 的数字".into());
    }
    match s.parse::<u32>() {
        Ok(p) if (ADBD_MIN_PORT as u32..=ADBD_MAX_PORT as u32).contains(&p) => Ok(p as u16),
        _ => Err("ADB 端口无效：需为 1024–65535 的数字".into()),
    }
}
pub const ALLOWED_PROVIDERS: [&str; 3] = ["microsoft", "google", "github"];

pub fn parse_providers(value: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = value.and_then(Value::as_array) {
        for item in arr {
            if let Some(p) = item.as_str() {
                let p = p.trim().to_ascii_lowercase();
                if ALLOWED_PROVIDERS.contains(&p.as_str()) && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    if out.is_empty() {
        out = ALLOWED_PROVIDERS.iter().map(|s| s.to_string()).collect();
    }
    out
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: String,
    pub tun_name: String,
    pub lan_mode: String,
    pub port: u16,
    pub web_listen: String,
    pub socks_listen: String,
    pub control_proxy: String,
    pub device_hostname: String,
    pub auto_auth: bool,
    pub auth_package: String,
    pub auth_providers: Vec<String>,
    pub adbd_keep: bool,
    pub adbd_port: u16,
    pub adb_silent: String,
    pub usb_default: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: "native".into(),
            tun_name: "tailscale0".into(),
            lan_mode: "auto".into(),
            port: 41641,
            web_listen: "127.0.0.1:8088".into(),
            socks_listen: "127.0.0.1:1055".into(),
            control_proxy: String::new(),
            device_hostname: String::new(),
            auto_auth: true,
            auth_package: DEFAULT_AUTH_PACKAGE.into(),
            auth_providers: ALLOWED_PROVIDERS.iter().map(|s| s.to_string()).collect(),
            adbd_keep: false,
            adbd_port: DEFAULT_ADBD_PORT,
            adb_silent: "off".into(),
            usb_default: String::new(),
        }
    }
}

impl Config {
    pub fn web_port(&self) -> u16 {
        self.web_listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(8088)
    }

    pub fn web_url(&self) -> String {
        format!("http://{}/", self.web_listen)
    }
}

fn valid_number(s: &str, min: u32, max: u32) -> bool {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || (s.len() > 1 && s.starts_with('0')) {
        return false;
    }
    matches!(s.parse::<u32>(), Ok(v) if v >= min && v <= max)
}

fn valid_loopback(s: &str) -> bool {
    match s.strip_prefix("127.0.0.1:") {
        Some(port) => valid_number(port, 1, 65535),
        None => false,
    }
}

pub fn parse(text: &str, lan_override: Option<&str>, auto_auth: bool, auth_package: &str) -> Result<Config, String> {
    let mut cfg = Config {
        auto_auth,
        auth_package: if auth_package.is_empty() { DEFAULT_AUTH_PACKAGE.into() } else { auth_package.to_string() },
        ..Config::default()
    };
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err("Malformed configuration line".into());
        };
        match key {
            "MODE" => match value {
                "native" | "userspace" => cfg.mode = value.into(),
                _ => return Err("Invalid MODE".into()),
            },
            "LAN_MODE" => match value {
                "auto" | "local" | "tailscale" => cfg.lan_mode = value.into(),
                _ => return Err("Invalid LAN_MODE".into()),
            },
            "TUN_NAME" => {
                if value.is_empty()
                    || value.len() > 15
                    || !value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
                {
                    return Err("Invalid TUN_NAME".into());
                }
                cfg.tun_name = value.into();
            }
            "TAILSCALE_PORT" => match value.parse::<u16>() {
                Ok(p) if p >= 1 => cfg.port = p,
                _ => return Err("Invalid TAILSCALE_PORT".into()),
            },
            "WEB_LISTEN" => {
                if !valid_loopback(value) {
                    return Err("Invalid loopback WEB_LISTEN".into());
                }
                cfg.web_listen = value.into();
            }
            "SOCKS_LISTEN" => {
                if !valid_loopback(value) {
                    return Err("Invalid loopback SOCKS_LISTEN".into());
                }
                cfg.socks_listen = value.into();
            }
            "CONTROL_PROXY" => {
                if !value.is_empty() {
                    let rest = value
                        .strip_prefix("http://127.0.0.1:")
                        .or_else(|| value.strip_prefix("socks5://127.0.0.1:"));
                    if rest.map(|p| valid_number(p, 1, 65535)) != Some(true) {
                        return Err("Invalid loopback CONTROL_PROXY".into());
                    }
                }
                cfg.control_proxy = value.into();
            }
            "DEVICE_HOSTNAME" => {
                if value.len() > 63
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b' '))
                {
                    return Err("Invalid DEVICE_HOSTNAME".into());
                }
                cfg.device_hostname = value.into();
            }
            "SUPERVISOR_INTERVAL" | "RESTART_BACKOFF_MAX" => {
                // Accepted for compatibility with kernelsu-tailscaled configs; the Rust
                // daemon uses event-driven supervision with its own bounded backoff.
                if !valid_number(value, 1, 300) {
                    return Err(format!("Invalid {key}"));
                }
            }
            _ => return Err("Unknown configuration key".into()),
        }
    }
    if let Some(over) = lan_override {
        match over {
            "auto" | "local" | "tailscale" => cfg.lan_mode = over.into(),
            _ => return Err("Invalid LAN_MODE override".into()),
        }
    }
    Ok(cfg)
}

pub fn load() -> Result<Config, String> {
    let override_path = paths::lan_override_file();
    if override_path.exists() {
        let meta = fs::symlink_metadata(&override_path).map_err(|_| "Invalid LAN_MODE override".to_string())?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("Invalid LAN_MODE override".into());
        }
    }
    let lan_override = fs::read_to_string(&override_path).ok().map(|s| s.trim().to_string());
    let settings: Value = fs::read_to_string(paths::settings_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}));
    let auto_auth = settings.get("autoAuth").and_then(Value::as_bool).unwrap_or(true);
    let auth_pkg = settings
        .get("authPackage")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_AUTH_PACKAGE);

    let mut path = paths::cfg_dir().join("module.conf");
    if !path.exists() {
        path = paths::mod_dir().join("tailscale/config/module.conf");
    } else if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err("Configuration path is a symlink".into());
        }
    }
    let text = fs::read_to_string(&path).map_err(|_| "Configuration file is missing".to_string())?;
    let mut cfg = parse(&text, lan_override.as_deref(), auto_auth, auth_pkg)?;
    cfg.auth_providers = parse_providers(settings.get("authProviders"));
    apply_adbd_settings(&mut cfg, &settings);
    Ok(cfg)
}

fn apply_adbd_settings(cfg: &mut Config, settings: &Value) {
    cfg.adbd_keep = settings.get("adbdKeep").and_then(Value::as_bool).unwrap_or(false);
    cfg.adbd_port = settings
        .get("adbdPort")
        .and_then(Value::as_u64)
        .filter(|p| (ADBD_MIN_PORT as u64..=ADBD_MAX_PORT as u64).contains(p))
        .map(|p| p as u16)
        .unwrap_or(DEFAULT_ADBD_PORT);
    cfg.adb_silent = settings
        .get("adbSilent")
        .and_then(Value::as_str)
        .and_then(|s| parse_adb_silent(s).ok())
        .unwrap_or_else(|| "off".into());
    cfg.usb_default = settings
        .get("usbDefault")
        .and_then(Value::as_str)
        .and_then(|s| crate::usbpref::parse_mode(s).ok())
        .unwrap_or_default();
}

fn update_setting(key: &str, value: Value) -> Result<(), String> {
    let path = paths::settings_file();
    let mut settings: Value = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}));
    if !settings.is_object() {
        settings = json!({});
    }
    settings[key] = value;
    crate::util::write_private(&path, settings.to_string().as_bytes()).map_err(|e| format!("保存设置失败：{e}"))
}

pub fn save_adbd_keep(enabled: bool) -> Result<(), String> {
    update_setting("adbdKeep", json!(enabled))
}

pub fn save_usb_default(mode: &str) -> Result<(), String> {
    let mode = crate::usbpref::parse_mode(mode)?;
    update_setting("usbDefault", json!(mode))
}

pub fn save_adb_silent(mode: &str) -> Result<(), String> {
    let mode = parse_adb_silent(mode)?;
    update_setting("adbSilent", json!(mode))
}

pub fn save_adbd_port(port: u16) -> Result<(), String> {
    if !(ADBD_MIN_PORT..=ADBD_MAX_PORT).contains(&port) {
        return Err("ADB 端口无效：需为 1024–65535 的数字".into());
    }
    update_setting("adbdPort", json!(port))
}

pub fn save_auto_auth(enabled: bool) -> Result<(), String> {
    let path = paths::settings_file();
    let mut settings: Value = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}));
    settings["autoAuth"] = json!(enabled);
    crate::util::write_private(&path, settings.to_string().as_bytes()).map_err(|e| e.to_string())
}

pub fn write_lan_override(mode: &str) -> Result<(), String> {
    match mode {
        "auto" | "local" | "tailscale" => {}
        _ => return Err("Invalid LAN mode".into()),
    }
    if let Ok(meta) = fs::symlink_metadata(paths::cfg_dir()) {
        if meta.file_type().is_symlink() {
            return Err("Configuration path is a symlink".into());
        }
    }
    crate::util::write_private(&paths::lan_override_file(), format!("{mode}\n").as_bytes())
        .map_err(|e| format!("Failed to save LAN mode: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_override() {
        let cfg = parse("MODE=native\nLAN_MODE=tailscale\n", None, true, "").unwrap();
        assert_eq!(cfg.lan_mode, "tailscale");
        let cfg = parse("MODE=native\n", Some("local"), false, "").unwrap();
        assert_eq!(cfg.lan_mode, "local");
        assert!(!cfg.auto_auth);
        assert_eq!(cfg.web_listen, "127.0.0.1:8088");
    }

    #[test]
    fn providers_default_and_filter() {
        let cfg = parse("MODE=native\n", None, true, "").unwrap();
        assert_eq!(cfg.auth_providers, vec!["microsoft", "google", "github"]);
        assert_eq!(parse_providers(None), vec!["microsoft", "google", "github"]);
        let v = serde_json::json!(["google", "apple", "github", "google", "bogus"]);
        assert_eq!(parse_providers(Some(&v)), vec!["google", "github"]);
        let empty = serde_json::json!([]);
        assert_eq!(parse_providers(Some(&empty)), vec!["microsoft", "google", "github"]);
    }

    #[test]
    fn adbd_defaults_and_settings() {
        let cfg = parse("MODE=native\n", None, false, "").unwrap();
        assert!(!cfg.adbd_keep);
        assert_eq!(cfg.adbd_port, DEFAULT_ADBD_PORT);
        assert_eq!(parse_adbd_port("5354"), Ok(5354));
        assert_eq!(parse_adbd_port(" 1024 "), Ok(1024));
        assert_eq!(parse_adbd_port("65535"), Ok(65535));
        assert!(parse_adbd_port("80").is_err());
        assert!(parse_adbd_port("65536").is_err());
        assert!(parse_adbd_port("05354").is_err());
        assert!(parse_adbd_port("5354;reboot").is_err());
        assert!(parse_adbd_port("").is_err());
        assert_eq!(parse_adb_silent("off"), Ok("off".into()));
        assert_eq!(parse_adb_silent(" privileged "), Ok("privileged".into()));
        assert_eq!(parse_adb_silent("all"), Ok("all".into()));
        assert!(parse_adb_silent("yes").is_err());
        let fresh = parse("MODE=native\n", None, false, "").unwrap();
        assert_eq!(fresh.adb_silent, "off");
        let mut cfg = Config::default();
        apply_adbd_settings(&mut cfg, &json!({"adbdKeep": true, "adbdPort": 12345, "adbSilent": "privileged"}));
        assert!(cfg.adbd_keep);
        assert_eq!(cfg.adbd_port, 12345);
        assert_eq!(cfg.adb_silent, "privileged");
        apply_adbd_settings(&mut cfg, &json!({"adbdKeep": false, "adbSilent": "bogus"}));
        assert_eq!(cfg.adb_silent, "off");
        let mut cfg = Config::default();
        apply_adbd_settings(&mut cfg, &json!({"adbdKeep": "yes", "adbdPort": 80}));
        assert!(!cfg.adbd_keep);
        assert_eq!(cfg.adbd_port, DEFAULT_ADBD_PORT);
        apply_adbd_settings(&mut cfg, &json!({"usbDefault": "mtp"}));
        assert_eq!(cfg.usb_default, "mtp");
        apply_adbd_settings(&mut cfg, &json!({"usbDefault": "bogus"}));
        assert_eq!(cfg.usb_default, "");
    }

    #[test]
    fn rejects_bad_values() {
        assert!(parse("MODE=bogus\n", None, true, "").is_err());
        assert!(parse("WEB_LISTEN=0.0.0.0:8088\n", None, true, "").is_err());
        assert!(parse("TAILSCALE_PORT=0\n", None, true, "").is_err());
        assert!(parse("LAN_MODE=weird\n", None, true, "").is_err());
        assert!(parse("UNKNOWN=1\n", None, true, "").is_err());
        assert!(parse("noequals\n", None, true, "").is_err());
        assert!(parse("LAN_MODE=auto\n", Some("bad"), true, "").is_err());
    }
}
