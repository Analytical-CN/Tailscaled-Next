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
//! No UI automation, no key extraction from other applications, no access to
//! adbd sockets; only keys actually presented by a tailnet peer are appended.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::json;

use crate::paths;
use crate::util;

const ADB_KEYS_PATH: &str = "/data/misc/adb/adb_keys";
const ADB_KEY_DECODED_LEN: usize = 524;
const ADB_AUTH: u32 = 0x4854_5541; // "AUTH" little-endian
const ADB_AUTH_RSAPUBLICKEY: u32 = 3;
const MAX_PACKET_LEN: usize = 1024 * 1024;
const HEADER_LEN: usize = 24;

#[derive(Default)]
struct Stats {
    auto_authorized: u64,
    last_auto_at: u64,
    last_host: String,
    last_error: String,
}

struct Shared {
    listen_port: u16,
    backend_port: u16,
    started_at: u64,
    key_lock: Mutex<()>,
    stats: Mutex<Stats>,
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

fn authorize_key(shared: &Shared, line: &str, host: &str) -> Result<(bool, String), String> {
    let _guard = shared.key_lock.lock().unwrap_or_else(|e| e.into_inner());
    let path = Path::new(ADB_KEYS_PATH);
    let existing = fs::read_to_string(path).unwrap_or_default();
    let token = line.split(|c: char| c == ' ' || c == '\t').next().unwrap_or("");
    if existing_has_token(&existing, token) {
        shared.record_authorized(false, host);
        return Ok((false, host.to_string()));
    }
    let existed = path.exists();
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    let mut file = opts.open(path).map_err(|e| format!("写入 {ADB_KEYS_PATH} 失败：{e}"))?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        file.write_all(b"\n").map_err(|e| format!("追加换行失败：{e}"))?;
    }
    file.write_all(line.as_bytes()).map_err(|e| format!("写入公钥失败：{e}"))?;
    file.write_all(b"\n").map_err(|e| format!("写入换行失败：{e}"))?;
    let _ = file.sync_data();
    if !existed {
        set_key_perms(path);
    }
    shared.record_authorized(true, host);
    Ok((true, host.to_string()))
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
fn relay_client(
    client: &mut TcpStream,
    backend: &mut TcpStream,
    shared: &Shared,
) -> bool {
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
                Ok((line, host)) => match authorize_key(shared, &line, &host) {
                    Ok((true, host)) => {
                        log_line(&format!("auto-authorized tailnet adb key host={host}"));
                    }
                    Ok((false, host)) => {
                        log_line(&format!("tailnet adb key already authorized host={host}"));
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
    if !tailnet {
        raw_relay(stream, upstream);
        return;
    }
    let c_read = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let c_write = stream;
    let u_read = match upstream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let u_write = upstream;
    let c_kill = c_write.try_clone().ok();
    let u_kill = u_write.try_clone().ok();
    let st = shared.clone();
    let client_thread = thread::spawn(move || {
        let mut c_read = c_read;
        let mut u_write = u_write;
        let aborted = relay_client(&mut c_read, &mut u_write, &st);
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
}
