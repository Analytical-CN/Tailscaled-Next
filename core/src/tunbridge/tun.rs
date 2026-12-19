//! Linux/Android TUN device plumbing and raw IPv4 packet helpers.
//!
//! The bridge creates one non-persistent TUN interface (IFF_TUN | IFF_NO_PI)
//! per userspace-mode session. Closing the file descriptor destroys the
//! interface and, with it, every route that points at it.

use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::RawFd;
use std::process::Command;

use smoltcp::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

const TUNSETIFF: libc::c_ulong = 0x4004_54ca;
const IFF_TUN: i16 = 0x0001;
const IFF_NO_PI: i16 = 0x1000;

#[repr(C)]
struct IfReq {
    name: [u8; 16],
    flags: i16,
    _pad: [u8; 22],
}

pub struct Tun {
    fd: RawFd,
    pub name: String,
}

impl Tun {
    /// Open /dev/net/tun and attach a fresh non-persistent interface.
    pub fn create(name: &str, _mtu: usize) -> Result<Tun, String> {
        if name.is_empty() || name.len() > 15 {
            return Err("invalid TUN name".into());
        }
        let path = b"/dev/net/tun\0";
        let fd = unsafe { libc::open(path.as_ptr() as *const libc::c_char, libc::O_RDWR | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!("open /dev/net/tun: {}", io::Error::last_os_error()));
        }
        let mut ifr = IfReq {
            name: [0u8; 16],
            flags: IFF_TUN | IFF_NO_PI,
            _pad: [0u8; 22],
        };
        ifr.name[..name.len()].copy_from_slice(name.as_bytes());
        let rc = unsafe { libc::ioctl(fd, TUNSETIFF as _, &mut ifr) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(format!("ioctl TUNSETIFF {name}: {err}"));
        }
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(format!("fcntl O_NONBLOCK: {err}"));
        }
        Ok(Tun { fd, name: name.to_string() })
    }

    pub fn fd(&self) -> RawFd {
        self.fd
    }

    pub fn dup_fd(&self) -> Result<RawFd, String> {
        let fd = unsafe { libc::fcntl(self.fd, libc::F_DUPFD_CLOEXEC, 0) };
        if fd < 0 {
            return Err(format!("dup tun fd: {}", io::Error::last_os_error()));
        }
        Ok(fd)
    }

    /// Read one packet. Ok(None) means "nothing queued right now".
    pub fn read_packet(&self, buf: &mut [u8]) -> Result<Option<usize>, String> {
        loop {
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n >= 0 {
                return Ok(Some(n as usize));
            }
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::WouldBlock => return Ok(None),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(format!("tun read: {err}")),
            }
        }
    }
}

impl Drop for Tun {
    fn drop(&mut self) {
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
        }
    }
}

/// Best-effort single-packet write through a TUN fd.
pub fn write_packet(fd: RawFd, data: &[u8]) -> io::Result<()> {
    loop {
        let n = unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) };
        if n >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => {
                // Never drop a packet on a full TUN queue: smoltcp assumes the
                // TxToken consumed it, so dropping forces an RTO retransmit
                // or loses a FIN/ACK. Wait for writability instead.
                let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
                if rc > 0 {
                    continue;
                }
                if rc < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(io::Error::new(io::ErrorKind::TimedOut, "tun write queue full"));
            }
            _ => return Err(err),
        }
    }
}

// ---------------------------------------------------------------------------
// Raw IPv4 helpers
// ---------------------------------------------------------------------------

pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

pub struct Ipv4Meta {
    pub proto: u8,
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub payload: usize,
    pub end: usize,
}

/// Parse a raw IPv4 packet. `None` for anything that is not a complete,
/// unfragmented IPv4 packet.
pub fn parse_ipv4(pkt: &[u8]) -> Option<Ipv4Meta> {
    if pkt.len() < 20 || (pkt[0] >> 4) != 4 {
        return None;
    }
    let ihl = ((pkt[0] & 0x0f) as usize) * 4;
    if ihl < 20 || pkt.len() < ihl {
        return None;
    }
    let total = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let end = total.min(pkt.len());
    if end < ihl {
        return None;
    }
    // Drop fragments: MF flag or non-zero fragment offset.
    let frag = u16::from_be_bytes([pkt[6], pkt[7]]);
    if frag & 0x3fff != 0 {
        return None;
    }
    Some(Ipv4Meta {
        proto: pkt[9],
        src: Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]),
        dst: Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]),
        payload: ihl,
        end,
    })
}

pub struct TcpMeta {
    pub src: SocketAddrV4,
    pub dst: SocketAddrV4,
    pub flags: u8,
}

pub const TCP_SYN: u8 = 0x02;
pub const TCP_ACK: u8 = 0x10;

