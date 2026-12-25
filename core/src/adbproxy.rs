//! Tailnet-only silent ADB authorization proxy (`nextd _adb-proxy`).
//!
//! The daemon runs adbd on an internal TCP port and publishes the configured
//! `adbdPort` through this process. Connections arriving on the Tailscale IPv4
//! address are inspected during the ADB handshake:
//!   * normal handshake bytes are relayed unchanged;
//!   * when an unknown host sends AUTH(RSAPUBLICKEY), the public key is
//!     validated and appended to `/data/misc/adb/adb_keys`, then the connection
//!     is closed. adbd reads `adb_keys` on every verification and the standard
//!     adb client automatically reconnects (~250 ms), signing with its key and
//!     authenticating without any confirmation dialog;
//!   * connections arriving on any other address (USB never enters here, LAN
//!     hits the same listener) are relayed raw and keep the stock RSA prompt.
//!
//! Authorization lifecycle (`adb-grant long|once|off`, default `long`):
//!   * `long`  — append permanently (the original behaviour);
//!   * `once`  — the appended key is tracked in `run/adb-grants.json` and
//!     removed from `adb_keys` as soon as the peer's authenticated connection
//!     closes; the fingerprint is then marked `used` and further
//!     AUTH(RSAPUBLICKEY) attempts for it are rejected until re-allowed;
//!   * `off`   — do not intercept; tailnet connections are relayed raw to adbd
//!     so the stock RSA confirmation dialog applies again.
//!
//! No UI automation, no key extraction from other applications, no access to
//! adbd sockets; only keys actually presented by a tailnet peer are appended.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::paths;
use crate::util;

const ADB_KEYS_PATH: &str = "/data/misc/adb/adb_keys";
const ADB_KEY_DECODED_LEN: usize = 524;
const ADB_AUTH: u32 = 0x4854_5541; // "AUTH" little-endian
const ADB_AUTH_RSAPUBLICKEY: u32 = 3;
const MAX_PACKET_LEN: usize = 1024 * 1024;
const HEADER_LEN: usize = 24;
/// A `once` key that was appended but never used for an authenticated
/// connection (the client never reconnected) is dropped after this delay.
const PENDING_TTL_SECS: u64 = 15;
/// Used/revoked records are kept this long so status can still show them.
const RECORD_RETENTION_SECS: u64 = 7 * 86400;
const GRANT_MODES: [&str; 3] = ["long", "once", "off"];

#[derive(Default)]
struct Stats {
    auto_authorized: u64,
    last_auto_at: u64,
    last_host: String,
    last_error: String,
}

#[derive(Clone, Debug)]
struct Grant {
    fp: String,
    host: String,
    mode: String,  // once | long
    state: String, // pending | active | used | revoked
    peer: String,
    added_at: u64,
    expires_at: Option<u64>,
}

struct Shared {
    listen_port: u16,
    backend_port: u16,
    started_at: u64,
    key_lock: Mutex<()>,
    stats: Mutex<Stats>,
    /// Active tailnet connections per peer IP; a `once` grant is released when
    /// the peer's connection count drops back to zero.
    conns: Mutex<HashMap<String, usize>>,
}

impl Shared {
    fn write_stats(&self) {
        let st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        let body = json!({
            "pid": std::process::id(),
            "listenPort": self.listen_port,
            "backendPort": self.backend_port,
            "startedAt": self.started_at,
            "autoAuthorized": st.auto_authorized,
            "lastAutoAt": st.last_auto_at,
            "lastHost": st.last_host,
            "lastError": st.last_error,
        });
        let _ = util::write_private(&paths::adb_proxy_stats_file(), body.to_string().as_bytes());
    }

    fn record_error(&self, message: &str) {
        {
            let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            st.last_error = util::redact_line(message);
        }
        log_line(message);
        self.write_stats();
    }

    fn record_authorized(&self, appended: bool, host: &str) {
        {
            let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            if appended {
                st.auto_authorized = st.auto_authorized.saturating_add(1);
            }
            st.last_auto_at = util::now_secs();
            st.last_host = host.to_string();
            st.last_error.clear();
        }
        self.write_stats();
    }
}

