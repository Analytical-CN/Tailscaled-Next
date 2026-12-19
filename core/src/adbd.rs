//! Optional adbd maintenance for Tailscaled Next.
//!
//! Scope of this file: toggle the system USB-debugging switch, keep adbd
//! listening on a fixed TCP port (`service.adb.tcp.port`) and restart adbd when
//! it stops listening (boot, ROM stopping the service, etc). The optional
//! tailnet-only silent proxy lives in `adbproxy.rs`; USB/LAN connections keep
//! the stock adbd RSA prompt, and no UI automation or wireless pairing is used.

use std::fs;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use crate::{health, paths, util};

/// Internal port preference for the tailnet-only silent proxy. adbd listens
/// here on loopback/all interfaces; the module proxy publishes the configured
/// `adbdPort` and only auto-authorizes connections arriving via Tailscale.
pub const ADB_PROXY_BACKEND_PREFERRED: u16 = 5355;

pub fn listening(port: u16) -> bool {
    health::tcp_listening_any(port)
}

fn prop_needs_update(current: Option<&str>, port: u16) -> bool {
    match current {
        Some(v) => v.trim() != port.to_string(),
        None => true,
    }
}

/// Current `service.adb.tcp.port` value (empty string when unset, None when
/// getprop itself failed).
pub fn current_port_prop() -> Option<String> {
    util::capture_timeout(2, "getprop", &["service.adb.tcp.port"])
        .ok()
        .filter(|(code, _, _)| *code == 0)
        .map(|(_, out, _)| out.trim().to_string())
}

pub fn set_prop(key: &str, value: &str) -> Result<(), String> {
    let (code, _, err) = util::capture_timeout(3, "setprop", &[key, value]).map_err(|e| format!("setprop 失败：{e}"))?;
    if code != 0 {
        return Err(format!("setprop {key} 返回 {code}：{}", err.trim()));
    }
    Ok(())
}

fn wait_new_adbd_pid(old: Option<i32>, tries: u32) -> bool {
    for _ in 0..tries {
        sleep(Duration::from_millis(30));
        match (old, util::pid_of_comm("adbd")) {
            (Some(o), Some(n)) if n != o => return true,
            (None, Some(_)) => return true,
            _ => {}
        }
    }
    false
}

/// Restart adbd via init. `ctl.restart` is tried first; if init keeps a
/// previously stopped service down, fall back to `ctl.start`.
pub fn restart_adbd() -> Result<(), String> {
    let old = util::pid_of_comm("adbd");
    let (code, _, err) = util::capture_timeout(3, "setprop", &["ctl.restart", "adbd"])
        .map_err(|e| format!("重启 adbd 失败：{e}"))?;
    if code != 0 {
        return Err(format!("重启 adbd 失败（{code}）：{}", err.trim()));
    }
    if wait_new_adbd_pid(old, 70) {
        return Ok(());
    }
    let (code, _, err) = util::capture_timeout(3, "setprop", &["ctl.start", "adbd"])
        .map_err(|e| format!("启动 adbd 失败：{e}"))?;
    if code != 0 {
        return Err(format!("启动 adbd 失败（{code}）：{}", err.trim()));
    }
    if wait_new_adbd_pid(old, 70) {
        return Ok(());
    }
    Err("adbd 未在预期时间内恢复运行".into())
}

/// Ensure `service.adb.tcp.port` is the desired port, then restart adbd so the
/// listener picks it up. Does not wait for the TCP listener itself; callers
/// check `listening(port)` shortly afterwards.
pub fn apply(port: u16) -> Result<(), String> {
    let prop = current_port_prop();
    if prop_needs_update(prop.as_deref(), port) {
        set_prop("service.adb.tcp.port", &port.to_string())?;
    }
    restart_adbd()
}

/// Clear the TCP port property and restart adbd so the TCP listener goes away.
pub fn stop_tcp() -> Result<(), String> {
    if current_port_prop().map(|p| !p.is_empty()).unwrap_or(false) {
        set_prop("service.adb.tcp.port", "")?;
    }
    restart_adbd()
}


pub fn proxy_backend_port(advertised: u16) -> u16 {
    if advertised == ADB_PROXY_BACKEND_PREFERRED {
        ADB_PROXY_BACKEND_PREFERRED + 1
    } else {
        ADB_PROXY_BACKEND_PREFERRED
    }
}

