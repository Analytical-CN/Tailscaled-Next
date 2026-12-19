use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = find_bytes(data, b"\r\n") else { return Err("bad chunk header".into()) };
        let line = std::str::from_utf8(&data[..pos]).map_err(|_| "bad chunk header".to_string())?;
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "bad chunk size".to_string())?;
        data = &data[pos + 2..];
        if size == 0 {
            return Ok(out);
        }
        if data.len() < size + 2 {
            return Err("truncated chunk".into());
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

fn parse_http(resp: &[u8]) -> Result<Vec<u8>, String> {
    let Some(header_end) = find_bytes(resp, b"\r\n\r\n") else {
        return Err("malformed HTTP response".into());
    };
    let head = std::str::from_utf8(&resp[..header_end]).map_err(|_| "malformed HTTP headers".to_string())?;
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("");
    if !status.contains(" 200") {
        return Err(format!("HTTP error: {status}"));
    }
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if k == "content-length" {
                content_length = v.parse().ok();
            }
        }
    }
    let body = &resp[header_end + 4..];
    if chunked {
        return decode_chunked(body);
    }
    if let Some(len) = content_length {
        if body.len() < len {
            return Err("truncated HTTP body".into());
        }
        return Ok(body[..len].to_vec());
    }
    Ok(body.to_vec())
}

/// Minimal HTTP/1.1 GET over the Tailscale unix socket. Avoids forking the Go
/// CLI for every status query (the dominant cost in the shell implementation).
pub fn get(sock: &Path, path: &str, timeout_ms: u64) -> Result<Vec<u8>, String> {
    let mut stream = UnixStream::connect(sock).map_err(|e| format!("connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: local-tailscaled.sock\r\nUser-Agent: tailscaled-next\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).map_err(|e| format!("write: {e}"))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.len() > 4 * 1024 * 1024 {
                    return Err("response too large".into());
                }
            }
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    parse_http(&buf)
}

pub fn status(sock: &Path, timeout_ms: u64) -> Result<Value, String> {
    let bytes = get(sock, "/localapi/v0/status", timeout_ms)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("status JSON: {e}"))
}

pub fn prefs(sock: &Path, timeout_ms: u64) -> Result<Value, String> {
    let bytes = get(sock, "/localapi/v0/prefs", timeout_ms)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("prefs JSON: {e}"))
}

/// Fallback for unusual builds without localapi: bounded CLI invocation.
pub fn status_cli(cli: &Path, sock: &Path, timeout_secs: u64) -> Result<Value, String> {
    let (code, stdout, stderr) = crate::util::capture_timeout(
        timeout_secs,
        cli.to_str().ok_or("bad cli path")?,
        &["--socket", &sock.to_string_lossy(), "--json", "status"],
    )?;
    if code != 0 {
        return Err(format!("tailscale status failed ({code}): {}", stderr.trim()));
    }
    serde_json::from_str(&stdout).map_err(|e| format!("status JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked() {
        let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_http(resp).unwrap(), b"{}");
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert_eq!(parse_http(chunked).unwrap(), b"{}");
        let err = parse_http(b"HTTP/1.1 404 Not Found\r\n\r\n");
        assert!(err.is_err());
    }
}
