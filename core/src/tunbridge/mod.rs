//! Rust userspace tunnel bridge for `MODE=userspace` (runs as the
//! `nextd _tun-bridge` child mode).
//!
//! Owns one TUN interface (`TUN_NAME`, default `tailscale0`), routes
//! `100.64.0.0/10` (Tailscale's CGNAT range) into it through table 52 /
//! rule 5270, terminates TCP flows with the smoltcp stack and forwards them
//! through the local tailscaled SOCKS5 endpoint (`SOCKS_LISTEN`). UDP
//! datagrams use a SOCKS5 UDP ASSOCIATE session and are relayed as raw IPv4
//! packets. The daemon spawns `current_exe() _tun-bridge` as a supervised
//! child so a bridge crash cannot take `nextd` down with it.

mod socks;
mod tun;

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::socket::tcp::{self, SocketBuffer, State as TcpState};
use smoltcp::time::{Duration as SmolDuration, Instant as SmolInstant};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, Ipv4Address};

/// Shared bridge constants (also exported for status/diagnostics so there is a
/// single source of truth for the route/table/rule/metric values).
pub const ROUTE_CIDR: &str = "100.64.0.0/10";
pub const ROUTE_METRIC: u16 = 5;
pub const ROUTE_TABLE: &str = "52";
pub const RULE_PREF: &str = "5270";
pub const MTU: usize = 1280;
const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 1);
const TCP_BUF: usize = 32768;
const MAX_TCP_FLOWS: usize = 32;
const TCP_PENDING_MAX: usize = 256 * 1024;
const UDP_PENDING_MAX: usize = 32;
const UDP_IDLE_MS: u64 = 120_000;
const DIAL_TIMEOUT_MS: u64 = 10_000;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn log(msg: &str) {
    eprintln!("tsnext-tun: {msg}");
}

/// Eventfd used by pump threads to wake the single poll loop immediately when
/// data or a dial result arrives, replacing the former 5 ms fixed polling.
struct Waker {
    fd: RawFd,
}

impl Waker {
    fn new() -> Result<Arc<Waker>, String> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("eventfd: {}", io::Error::last_os_error()));
        }
        Ok(Arc::new(Waker { fd }))
    }

    fn fd(&self) -> RawFd {
        self.fd
    }

    fn wake(&self) {
        let v: u64 = 1;
        let _ = unsafe { libc::write(self.fd, &v as *const u64 as *const libc::c_void, 8) };
    }

    fn drain(&self) {
        let mut v: u64 = 0;
        loop {
            let n = unsafe { libc::read(self.fd, &mut v as *mut u64 as *mut libc::c_void, 8) };
            if n != 8 {
                break;
            }
        }
    }
}

impl Drop for Waker {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

struct Args {
    tun: String,
    socks: SocketAddr,
    mtu: usize,
    addr: Ipv4Addr,
    route: String,
    metric: u16,
}

/// Entry point for `nextd _tun-bridge`: configuration is read through the same
/// `config::load()` used by the daemon (module.conf fallback, validation and
/// environment overrides are shared).
pub fn main_entry() -> i32 {
    let cfg = match crate::config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("tsnext-tun: config error: {e}");
            return 2;
        }
    };
    let socks: SocketAddr = match cfg.socks_listen.parse() {
        Ok(a) => a,
        Err(_) => {
            eprintln!("tsnext-tun: invalid SOCKS_LISTEN");
            return 2;
        }
    };
    let args = Args {
        tun: cfg.tun_name.clone(),
        socks,
        mtu: MTU,
        addr: TUN_ADDR,
        route: ROUTE_CIDR.to_string(),
        metric: ROUTE_METRIC,
    };
    match run(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("tsnext-tun: fatal: {e}");
            1
        }
    }
}

// ---------------------------------------------------------------------------
// Socket buffer slots
// ---------------------------------------------------------------------------

struct TcpSlot {
    rx: Box<[u8]>,
    tx: Box<[u8]>,
}

struct SlotPool {
    slots: Vec<Option<Box<TcpSlot>>>,
}