pub fn parse_tcp(pkt: &[u8], ip: &Ipv4Meta) -> Option<TcpMeta> {
    let t = &pkt[ip.payload..ip.end];
    if t.len() < 20 {
        return None;
    }
    let doff = ((t[12] >> 4) as usize) * 4;
    if doff < 20 || t.len() < doff {
        return None;
    }
    Some(TcpMeta {
        src: SocketAddrV4::new(ip.src, u16::from_be_bytes([t[0], t[1]])),
        dst: SocketAddrV4::new(ip.dst, u16::from_be_bytes([t[2], t[3]])),
        flags: t[13],
    })
}

/// Extract the UDP payload as (source, destination, payload).
pub fn parse_udp<'a>(pkt: &'a [u8], ip: &Ipv4Meta) -> Option<(SocketAddrV4, SocketAddrV4, &'a [u8])> {
    let u = &pkt[ip.payload..ip.end];
    if u.len() < 8 {
        return None;
    }
    let len = u16::from_be_bytes([u[4], u[5]]) as usize;
    if len < 8 || len > u.len() {
        return None;
    }
    let src = SocketAddrV4::new(ip.src, u16::from_be_bytes([u[0], u[1]]));
    let dst = SocketAddrV4::new(ip.dst, u16::from_be_bytes([u[2], u[3]]));
    Some((src, dst, &u[8..len]))
}

fn ip_checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < header.len() {
        sum += u16::from_be_bytes([header[i], header[i + 1]]) as u32;
        i += 2;
    }
    if i < header.len() {
        sum += (header[i] as u32) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Build an IPv4/UDP packet. The UDP checksum is left as zero, which is valid
/// for IPv4 (RFC 768).
pub fn build_udp_ipv4(src: SocketAddrV4, dst: SocketAddrV4, payload: &[u8]) -> Vec<u8> {
    let total = 20 + 8 + payload.len();
    let mut pkt = vec![0u8; total];
    pkt[0] = 0x45;
    pkt[1] = 0;
    pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    pkt[4..6].copy_from_slice(&(rand_u16()).to_be_bytes());
    pkt[6] = 0x40; // DF
    pkt[8] = 64; // TTL
    pkt[9] = PROTO_UDP;
    pkt[12..16].copy_from_slice(&src.ip().octets());
    pkt[16..20].copy_from_slice(&dst.ip().octets());
    let csum = ip_checksum(&pkt[..20]);
    pkt[10..12].copy_from_slice(&csum.to_be_bytes());
    let ulen = (8 + payload.len()) as u16;
    pkt[20..22].copy_from_slice(&src.port().to_be_bytes());
    pkt[22..24].copy_from_slice(&dst.port().to_be_bytes());
    pkt[24..26].copy_from_slice(&ulen.to_be_bytes());
    // checksum stays 0
    pkt[28..].copy_from_slice(payload);
    pkt
}

fn rand_u16() -> u16 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0x5a17);
    let v = COUNTER.fetch_add(0x9e37, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    (v ^ t) as u16
}

// ---------------------------------------------------------------------------
// smoltcp device adapter
// ---------------------------------------------------------------------------

pub struct TunDev {
    tx_fd: RawFd,
    mtu: usize,
    pub rx: VecDeque<Vec<u8>>,
    pub tx_drops: u64,
}

impl TunDev {
    pub fn new(tx_fd: RawFd, mtu: usize) -> Self {
        TunDev { tx_fd, mtu, rx: VecDeque::new(), tx_drops: 0 }
    }

    pub fn push_rx(&mut self, pkt: Vec<u8>) {
        // Bound the queue so a stuck socket cannot grow without limit.
        if self.rx.len() < 1024 {
            self.rx.push_back(pkt);
        }
    }
}

pub struct TunRx {
    data: Vec<u8>,
}

impl RxToken for TunRx {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.data)
    }
}

pub struct TunTx {
    fd: RawFd,
}

impl TxToken for TunTx {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let out = f(&mut buf);
        let _ = write_packet(self.fd, &buf);
        out
    }
}

impl Device for TunDev {
    type RxToken<'a> = TunRx;
    type TxToken<'a> = TunTx;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        self.rx.pop_front().map(|data| (TunRx { data }, TunTx { fd: self.tx_fd }))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(TunTx { fd: self.tx_fd })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps.max_burst_size = None;
        caps.checksum = ChecksumCapabilities::default();
        caps
    }
}

// ---------------------------------------------------------------------------
// Interface / route configuration via the platform `ip` tool
// ---------------------------------------------------------------------------

fn ip_bin() -> &'static str {
    for p in ["/system/bin/ip", "/system/xbin/ip", "/sbin/ip"] {
        if std::path::Path::new(p).exists() {
            return p;
        }
    }
    "ip"
}