fn log_line(message: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = paths::log_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("adb-proxy.log");
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > 512 * 1024 {
        let _ = OpenOptions::new().write(true).truncate(true).open(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let line = util::redact_line(message);
        let _ = writeln!(f, "{} {}", util::fmt_utc(util::now_secs()), line);
    }
}

fn is_tailnet_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (o[1] & 0xc0) == 64
        }
        IpAddr::V6(_) => false,
    }
}

fn b64_value(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decoded_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let chunks = bytes.len() / 4;
    let mut out = 0usize;
    for (ci, chunk) in bytes.chunks(4).enumerate() {
        let last = ci + 1 == chunks;
        let mut pad = 0usize;
        for (i, &c) in chunk.iter().enumerate() {
            if c == b'=' {
                if !last || i < 2 {
                    return None;
                }
                pad += 1;
            } else {
                if pad > 0 {
                    return None;
                }
                b64_value(c)?;
            }
        }
        out += 3usize.saturating_sub(pad);
    }
    Some(out)
}

/// Validate an ADB public key line (`base64 user@host`) and return its first
/// token (the encoded key) plus a sanitized comment suitable for status.
fn parse_key_payload(payload: &[u8]) -> Result<(String, String), String> {
    let end = payload.iter().position(|&b| b == 0).unwrap_or(payload.len());
    let raw = &payload[..end];
    let text = std::str::from_utf8(raw).map_err(|_| "ADB 公钥不是有效 UTF-8".to_string())?;
    let text = text.trim_matches(|c: char| c == '\r' || c == '\n' || c == ' ' || c == '\t');
    if text.is_empty() || text.len() > 4096 {
        return Err("ADB 公钥长度无效".into());
    }
    if text.bytes().any(|b| !(0x20..=0x7e).contains(&b)) {
        return Err("ADB 公钥包含非法字符".into());
    }
    let mut parts = text.splitn(2, |c: char| c == ' ' || c == '\t');
    let token = parts.next().unwrap_or("");
    let comment = parts.next().unwrap_or("").trim();
    if b64_decoded_len(token) != Some(ADB_KEY_DECODED_LEN) {
        return Err("ADB 公钥格式无效".into());
    }
    let host: String = comment
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect::<String>();
    let host = if host.is_empty() { "unknown".to_string() } else { host };
    Ok((format!("{token} {comment}"), host))
}

fn existing_has_token(content: &str, token: &str) -> bool {
    content.lines().any(|line| {
        line.split(|c: char| c == ' ' || c == '\t')
            .next()
            .map(|t| t == token)
            .unwrap_or(false)
    })
}

fn set_key_perms(path: &Path) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o640));
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok();
    if let Some(c) = c {
        let _ = unsafe { libc::chown(c.as_ptr(), 1000, 2000) };
    }
}

fn key_token(line: &str) -> &str {
    line.split(|c: char| c == ' ' || c == '\t').next().unwrap_or("")
}

/// Stable non-reversible fingerprint (12 hex chars) of an ADB public key token.
fn fp_for_token(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    let out = h.finalize();
    out.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

fn keys_path() -> PathBuf {
    match std::env::var("NEXT_ADB_KEYS") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => PathBuf::from(ADB_KEYS_PATH),
    }
}

/// Cross-process lock guarding `run/adb-grants.json` (daemon + proxy).
struct FileLock(File);

impl Drop for FileLock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn lock_grants() -> Option<FileLock> {
    let path = paths::adb_grants_lock();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let f = OpenOptions::new().create(true).read(true).write(true).open(&path).ok()?;
    loop {
        let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        if rc == 0 {
            return Some(FileLock(f));
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return None;
        }
    }
}