impl SlotPool {
    fn new(cap: usize) -> Self {
        SlotPool { slots: (0..cap).map(|_| None).collect() }
    }

    fn alloc(&mut self) -> Option<usize> {
        let idx = self.slots.iter().position(|s| s.is_none())?;
        self.slots[idx] = Some(Box::new(TcpSlot {
            rx: vec![0u8; TCP_BUF].into_boxed_slice(),
            tx: vec![0u8; TCP_BUF].into_boxed_slice(),
        }));
        Some(idx)
    }

    /// Hand out 'static mutable slices for a socket. The borrow checker cannot
    /// track that the slot is freed when the socket is removed from the set, so
    /// the pool guarantees a slot is never handed out twice before `free`.
    fn bufs(&mut self, idx: usize) -> (&'static mut [u8], &'static mut [u8]) {
        let slot: &'static mut TcpSlot =
            unsafe { &mut *(self.slots[idx].as_deref_mut().expect("slot allocated") as *mut TcpSlot) };
        (&mut slot.rx[..], &mut slot.tx[..])
    }

    fn free(&mut self, idx: usize) {
        self.slots[idx] = None;
    }
}

// ---------------------------------------------------------------------------
// TCP flows
// ---------------------------------------------------------------------------

enum Inbound {
    Data(Vec<u8>),
    Eof,
    Error(String),
}

struct Flow {
    handle: SocketHandle,
    slot: usize,
    local: SocketAddrV4,  // presented destination (server side of the app)
    remote: SocketAddrV4, // app source endpoint
    dial_rx: Option<Receiver<Result<TcpStream, String>>>,
    in_rx: Option<Receiver<Inbound>>,
    out_tx: Option<SyncSender<Vec<u8>>>,
    out_retry: Option<Vec<u8>>,
    in_pending: Vec<u8>,
    stop: Arc<AtomicBool>,
    remote_eof: bool,
    app_eof: bool,
    fin_sent: bool,
    dead: bool,
    created_ms: u64,
    last_active_ms: u64,
}

fn spawn_tcp_dial(proxy: SocketAddr, dst: SocketAddrV4, waker: Arc<Waker>) -> Receiver<Result<TcpStream, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = socks::connect_v4(proxy, dst, Duration::from_secs(6));
        let _ = tx.send(result);
        waker.wake();
    });
    rx
}

