use std::ffi::{CStr, CString};
use std::fs;

/// True when the kernel knows an interface with this name.
pub fn iface_exists(name: &str) -> bool {
    let Ok(cname) = CString::new(name) else { return false };
    unsafe { libc::if_nametoindex(cname.as_ptr()) != 0 }
}

/// Collect IP address strings for an interface using getifaddrs. Cheap (one
/// syscall sequence) compared with shelling out to `ip -o address`.
pub fn iface_addrs(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
        return out;
    }
    let mut cur = ifap;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
            let ifname = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy();
            if ifname == name {
                let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
                match family {
                    libc::AF_INET => {
                        let addr = unsafe { (*((ifa.ifa_addr as *const libc::sockaddr_in))).sin_addr };
                        let b = addr.s_addr.to_ne_bytes();
                        out.push(format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]));
                    }
                    libc::AF_INET6 => {
                        let addr = unsafe { (*((ifa.ifa_addr as *const libc::sockaddr_in6))).sin6_addr };
                        let b = addr.s6_addr;
                        let groups: Vec<String> = (0..8)
                            .map(|i| format!("{:x}", u16::from_be_bytes([b[i * 2], b[i * 2 + 1]])))
                            .collect();
                        out.push(groups.join(":"));
                    }
                    _ => {}
                }
            }
        }
        cur = unsafe { (*cur).ifa_next };
    }
    unsafe { libc::freeifaddrs(ifap) };
    out
}

fn parse_listening_port(text: &str, port: u16, loopback_only: bool) -> bool {
    let needle_port = format!(":{port:04X}");
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let local = cols[1];
        let state = cols[3];
        if state == "0A" && local.ends_with(&needle_port) && (!loopback_only || local.starts_with("0100007F")) {
            return true;
        }
    }
    false
}

/// Detect a loopback IPv4 listener via /proc/net/tcp (no probe connection, so
/// a stopped web panel costs nothing to report).
pub fn tcp_listening(port: u16) -> bool {
    let Ok(text) = fs::read_to_string("/proc/net/tcp") else { return false };
    parse_listening_port(&text, port, true)
}

/// True when a TCP listener exists on `port` on any address: IPv4 listeners
/// appear in /proc/net/tcp and IPv6 (including v4-mapped, as adbd uses) in
/// /proc/net/tcp6. Used for adbd maintenance without shelling out.
pub fn tcp_listening_any(port: u16) -> bool {
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .any(|p| fs::read_to_string(p).map(|t| parse_listening_port(&t, port, false)).unwrap_or(false))
}

pub fn package_installed(pkg: &str) -> bool {
    for root in ["/data/app", "/system/app", "/product/app"] {
        if let Ok(rd) = fs::read_dir(root) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let path = entry.path();
                if name.starts_with(pkg) && path.join("base.apk").exists() {
                    return true;
                }
                if path.is_dir() {
                    if let Ok(inner) = fs::read_dir(&path) {
                        for e2 in inner.flatten() {
                            let n2 = e2.file_name().to_string_lossy().to_string();
                            if n2.starts_with(pkg) && e2.path().join("base.apk").exists() {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}


#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000 1021 0 12345 1 0 100 0 0 10 0\n   1: 00000000:14EA 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 23456 1 0 100 0 0 10 0\n";

    #[test]
    fn parse_listening_port_v4_any_vs_loopback() {
        assert!(parse_listening_port(SAMPLE, 8080, true));
        assert!(parse_listening_port(SAMPLE, 8080, false));
        assert!(parse_listening_port(SAMPLE, 5354, false));
        assert!(!parse_listening_port(SAMPLE, 5354, true));
        assert!(!parse_listening_port(SAMPLE, 5355, false));
    }

    #[test]
    fn parse_listening_port_v6() {
        let t = "  sl  local_address                         remote_address                        st\n   0: 00000000000000000000000000000000:14EA 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 1 1 0 100 0 0 10 0\n";
        assert!(parse_listening_port(t, 5354, false));
        assert!(!parse_listening_port(t, 5355, false));
        // Non-LISTEN state (ESTABLISHED = 01) must not count.
        let est = t.replace(" 0A ", " 01 ");
        assert!(!parse_listening_port(&est, 5354, false));
    }
}