fn parse_grants(text: &str) -> (String, Vec<Grant>) {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mode = v
        .get("mode")
        .and_then(Value::as_str)
        .filter(|m| GRANT_MODES.contains(m))
        .unwrap_or("long")
        .to_string();
    let mut grants = Vec::new();
    if let Some(arr) = v.get("grants").and_then(Value::as_array) {
        for g in arr {
            let fp = g.get("fp").and_then(Value::as_str).unwrap_or("");
            if fp.is_empty() {
                continue;
            }
            grants.push(Grant {
                fp: fp.to_string(),
                host: g.get("host").and_then(Value::as_str).unwrap_or("").to_string(),
                mode: g.get("mode").and_then(Value::as_str).unwrap_or("long").to_string(),
                state: g.get("state").and_then(Value::as_str).unwrap_or("active").to_string(),
                peer: g.get("peer").and_then(Value::as_str).unwrap_or("").to_string(),
                added_at: g.get("addedAt").and_then(Value::as_u64).unwrap_or(0),
                expires_at: g.get("expiresAt").and_then(Value::as_u64),
            });
        }
    }
    (mode, grants)
}

fn load_grants_locked() -> (String, Vec<Grant>) {
    let text = fs::read_to_string(paths::adb_grants_file()).unwrap_or_default();
    parse_grants(&text)
}

fn save_grants_locked(mode: &str, grants: &[Grant]) {
    let arr: Vec<Value> = grants
        .iter()
        .map(|g| {
            json!({
                "fp": g.fp,
                "host": g.host,
                "mode": g.mode,
                "state": g.state,
                "peer": g.peer,
                "addedAt": g.added_at,
                "expiresAt": g.expires_at,
            })
        })
        .collect();
    let body = json!({"mode": mode, "grants": arr});
    let _ = util::write_private(&paths::adb_grants_file(), body.to_string().as_bytes());
}

/// Remove the exact line whose first token matches; never rewrites or renames
/// the file so inode, mode 640 and SELinux label stay intact.
fn remove_key_line(token: &str) -> bool {
    let path = keys_path();
    let Ok(content) = fs::read_to_string(&path) else {
        return false;
    };
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    let kept: Vec<&str> = lines.iter().copied().filter(|l| key_token(l) != token).collect();
    if kept.len() == lines.len() {
        return false;
    }
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    match OpenOptions::new().write(true).truncate(true).open(&path) {
        Ok(mut f) => {
            let _ = f.write_all(out.as_bytes());
            let _ = f.sync_data();
            true
        }
        Err(_) => false,
    }
}

fn find_token_by_fp(fp: &str) -> Option<String> {
    let content = fs::read_to_string(keys_path()).ok()?;
    for line in content.lines() {
        let token = key_token(line);
        if !token.is_empty() && fp_for_token(token) == fp {
            return Some(token.to_string());
        }
    }
    None
}

fn append_key_line(line: &str) -> Result<(), String> {
    let path = keys_path();
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let existed = path.exists();
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    let mut file = opts.open(&path).map_err(|e| format!("写入 {ADB_KEYS_PATH} 失败：{e}"))?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        file.write_all(b"\n").map_err(|e| format!("追加换行失败：{e}"))?;
    }
    file.write_all(line.as_bytes()).map_err(|e| format!("写入公钥失败：{e}"))?;
    file.write_all(b"\n").map_err(|e| format!("写入换行失败：{e}"))?;
    let _ = file.sync_data();
    if !existed {
        set_key_perms(&path);
    }
    Ok(())
}

// ---- Public helpers used by the daemon (commands + status) ----

/// Current authorization mode: `long` (default), `once` or `off`.
pub fn grant_mode() -> String {
    let _lock = lock_grants();
    load_grants_locked().0
}

pub fn set_grant_mode(mode: &str) -> Result<String, String> {
    let mode = mode.trim();
    if !GRANT_MODES.contains(&mode) {
        return Err("授权模式只能是 long / once / off".into());
    }
    let _lock = lock_grants();
    let (_, grants) = load_grants_locked();
    save_grants_locked(mode, &grants);
    Ok(mode.to_string())
}

/// Redacted snapshot for `status.adbd` and `adb-grants` (no full public keys).
pub fn list_grants() -> Value {
    let _lock = lock_grants();
    let (mode, grants) = load_grants_locked();
    let arr: Vec<Value> = grants
        .iter()
        .map(|g| {
            json!({
                "fp": g.fp,
                "host": g.host,
                "mode": g.mode,
                "state": g.state,
                "addedAt": g.added_at,
                "expiresAt": g.expires_at,
            })
        })
        .collect();
    json!({"mode": mode, "grants": arr})
}

