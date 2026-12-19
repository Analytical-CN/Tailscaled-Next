//! Minimal SOCKS5 client used by the userspace tunnel bridge.
//!
//! Only loopback SOCKS5 (no authentication) is supported, which is what the
//! tailscaled `--socks5-server` endpoint provides. Two commands are used:
//! CONNECT for TCP flows and UDP ASSOCIATE for datagrams.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::Duration;

const VER: u8 = 5;
const CMD_CONNECT: u8 = 1;
const CMD_UDP_ASSOCIATE: u8 = 3;
const ATYP_IPV4: u8 = 1;
const ATYP_DOMAIN: u8 = 3;
const ATYP_IPV6: u8 = 4;

fn read_exact(stream: &mut TcpStream, buf: &mut [u8]) -> Result<(), String> {
    stream.read_exact(buf).map_err(|e| format!("socks5 read: {e}"))
}

/// Perform the greeting and one request; returns the bound address decoded
/// from the server reply.
fn request(stream: &mut TcpStream, cmd: u8, dst: Option<SocketAddrV4>) -> Result<SocketAddr, String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    stream
        .write_all(&[VER, 1, 0])
        .map_err(|e| format!("socks5 greet: {e}"))?;
    let mut greet = [0u8; 2];
    read_exact(stream, &mut greet)?;
    if greet[0] != VER || greet[1] != 0 {
        return Err(format!("socks5 method rejected (ver={} method={})", greet[0], greet[1]));
    }
    let mut req = vec![VER, cmd, 0];
    match dst {
        Some(v4) => {
            req.push(ATYP_IPV4);
            req.extend_from_slice(&v4.ip().octets());
            req.extend_from_slice(&v4.port().to_be_bytes());
        }
        None => {
            // UDP ASSOCIATE: the client address hint is optional; all-zeroes
            // lets the server accept datagrams from any source.
            req.extend_from_slice(&[ATYP_IPV4, 0, 0, 0, 0, 0, 0]);
        }
    }
    stream.write_all(&req).map_err(|e| format!("socks5 request: {e}"))?;
    let mut head = [0u8; 4];
    read_exact(stream, &mut head)?;
    if head[0] != VER {
        return Err(format!("socks5 bad reply version {}", head[0]));
    }
    if head[1] != 0 {
        return Err(format!("socks5 command rejected (rep={})", head[1]));
    }
    let host: Ipv4Addr = match head[3] {
        ATYP_IPV4 => {
            let mut a = [0u8; 4];
            read_exact(stream, &mut a)?;
            Ipv4Addr::from(a)
        }
        ATYP_IPV6 => {
            let mut a = [0u8; 16];
            read_exact(stream, &mut a)?;
            // The bridge only carries IPv4; an IPv6 bind address is unusable.
            let _ = a;
            return Err("socks5 server bound an IPv6 address".into());
        }
        ATYP_DOMAIN => {
            let mut len = [0u8; 1];
            read_exact(stream, &mut len)?;
            let mut host = vec![0u8; len[0] as usize];
            read_exact(stream, &mut host)?;
            let s = String::from_utf8_lossy(&host).to_string();
            return Err(format!("socks5 server returned a domain bind address ({s}); unsupported"));
        }
        other => return Err(format!("socks5 unknown address type {other}")),
    };
    let mut port = [0u8; 2];
    read_exact(stream, &mut port)?;
    let port = u16::from_be_bytes(port);
    let peer = stream.peer_addr().map_err(|e| e.to_string())?;
    let addr = if host.is_unspecified() {
        // RFC 1928 allows 0.0.0.0 as "use the control connection's address".
        match peer {
            SocketAddr::V4(v4) => SocketAddr::V4(SocketAddrV4::new(*v4.ip(), port)),
            SocketAddr::V6(_v6) => SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)),
        }
    } else {
        SocketAddr::V4(SocketAddrV4::new(host, port))
    };
    stream.set_read_timeout(None).ok();
    stream.set_write_timeout(None).ok();
    Ok(addr)
}

pub fn connect_v4(proxy: SocketAddr, dst: SocketAddrV4, timeout: Duration) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect_timeout(&proxy, timeout).map_err(|e| format!("socks5 dial {proxy}: {e}"))?;
    let _ = stream.set_nodelay(true);
    request(&mut stream, CMD_CONNECT, Some(dst))?;
    Ok(stream)
}

pub struct UdpAssociation {
    pub ctrl: TcpStream,
    pub relay: SocketAddr,
}

