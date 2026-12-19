//! Optional adbd maintenance for Tailscaled Next.
//!
//! Scope is deliberately narrow: when enabled by the user, keep adbd listening
//! on a fixed TCP port (`service.adb.tcp.port`) and restart adbd when it stops
//! listening (boot, ROM stopping the service, etc). Authorization stays with
//! the stock adbd RSA prompt and `/data/misc/adb/adb_keys`: this module never
//! imports keys, never pairs wireless debugging and never touches UI prompts.

use std::thread::sleep;
use std::time::Duration;

use crate::{health, util};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prop_comparison_handles_empty_and_mismatch() {
        assert!(prop_needs_update(None, 5354));
        assert!(prop_needs_update(Some(""), 5354));
        assert!(prop_needs_update(Some("5555"), 5354));
        assert!(!prop_needs_update(Some("5354"), 5354));
        assert!(!prop_needs_update(Some(" 5354\n"), 5354));
    }
}