pub fn revoke_fp(fp: &str) -> Result<String, String> {
    let fp = fp.trim();
    if fp.is_empty() {
        return Err("缺少授权指纹".into());
    }
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let Some(idx) = grants.iter().position(|g| g.fp == fp) else {
        return Err("未找到该授权记录".into());
    };
    let removed = match find_token_by_fp(fp) {
        Some(tok) => remove_key_line(&tok),
        None => false,
    };
    grants[idx].state = "revoked".into();
    save_grants_locked(&mode, &grants);
    Ok(if removed {
        "已撤销并删除公钥（已建立的连接不受影响，需重启 adbd 才能断开）".into()
    } else {
        "已标记撤销（adb_keys 中无对应公钥行）".into()
    })
}

/// Drop a used/revoked record so the next connection is authorized again.
pub fn allow_fp(fp: &str) -> Result<String, String> {
    let fp = fp.trim();
    if fp.is_empty() {
        return Err("缺少授权指纹".into());
    }
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let before = grants.len();
    grants.retain(|g| g.fp != fp);
    if grants.len() == before {
        return Err("未找到该授权记录".into());
    }
    save_grants_locked(&mode, &grants);
    Ok("已重新放行该指纹，下次连接按当前模式重新授权".into())
}

/// Drop stale `pending` once-keys (client never reconnected) and expired
/// entries. Called from the daemon tick so keys do not linger in `adb_keys`.
pub fn cleanup_grants() {
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let now = util::now_secs();
    let mut changed = false;
    for g in grants.iter_mut() {
        let expired = g.expires_at.map(|t| now >= t).unwrap_or(false);
        let stale_pending = g.state == "pending" && now >= g.added_at.saturating_add(PENDING_TTL_SECS);
        if (expired || stale_pending) && matches!(g.state.as_str(), "pending" | "active") {
            if let Some(tok) = find_token_by_fp(&g.fp) {
                remove_key_line(&tok);
            }
            g.state = "used".into();
            changed = true;
            log_line(&format!("grant expired fp={} host={}", g.fp, g.host));
        }
    }
    let before = grants.len();
    grants.retain(|g| {
        !(matches!(g.state.as_str(), "used" | "revoked")
            && now.saturating_sub(g.added_at) > RECORD_RETENTION_SECS)
    });
    if changed || grants.len() != before {
        save_grants_locked(&mode, &grants);
    }
}

fn conn_enter(shared: &Shared, peer: &str) {
    if peer.is_empty() {
        return;
    }
    {
        let mut map = shared.conns.lock().unwrap_or_else(|e| e.into_inner());
        *map.entry(peer.to_string()).or_insert(0) += 1;
    }
    // A pending once-key becomes active when the peer reconnects after the
    // key was appended.
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let mut changed = false;
    for g in grants.iter_mut() {
        if g.peer == peer && g.state == "pending" {
            g.state = "active".into();
            changed = true;
        }
    }
    if changed {
        save_grants_locked(&mode, &grants);
    }
}

fn conn_leave(shared: &Shared, peer: &str) {
    if peer.is_empty() {
        return;
    }
    let now_zero = {
        let mut map = shared.conns.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(peer) {
            Some(n) => {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    map.remove(peer);
                    true
                } else {
                    false
                }
            }
            None => false,
        }
    };
    if !now_zero {
        return;
    }
    // The peer's session ended: drop active once-keys from adb_keys.
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let mut changed = false;
    for g in grants.iter_mut() {
        if g.peer == peer && g.mode == "once" && g.state == "active" {
            if let Some(tok) = find_token_by_fp(&g.fp) {
                remove_key_line(&tok);
            }
            g.state = "used".into();
            changed = true;
            log_line(&format!("once grant used up fp={} host={}", g.fp, g.host));
        }
    }
    if changed {
        save_grants_locked(&mode, &grants);
    }
}

