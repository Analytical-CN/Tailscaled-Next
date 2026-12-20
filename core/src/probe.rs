//! TTL cache for expensive read-only probes used by `nextd status`.
//!
//! The KernelSU WebUI polls `nextd status` by executing a fresh CLI process.
//! Several fields inside a status snapshot cost a process fork or a file
//! verification (`settings get` starts a full app_process JVM, helper package
//! lookup walks /data/app, engine status hashes manifests when an external
//! engine is selected, prefs is a localapi round trip). Those values change
//! rarely, so this module caches each probe independently in
//! `run/probe-cache.json` with a short TTL. Write commands routed through the
//! daemon invalidate the cache immediately (`invalidate`), and the daemon's
//! own generic ticks never depend on this file.
//!
//! The prefs probe is projected through `status_prefs_from` before caching:
//! the raw localapi prefs payload carries private node / lock keys and must
//! never be written to disk or exposed in the status snapshot.

use serde_json::{json, Value};
use std::fs;
use std::path::Path;

use crate::{adbd, engine, health, localapi, paths, util};

/// USB debugging switch (system `Settings.Global.ADB_ENABLED`). 30 s covers
/// two WebUI idle polls while still noticing manual Developer-options toggles;
/// control commands invalidate the cache so UI toggles apply immediately.
pub const TTL_USB_SECS: u64 = 30;
/// Login helper package presence.
pub const TTL_HELPER_SECS: u64 = 60;
/// Engine selection / staged manifest status.
pub const TTL_ENGINE_SECS: u64 = 60;
/// Tailscale live preferences (accept-routes / DNS / exit node).
pub const TTL_PREFS_SECS: u64 = 15;
/// Cache schema version; bump when the stored shape changes so an old file is
/// ignored instead of being misread.
pub const CACHE_VERSION: u64 = 2;

pub fn invalidate() {
    let _ = fs::remove_file(paths::probe_cache_file());
}

fn fresh_entry<'a>(cache: &'a Value, key: &str, now: u64, ttl: u64) -> Option<&'a Value> {
    let entry = cache.get(key)?;
    let at = entry.get("at")?.as_u64()?;
    if now.saturating_sub(at) <= ttl {
        Some(entry)
    } else {
        None
    }
}

fn load_cache(now: u64) -> Value {
    fs::read_to_string(paths::probe_cache_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| {
            v.get("version").and_then(Value::as_u64) == Some(CACHE_VERSION)
                && v.get("savedAt")
                    .and_then(Value::as_u64)
                    .map(|t| now.saturating_sub(t) <= 6 * 3600)
                    .unwrap_or(false)
        })
        .unwrap_or_else(|| json!({ "version": CACHE_VERSION, "savedAt": now }))
}

fn put_entry(cache: &mut Value, key: &str, value: Value, now: u64) {
    cache[key] = json!({ "at": now, "value": value });
    cache["savedAt"] = json!(now);
}

fn save_cache(cache: &mut Value) {
    cache["version"] = json!(CACHE_VERSION);
    let _ = util::write_private(&paths::probe_cache_file(), cache.to_string().as_bytes());
}

pub fn usb_enabled(now: u64) -> Option<bool> {
    let mut cache = load_cache(now);
    if let Some(entry) = fresh_entry(&cache, "usb", now, TTL_USB_SECS) {
        return entry.get("value").and_then(Value::as_bool);
    }
    let value = adbd::usb_enabled();
    put_entry(&mut cache, "usb", json!(value), now);
    save_cache(&mut cache);
    value
}

pub fn helper_installed(pkg: &str, now: u64) -> bool {
    let mut cache = load_cache(now);
    if let Some(entry) = fresh_entry(&cache, "helper", now, TTL_HELPER_SECS) {
        if entry.get("package").and_then(Value::as_str) == Some(pkg) {
            return entry.get("value").and_then(Value::as_bool).unwrap_or(false);
        }
    }
    let value = health::package_installed(pkg);
    cache["helper"] = json!({
        "at": now,
        "package": pkg,
        "value": value,
    });
    cache["savedAt"] = json!(now);
    save_cache(&mut cache);
    value
}