fn spawn_tcp_pumps(stream: TcpStream, stop: Arc<AtomicBool>, waker: Arc<Waker>) -> Result<(Receiver<Inbound>, SyncSender<Vec<u8>>), String> {
    let mut reader = stream.try_clone().map_err(|e| format!("clone stream: {e}"))?;
    let mut writer = stream;
    reader.set_read_timeout(Some(Duration::from_millis(500))).ok();
    let (in_tx, in_rx) = mpsc::sync_channel::<Inbound>(8);
    let (out_tx, out_rx) = mpsc::sync_channel::<Vec<u8>>(8);

    let stop_r = stop.clone();
    let tx_r = in_tx.clone();
    let wake_r = waker.clone();
    thread::spawn(move || {
        let mut buf = vec![0u8; 16384];
        loop {
            if stop_r.load(Ordering::Relaxed) {
                break;
            }
            match reader.read(&mut buf) {
                Ok(0) => {
                    if tx_r.send(Inbound::Eof).is_ok() {
                        wake_r.wake();
                    }
                    break;
                }
                Ok(n) => {
                    let chunk = buf[..n].to_vec();
                    if tx_r.send(Inbound::Data(chunk)).is_err() {
                        break;
                    }
                    wake_r.wake();
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
                Err(e) => {
                    if tx_r.send(Inbound::Error(e.to_string())).is_ok() {
                        wake_r.wake();
                    }
                    break;
                }
            }
        }
    });

    let stop_w = stop;
    let tx_w = in_tx;
    thread::spawn(move || {
        while let Ok(chunk) = out_rx.recv() {
            if stop_w.load(Ordering::Relaxed) {
                break;
            }
            if writer.write_all(&chunk).is_err() {
                if tx_w.send(Inbound::Error("write failed".into())).is_ok() {
                    waker.wake();
                }
                break;
            }
            // A chunk leaving the bounded out_rx channel frees space for the
            // main loop to retry out_retry / keep draining smoltcp. Without
            // this wakeup a full channel lets the main loop sleep until the
            // peer's ~200 ms persist probe arrives, stalling uploads that end
            // on a partial TCP window (captured: 206 ms gap before window update).
            waker.wake();
        }
        let _ = writer.shutdown(std::net::Shutdown::Write);
    });

    Ok((in_rx, out_tx))
}

// ---------------------------------------------------------------------------
// UDP flows
// ---------------------------------------------------------------------------

struct UdpFlow {
    app: SocketAddrV4,
    dial_rx: Option<Receiver<Result<(socks::UdpAssociation, UdpSocket), String>>>,
    relay: Option<SocketAddr>,
    ctrl: Option<TcpStream>,
    sock: Option<Arc<UdpSocket>>,
    pending: VecDeque<(SocketAddrV4, Vec<u8>)>,
    stop: Arc<AtomicBool>,
    last_active_ms: u64,
    failed: bool,
}

fn udp_reader_loop(sock: Arc<UdpSocket>, relay: SocketAddr, app: SocketAddrV4, tun_fd: RawFd, stop: Arc<AtomicBool>, mtu: usize) {
    sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
    let mut buf = vec![0u8; 65535];
    let mut logged = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if from != relay {
                    continue;
                }
                if let Some((remote, payload)) = socks::decode_udp(&buf[..n]) {
                    if payload.len() + 28 <= mtu {
                        let pkt = tun::build_udp_ipv4(remote, app, payload);
                        if !logged {
                            log(&format!("udp reply {} -> {} ({} bytes)", remote, app, payload.len()));
                            logged = true;
                        }
                        let _ = tun::write_packet(tun_fd, &pkt);
                    }
                }
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
            Err(_) => break,
        }
    }
    unsafe { libc::close(tun_fd) };
}

fn spawn_udp_dial(proxy: SocketAddr, waker: Arc<Waker>) -> Receiver<Result<(socks::UdpAssociation, UdpSocket), String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = (|| {
            let assoc = socks::udp_associate(proxy, Duration::from_secs(5))?;
            let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("udp bind: {e}"))?;
            Ok((assoc, sock))
        })();
        let _ = tx.send(result);
        waker.wake();
    });
    rx
}

// ---------------------------------------------------------------------------
// Main loop
// ---------------------------------------------------------------------------

/// Next relative wakeup deadline in milliseconds (-1 = block until an event).
fn compute_timeout(
    now_ms: u64,
    now: SmolInstant,
    iface: &mut Interface,
    sockets: &SocketSet<'static>,
    flows: &[Flow],
    udp_flows: &[UdpFlow],
) -> i32 {
    let mut best: Option<u64> = None;
    let mut consider = |deadline_ms: u64| {
        let d = deadline_ms.saturating_sub(now_ms);
        best = Some(best.map_or(d, |b| b.min(d)));
    };
    if let Some(delay) = iface.poll_delay(now, sockets) {
        consider(now_ms.saturating_add(delay.total_millis()));
    }
    for f in flows {
        if f.dead {
            continue;
        }
        if f.dial_rx.is_some() {
            consider(f.created_ms.saturating_add(DIAL_TIMEOUT_MS));
            continue;
        }
        // The main loop must not sleep while a socket can make progress: the
        // upload direction (smoltcp drained into the SOCKS channel), queued
        // remote data waiting for smoltcp send-buffer space, an app FIN in
        // CLOSE-WAIT that still needs propagating, or a socket that is ready
        // to be reaped. Without these the loop could wait up to the 60 s
        // keep-alive before handling the state change (previously observed as
        // multi-second stalls on upload completion / idle).
        let sock = sockets.get::<tcp::Socket>(f.handle);
        let st = sock.state();
        let can_drain = sock.can_recv() && f.out_retry.is_none() && f.out_tx.is_some();
        let can_push = !f.in_pending.is_empty() && sock.can_send();
        let need_close = !f.app_eof && st == TcpState::CloseWait && !sock.can_recv();
        let need_cleanup = st == TcpState::Closed || st == TcpState::TimeWait;
        if can_drain || can_push || need_close || need_cleanup {
            consider(now_ms);
        }
    }
    for f in udp_flows {
        if f.failed {
            consider(now_ms);
        } else if f.relay.is_none() {
            consider(f.last_active_ms.saturating_add(10_000));
        } else {
            consider(f.last_active_ms.saturating_add(UDP_IDLE_MS));
        }
    }
    match best {
        Some(d) => d.min(i32::MAX as u64) as i32,
        None => -1,
    }
}