/// Open a UDP ASSOCIATE control connection. The returned TCP stream must be
/// kept open for as long as the relay is used.
pub fn udp_associate(proxy: SocketAddr, timeout: Duration) -> Result<UdpAssociation, String> {
    let mut stream = TcpStream::connect_timeout(&proxy, timeout).map_err(|e| format!("socks5 dial {proxy}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let relay = request(&mut stream, CMD_UDP_ASSOCIATE, None)?;
    Ok(UdpAssociation { ctrl: stream, relay })
}

/// Wrap a payload in a SOCKS5 UDP request header (address = IPv4).
pub fn encode_udp(dst: SocketAddrV4, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    out.extend_from_slice(&[0, 0, 0, ATYP_IPV4]);
    out.extend_from_slice(&dst.ip().octets());
    out.extend_from_slice(&dst.port().to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// Parse a SOCKS5 UDP datagram received from the relay.
pub fn decode_udp(pkt: &[u8]) -> Option<(SocketAddrV4, &[u8])> {
    if pkt.len() < 10 || pkt[0] != 0 || pkt[1] != 0 || pkt[2] != 0 || pkt[3] != ATYP_IPV4 {
        return None;
    }
    let ip = Ipv4Addr::new(pkt[4], pkt[5], pkt[6], pkt[7]);
    let port = u16::from_be_bytes([pkt[8], pkt[9]]);
    Some((SocketAddrV4::new(ip, port), &pkt[10..]))
}

#[allow(dead_code)]
fn _unused(_: io::Error) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn udp_header_roundtrip() {
        let dst = SocketAddrV4::new(Ipv4Addr::new(100, 64, 0, 9), 53);
        let enc = encode_udp(dst, b"hello");
        assert_eq!(&enc[..10], &[0, 0, 0, 1, 100, 64, 0, 9, 0, 53]);
        let (got, payload) = decode_udp(&enc).unwrap();
        assert_eq!(got, dst);
        assert_eq!(payload, b"hello");
        assert!(decode_udp(&[0, 0, 1]).is_none());
        // FRAG != 0 must be rejected (we do not implement fragmentation).
        let mut bad = enc.clone();
        bad[2] = 1;
        assert!(decode_udp(&bad).is_none());
    }

    fn mock_server(reply: Vec<u8>) -> (SocketAddr, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut greet = [0u8; 3];
            c.read_exact(&mut greet).unwrap();
            assert_eq!(greet, [5, 1, 0]);
            c.write_all(&[5, 0]).unwrap();
            let mut head = [0u8; 4];
            c.read_exact(&mut head).unwrap();
            let mut rest = match head[3] {
                1 => vec![0u8; 6],
                3 => {
                    let mut l = [0u8; 1];
                    c.read_exact(&mut l).unwrap();
                    vec![0u8; l[0] as usize + 2]
                }
                _ => vec![0u8; 18],
            };
            c.read_exact(&mut rest).unwrap();
            let mut req = head.to_vec();
            req.extend_from_slice(&rest);
            c.write_all(&reply).unwrap();
            c.flush().unwrap();
            req
        });
        (addr, handle)
    }

    #[test]
    fn connect_sends_ipv4_request_and_parses_reply() {
        let reply = vec![5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        let (addr, h) = mock_server(reply);
        let dst = SocketAddrV4::new(Ipv4Addr::new(100, 64, 1, 2), 8080);
        let _stream = connect_v4(addr, dst, Duration::from_secs(2)).unwrap();
        let req = h.join().unwrap();
        assert_eq!(req, vec![5, 1, 0, 1, 100, 64, 1, 2, 0x1f, 0x90]);
    }

    #[test]
    fn udp_associate_uses_control_peer_when_bind_is_unspecified() {
        let reply = vec![5, 0, 0, 1, 0, 0, 0, 0, 0x1f, 0x90];
        let (addr, h) = mock_server(reply);
        let assoc = udp_associate(addr, Duration::from_secs(2)).unwrap();
        assert_eq!(assoc.relay, SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0x1f90)));
        let req = h.join().unwrap();
        assert_eq!(req, vec![5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
        drop(assoc);
    }

    #[test]
    fn connect_rejected_is_error() {
        let reply = vec![5, 5, 0, 1, 0, 0, 0, 0, 0, 0];
        let (addr, h) = mock_server(reply);
        let dst = SocketAddrV4::new(Ipv4Addr::new(100, 64, 1, 2), 80);
        assert!(connect_v4(addr, dst, Duration::from_secs(2)).is_err());
        h.join().unwrap();
    }
}
