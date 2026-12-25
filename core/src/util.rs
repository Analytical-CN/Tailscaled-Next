use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// Serializes tests that redirect `NEXT_DATA_DIR` / `NEXT_ADB_KEYS` env vars.
#[cfg(test)]
pub static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
use std::time::{SystemTime, UNIX_EPOCH};

/// Write a line to stdout without panicking when the reader closed the pipe
/// early (e.g. `nextd status | head`); Rust's println! aborts on EPIPE.
pub fn print_stdout_line(text: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

pub fn print_stdout_raw(text: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

pub fn print_stderr_line(text: &str) {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "{text}");
    let _ = err.flush();
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// UTC timestamp `YYYY-MM-DD HH:MM:SS` for daemon logs without spawning date(1).
pub fn fmt_utc(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let sod = secs % 86400;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", sod / 3600, (sod % 3600) / 60, sod % 60)
}

pub fn atomic_write(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    {
        let mut f = OpenOptions::new().create(true).write(true).truncate(true).open(&tmp)?;
        f.write_all(data)?;
        f.flush()?;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    fs::rename(&tmp, path)
}

pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    atomic_write(path, data, 0o600)
}

pub fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    // The comm field may contain spaces or parentheses; everything after the
    // final ')' starts with the process state.
    let Some(idx) = stat.rfind(')') else { return false };
    let rest = &stat[idx + 1..];
    let state = rest.trim_start().chars().next().unwrap_or(' ');
    !matches!(state, 'Z' | 'X' | 'x' | '\0' | ' ')
}

/// First live PID whose /proc/<pid>/comm matches `name` (for adbd status).
pub fn pid_of_comm(name: &str) -> Option<i32> {
    let rd = fs::read_dir("/proc").ok()?;
    for entry in rd.flatten() {
        let fname = entry.file_name();
        let s = fname.to_string_lossy();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else { continue };
        if comm.trim() == name {
            if let Ok(pid) = s.parse::<i32>() {
                if pid_alive(pid) {
                    return Some(pid);
                }
            }
        }
    }
    None
}

pub fn redact_line(line: &str) -> String {
    let lowered = line.to_ascii_lowercase();
    let sensitive_patterns = [
        "privatekey",
        "private_key",
        "private-key",
        "privkey:",
        "nodekey:",
        "tskey-",
        "authorization",
        "bearer ",
        "bearer:",
        "token\"",
        "token ",
        "token=",
        "token:",
        "password",
        "secret",
        "authurl",
    ];
    if sensitive_patterns.iter().any(|p| lowered.contains(p)) {
        return "[REDACTED sensitive log entry]".to_string();
    }
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &line[i..];
        let scheme = if rest.starts_with("http://") {
            Some("http://")
        } else if rest.starts_with("https://") {
            Some("https://")
        } else if rest.starts_with("socks5://") {
            Some("socks5://")
        } else {
            None
        };
        if let Some(s) = scheme {
            out.push_str("[REDACTED_URL]");
            let mut j = i + s.len();
            while j < bytes.len() {
                let c = bytes[j] as char;
                if c.is_whitespace() || c == '"' || c == '<' || c == '>' {
                    break;
                }
                j += 1;
            }
            i = j;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out.chars().take(2048).collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut f = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    io::copy(&mut f, &mut hasher).map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn parse_rfc3339_secs(input: &str) -> Option<i64> {
    // Accepts YYYY-MM-DDTHH:MM:SS(.fraction)?Z and numeric offsets.
    let s = input.trim();
    if s.len() < 20 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut secs = days * 86400 + hour * 3600 + minute * 60 + second;
    let tail = &s[19..];
    if let Some(rest) = tail.strip_prefix('.') {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let off = 1 + digits.len();
        let tz = &tail[off..];
        secs += tz_offset(tz)?;
    } else {
        secs += tz_offset(tail)?;
    }
    Some(secs)
}

fn tz_offset(tz: &str) -> Option<i64> {
    if tz.is_empty() || tz == "Z" || tz == "z" {
        return Some(0);
    }
    let sign = if tz.starts_with('+') { 1 } else if tz.starts_with('-') { -1 } else { return None };
    let body = tz.get(1..)?;
    let (h, m) = if let Some((h, m)) = body.split_once(':') {
        (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
    } else if body.len() >= 4 {
        (body[0..2].parse::<i64>().ok()?, body[2..4].parse::<i64>().ok()?)
    } else {
        return None;
    };
    Some(sign * (h * 3600 + m * 60))
}

pub fn capture_timeout(secs: u64, program: &str, args: &[&str]) -> Result<(i32, String, String), String> {
    let secs_s = secs.to_string();
    let mut full: Vec<&str> = vec!["-s", "KILL", &secs_s, program];
    full.extend_from_slice(args);
    let out = Command::new("timeout")
        .args(&full)
        .output()
        .or_else(|_| Command::new(program).args(args).output())
        .map_err(|e| format!("spawn {program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    ))
}

/// Like `capture_timeout`, but feeds `stdin_data` to the child so secrets can
/// be passed through `curl --config -` instead of argv (invisible to `ps`).
pub fn capture_timeout_stdin(
    secs: u64,
    program: &str,
    args: &[&str],
    stdin_data: &[u8],
) -> Result<(i32, String, String), String> {
    use std::process::Stdio;
    let secs_s = secs.to_string();
    let mut full: Vec<&str> = vec!["-s", "KILL", &secs_s, program];
    full.extend_from_slice(args);
    let mut child = Command::new("timeout")
        .args(&full)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .or_else(|_| {
            Command::new(program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        })
        .map_err(|e| format!("spawn {program}: {e}"))?;
    if let Some(mut sin) = child.stdin.take() {
        let _ = sin.write_all(stdin_data);
    }
    let out = child.wait_with_output().map_err(|e| format!("wait {program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    ))
}

/// Copy state from the legacy kernelsu-tailscaled module on first use so an
/// existing device identity (node key / login) can be reused.
pub fn migrate_legacy_state_if_needed() -> Option<String> {
    let target = crate::paths::state_file();
    if target.exists() {
        return None;
    }
    let legacy = crate::paths::legacy_state_file();
    if !legacy.is_file() {
        return None;
    }
    let data = fs::read(&legacy).ok()?;
    if data.is_empty() {
        return None;
    }
    crate::paths::ensure_dirs().ok()?;
    atomic_write(&target, &data, 0o600).ok()?;
    Some(format!("copied legacy state ({}) bytes from {}", data.len(), legacy.display()))
}
