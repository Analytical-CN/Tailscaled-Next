//! Default USB preference bridge.
//!
//! Unlike polling USB gadget configfs, this module talks to the Android
//! framework's own "Default USB configuration" state (`UsbDeviceManager` /
//! `UsbManager.setScreenUnlockedFunctions`). The framework persists the choice
//! per user and applies it when the screen is unlocked; `svc usb
//! setScreenUnlockedFunctions` is the shell entry to the same API used by
//! Settings -> Developer options -> Default USB configuration.

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util;

pub const MODES: [&str; 5] = ["none", "mtp", "ptp", "midi", "rndis"];
const PREFERENCE_KEYS: [&str; 2] = ["screen_unlocked_functions", "current_functions"];

pub fn parse_mode(raw: &str) -> Result<String, String> {
    let mode = raw.trim().to_ascii_lowercase();
    if MODES.contains(&mode.as_str()) {
        Ok(mode)
    } else {
        Err("默认 USB 配置无效：仅支持 none / mtp / ptp / midi / rndis".into())
    }
}

pub fn label(mode: &str) -> &'static str {
    match mode {
        "none" => "仅充电（关闭默认数据功能）",
        "mtp" => "文件传输（MTP）",
        "ptp" => "照片传输（PTP）",
        "midi" => "MIDI",
        "rndis" => "USB 网络共享（RNDIS）",
        _ => "未知",
    }
}

fn normalize_function(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "NONE" => "none".into(),
        "MTP" => "mtp".into(),
        "PTP" => "ptp".into(),
        "MIDI" => "midi".into(),
        "RNDIS" => "rndis".into(),
        "NCM" => "ncm".into(),
        "ADB" => "adb".into(),
        "AUDIO_SOURCE" => "audio_source".into(),
        "ACCESSORY" => "accessory".into(),
        "MASS_STORAGE" => "mass_storage".into(),
        other => other.to_ascii_lowercase(),
    }
}

fn collect_functions(text: &str, key: &str) -> Vec<String> {
    let prefix = format!("{key}=");
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(&prefix) else { continue };
        let fn_name = normalize_function(rest);
        if fn_name != "none" && !fn_name.is_empty() && !out.contains(&fn_name) {
            out.push(fn_name);
        }
    }
    out
}

fn join_functions(list: &[String]) -> String {
    if list.is_empty() {
        "none".into()
    } else {
        list.join("+")
    }
}

fn first_bool(text: &str, key: &str) -> bool {
    let prefix = format!("{key}=");
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(&prefix))
        .next()
        .map(|v| v.trim() == "true")
        .unwrap_or(false)
}

/// Parse the relevant fields of `dumpsys usb`. Only the first `connected=` and
/// `screen_locked=` lines belong to the device handler; port status has its own
/// `connected=` fields later in the dump.
pub fn parse_dump(text: &str) -> Value {
    let defaults = collect_functions(text, PREFERENCE_KEYS[0]);
    let current = collect_functions(text, PREFERENCE_KEYS[1]);
    json!({
        "available": true,
        "default": join_functions(&defaults),
        "current": join_functions(&current),
        "connected": first_bool(text, "connected"),
        "screenLocked": first_bool(text, "screen_locked"),
    })
}

pub fn read_state() -> Result<Value, String> {
    let (code, out, err) = util::capture_timeout(4, "dumpsys", &["usb"])
        .map_err(|e| format!("读取系统 USB 默认配置失败：{e}"))?;
    if code != 0 {
        return Err(format!("读取系统 USB 默认配置失败（{code}）：{}", err.trim()));
    }
    Ok(parse_dump(&out))
}

fn svc_args(mode: &str) -> Vec<&str> {
    if mode == "none" {
        vec!["usb", "setScreenUnlockedFunctions"]
    } else {
        vec!["usb", "setScreenUnlockedFunctions", mode]
    }
}

/// Apply the system default USB preference through UsbService's shell command
/// (same framework setter as Developer options), then confirm by reading the
/// framework dump. `none` clears the preference so unlock leaves charging-only.
fn has_adb(state: &Value) -> bool {
    state
        .get("current")
        .and_then(Value::as_str)
        .map(|v| v.split('+').any(|f| f == "adb"))
        .unwrap_or(false)
}