enum AuthOutcome {
    Appended,
    Already,
    Rejected,
}

fn authorize_key(shared: &Shared, line: &str, host: &str, peer: &str) -> Result<(AuthOutcome, String), String> {
    let _guard = shared.key_lock.lock().unwrap_or_else(|e| e.into_inner());
    let token = key_token(line);
    let fp = fp_for_token(token);
    let _lock = lock_grants();
    let (mode, mut grants) = load_grants_locked();
    let existing = fs::read_to_string(keys_path()).unwrap_or_default();
    let already = existing_has_token(&existing, token);
    let once = mode == "once";

    // A used (once) or revoked (any mode) key must not come back automatically;
    // only an explicit `adb-grant allow <fp>` re-arms it.
    if let Some(g) = grants.iter().find(|g| g.fp == fp) {
        if g.state == "revoked" || (once && g.state == "used") {
            if already {
                remove_key_line(token);
            }
            return Ok((AuthOutcome::Rejected, host.to_string()));
        }
    }

    if already {
        if let Some(g) = grants.iter_mut().find(|g| g.fp == fp) {
            if g.state == "pending" {
                g.state = "active".into();
                save_grants_locked(&mode, &grants);
            }
        } else {
            grants.push(Grant {
                fp,
                host: host.to_string(),
                mode: if once { "once" } else { "long" }.into(),
                state: "active".into(),
                peer: peer.to_string(),
                added_at: util::now_secs(),
                expires_at: None,
            });
            save_grants_locked(&mode, &grants);
        }
        shared.record_authorized(false, host);
        return Ok((AuthOutcome::Already, host.to_string()));
    }

    append_key_line(line)?;
    let entry_mode = if once { "once" } else { "long" };
    let state = if once { "pending" } else { "active" };
    if let Some(g) = grants.iter_mut().find(|g| g.fp == fp) {
        g.mode = entry_mode.into();
        g.state = state.into();
        g.host = host.to_string();
        g.peer = peer.to_string();
        g.added_at = util::now_secs();
    } else {
        grants.push(Grant {
            fp,
            host: host.to_string(),
            mode: entry_mode.into(),
            state: state.into(),
            peer: peer.to_string(),
            added_at: util::now_secs(),
            expires_at: None,
        });
    }
    save_grants_locked(&mode, &grants);
    shared.record_authorized(true, host);
    Ok((AuthOutcome::Appended, host.to_string()))
}

fn read_exact_or_eof(r: &mut TcpStream, buf: &mut [u8]) -> Result<bool, io::Error> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Relay client→backend while optionally intercepting AUTH(RSAPUBLICKEY).
/// Returns true when the connection should be torn down (key captured/invalid).
fn relay_client(client: &mut TcpStream, backend: &mut TcpStream, shared: &Shared, peer: &str) -> bool {
    let mut header = [0u8; HEADER_LEN];
    loop {
        match read_exact_or_eof(client, &mut header) {
            Ok(true) => {}
            _ => return false,
        }
        let cmd = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let arg0 = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
        let magic = u32::from_le_bytes([header[20], header[21], header[22], header[23]]);
        if magic != (cmd ^ 0xffff_ffff) || len > MAX_PACKET_LEN {
            // Unknown framing: stop parsing and relay the rest unchanged.
            if header[0..4] == [0, 0, 0, 0] {
                return false;
            }
            let _ = backend.write_all(&header);
            let _ = io::copy(client, backend);
            return false;
        }
        let mut payload = vec![0u8; len];
        if len > 0 && !matches!(read_exact_or_eof(client, &mut payload), Ok(true)) {
            return false;
        }
        if cmd == ADB_AUTH && arg0 == ADB_AUTH_RSAPUBLICKEY {
            match parse_key_payload(&payload) {
                Ok((line, host)) => match authorize_key(shared, &line, &host, peer) {
                    Ok((AuthOutcome::Appended, host)) => {
                        log_line(&format!(
                            "auto-authorized tailnet adb key host={host} fp={}",
                            fp_for_token(key_token(&line))
                        ));
                    }
                    Ok((AuthOutcome::Already, host)) => {
                        log_line(&format!("tailnet adb key already authorized host={host}"));
                    }
                    Ok((AuthOutcome::Rejected, host)) => {
                        log_line(&format!("rejected used/revoked tailnet adb key host={host}"));
                    }
                    Err(e) => {
                        shared.record_error(&format!("auto-authorize failed: {e}"));
                    }
                },
                Err(e) => {
                    shared.record_error(&format!("rejected invalid tailnet adb key: {e}"));
                }
            }
            // Never forward AUTH(RSAPUBLICKEY): that would trigger the system
            // confirmation dialog. Closing makes the adb server reconnect and
            // sign with its key, which adbd now finds in adb_keys.
            return true;
        }
        if backend.write_all(&header).is_err() {
            return false;
        }
        if !payload.is_empty() && backend.write_all(&payload).is_err() {
            return false;
        }
    }
}