fn run_ip(args: &[&str]) -> Result<String, String> {
    let out = Command::new(ip_bin())
        .args(args)
        .output()
        .map_err(|e| format!("run ip {}: {e}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!("ip {} failed ({}): {err}", args.join(" "), out.status))
    }
}

pub fn configure_interface(name: &str, addr: Ipv4Addr, mtu: usize) -> Result<(), String> {
    let mtu_s = mtu.to_string();
    let cidr = format!("{addr}/32");
    run_ip(&["link", "set", "dev", name, "mtu", &mtu_s])?;
    run_ip(&["addr", "add", &cidr, "dev", name])?;
    run_ip(&["link", "set", "dev", name, "up"])?;
    Ok(())
}

/// Android assigns per-network fwmarks whose routing rules (priority 16000+)
/// run before the main table, so a main-table route is bypassed by app
/// traffic. Tailscale itself uses table 52 with rule priority 5270; the bridge
/// reuses the same table/rule pair while it is active in userspace mode.

pub struct RouteHandle {
    cidr: String,
    dev: String,
    metric: u16,
    added_rule: bool,
}

fn rule_present() -> bool {
    match run_ip(&["rule", "show"]) {
        Ok(out) => out
            .lines()
            .any(|l| l.trim_start().starts_with(&format!("{}:", super::RULE_PREF)) && l.contains(&format!("lookup {}", super::ROUTE_TABLE))),
        Err(_) => false,
    }
}

pub fn add_route(name: &str, cidr: &str, metric: u16) -> Result<RouteHandle, String> {
    let mut added_rule = false;
    if !rule_present() {
        run_ip(&["rule", "add", "pref", super::RULE_PREF, "lookup", super::ROUTE_TABLE])?;
        added_rule = true;
    }
    let metric_s = metric.to_string();
    // Never `replace`: an existing route for the prefix belongs to someone
    // else and must not be hijacked. Main-table route is also kept as a
    // fallback for environments without Android's per-network rules.
    let res = run_ip(&["route", "add", cidr, "dev", name, "table", super::ROUTE_TABLE, "metric", &metric_s]);
    if let Err(e) = res {
        if added_rule {
            let _ = run_ip(&["rule", "del", "pref", super::RULE_PREF]);
        }
        return Err(e);
    }
    Ok(RouteHandle { cidr: cidr.to_string(), dev: name.to_string(), metric, added_rule })
}

pub fn del_route(handle: &RouteHandle) {
    let metric_s = handle.metric.to_string();
    let _ = run_ip(&["route", "del", &handle.cidr, "dev", &handle.dev, "table", super::ROUTE_TABLE, "metric", &metric_s]);
    if handle.added_rule {
        let _ = run_ip(&["rule", "del", "pref", super::RULE_PREF]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ipv4_tcp_syn() {
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = PROTO_TCP;
        pkt[12..16].copy_from_slice(&[100, 100, 100, 1]);
        pkt[16..20].copy_from_slice(&[100, 64, 1, 2]);
        pkt[20..22].copy_from_slice(&40000u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&443u16.to_be_bytes());
        pkt[32] = 0x50; // data offset 5
        pkt[33] = TCP_SYN;
        let ip = parse_ipv4(&pkt).unwrap();
        assert_eq!(ip.proto, PROTO_TCP);
        assert_eq!(ip.dst, Ipv4Addr::new(100, 64, 1, 2));
        let tcp = parse_tcp(&pkt, &ip).unwrap();
        assert_eq!(tcp.src, SocketAddrV4::new(Ipv4Addr::new(100, 100, 100, 1), 40000));
        assert_eq!(tcp.dst, SocketAddrV4::new(Ipv4Addr::new(100, 64, 1, 2), 443));
        assert_eq!(tcp.flags & TCP_SYN, TCP_SYN);
        assert_eq!(tcp.flags & TCP_ACK, 0);
    }

    #[test]
    fn rejects_fragments_and_v6() {
        let mut pkt = vec![0u8; 20];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&20u16.to_be_bytes());
        pkt[6..8].copy_from_slice(&0x2000u16.to_be_bytes());
        assert!(parse_ipv4(&pkt).is_none());
        pkt[0] = 0x60;
        assert!(parse_ipv4(&pkt).is_none());
    }

    #[test]
    fn udp_packet_roundtrip_and_checksum() {
        let src = SocketAddrV4::new(Ipv4Addr::new(100, 64, 0, 9), 53);
        let dst = SocketAddrV4::new(Ipv4Addr::new(100, 100, 100, 1), 40000);
        let pkt = build_udp_ipv4(src, dst, b"hello");
        assert_eq!(pkt[0], 0x45);
        assert_eq!(pkt[9], PROTO_UDP);
        // Recompute and verify the IPv4 header checksum.
        let mut sum = 0u32;
        for c in pkt[..20].chunks(2) {
            sum += u16::from_be_bytes([c[0], c[1]]) as u32;
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        assert_eq!(sum as u16, 0xffff);
        let ip = parse_ipv4(&pkt).unwrap();
        let (s, d, payload) = parse_udp(&pkt, &ip).unwrap();
        assert_eq!(s, src);
        assert_eq!(d, dst);
        assert_eq!(payload, b"hello");
    }
}