/// Read the system "USB debugging" master switch (`Settings.Global.ADB_ENABLED`).
pub fn usb_enabled() -> Option<bool> {
    let (code, out, _) = util::capture_timeout(2, "settings", &["get", "global", "adb_enabled"]).ok()?;
    if code != 0 {
        return None;
    }
    match out.trim() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// Stop adbd and clear any TCP listener property. Used when the master switch
/// is turned off or when the module must not keep adbd alive.
pub fn stop_adbd_raw() -> Result<(), String> {
    let _ = set_prop("service.adb.tcp.port", "");
    let _ = set_prop("ctl.stop", "adbd");
    for _ in 0..50 {
        if util::pid_of_comm("adbd").is_none() {
            return Ok(());
        }
        sleep(Duration::from_millis(40));
    }
    Err("adbd 未在预期时间内停止".into())
}

/// Toggle the system USB debugging switch, matching Developer options.
pub fn set_usb_enabled(on: bool) -> Result<(), String> {
    let value = if on { "1" } else { "0" };
    let (code, _, err) = util::capture_timeout(3, "settings", &["put", "global", "adb_enabled", value])
        .map_err(|e| format!("设置 USB 调试失败：{e}"))?;
    if code != 0 {
        return Err(format!("设置 USB 调试失败（{code}）：{}", err.trim()));
    }
    if !on {
        // Kick off stopping immediately; the daemon's policy tick stops the
        // silent proxy first and then waits for adbd/clears the port. Do not
        // block here so the command returns promptly.
        let _ = set_prop("service.adb.tcp.port", "");
        let _ = set_prop("ctl.stop", "adbd");
        return Ok(());
    }
    for _ in 0..60 {
        if util::pid_of_comm("adbd").is_some() {
            return Ok(());
        }
        sleep(Duration::from_millis(50));
    }
    let _ = set_prop("ctl.start", "adbd");
    for _ in 0..20 {
        if util::pid_of_comm("adbd").is_some() {
            return Ok(());
        }
        sleep(Duration::from_millis(50));
    }
    // Policy tick will start/restart adbd if it still has not appeared.
    Ok(())
}

fn resetprop_bin() -> Option<String> {
    for path in ["/data/adb/ksu/bin/resetprop", "/data/adb/magisk/resetprop", "/data/adb/ap/bin/resetprop"] {
        if Path::new(path).exists() {
            return Some(path.to_string());
        }
    }
    None
}

pub fn set_secure_prop(value: &str) -> Result<(), String> {
    let (code, _, err) = if let Some(bin) = resetprop_bin() {
        util::capture_timeout(3, &bin, &["-n", "ro.adb.secure", value])
    } else {
        util::capture_timeout(3, "resetprop", &["-n", "ro.adb.secure", value])
    }
    .map_err(|e| format!("重置 ro.adb.secure 失败：{e}"))?;
    if code != 0 {
        return Err(format!("重置 ro.adb.secure 失败（{code}）：{}", err.trim()));
    }
    Ok(())
}

pub fn secure_prop() -> Option<String> {
    util::capture_timeout(2, "getprop", &["ro.adb.secure"])
        .ok()
        .filter(|(c, _, _)| *c == 0)
        .map(|(_, o, _)| o.trim().to_string())
}

pub fn load_secure_orig() -> String {
    fs::read_to_string(paths::cfg_dir().join("adb-secure-orig"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_else(|| "1".into())
}

pub fn save_secure_orig(value: &str) -> Result<(), String> {
    util::write_private(&paths::cfg_dir().join("adb-secure-orig"), format!("{value}\n").as_bytes())
        .map_err(|e| format!("保存 ro.adb.secure 原值失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_backend_port_never_equals_advertised() {
        assert_eq!(proxy_backend_port(5354), 5355);
        assert_eq!(proxy_backend_port(5355), 5356);
        assert_eq!(proxy_backend_port(12345), 5355);
    }

    #[test]
    fn prop_comparison_handles_empty_and_mismatch() {
        assert!(prop_needs_update(None, 5354));
        assert!(prop_needs_update(Some(""), 5354));
        assert!(prop_needs_update(Some("5555"), 5354));
        assert!(!prop_needs_update(Some("5354"), 5354));
        assert!(!prop_needs_update(Some(" 5354\n"), 5354));
    }
}
