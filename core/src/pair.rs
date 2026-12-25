//! Cross-account device-share helpers (`pair-*`).
//!
//! Tailscale only lets user-owned credentials create device-share invites
//! (OAuth clients get `400 API access token must be user-owned`), so the share
//! side optionally stores a user API token (`tskey-api-`, 0600) and calls the
//! public API with it. The token is passed to `curl --config -` through stdin,
//! never argv; it is never written to logs or status. Without a token the UI
//! falls back to opening the Tailscale admin page in the login helper WebView.
//!
//! `inviteUrl` is treated as a password: returned once on stdout only.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

use crate::paths;
use crate::util;

const API_BASE: &str = "https://api.tailscale.com/api/v2";

pub fn token_file() -> PathBuf {
    paths::cfg_dir().join("pair-token")
}

pub fn token_ready() -> bool {
    util::read_trim(&token_file()).is_some()
}

/// Store or clear the user API token. Never logs the token itself.
pub fn set_token(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t == "clear" || t.is_empty() {
        let _ = fs::remove_file(token_file());
        return Ok("已清除保存的 API token".into());
    }
    if !t.starts_with("tskey-api-")
        || t.len() < 20
        || t.len() > 200
        || t.chars().any(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
    {
        return Err("token 格式无效（应为 tskey-api- 开头的用户 API token）".into());
    }
    util::write_private(&token_file(), format!("{t}\n").as_bytes())
        .map_err(|e| format!("保存 token 失败：{e}"))?;
    Ok("已保存 API token（0600）；可在 Tailscale Keys 页随时撤销".into())
}

fn token() -> Result<String, String> {
    util::read_trim(&token_file())
        .ok_or_else(|| "未保存 API token：请先保存 tskey-api- token，或改用「打开分享页」".to_string())
}

fn curl_bin() -> String {
    if Path::new("/system/bin/curl").exists() {
        "/system/bin/curl".into()
    } else {
        "curl".into()
    }
}

fn api_err(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| body.trim().chars().take(120).collect())
}

/// One API call: returns (HTTP status, body). Token travels via stdin config.
fn api(method: &str, path: &str, body: Option<&str>) -> Result<(u16, String), String> {
    let tok = token()?;
    let cfg = format!("header = \"Authorization: Bearer {tok}\"\n");
    let url = format!("{API_BASE}{path}");
    let mut args: Vec<&str> = vec![
        "-sS",
        "--max-time",
        "30",
        "--config",
        "-",
        "-X",
        method,
        "-w",
        "\n%{http_code}",
    ];
    if let Some(b) = body {
        args.extend(["-H", "Content-Type: application/json", "--data-binary", b]);
    }
    args.push(&url);
    let (code, out, err) = util::capture_timeout_stdin(40, &curl_bin(), &args, cfg.as_bytes())?;
    if code != 0 {
        return Err(format!("请求 Tailscale API 失败（{code}）：{}", util::redact_line(err.trim())));
    }
    let (body_text, status_text) = match out.rsplit_once('\n') {
        Some((b, s)) => (b.to_string(), s.trim()),
        None => (out.clone(), ""),
    };
    let status = status_text.parse::<u16>().unwrap_or(0);
    Ok((status, body_text))
}