fn raw_relay(client: TcpStream, upstream: TcpStream) {
    let (mut c_read, mut c_write) = match (client.try_clone(), client) {
        (Ok(r), w) => (r, w),
        (Err(_), _) => return,
    };
    let (mut u_read, mut u_write) = match (upstream.try_clone(), upstream) {
        (Ok(r), w) => (r, w),
        (Err(_), _) => return,
    };
    let _ = thread::spawn(move || {
        let _ = io::copy(&mut c_read, &mut u_write);
        let _ = u_write.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut u_read, &mut c_write);
    let _ = c_write.shutdown(Shutdown::Write);
}

fn handle_connection(stream: TcpStream, backend: SocketAddr, shared: Arc<Shared>) {
    let _ = stream.set_nodelay(true);
    let local = stream.local_addr().ok();
    let peer = stream.peer_addr().ok().map(|a| a.ip().to_string()).unwrap_or_default();
    let tailnet = local.map(|a| is_tailnet_ip(a.ip())).unwrap_or(false);
    let upstream = match TcpStream::connect_timeout(&backend, Duration::from_millis(1500)) {
        Ok(s) => {
            let _ = s.set_nodelay(true);
            s
        }
        Err(e) => {
            shared.record_error(&format!("connect backend {backend} failed: {e}"));
            return;
        }
    };
    if !tailnet || grant_mode() == "off" {
        raw_relay(stream, upstream);
        return;
    }
    conn_enter(&shared, &peer);
    let c_read = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => {
            conn_leave(&shared, &peer);
            return;
        }
    };
    let c_write = stream;
    let u_read = match upstream.try_clone() {
        Ok(s) => s,
        Err(_) => {
            conn_leave(&shared, &peer);
            return;
        }
    };
    let u_write = upstream;
    let c_kill = c_write.try_clone().ok();
    let u_kill = u_write.try_clone().ok();
    let st = shared.clone();
    let peer_thread = peer.clone();
    let client_thread = thread::spawn(move || {
        let mut c_read = c_read;
        let mut u_write = u_write;
        let aborted = relay_client(&mut c_read, &mut u_write, &st, &peer_thread);
        if aborted {
            if let Some(s) = c_kill {
                let _ = s.shutdown(Shutdown::Both);
            }
            if let Some(s) = u_kill {
                let _ = s.shutdown(Shutdown::Both);
            }
        } else {
            let _ = u_write.shutdown(Shutdown::Write);
        }
    });
    let mut c_write = c_write;
    let mut u_read = u_read;
    let _ = io::copy(&mut u_read, &mut c_write);
    let _ = c_write.shutdown(Shutdown::Write);
    let _ = client_thread.join();
    conn_leave(&shared, &peer);
}