pub fn engine_status(now: u64) -> Value {
    let mut cache = load_cache(now);
    if let Some(entry) = fresh_entry(&cache, "engine", now, TTL_ENGINE_SECS) {
        return entry.get("value").cloned().unwrap_or_else(engine::status_json);
    }
    let value = engine::status_json();
    put_entry(&mut cache, "engine", value.clone(), now);
    save_cache(&mut cache);
    value
}

/// Project raw Tailscale prefs to the fields the status snapshot exposes.
/// Private node / lock keys stay out of the disk cache and the snapshot.
pub fn status_prefs_from(p: &Value) -> Value {
    json!({
        "acceptRoutes": p.get("RouteAll").and_then(Value::as_bool),
        "acceptDNS": p.get("CorpDNS").and_then(Value::as_bool),
        "exitNode": p.get("ExitNodeID").and_then(Value::as_str).unwrap_or(""),
        "exitNodeAllowLanAccess": p.get("ExitNodeAllowLANAccess").and_then(Value::as_bool),
        "advertiseRoutes": p.get("AdvertiseRoutes").and_then(Value::as_array).map(|a| !a.is_empty()).unwrap_or(false),
    })
}

pub fn prefs(sock: &Path, now: u64) -> Option<Value> {
    let mut cache = load_cache(now);
    if let Some(entry) = fresh_entry(&cache, "prefs", now, TTL_PREFS_SECS) {
        return entry.get("value").cloned().filter(|v| !v.is_null());
    }
    let value = localapi::prefs(sock, 600).ok().map(|p| status_prefs_from(&p));
    put_entry(&mut cache, "prefs", json!(value), now);
    save_cache(&mut cache);
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_entries_expire_and_reject_corrupt() {
        let cache = json!({
            "version": CACHE_VERSION,
            "savedAt": 100,
            "usb": {"at": 100, "value": true},
            "bad": {"at": "x", "value": false}
        });
        assert!(fresh_entry(&cache, "usb", 100, TTL_USB_SECS).is_some());
        assert!(fresh_entry(&cache, "usb", 100 + TTL_USB_SECS, TTL_USB_SECS).is_some());
        assert!(fresh_entry(&cache, "usb", 101 + TTL_USB_SECS, TTL_USB_SECS).is_none());
        assert!(fresh_entry(&cache, "bad", 100, TTL_USB_SECS).is_none());
        assert!(fresh_entry(&cache, "missing", 100, TTL_USB_SECS).is_none());
    }

    #[test]
    fn put_entry_records_timestamp_and_value() {
        let mut cache = json!({"savedAt": 0});
        put_entry(&mut cache, "usb", json!(Some(false)), 42);
        assert_eq!(cache["savedAt"].as_u64(), Some(42));
        assert_eq!(cache["usb"]["at"].as_u64(), Some(42));
    }

    #[test]
    fn status_prefs_drops_private_material() {
        let raw = json!({
            "RouteAll": true,
            "CorpDNS": false,
            "ExitNodeID": "abc",
            "ExitNodeAllowLANAccess": true,
            "AdvertiseRoutes": ["100.64.0.0/10"],
            "Config": {"PrivateNodeKey": "privkey:secret", "NetworkLockKey": "nlpriv:x"}
        });
        let out = status_prefs_from(&raw);
        assert_eq!(out["acceptRoutes"].as_bool(), Some(true));
        assert_eq!(out["acceptDNS"].as_bool(), Some(false));
        assert_eq!(out["exitNode"].as_str(), Some("abc"));
        assert_eq!(out["exitNodeAllowLanAccess"].as_bool(), Some(true));
        assert_eq!(out["advertiseRoutes"].as_bool(), Some(true));
        assert!(out.get("Config").is_none());
        assert!(!out.to_string().contains("privkey"));
    }
}