fn node_id_from(v: &Value) -> Option<String> {
    let node = v.get("nodeId");
    if let Some(s) = node.and_then(Value::as_str) {
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(n) = node.and_then(Value::as_i64) {
        return Some(n.to_string());
    }
    v.get("id").and_then(Value::as_str).map(String::from)
}

/// Match this device in the tailnet device list by its node public key.
pub fn device_id() -> Result<String, String> {
    let st = crate::localapi::status(&paths::socket_file(), 600)?;
    let node_key = st
        .get("Self")
        .and_then(|s| s.get("PublicKey"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if node_key.is_empty() {
        return Err("无法读取本机节点公钥".into());
    }
    let (status, body) = api("GET", "/tailnet/-/devices", None)?;
    if status != 200 {
        return Err(format!("读取设备列表失败（HTTP {status}）：{}", api_err(&body)));
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| "设备列表响应格式无效".to_string())?;
    let devs = v.get("devices").and_then(Value::as_array).cloned().unwrap_or_default();
    for d in devs {
        if d.get("nodeKey").and_then(Value::as_str) == Some(node_key) {
            if let Some(id) = node_id_from(&d) {
                return Ok(id);
            }
        }
    }
    Err("在 tailnet 设备列表中找不到本机（确认 token 属于当前 tailnet）".into())
}

fn valid_email(e: &str) -> bool {
    e.len() <= 254
        && e.contains('@')
        && e.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '@'))
}

/// Create a share invite. With `email` Tailscale sends the mail; without it the
/// returned `inviteUrl` is shown once for manual sharing.
pub fn share(email: Option<&str>) -> Result<Value, String> {
    let email = email.map(str::trim).filter(|s| !s.is_empty());
    if let Some(e) = email {
        if !valid_email(e) {
            return Err("邮箱格式无效".into());
        }
    }
    let id = device_id()?;
    let payload = match email {
        Some(e) => format!("[{{\"email\":\"{e}\"}}]"),
        None => "[{}]".to_string(),
    };
    let (status, body) = api("POST", &format!("/device/{id}/device-invites"), Some(&payload))?;
    if status != 200 && status != 201 {
        return Err(format!("创建邀请失败（HTTP {status}）：{}", api_err(&body)));
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| "创建邀请响应格式无效".to_string())?;
    let inv = v.as_array().and_then(|a| a.first()).cloned().unwrap_or(Value::Null);
    let url = inv.get("inviteUrl").and_then(Value::as_str).unwrap_or("");
    if url.is_empty() {
        return Err("响应中没有 inviteUrl".into());
    }
    Ok(json!({
        "inviteUrl": url,
        "inviteId": inv.get("id").cloned().unwrap_or(Value::Null),
        "email": inv.get("email").cloned().unwrap_or(Value::Null),
    }))
}

/// List invites for this device without `inviteUrl` (treated as a secret).
pub fn list_invites() -> Result<Value, String> {
    let id = device_id()?;
    let (status, body) = api("GET", &format!("/device/{id}/device-invites"), None)?;
    if status != 200 {
        return Err(format!("读取邀请列表失败（HTTP {status}）：{}", api_err(&body)));
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| "邀请列表响应格式无效".to_string())?;
    let arr = v.as_array().cloned().unwrap_or_default();
    let out: Vec<Value> = arr
        .iter()
        .map(|x| {
            json!({
                "id": x.get("id").cloned().unwrap_or(Value::Null),
                "email": x.get("email").cloned().unwrap_or(Value::Null),
                "created": x.get("created").cloned().unwrap_or(Value::Null),
                "accepted": x.get("accepted").cloned().unwrap_or(Value::Bool(false)),
                "acceptedBy": x.get("acceptedBy").and_then(|b| b.get("loginName")).cloned().unwrap_or(Value::Null),
                "multiUse": x.get("multiUse").cloned().unwrap_or(Value::Bool(false)),
            })
        })
        .collect();
    Ok(Value::Array(out))
}

/// Revoke an invite (works for pending invites; accepted shares may need the
/// admin console). Uses `DELETE /api/v2/device-invites/{id}` (204).
pub fn revoke(id: &str) -> Result<String, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("邀请 ID 格式无效".into());
    }
    let (status, body) = api("DELETE", &format!("/device-invites/{id}"), None)?;
    if status != 204 && status != 200 {
        return Err(format!("撤销邀请失败（HTTP {status}）：{}", api_err(&body)));
    }
    Ok("已撤销该邀请（已接受的分享若仍可连，请在管理页 Machines → Share 里 Revoke）".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_token_and_email_shapes() {
        assert!(valid_email("a.b+c@example.com"));
        assert!(!valid_email("no-at-sign"));
        assert!(!valid_email("a b@example.com"));
        assert!(!valid_email("a;rm@example.com"));
        assert!(valid_email("x@y"));
    }

    #[test]
    fn token_store_roundtrip_and_validation() {
        let _env_guard = crate::util::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("nextd-pair-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("NEXT_DATA_DIR", &dir);
        assert!(!token_ready());
        assert!(set_token("bogus").is_err());
        assert!(set_token("tskey-api-short").is_err());
        let tok = format!("tskey-api-{}", "A".repeat(24));
        set_token(&tok).unwrap();
        assert!(token_ready());
        assert_eq!(util::read_trim(&token_file()).unwrap(), tok);
        // File must be private (0600).
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(token_file()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        set_token("clear").unwrap();
        assert!(!token_ready());
        let _ = fs::remove_dir_all(&dir);
    }
}