pub fn apply_mode(raw: &str) -> Result<Value, String> {
    let mode = parse_mode(raw)?;
    let had_adb = read_state().map(|s| has_adb(&s)).unwrap_or(false);
    let (code, out, err) = util::capture_timeout(6, "svc", &svc_args(&mode))
        .map_err(|e| format!("设置默认 USB 配置失败：{e}"))?;
    let combined = format!("{} {}", out.trim(), err.trim());
    let normalized = combined.to_ascii_lowercase();
    if code != 0 || normalized.contains("error") || normalized.contains("invalid") || normalized.contains("exception") {
        let detail = if combined.trim().is_empty() {
            format!("svc 返回 {code}")
        } else {
            combined.trim().to_string()
        };
        return Err(format!("设置默认 USB 配置失败：{detail}"));
    }

    let deadline = Instant::now() + Duration::from_millis(1800);
    loop {
        let state = read_state().ok();
        let accepted = state
            .as_ref()
            .and_then(|s| s.get("default"))
            .and_then(Value::as_str)
            == Some(mode.as_str());
        if accepted {
            let mut state = state.unwrap_or_else(|| json!({}));
            // Some ROMs (Honor MagicOS) replace the whole USB composition with
            // the chosen data function and drop the ADB interface. If ADB was
            // present before and USB debugging is still on, restore it as part
            // of the current composition without touching the saved default.
            if had_adb && crate::adbd::usb_enabled() == Some(true) && !has_adb(&state) {
                let funcs = if mode == "none" { "adb".to_string() } else { format!("{mode},adb") };
                let _ = util::capture_timeout(6, "svc", &["usb", "setFunctions", &funcs]);
                sleep(Duration::from_millis(150));
                if let Ok(after) = read_state() {
                    state = after;
                }
            }
            return Ok(json!({
                "ok": true,
                "message": format!("系统默认 USB 配置已设为：{}", label(&mode)),
                "usbPref": state,
            }));
        }
        if Instant::now() >= deadline {
            let actual = state
                .as_ref()
                .and_then(|s| s.get("default"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            return Err(format!(
                "系统未接受默认 USB 配置（目标 {}，当前 {}）",
                label(&mode),
                label(actual)
            ));
        }
        sleep(Duration::from_millis(120));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_framework_usb_dump() {
        let dump = "USB MANAGER STATE (dumpsys usb):\n{\n  device_manager={\n    handler={\n      current_functions=MTP\n      current_functions_applied=true\n      screen_unlocked_functions=PTP\n      screen_locked=false\n      connected=true\n      configured=true\n    }\n  }\n  port_manager={\n    usb_ports=[\n      {\n        status={\n          connected=false\n        }\n      }\n    ]\n  }\n}\n";
        let state = parse_dump(dump);
        assert_eq!(state["available"], true);
        assert_eq!(state["default"], "ptp");
        assert_eq!(state["current"], "mtp");
        assert_eq!(state["connected"], true);
        assert_eq!(state["screenLocked"], false);

        let cleared = parse_dump("handler={\n  current_functions=MTP\n  screen_unlocked_functions=NONE\n  screen_locked=true\n  connected=false\n}\n");
        assert_eq!(cleared["default"], "none");
        assert_eq!(cleared["current"], "mtp");
        assert_eq!(cleared["connected"], false);
        assert_eq!(cleared["screenLocked"], true);

        let multi = parse_dump("screen_unlocked_functions=MTP\nscreen_unlocked_functions=ADB\n");
        assert_eq!(multi["default"], "mtp+adb");
    }

    #[test]
    fn detects_adb_in_current_functions() {
        assert!(has_adb(&json!({"current": "mtp+adb"})));
        assert!(has_adb(&json!({"current": "adb"})));
        assert!(!has_adb(&json!({"current": "mtp"})));
        assert!(!has_adb(&json!({})));
    }

    #[test]
    fn validates_modes_and_shell_arguments() {
        for mode in MODES {
            assert_eq!(parse_mode(mode).unwrap(), mode);
        }
        assert_eq!(parse_mode(" MTP ").unwrap(), "mtp");
        assert!(parse_mode("mtp;reboot").is_err());
        assert!(parse_mode("ncm").is_err());
        assert_eq!(svc_args("none"), vec!["usb", "setScreenUnlockedFunctions"]);
        assert_eq!(svc_args("mtp"), vec!["usb", "setScreenUnlockedFunctions", "mtp"]);
        assert_eq!(label("rndis"), "USB 网络共享（RNDIS）");
    }
}