/// Entry point for `nextd _adb-proxy <listen_port> <backend_port>`.
pub fn run(listen_port: u16, backend_port: u16) -> i32 {
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, listen_port));
    let listener = match TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("adb-proxy: bind {addr} failed: {e}");
            return 2;
        }
    };
    let backend = SocketAddr::from((Ipv4Addr::LOCALHOST, backend_port));
    let shared = Arc::new(Shared {
        listen_port,
        backend_port,
        started_at: util::now_secs(),
        key_lock: Mutex::new(()),
        stats: Mutex::new(Stats::default()),
        conns: Mutex::new(HashMap::new()),
    });
    shared.write_stats();
    log_line(&format!("listening :{listen_port} -> 127.0.0.1:{backend_port}"));
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let shared = shared.clone();
                let _ = thread::Builder::new()
                    .name("adb-proxy-conn".into())
                    .spawn(move || handle_connection(stream, backend, shared));
            }
            Err(e) => {
                log_line(&format!("accept failed: {e}"));
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_shared() -> Arc<Shared> {
        Arc::new(Shared {
            listen_port: 5354,
            backend_port: 5355,
            started_at: 0,
            key_lock: Mutex::new(()),
            stats: Mutex::new(Stats::default()),
            conns: Mutex::new(HashMap::new()),
        })
    }

    fn test_key(seed: u8, host: &str) -> String {
        // 524 decoded bytes => 700 base64 chars ending with '='
        let token = format!("{}{}=", "Q".repeat(698), (b'A' + seed % 26) as char);
        assert_eq!(b64_decoded_len(&token), Some(ADB_KEY_DECODED_LEN));
        format!("{token} {host}")
    }

    #[test]
    fn detects_tailnet_ipv4_range() {
        assert!(is_tailnet_ip("100.64.0.1".parse().unwrap()));
        assert!(is_tailnet_ip("100.115.103.14".parse().unwrap()));
        assert!(is_tailnet_ip("100.127.255.254".parse().unwrap()));
        assert!(!is_tailnet_ip("100.63.255.255".parse().unwrap()));
        assert!(!is_tailnet_ip("100.128.0.1".parse().unwrap()));
        assert!(!is_tailnet_ip("192.168.1.2".parse().unwrap()));
    }

    #[test]
    fn validates_adb_key_line_shape() {
        let token = format!("{}=", "Q".repeat(699));
        assert_eq!(b64_decoded_len(&token), Some(ADB_KEY_DECODED_LEN));
        let payload = format!("{token} host@test\0");
        let (line, host) = parse_key_payload(payload.as_bytes()).unwrap();
        assert_eq!(host, "host@test");
        assert!(line.ends_with("host@test"));
        assert!(parse_key_payload(b"not-base64 host").is_err());
        assert!(parse_key_payload(b"AAAA host").is_err());
        assert!(parse_key_payload(b"\0").is_err());
    }

    #[test]
    fn fingerprints_are_stable_and_short() {
        let fp = fp_for_token("abc");
        assert_eq!(fp.len(), 12);
        assert_eq!(fp, fp_for_token("abc"));
        assert_ne!(fp, fp_for_token("abd"));
    }

    /// One serial test covers the grant lifecycle; it redirects the private
    /// files to a temp dir so no real adb_keys/grants are touched.
    #[test]
    fn grant_lifecycle_once_long_off() {
        let _env_guard = crate::util::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("nextd-adbproxy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let keys = dir.join("adb_keys");
        let usb_key = test_key(1, "usb@host");
        fs::write(&keys, format!("{usb_key}\n")).unwrap();
        std::env::set_var("NEXT_ADB_KEYS", &keys);
        std::env::set_var("NEXT_DATA_DIR", &dir);
        let shared = test_shared();
        let usb_token = key_token(&usb_key).to_string();

        // --- once mode ---
        assert_eq!(set_grant_mode("once").unwrap(), "once");
        let k2 = test_key(2, "peer@a");
        let tok2 = key_token(&k2).to_string();
        let fp2 = fp_for_token(&tok2);
        let (out, _) = authorize_key(&shared, &k2, "peer@a", "100.64.0.9").unwrap();
        assert!(matches!(out, AuthOutcome::Appended));
        assert!(existing_has_token(&fs::read_to_string(&keys).unwrap(), &tok2));
        let snap = list_grants();
        let g = snap["grants"].as_array().unwrap().iter().find(|g| g["fp"] == fp2).unwrap();
        assert_eq!(g["mode"], "once");
        assert_eq!(g["state"], "pending");

        // Peer reconnects: pending -> active.
        conn_enter(&shared, "100.64.0.9");
        let snap = list_grants();
        let g = snap["grants"].as_array().unwrap().iter().find(|g| g["fp"] == fp2).unwrap();
        assert_eq!(g["state"], "active");

        // Session closes: key line removed, state used, USB line intact.
        conn_leave(&shared, "100.64.0.9");
        let content = fs::read_to_string(&keys).unwrap();
        assert!(!existing_has_token(&content, &tok2));
        assert!(existing_has_token(&content, &usb_token));
        let snap = list_grants();
        let g = snap["grants"].as_array().unwrap().iter().find(|g| g["fp"] == fp2).unwrap();
        assert_eq!(g["state"], "used");

        // Re-presenting the same key is rejected and not appended.
        let (out, _) = authorize_key(&shared, &k2, "peer@a", "100.64.0.9").unwrap();
        assert!(matches!(out, AuthOutcome::Rejected));
        assert!(!existing_has_token(&fs::read_to_string(&keys).unwrap(), &tok2));

        // Explicit allow re-arms it for the next connection.
        allow_fp(&fp2).unwrap();
        let (out, _) = authorize_key(&shared, &k2, "peer@a", "100.64.0.9").unwrap();
        assert!(matches!(out, AuthOutcome::Appended));

        // --- long mode ---
        assert_eq!(set_grant_mode("long").unwrap(), "long");
        let k3 = test_key(3, "peer@b");
        let tok3 = key_token(&k3).to_string();
        let (out, _) = authorize_key(&shared, &k3, "peer@b", "100.64.0.10").unwrap();
        assert!(matches!(out, AuthOutcome::Appended));
        conn_enter(&shared, "100.64.0.10");
        conn_leave(&shared, "100.64.0.10");
        assert!(existing_has_token(&fs::read_to_string(&keys).unwrap(), &tok3));

        // Revoke removes exactly that line and keeps the others.
        let fp3 = fp_for_token(&tok3);
        revoke_fp(&fp3).unwrap();
        let content = fs::read_to_string(&keys).unwrap();
        assert!(!existing_has_token(&content, &tok3));
        assert!(existing_has_token(&content, &usb_token));
        // A revoked key is rejected even in long mode until explicitly re-allowed.
        let (out, _) = authorize_key(&shared, &k3, "peer@b", "100.64.0.10").unwrap();
        assert!(matches!(out, AuthOutcome::Rejected));
        assert!(!existing_has_token(&fs::read_to_string(&keys).unwrap(), &tok3));
        allow_fp(&fp3).unwrap();
        let (out, _) = authorize_key(&shared, &k3, "peer@b", "100.64.0.10").unwrap();
        assert!(matches!(out, AuthOutcome::Appended));

        // --- pending timeout cleanup ---
        assert_eq!(set_grant_mode("once").unwrap(), "once");
        let k4 = test_key(4, "peer@c");
        let tok4 = key_token(&k4).to_string();
        let fp4 = fp_for_token(&tok4);
        let (out, _) = authorize_key(&shared, &k4, "peer@c", "100.64.0.11").unwrap();
        assert!(matches!(out, AuthOutcome::Appended));
        // Force addedAt into the past to simulate a client that never reconnected.
        {
            let _lock = lock_grants();
            let (mode, mut grants) = load_grants_locked();
            for g in grants.iter_mut() {
                if g.fp == fp4 {
                    g.added_at = util::now_secs() - PENDING_TTL_SECS - 1;
                }
            }
            save_grants_locked(&mode, &grants);
        }
        cleanup_grants();
        assert!(!existing_has_token(&fs::read_to_string(&keys).unwrap(), &tok4));
        let snap = list_grants();
        let g = snap["grants"].as_array().unwrap().iter().find(|g| g["fp"] == fp4).unwrap();
        assert_eq!(g["state"], "used");

        // off is a valid mode and anything else is rejected.
        assert_eq!(set_grant_mode("off").unwrap(), "off");
        assert!(set_grant_mode("bogus").is_err());
        assert_eq!(grant_mode(), "off");

        let _ = fs::remove_dir_all(&dir);
    }
}