fn run(args: Args) -> Result<(), String> {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_signal as *const () as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        // No SA_RESTART: poll() returns EINTR so a signal exits the loop promptly.
        sa.sa_flags = 0;
        libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
        libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
    }

    let tun = tun::Tun::create(&args.tun, args.mtu)?;
    if let Err(e) = tun::configure_interface(&tun.name, args.addr, args.mtu) {
        return Err(e);
    }
    let route_handle = match tun::add_route(&tun.name, &args.route, args.metric) {
        Ok(h) => h,
        Err(e) => {
            // Closing the TUN fd (Drop) removes the interface and its addresses.
            return Err(e);
        }
    };
    log(&format!(
        "ready tun={} mtu={} addr={} route={} table=52 metric={} socks={}",
        tun.name, args.mtu, args.addr, args.route, args.metric, args.socks
    ));
    let _ = io::stdout().flush();

    let started = Instant::now();
    let mut dev = tun::TunDev::new(tun.fd(), args.mtu);
    let mut iface_cfg = IfaceConfig::new(HardwareAddress::Ip);
    iface_cfg.random_seed = 0x5453_4e58_544e_0001;
    let mut iface = Interface::new(iface_cfg, &mut dev, SmolInstant::from_millis(0));
    iface.update_ip_addrs(|addrs| {
        let _ = addrs.push(IpCidr::new(IpAddress::v4(args.addr.octets()[0], args.addr.octets()[1], args.addr.octets()[2], args.addr.octets()[3]), 32));
    });
    let oct = args.addr.octets();
    let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::new(oct[0], oct[1], oct[2], oct[3]));
    iface.set_any_ip(true);

    let mut sockets: SocketSet<'static> = SocketSet::new(Vec::new());
    let mut pool = SlotPool::new(MAX_TCP_FLOWS);
    let mut flows: Vec<Flow> = Vec::new();
    let mut udp_flows: Vec<UdpFlow> = Vec::new();
    let mut udp_failed_at: Option<u64> = None;
    let mut read_buf = vec![0u8; 2048];
    let mut tcp_tmp = vec![0u8; 16384];
    let mut incoming: Vec<Inbound> = Vec::with_capacity(16);
    let waker = Waker::new()?;

    loop {
        if STOP.load(Ordering::Relaxed) {
            break;
        }
        let now_ms = started.elapsed().as_millis() as u64;
        let now = SmolInstant::from_millis(now_ms as i64);

        // 1. Sleep until TUN readability, a channel wakeup (eventfd) or the
        //    next protocol/dial/idle deadline. No periodic idle polling.
        let timeout_ms = compute_timeout(now_ms, now, &mut iface, &sockets, &flows, &udp_flows);
        let mut pfds = [
            libc::pollfd { fd: tun.fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: waker.fd(), events: libc::POLLIN, revents: 0 },
        ];
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, timeout_ms) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                log(&format!("poll: {err}"));
                break;
            }
        }
        if pfds[1].revents & libc::POLLIN != 0 {
            waker.drain();
        }
        // Refresh time after the (possibly long) sleep; using the pre-poll
        // timestamp here would backdate new flows/UDP state and trigger false
        // dial timeouts on the first packet after an idle period.
        let now_ms = started.elapsed().as_millis() as u64;
        let now = SmolInstant::from_millis(now_ms as i64);

        // 2. Read packets from TUN: create TCP flows on SYN, feed TCP to smoltcp,
        //    forward UDP through the SOCKS5 association.
        for _ in 0..128 {
            let n = match tun.read_packet(&mut read_buf) {
                Ok(Some(n)) => n,
                Ok(None) => break,
                Err(e) => {
                    log(&e);
                    return Err(e);
                }
            };
            let pkt = &read_buf[..n];
            let Some(ip) = tun::parse_ipv4(pkt) else { continue };
            match ip.proto {
                tun::PROTO_TCP => {
                    if let Some(t) = tun::parse_tcp(pkt, &ip) {
                        if t.flags & tun::TCP_SYN != 0 && t.flags & tun::TCP_ACK == 0 {
                            let known = flows.iter().any(|f| f.local == t.dst && f.remote == t.src);
                            if !known && flows.len() < MAX_TCP_FLOWS {
                                if let Some(slot) = pool.alloc() {
                                    let (rx_buf, tx_buf) = pool.bufs(slot);
                                    let mut sock = tcp::Socket::new(SocketBuffer::new(rx_buf), SocketBuffer::new(tx_buf));
                                    sock.set_keep_alive(Some(SmolDuration::from_secs(60)));
                                    sock.set_timeout(Some(SmolDuration::from_secs(600)));
                                    if sock.listen(t.dst).is_ok() {
                                        let handle = sockets.add(sock);
                                        let dial_rx = spawn_tcp_dial(args.socks, t.dst, waker.clone());
                                        flows.push(Flow {
                                            handle,
                                            slot,
                                            local: t.dst,
                                            remote: t.src,
                                            dial_rx: Some(dial_rx),
                                            in_rx: None,
                                            out_tx: None,
                                            out_retry: None,
                                            in_pending: Vec::new(),
                                            stop: Arc::new(AtomicBool::new(false)),
                                            remote_eof: false,
                                            app_eof: false,
                                            fin_sent: false,
                                            dead: false,
                                            created_ms: now_ms,
                                            last_active_ms: now_ms,
                                        });
                                    } else {
                                        pool.free(slot);
                                    }
                                }
                            }
                        }
                    }
                    dev.push_rx(pkt.to_vec());
                }
                tun::PROTO_UDP => {
                    let Some((src, dst, payload)) = tun::parse_udp(pkt, &ip) else { continue };
                    if !udp_flows.iter().any(|f| f.app == src) {
                        if let Some(t) = udp_failed_at {
                            if now_ms.saturating_sub(t) < 30_000 {
                                continue;
                            }
                        }
                        log(&format!("udp flow {} -> {}:{}", src, dst.ip(), dst.port()));
                        udp_flows.push(UdpFlow {
                            app: src,
                            dial_rx: Some(spawn_udp_dial(args.socks, waker.clone())),
                            relay: None,
                            ctrl: None,
                            sock: None,
                            pending: VecDeque::new(),
                            stop: Arc::new(AtomicBool::new(false)),
                            last_active_ms: now_ms,
                            failed: false,
                        });
                    }
                    if let Some(flow) = udp_flows.iter_mut().find(|f| f.app == src) {
                        flow.last_active_ms = now_ms;
                        if let (Some(sock), Some(relay)) = (&flow.sock, flow.relay) {
                            let enc = socks::encode_udp(dst, payload);
                            let _ = sock.send_to(&enc, relay);
                        } else if flow.pending.len() < UDP_PENDING_MAX {
                            flow.pending.push_back((dst, payload.to_vec()));
                        }
                    }
                }
                _ => {}
            }
        }

        // 3. TCP flows: dial results, inbound channels.
        let mut remove: Vec<usize> = Vec::new();
        for i in 0..flows.len() {
            let dial_msg = flows[i].dial_rx.as_ref().map(|rx| rx.try_recv());
            match dial_msg {
                Some(Ok(Ok(stream))) => {
                    flows[i].dial_rx = None;
                    match spawn_tcp_pumps(stream, flows[i].stop.clone(), waker.clone()) {
                        Ok((in_rx, out_tx)) => {
                            flows[i].in_rx = Some(in_rx);
                            flows[i].out_tx = Some(out_tx);
                            flows[i].last_active_ms = now_ms;
                        }
                        Err(e) => {
                            log(&format!("pump setup failed: {e}"));
                            flows[i].dead = true;
                        }
                    }
                }
                Some(Ok(Err(e))) => {
                    log(&format!("tcp dial {} failed: {e}", flows[i].local));
                    flows[i].dial_rx = None;
                    flows[i].dead = true;
                }
                Some(Err(TryRecvError::Disconnected)) => {
                    flows[i].dial_rx = None;
                    flows[i].dead = true;
                }
                _ => {}
            }

            incoming.clear();
            if flows[i].in_pending.len() < TCP_PENDING_MAX {
                if let Some(rx) = &flows[i].in_rx {
                    loop {
                        match rx.try_recv() {
                            Ok(m) => {
                                incoming.push(m);
                                if incoming.len() >= 16 {
                                    break;
                                }
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => {
                                incoming.push(Inbound::Eof);
                                break;
                            }
                        }
                    }
                }
            }
            for m in incoming.drain(..) {
                match m {
                    Inbound::Data(d) => {
                        if flows[i].in_pending.len() < TCP_PENDING_MAX {
                            flows[i].in_pending.extend_from_slice(&d);
                        }
                        flows[i].last_active_ms = now_ms;
                    }
                    Inbound::Eof => {
                        flows[i].remote_eof = true;
                        flows[i].in_rx = None;
                    }
                    Inbound::Error(e) => {
                        log(&format!("socks stream error {}: {e}", flows[i].local));
                        flows[i].in_rx = None;
                        flows[i].dead = true;
                    }
                }
            }
        }

        // 4. TCP flows: socket state machine and data movement.
        for i in 0..flows.len() {
            if flows[i].dead {
                sockets.get_mut::<tcp::Socket>(flows[i].handle).abort();
                remove.push(i);
                continue;
            }
            if flows[i].dial_rx.is_some() && now_ms.saturating_sub(flows[i].created_ms) > DIAL_TIMEOUT_MS {
                log(&format!(
                    "tcp flow {} timed out before authentication (age {}ms)",
                    flows[i].local,
                    now_ms.saturating_sub(flows[i].created_ms)
                ));
                sockets.get_mut::<tcp::Socket>(flows[i].handle).abort();
                remove.push(i);
                continue;
            }
            let sock = sockets.get_mut::<tcp::Socket>(flows[i].handle);
            let state = sock.state();
            if state == TcpState::Closed {
                remove.push(i);
                continue;
            }
            if state == TcpState::TimeWait {
                remove.push(i);
                continue;
            }
            // remote → app: push into the socket transmit buffer
            while sock.can_send() && !flows[i].in_pending.is_empty() {
                match sock.send_slice(&flows[i].in_pending[..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        flows[i].in_pending.drain(..n);
                        flows[i].last_active_ms = now_ms;
                    }
                    Err(_) => break,
                }
            }
            // App half-closed (FIN): once everything buffered from smoltcp has
            // been handed to the pump, drop the outbound channel so the writer
            // drains queued chunks and shutdown(SHUT_WR) reaches the SOCKS peer.
            if !flows[i].app_eof
                && !flows[i].remote_eof
                && sock.state() == TcpState::CloseWait
                && !sock.can_recv()
                && flows[i].out_retry.is_none()
            {
                flows[i].app_eof = true;
                flows[i].out_tx = None;
            }
            if flows[i].remote_eof && flows[i].in_pending.is_empty() && !flows[i].fin_sent && sock.state() != TcpState::Closed {
                sock.close();
                flows[i].fin_sent = true;
                flows[i].out_tx = None;
            }
            // retry a chunk that hit a full channel
            if let Some(buf) = flows[i].out_retry.take() {
                if let Some(tx) = flows[i].out_tx.as_ref() {
                    match tx.try_send(buf) {
                        Ok(()) => {}
                        Err(TrySendError::Full(b)) => flows[i].out_retry = Some(b),
                        Err(TrySendError::Disconnected(_)) => flows[i].out_tx = None,
                    }
                }
            }
            // app → remote
            loop {
                if flows[i].out_retry.is_some() || flows[i].out_tx.is_none() || !sock.may_recv() {
                    break;
                }
                match sock.recv_slice(&mut tcp_tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        flows[i].last_active_ms = now_ms;
                        let chunk = tcp_tmp[..n].to_vec();
                        let sent = {
                            let tx = flows[i].out_tx.as_ref().unwrap();
                            tx.try_send(chunk)
                        };
                        match sent {
                            Ok(()) => {}
                            Err(TrySendError::Full(v)) => {
                                flows[i].out_retry = Some(v);
                                break;
                            }
                            Err(TrySendError::Disconnected(_)) => {
                                flows[i].out_tx = None;
                                break;
                            }
                        }
                    }
                    Err(tcp::RecvError::Finished) => {
                        if flows[i].in_pending.is_empty() && !flows[i].fin_sent {
                            sock.close();
                            flows[i].fin_sent = true;
                        }
                        flows[i].out_tx = None;
                        break;
                    }
                    Err(tcp::RecvError::InvalidState) => {
                        flows[i].out_tx = None;
                        break;
                    }
                }
            }
        }
        if !remove.is_empty() {
            remove.sort_unstable();
            remove.dedup();
            for &i in remove.iter().rev() {
                let f = flows.remove(i);
                f.stop.store(true, Ordering::Relaxed);
                let _ = sockets.remove(f.handle);
                pool.free(f.slot);
            }
        }

        // 5. UDP associations: dial results, pending flush, idle cleanup.
        let mut udp_remove: Vec<usize> = Vec::new();
        for i in 0..udp_flows.len() {
            let dial_msg = udp_flows[i].dial_rx.as_ref().map(|rx| rx.try_recv());
            if let Some(Ok(Ok((assoc, sock)))) = dial_msg {
                udp_flows[i].dial_rx = None;
                let relay = assoc.relay;
                let sock = Arc::new(sock);
                let stop = udp_flows[i].stop.clone();
                let app = udp_flows[i].app;
                match tun.dup_fd() {
                    Ok(fd) => {
                        let sf = sock.clone();
                        let mtu = args.mtu;
                        thread::spawn(move || udp_reader_loop(sf, relay, app, fd, stop, mtu));
                    }
                    Err(e) => {
                        log(&format!("udp reader fd: {e}"));
                        udp_flows[i].failed = true;
                    }
                }
                while let Some((dst, payload)) = udp_flows[i].pending.pop_front() {
                    let enc = socks::encode_udp(dst, &payload);
                    let _ = sock.send_to(&enc, relay);
                }
                log(&format!("udp associate ready for {}, relay {}", app, relay));
                udp_flows[i].relay = Some(relay);
                udp_flows[i].ctrl = Some(assoc.ctrl);
                udp_flows[i].sock = Some(sock);
                udp_failed_at = None;
            } else if let Some(Ok(Err(e))) = dial_msg {
                log(&format!("udp associate failed: {e}"));
                udp_failed_at = Some(now_ms);
                udp_flows[i].dial_rx = None;
                udp_flows[i].failed = true;
            } else if let Some(Err(TryRecvError::Disconnected)) = dial_msg {
                udp_flows[i].dial_rx = None;
                udp_flows[i].failed = true;
            }
            if udp_flows[i].failed || now_ms.saturating_sub(udp_flows[i].last_active_ms) > UDP_IDLE_MS {
                udp_remove.push(i);
            }
        }
        if !udp_remove.is_empty() {
            udp_remove.sort_unstable();
            udp_remove.dedup();
            for &i in udp_remove.iter().rev() {
                let f = udp_flows.remove(i);
                f.stop.store(true, Ordering::Relaxed);
            }
        }

        // 6. Drive smoltcp (handshakes, ACKs, retransmits, packets to TUN).
        let poll_now = SmolInstant::from_millis(started.elapsed().as_millis() as i64);
        iface.poll(poll_now, &mut dev, &mut sockets);
    }

    for f in flows.iter() {
        f.stop.store(true, Ordering::Relaxed);
    }
    for f in udp_flows.iter() {
        f.stop.store(true, Ordering::Relaxed);
    }
    tun::del_route(&route_handle);
    log("stopped");
    Ok(())
}
