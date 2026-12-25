use serde_json::{json, Value};
use std::fs;
use std::time::Instant;

use crate::config::Config;
use crate::paths;
use crate::util;
use crate::{adbd, config, engine, health, localapi, probe};

pub struct Ctx<'a> {
    pub enabled: bool,
    pub wanted: bool,
    pub supervisor_alive: bool,
    pub tailscaled_alive: bool,
    pub backend: Option<&'a str>,
    pub health: &'a [String],
    pub auth_state: &'a str,
    pub auth_enabled: bool,
    pub helper_installed: bool,
    pub auth_attempts: u32,
    pub auth_error: &'a str,
    pub native: bool,
    pub tun_exists: bool,
    pub addrs_ok: bool,
    pub key_expired: bool,
    /// Userspace mode only: the Rust tunnel bridge is alive and its TUN
    /// interface exists. Always true in native mode.
    pub userspace_tun_ok: bool,
}

pub struct Verdict {
    pub verdict: &'static str,
    pub lifecycle: &'static str,
    pub title: &'static str,
    pub detail: String,
    pub hint: &'static str,
}

/// Warnings that are expected on rooted Android when Tailscale tries to read
/// /etc/resolv.conf (which does not exist on Android). The daemon also heals
/// the underlying `accept-dns` preference, so these must not be shown as a
/// connection failure.
pub fn health_is_benign(h: &str) -> bool {
    let l = h.to_ascii_lowercase();
    l.contains("/etc/resolv.conf") || l.contains("fetch the dns configuration")
}

fn health_is_network(h: &str) -> bool {
    let l = h.to_ascii_lowercase();
    [
        "derp",
        "network is unreachable",
        "is having network issues",
        "controller",
        "connection",
        "no route",
        "internet",
        "unreachable",
        "dial",
        "stun",
        "udp",
        "timeout",
    ]
    .iter()
    .any(|k| l.contains(k))
}

pub fn classify(c: &Ctx) -> Verdict {
    let v = |verdict, lifecycle, title, detail: String, hint| Verdict { verdict, lifecycle, title, detail, hint };
    if !c.enabled {
        return v("disabled", "disabled", "模块已禁用", "在模块管理器中启用 Tailscaled Next 后即可恢复服务".into(), "none");
    }
    if !c.wanted {
        return v("stopped", "stopped", "服务已停止", "Tailscale 当前未运行，随时可以重新启动".into(), "start");
    }
    if !c.supervisor_alive && !c.tailscaled_alive {
        return v("daemon-down", "failed", "后台服务未运行", "守护进程与 Tailscale 均未运行，请点“重启服务”恢复".into(), "restart");
    }
    if !c.supervisor_alive {
        return v(
            "degraded",
            "degraded",
            "守护进程未运行",
            "Tailscale 仍在运行，但自愈与自动登录已暂停；请点“重启服务”恢复".into(),
            "restart",
        );
    }
    if !c.tailscaled_alive {
        return v("daemon-down", "failed", "Tailscale 进程未运行", "后台守护正在自动重新启动 Tailscale 服务".into(), "wait");
    }
    let Some(backend) = c.backend else {
        return v("starting", "starting", "正在启动…", "正在等待 Tailscale 完成初始化".into(), "wait");
    };
    match backend {
        "Running" => {
            if c.native && !c.tun_exists {
                return v("degraded", "degraded", "数据通道异常", "Tailscale 已连接，但虚拟网卡尚未就绪，请重启服务".into(), "restart");
            }
            if c.native && !c.addrs_ok {
                return v("degraded", "degraded", "地址未就绪", "Tailscale 已连接，但 Tailscale 地址尚未配置到网卡，请稍候或重启服务".into(), "restart");
            }
            if !c.native && !c.userspace_tun_ok {
                return v(
                    "degraded",
                    "degraded",
                    "转发桥未就绪",
                    "Tailscale 已运行，但用户空间转发桥未接管 Tailscale 网段流量；守护正在自动重试".into(),
                    "wait",
                );
            }
            if let Some(h) = c.health.first() {
                if health_is_network(h) {
                    return v("network-issue", "degraded", "网络连接异常", format!("Tailscale 已运行，但网络检测异常：{h}"), "retry");
                }
                return v("degraded", "degraded", "运行中（有提示）", format!("Tailscale 正在运行，但有需要注意的提示：{h}"), "none");
            }
            v("ok", "running", "运行正常", "已连接到 Tailnet，后台运行中，未占用 VPN 通道".into(), "none")
        }
        "NeedsLogin" => {
            if c.key_expired {
                return v(
                    "login-expired",
                    "degraded",
                    "登录已过期",
                    if c.auth_enabled && c.helper_installed {
                        "设备密钥已到期，后台将自动使用已保存的账户重新登录".into()
                    } else {
                        "设备密钥已到期，请打开登录助手完成一次登录".into()
                    },
                    if c.auth_enabled && c.helper_installed { "wait" } else { "login" },
                );
            }
            if c.auth_state == "attempting" {
                return v("needs-login", "degraded", "正在自动恢复登录…", "正在使用已保存的账户静默重新登录，请稍候".into(), "wait");
            }
            if c.auth_enabled && c.helper_installed && c.auth_state != "failed" && c.auth_attempts < 3 {
                return v("needs-login", "degraded", "登录已过期", "检测到登录会话已过期，后台将自动恢复登录".into(), "wait");
            }
            let detail = if !c.auth_enabled {
                "自动恢复登录已关闭，请打开登录助手或浏览器完成 Tailscale 登录".to_string()
            } else if !c.helper_installed {
                "未安装登录助手，请重新安装模块以启用自动恢复，或手动打开 Tailscale 登录页".to_string()
            } else if !c.auth_error.is_empty() {
                format!("自动登录未成功（{}）。请点“登录”打开登录助手完成一次登录", c.auth_error)
            } else {
                "自动登录未成功，请点“登录”打开登录助手完成一次登录".to_string()
            };
            v("needs-login", "degraded", "需要重新登录", detail, "login")
        }
        "NeedsMachineAuth" => v(
            "needs-machine-auth",
            "degraded",
            "等待管理员批准",
            "此设备需要在 Tailscale 管理控制台批准后才能连接".into(),
            "retry",
        ),
        "Starting" | "NoState" | "Stopped" => v("starting", "starting", "正在启动…", "正在等待 Tailscale 完成初始化".into(), "wait"),
        other => v("unknown", "degraded", "状态未知", format!("收到未识别的 Tailscale 状态：{other}"), "restart"),
    }
}

fn read_auth(runtime: &Value) -> Value {
    if runtime.get("auth").is_some() && runtime["auth"].is_object() {
        return runtime["auth"].clone();
    }
    fs::read_to_string(paths::auth_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

/// Project the Tailscale status `Peer` map into the small, display-only list
/// the WebUI renders: names, reachability and connection path only. Node
/// keys and any other private material are never copied out.
fn project_peers(st: &Value) -> Vec<Value> {
    let Some(map) = st.get("Peer").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<Value> = map
        .values()
        .filter_map(|p| {
            let host = p.get("HostName").and_then(Value::as_str).unwrap_or("").to_string();
            let dns_name = p
                .get("DNSName")
                .and_then(Value::as_str)
                .map(|s| s.trim_end_matches('.').to_string())
                .unwrap_or_default();
            let name = if dns_name.is_empty() { host.clone() } else { dns_name.clone() };
            if name.is_empty() {
                return None;
            }
            let ipv4 = p
                .get("TailscaleIPs")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().filter_map(Value::as_str).find(|s| s.contains('.') && !s.contains(':')))
                .map(String::from);
            let online = p.get("Online").and_then(Value::as_bool).unwrap_or(false);
            let direct = p.get("CurAddr").and_then(Value::as_str).map(|s| !s.is_empty()).unwrap_or(false);
            Some(json!({
                "name": name,
                "host": host,
                "online": online,
                "ipv4": ipv4,
                "direct": direct,
                "relay": p.get("Relay").and_then(Value::as_str).unwrap_or(""),
                "os": p.get("OS").and_then(Value::as_str).unwrap_or(""),
                "lastSeen": p.get("LastSeen").and_then(Value::as_str).unwrap_or(""),
            }))
        })
        .collect();
    out.sort_by(|a, b| {
        let pa = a.get("online").and_then(Value::as_bool).unwrap_or(false);
        let pb = b.get("online").and_then(Value::as_bool).unwrap_or(false);
        pb.cmp(&pa).then_with(|| {
            let na = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
            let nb = b.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
            na.cmp(&nb)
        })
    });
    out
}

/// Coarse problem attribution shown on the status page and in the detailed
/// report: network, DNS, account, engine, config, ADB, starting, unknown or ok.
/// Rules are deliberately simple and conservative: the evidence is only what
/// collect() already gathered (Health text, backend state, diagnostics items).
/// Transport causes (DNS, then network) are checked before account so an
/// offline device that also needs re-login points at the network first; when
/// nothing matches the answer is "unknown" instead of a guess.
#[allow(clippy::too_many_arguments)]
fn diagnose(
    verdict: &str,
    backend: Option<&str>,
    health: &[String],
    key_expired: bool,
    auth_state: &str,
    auth_error: &str,
    helper_installed: bool,
    diagnostics: &[Value],
) -> Value {
    let mk = |cause: &str, label: &str, summary: &str, advice: &str, evidence: Vec<String>| {
        json!({"cause": cause, "label": label, "summary": summary, "advice": advice, "evidence": evidence})
    };
    let codes_of = |codes: &[&str]| -> Vec<String> {
        diagnostics
            .iter()
            .filter(|d| codes.contains(&d.get("code").and_then(Value::as_str).unwrap_or("")))
            .filter_map(|d| d.get("message").and_then(Value::as_str))
            .take(1)
            .map(String::from)
            .collect()
    };
    let has_code = |codes: &[&str]| -> bool {
        diagnostics.iter().any(|d| codes.contains(&d.get("code").and_then(Value::as_str).unwrap_or("")))
    };
    match verdict {
        "disabled" => return mk("none", "已禁用", "模块已禁用", "在模块管理器中启用 Tailscaled Next 后恢复", vec![]),
        "stopped" => return mk("none", "已停止", "服务已停止", "在状态页点「启动服务」", vec![]),
        "ok" => return mk("ok", "正常", "网络、账号与引擎均正常", "", vec![]),
        _ => {}
    }
    if has_code(&["config-invalid"]) {
        return mk("config", "配置", "模块配置无效", "检查模块配置文件后重启服务", codes_of(&["config-invalid"]));
    }
    let engine_codes = [
        "supervisor-down",
        "daemon-stopped",
        "api-unavailable",
        "native-interface-missing",
        "native-address-missing",
        "userspace-bridge-down",
        "userspace-interface-missing",
        "engine-invalid",
    ];
    if has_code(&engine_codes) {
        return mk("engine", "引擎", "Tailscale 引擎或本地服务异常", "点「重启服务」；仍失败时查看详细诊断与日志", codes_of(&engine_codes));
    }
    // DNS before network: resolver failures also contain generic network
    // keywords such as "dial" or "timeout".
    let dns_kw = ["lookup ", "no such host", "server misbehaving", "name resolution", "dns"];
    if let Some(h) = health.iter().find(|h| {
        let l = h.to_ascii_lowercase();
        dns_kw.iter().any(|k| l.contains(k))
    }) {
        return mk("dns", "DNS", "域名解析失败，无法解析 Tailscale 控制面域名", "检查当前 Wi-Fi 的 DNS 或代理设置；恢复后会自动重连", vec![h.clone()]);
    }
    if let Some(h) = health.iter().find(|h| {
        let l = h.to_ascii_lowercase();
        health_is_network(h) || ["x509", "intercepted", "connection refused", "controlplane"].iter().any(|k| l.contains(k))
    }) {
        return mk("network", "网络", "到 Tailscale 控制面的网络连接异常", "检查当前网络、代理或分流是否拦截 controlplane.tailscale.com；恢复后会自动重连", vec![h.clone()]);
    }
    if backend == Some("NeedsMachineAuth") || verdict == "needs-machine-auth" {
        return mk("account", "账号", "设备等待管理员在 Tailscale 后台批准", "在 Tailscale 管理控制台批准这台设备", vec![]);
    }
    if backend == Some("NeedsLogin") || verdict == "login-expired" || verdict == "needs-login" {
        let (summary, advice) = if auth_state == "attempting" {
            ("登录会话已过期，正在自动恢复登录", "稍候；长时间失败请打开登录助手完成一次登录")
        } else if auth_state == "failed" {
            ("自动恢复登录未成功", "打开登录助手完成一次登录；仍失败时查看详细诊断")
        } else if key_expired {
            ("设备密钥已过期，需要重新登录", "打开登录助手或浏览器完成一次登录")
        } else if !helper_installed {
            ("登录会话已过期，且未安装登录助手", "重新安装模块或手动打开登录页")
        } else {
            ("登录会话已过期", "打开登录助手完成一次登录")
        };
        let ev = if auth_error.is_empty() { vec![] } else { vec![auth_error.to_string()] };
        return mk("account", "账号", summary, advice, ev);
    }
    // Device-key expiry without a NeedsLogin backend means the control plane
    // has not caught up yet; still classify as account so the user can re-login.
    if key_expired {
        return mk("account", "账号", "设备密钥已过期，需要重新登录", "打开登录助手或浏览器完成一次登录", vec![]);
    }
    if verdict == "starting" || matches!(backend, None | Some("Starting") | Some("NoState") | Some("Stopped")) {
        return mk("starting", "启动中", "正在等待 Tailscale 连接控制面", "稍候；若长时间停在此处，查看详细诊断里的网络与日志", vec![]);
    }
    let adb_codes = ["adbd-not-listening", "adb-silent-not-ready"];
    if has_code(&adb_codes) {
        return mk("adb", "ADB", "ADB 调试相关配置尚未生效", "稍候，或查看 ADB 页面与详细诊断", codes_of(&adb_codes));
    }
    if has_code(&["upstream-health"]) {
        return mk("unknown", "未归类", "存在 Tailscale 健康提示，但无法自动归类", "点「详细诊断」查看提示原文", codes_of(&["upstream-health"]));
    }
    mk("unknown", "未归类", "当前状态异常但未能自动归类", "点「详细诊断」查看诊断项与日志", vec![])
}

fn adbd_connect_command(ipv4: Option<&str>, port: u16) -> Option<String> {
    ipv4.filter(|s| !s.is_empty()).map(|ip| format!("adb connect {ip}:{port}"))
}

pub fn collect() -> Value {
    let started = Instant::now();
    let now = util::now_secs() as i64;
    let (cfg, config_error) = match config::load() {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(e)),
    };
    let enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
    let runtime: Value = fs::read_to_string(paths::runtime_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let wanted = runtime
        .get("wanted")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| util::read_trim(&paths::wanted_file()).as_deref() != Some("0"));
    let nextd_pid = runtime.get("nextdPid").and_then(Value::as_i64).unwrap_or(0) as i32;
    let mut supervisor_alive = util::pid_alive(nextd_pid);
    if !supervisor_alive {
        if let Some(pid) = util::read_trim(&paths::nextd_pid_file()).and_then(|v| v.parse::<i32>().ok()) {
            supervisor_alive = util::pid_alive(pid);
        }
    }
    let tailscaled_pid = runtime.get("daemonPid").and_then(Value::as_i64).unwrap_or(0) as i32;
    let mut tailscaled_alive = util::pid_alive(tailscaled_pid);
    let tun_bridge_pid = runtime.get("tunBridgePid").and_then(Value::as_i64).unwrap_or(0) as i32;
    let tun_bridge_alive = tun_bridge_pid > 0 && util::pid_alive(tun_bridge_pid);

    let sock = paths::socket_file();
    let mut status_value: Option<Value> = None;
    let mut backend_lookup_error: Option<String> = None;
    if sock.exists() {
        match localapi::status(&sock, 700) {
            Ok(v) => {
                status_value = Some(v);
                if tailscaled_pid == 0 {
                    tailscaled_alive = true;
                }
            }
            Err(e) => {
                backend_lookup_error = Some(e.clone());
                if tailscaled_alive {
                    if let Ok(eng) = engine::select() {
                        match localapi::status_cli(&eng.tailscale, &sock, 2) {
                            Ok(v) => status_value = Some(v),
                            Err(e2) => backend_lookup_error = Some(e2),
                        }
                    }
                }
            }
        }
    }

    let mut backend: Option<String> = None;
    let mut health_list: Vec<String> = Vec::new();
    let mut hostname: Option<String> = None;
    let mut dns_name: Option<String> = None;
    let mut ipv4: Option<String> = None;
    let mut ipv6: Option<String> = None;
    let mut tailnet: Option<String> = None;
    let mut peers_online = 0u64;
    let mut peers_total = 0u64;
    let mut key_expiry: Option<String> = None;
    let mut key_expired = false;
    let mut auth_url_present = false;
    let mut self_ips: Vec<String> = Vec::new();
    let mut peer_list: Vec<Value> = Vec::new();
    if let Some(st) = &status_value {
        backend = st.get("BackendState").and_then(Value::as_str).map(String::from);
        auth_url_present = st.get("AuthURL").and_then(Value::as_str).map(|s| !s.is_empty()).unwrap_or(false);
        if let Some(arr) = st.get("Health").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let cleaned = util::redact_line(s);
                    if cleaned != "[REDACTED sensitive log entry]" {
                        health_list.push(cleaned);
                    } else {
                        health_list.push("[已隐藏敏感提示]".to_string());
                    }
                }
            }
        }
        if let Some(hel) = st.get("Self") {
            hostname = hel.get("HostName").and_then(Value::as_str).map(String::from);
            dns_name = hel.get("DNSName").and_then(Value::as_str).map(|s| s.trim_end_matches('.').to_string());
            if let Some(ips) = hel.get("TailscaleIPs").and_then(Value::as_array) {
                for ip in ips {
                    if let Some(s) = ip.as_str() {
                        self_ips.push(s.to_string());
                        if s.contains('.') && !s.contains(':') && ipv4.is_none() {
                            ipv4 = Some(s.to_string());
                        } else if s.contains(':') && ipv6.is_none() {
                            ipv6 = Some(s.to_string());
                        }
                    }
                }
            }
            key_expiry = hel.get("KeyExpiry").and_then(Value::as_str).map(String::from);
            if let Some(exp) = key_expiry.as_deref().and_then(util::parse_rfc3339_secs) {
                key_expired = exp < now;
            }
        }
        if let Some(t) = st.get("CurrentTailnet") {
            tailnet = t.get("Name").and_then(Value::as_str).map(String::from);
        }
        if let Some(peers) = st.get("Peer").and_then(Value::as_object) {
            peers_total = peers.len() as u64;
            for p in peers.values() {
                if p.get("Online").and_then(Value::as_bool) == Some(true) {
                    peers_online += 1;
                }
            }
        }
        peer_list = project_peers(st);
    }

    let display_hostname = dns_name
        .as_ref()
        .map(|d| d.split('.').next().unwrap_or(d).to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| hostname.clone());

    let auth = read_auth(&runtime);
    let auth_state = auth.get("state").and_then(Value::as_str).unwrap_or("idle").to_string();
    let auth_attempts = auth.get("attempts").and_then(Value::as_u64).unwrap_or(0) as u32;
    let auth_error = auth.get("lastError").and_then(Value::as_str).unwrap_or("").to_string();
    let auth_enabled = cfg.auto_auth;
    let helper_installed = probe::helper_installed(&cfg.auth_package, now as u64);
    let cooldown_until = auth.get("cooldownUntil").and_then(Value::as_u64).unwrap_or(0);
    let next_retry_in = (cooldown_until as i64 - now).max(0);
    let last_attempt_at = auth.get("lastAttemptAt").and_then(Value::as_u64).unwrap_or(0);
    let last_success_at = auth.get("lastSuccessAt").and_then(Value::as_u64).unwrap_or(0);
    let success_count = auth.get("successCount").and_then(Value::as_u64).unwrap_or(0);

    let native = cfg.mode == "native";
    let tun_exists = if native { health::iface_exists(&cfg.tun_name) } else { true };
    let addrs = if native && tun_exists { health::iface_addrs(&cfg.tun_name) } else { Vec::new() };
    let addrs_ok = ipv4.as_ref().map(|ip| addrs.iter().any(|a| a == ip)).unwrap_or(false);
    let userspace_tun_ok = native || (tun_bridge_alive && health::iface_exists(&cfg.tun_name));
    let usb_debugging = probe::usb_enabled(now as u64);
    let usb_on = usb_debugging.unwrap_or(false);
    let adb_policy = runtime.get("adbPolicy");
    let adbd_rt = runtime.get("adbd");
    let adbd_rt_state = adbd_rt.and_then(|a| a.get("state")).and_then(Value::as_str).unwrap_or("off");
    let adbd_rt_error = adbd_rt.and_then(|a| a.get("lastError")).and_then(Value::as_str).unwrap_or("");
    let adbd_listening = health::tcp_listening_any(cfg.adbd_port);
    let adbd_rt_pid = adbd_rt.and_then(|a| a.get("pid")).and_then(Value::as_i64).unwrap_or(0) as i32;
    let adbd_pid = if cfg.adbd_keep && adbd_rt_pid > 0 && util::pid_alive(adbd_rt_pid) { adbd_rt_pid } else { 0 };
    let adbd_state = if !usb_on {
        "off"
    } else if !cfg.adbd_keep {
        if adbd_rt_state == "stopping" && adbd_listening { "stopping" } else { "off" }
    } else if adbd_listening {
        "ok"
    } else if adbd_rt_state == "failed" {
        "failed"
    } else {
        "starting"
    };
    let adbd_error = if cfg.adbd_keep && adbd_state == "failed" { adbd_rt_error.to_string() } else { String::new() };
    let proxy_pid = adb_policy.and_then(|p| p.get("proxyPid")).and_then(Value::as_i64).unwrap_or(0) as i32;
    let backend_port = adb_policy.and_then(|p| p.get("backendPort")).and_then(Value::as_u64).unwrap_or(0) as u16;
    let proxy_running = proxy_pid > 0 && util::pid_alive(proxy_pid);
    let secure_override = adb_policy.and_then(|p| p.get("secureOverride")).and_then(Value::as_bool).unwrap_or(false);
    let policy_error = adb_policy.and_then(|p| p.get("lastError")).and_then(Value::as_str).unwrap_or("").to_string();
    let proxy_stats: Value = fs::read_to_string(paths::adb_proxy_stats_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let auto_authorized = proxy_stats.get("autoAuthorized").and_then(Value::as_u64).unwrap_or(0);
    let last_auto_host = proxy_stats.get("lastHost").and_then(Value::as_str).unwrap_or("").to_string();
    let last_auto_at = proxy_stats.get("lastAutoAt").and_then(Value::as_u64).unwrap_or(0);
    let silent_mode = cfg.adb_silent.clone();
    let grants_info = crate::adbproxy::list_grants();
    let grant_mode = grants_info.get("mode").cloned().unwrap_or(json!("long"));
    let grants_list = grants_info.get("grants").cloned().unwrap_or(json!([]));
    let silent_active = match silent_mode.as_str() {
        "privileged" => {
            usb_on
                && proxy_running
                && adbd::listening(cfg.adbd_port)
                && backend_port > 0
                && adbd::listening(backend_port)
        }
        "all" => usb_on && secure_override,
        _ => false,
    };

    let prefs = if backend.is_some() {
        probe::prefs(&sock, now as u64)
    } else {
        None
    };

    let effective_health: Vec<String> = health_list.iter().filter(|h| !health_is_benign(h)).cloned().collect();
    let ctx = Ctx {
        enabled,
        wanted,
        supervisor_alive,
        tailscaled_alive,
        backend: backend.as_deref(),
        health: &effective_health,
        auth_state: &auth_state,
        auth_enabled,
        helper_installed,
        auth_attempts,
        auth_error: &auth_error,
        native,
        tun_exists,
        addrs_ok,
        key_expired,
        userspace_tun_ok,
    };
    let verdict = classify(&ctx);

    let mut diagnostics: Vec<Value> = Vec::new();
    let mut diag = |code: &str, severity: &str, message: &str| {
        diagnostics.push(json!({"code": code, "severity": severity, "message": message}));
    };
    if let Some(err) = &config_error {
        diag("config-invalid", "error", err);
    }
    if enabled && wanted && !supervisor_alive {
        diag("supervisor-down", "error", "nextd 守护进程未运行");
    }
    if enabled && wanted && supervisor_alive && !tailscaled_alive {
        diag("daemon-stopped", "error", "tailscaled 进程未运行");
    }
    if tailscaled_alive && status_value.is_none() {
        diag("api-unavailable", "error", backend_lookup_error.as_deref().unwrap_or("Tailscale 本地 API 不可用"));
    }
    if backend.as_deref() == Some("Running") {
        if native && !tun_exists {
            diag("native-interface-missing", "error", "Tailscale 虚拟网卡不存在");
        } else if native && !addrs_ok {
            diag("native-address-missing", "warning", "Tailscale 地址未出现在网卡上");
        }
    }
    if !native && enabled && wanted && tailscaled_alive {
        if !tun_bridge_alive {
            diag("userspace-bridge-down", "error", "用户空间转发桥未运行");
        } else if !health::iface_exists(&cfg.tun_name) {
            diag("userspace-interface-missing", "error", "用户空间转发网卡不存在");
        }
    }
    if !effective_health.is_empty() {
        diag("upstream-health", "warning", effective_health.first().map(String::as_str).unwrap_or(""));
    }
    if health_list.iter().any(|h| health_is_benign(h)) {
        diag("android-dns-config", "info", "已忽略 Android 不支持的系统 DNS 配置提示");
    }
    match backend.as_deref() {
        Some("NeedsLogin") => diag("login-required", "warning", if auth_state == "attempting" { "正在自动恢复登录" } else { "登录会话已过期" }),
        Some("NeedsMachineAuth") => diag("machine-auth-required", "warning", "等待管理员批准设备"),
        _ => {}
    }
    if key_expired {
        diag("key-expired", "warning", "设备密钥已过期");
    }
    if enabled && wanted && matches!(backend.as_deref(), Some("NeedsLogin") | Some("NeedsMachineAuth")) && !helper_installed {
        diag("auth-helper-missing", "warning", "未安装登录助手，无法自动恢复登录");
    }
    if usb_on && cfg.adbd_keep && !adbd_listening {
        diag(
            "adbd-not-listening",
            "warning",
            &format!("已开启维持 ADB 调试，但端口 {} 尚未监听（守护会自动重试）", cfg.adbd_port),
        );
    }
    if usb_on && !cfg.adbd_keep && adbd_listening {
        diag("adbd-listening-external", "info", &format!("adbd 正在 TCP 端口 {} 监听（非本模块维持）", cfg.adbd_port));
    }
    if usb_on && silent_mode != "off" && !silent_active {
        let label = if silent_mode == "privileged" { "仅特权（Tailscale）" } else { "一律允许" };
        let extra = if policy_error.is_empty() { String::new() } else { format!("：{policy_error}") };
        diag(
            "adb-silent-not-ready",
            "warning",
            &format!("静默调试（{label}）尚未生效，请稍候或查看诊断{extra}"),
        );
    }
    let engine_info = probe::engine_status(now as u64);
    if let Some(err) = engine_info.get("error").and_then(Value::as_str) {
        if !err.is_empty() {
            diag("engine-invalid", "error", err);
        }
    }

    let diagnosis = diagnose(
        verdict.verdict,
        backend.as_deref(),
        &effective_health,
        key_expired,
        &auth_state,
        &auth_error,
        helper_installed,
        &diagnostics,
    );
    let web_ready = health::tcp_listening(cfg.web_port());
    let lifecycle = match verdict.lifecycle {
        "running" if !web_ready => "running",
        l => l,
    };
    let key_expiry_days = key_expiry
        .as_deref()
        .and_then(util::parse_rfc3339_secs)
        .map(|exp| (exp - now) / 86400);

    let result = json!({
        "schemaVersion": 3,
        "name": "Tailscaled Next",
        "moduleVersion": paths::module_version(),
        "moduleId": "tailscaled-next",
        "enabled": enabled,
        "wanted": wanted,
        "verdict": verdict.verdict,
        "lifecycle": lifecycle,
        "title": verdict.title,
        "detail": verdict.detail,
        "hint": verdict.hint,
        "backendState": backend,
        "health": health_list,
        "hostname": display_hostname,
        "dnsName": dns_name,
        "tailnet": tailnet,
        "ipv4": ipv4,
        "ipv6": ipv6,
        "peersOnline": peers_online,
        "peersTotal": peers_total,
        "peers": peer_list,
        "keyExpiry": key_expiry,
        "keyExpiryDays": key_expiry_days,
        "keyExpired": key_expired,
        "authUrlPresent": auth_url_present,
        "mode": cfg.mode,
        "lanMode": cfg.lan_mode,
        "tunName": cfg.tun_name,
        "webUrl": cfg.web_url(),
        "webReady": web_ready,
        "prefs": prefs,
        "auth": {
            "enabled": auth_enabled,
            "helperInstalled": helper_installed,
            "package": cfg.auth_package,
            "state": auth_state,
            "attempts": auth_attempts,
            "lastError": auth_error,
            "lastAttemptAt": last_attempt_at,
            "lastSuccessAt": last_success_at,
            "successCount": success_count,
            "nextRetryIn": next_retry_in,
        },
        "userspaceTun": {
            "enabled": !native,
            "running": tun_bridge_alive,
            "tun": cfg.tun_name,
            "route": crate::tunbridge::ROUTE_CIDR,
            "routeMetric": crate::tunbridge::ROUTE_METRIC,
            "pid": tun_bridge_pid,
        },
        "adbd": {
            "enabled": cfg.adbd_keep,
            "port": cfg.adbd_port,
            "listening": usb_on && adbd_listening,
            "state": adbd_state,
            "pid": adbd_pid,
            "ipv4": ipv4,
            "connectCommand": adbd_connect_command(ipv4.as_deref(), cfg.adbd_port),
            "lastError": adbd_error,
            "usbDebugging": usb_debugging,
            "silent": silent_mode,
            "silentActive": silent_active,
            "proxyRunning": proxy_running,
            "backendPort": backend_port,
            "secureOverride": secure_override,
            "autoAuthorized": auto_authorized,
            "lastAutoHost": last_auto_host,
            "lastAutoAt": last_auto_at,
            "policyError": policy_error,
            "grantMode": grant_mode,
            "grants": grants_list,
        },
        "runtime": {
            "nextdPid": nextd_pid,
            "nextdAlive": supervisor_alive,
            "tailscaledPid": tailscaled_pid,
            "tailscaledAlive": tailscaled_alive,
            "tunBridgePid": tun_bridge_pid,
        },
        "engine": engine_info,
        "pair": {
            "tokenReady": crate::pair::token_ready(),
        },
        "diagnostics": diagnostics,
        "diagnosis": diagnosis,
        "queryMs": started.elapsed().as_millis() as u64,
    });
    result
}

fn tail_redacted(path: &std::path::Path, max_lines: usize) -> String {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return String::new(),
    };
    let start = if text.len() > 32768 {
        let mut cut = text.len() - 32768;
        while cut < text.len() && !text.is_char_boundary(cut) {
            cut += 1;
        }
        cut
    } else {
        0
    };
    let tail: Vec<&str> = text[start..].lines().collect();
    let skip = tail.len().saturating_sub(max_lines);
    tail[skip..].iter().map(|l| util::redact_line(l)).collect::<Vec<_>>().join("\n")
}

pub fn collect_logs() -> String {
    let mut out = String::new();
    for (name, file) in [
        ("nextd", paths::log_dir().join("nextd.log")),
        ("tailscaled", paths::log_dir().join("tailscaled.log")),
        ("tun-bridge", paths::log_dir().join("tun-bridge.log")),
        ("web", paths::log_dir().join("web.log")),
    ] {
        out.push_str(&format!("=== {name}.log ===\n"));
        let body = tail_redacted(&file, 80);
        if body.is_empty() {
            out.push_str("(暂无日志)\n");
        } else {
            out.push_str(&body);
            out.push('\n');
        }
    }
    out
}

/// Slow path, intended for the "详细诊断" panel only: runs a few bounded `ip`
/// probes and includes engine verification and config details.
pub fn diagnostics_report() -> String {
    let status = collect();
    let cfg = config::load().unwrap_or_default();
    let mut out = String::new();
    out.push_str("Tailscaled Next 详细诊断\n");
    out.push_str(&format!("模块版本: {}\n", paths::module_version()));
    out.push_str(&format!(
        "判定: {} / {} — {}\n",
        status["verdict"].as_str().unwrap_or(""),
        status["lifecycle"].as_str().unwrap_or(""),
        status["title"].as_str().unwrap_or("")
    ));
    out.push_str(&format!("说明: {}\n", status["detail"].as_str().unwrap_or("")));
    if let Some(d) = status.get("diagnosis") {
        out.push_str(&format!(
            "归因: {} [{}] — {}\n",
            d["label"].as_str().unwrap_or(""),
            d["cause"].as_str().unwrap_or(""),
            d["summary"].as_str().unwrap_or("")
        ));
        if let Some(a) = d["advice"].as_str() {
            if !a.is_empty() {
                out.push_str(&format!("建议: {a}\n"));
            }
        }
        if let Some(ev) = d["evidence"].as_array() {
            for e in ev {
                if let Some(t) = e.as_str() {
                    out.push_str(&format!("依据: {t}\n"));
                }
            }
        }
    }
    out.push_str(&format!(
        "Tailscale 后端: {} | 主机: {} | IPv4: {} | peers: {}/{}\n",
        status["backendState"].as_str().unwrap_or("null"),
        status["hostname"].as_str().unwrap_or("-"),
        status["ipv4"].as_str().unwrap_or("-"),
        status["peersOnline"],
        status["peersTotal"]
    ));
    out.push_str(&format!(
        "引擎: {} (来源 {}，内置 {})，可用更新: {}\n",
        status["engine"]["current"].as_str().unwrap_or("?"),
        status["engine"]["source"].as_str().unwrap_or("?"),
        status["engine"]["bundled"].as_str().unwrap_or("?"),
        status["engine"]["latest"].as_str().unwrap_or("-")
    ));
    out.push_str(&format!("配置: mode={} lan={} tun={} web={} auto_auth={}\n", cfg.mode, cfg.lan_mode, cfg.tun_name, cfg.web_listen, cfg.auto_auth));
    out.push_str(&format!("自动登录: {}\n", status["auth"]));
    out.push_str(&format!(
        "ADB 调试: usb={} silent={} active={} enabled={} port={} listening={} state={} pid={}\n",
        status["adbd"]["usbDebugging"],
        status["adbd"]["silent"],
        status["adbd"]["silentActive"],
        status["adbd"]["enabled"],
        status["adbd"]["port"],
        status["adbd"]["listening"],
        status["adbd"]["state"],
        status["adbd"]["pid"]
    ));
    out.push_str(&format!("运行时: {}\n", status["runtime"]));
    if let Some(arr) = status["diagnostics"].as_array() {
        out.push_str("诊断项:\n");
        for d in arr {
            out.push_str(&format!(
                "  - [{}] {}: {}\n",
                d["severity"].as_str().unwrap_or(""),
                d["code"].as_str().unwrap_or(""),
                d["message"].as_str().unwrap_or("")
            ));
        }
    }
    // Bounded peer route checks for the first few peers.
    if status["backendState"].as_str() == Some("Running") && status["mode"].as_str() == Some("native") {
        out.push_str("Peer 路由探测 (最多 6 个):\n");
        if let Ok(st) = localapi::status(&paths::socket_file(), 700) {
            if let Some(peers) = st.get("Peer").and_then(Value::as_object) {
                let mut checked = 0;
                for p in peers.values() {
                    if checked >= 6 {
                        break;
                    }
                    let ips = p.get("TailscaleIPs").and_then(Value::as_array);
                    let Some(ip) = ips.and_then(|a| a.first()).and_then(Value::as_str) else { continue };
                    let route = util::capture_timeout(1, "ip", &["-o", "route", "get", ip]);
                    let line = match route {
                        Ok((0, stdout, _)) => stdout.trim().lines().next().unwrap_or("").to_string(),
                        Ok((code, _, err)) => format!("失败({code}) {}", err.trim()),
                        Err(e) => e,
                    };
                    let ok = line.contains(&format!("dev {}", cfg.tun_name));
                    out.push_str(&format!("  {} {} {}\n", if ok { "OK " } else { "ERR" }, ip, line));
                    checked += 1;
                }
            }
        }
    }
    out.push('\n');
    out.push_str("=== 最近日志 ===\n");
    out.push_str(&collect_logs());
    let _ = util::now_ms();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base<'a>() -> Ctx<'a> {
        Ctx {
            enabled: true,
            wanted: true,
            supervisor_alive: true,
            tailscaled_alive: true,
            backend: Some("Running"),
            health: &[],
            auth_state: "idle",
            auth_enabled: true,
            helper_installed: true,
            auth_attempts: 0,
            auth_error: "",
            native: true,
            tun_exists: true,
            addrs_ok: true,
            key_expired: false,
            userspace_tun_ok: true,
        }
    }

    #[test]
    fn ok_path() {
        let v = classify(&base());
        assert_eq!(v.verdict, "ok");
        assert_eq!(v.lifecycle, "running");
    }

    #[test]
    fn userspace_bridge_down_is_degraded() {
        let mut c = base();
        c.native = false;
        c.tun_exists = true;
        c.addrs_ok = false;
        c.userspace_tun_ok = true;
        assert_eq!(classify(&c).verdict, "ok");
        c.userspace_tun_ok = false;
        let v = classify(&c);
        assert_eq!(v.verdict, "degraded");
        assert_eq!(v.title, "转发桥未就绪");
    }

    #[test]
    fn adbd_connect_command_formats_only_with_ipv4() {
        assert_eq!(
            adbd_connect_command(Some("100.115.103.14"), 5354).as_deref(),
            Some("adb connect 100.115.103.14:5354")
        );
        assert_eq!(adbd_connect_command(None, 5354), None);
        assert_eq!(adbd_connect_command(Some(""), 5354), None);
    }

    #[test]
    fn disabled_and_stopped() {
        let mut c = base();
        c.enabled = false;
        assert_eq!(classify(&c).verdict, "disabled");
        let mut c = base();
        c.wanted = false;
        assert_eq!(classify(&c).verdict, "stopped");
    }

    #[test]
    fn supervisor_down_vs_tailscaled_down() {
        let mut c = base();
        c.supervisor_alive = false;
        assert_eq!(classify(&c).verdict, "degraded");
        c.tailscaled_alive = false;
        assert_eq!(classify(&c).verdict, "daemon-down");
    }

    #[test]
    fn needs_login_states() {
        let mut c = base();
        c.backend = Some("NeedsLogin");
        let v = classify(&c);
        assert_eq!(v.verdict, "needs-login");
        assert_eq!(v.hint, "wait");
        c.auth_state = "attempting";
        assert_eq!(classify(&c).title, "正在自动恢复登录…");
        c.auth_state = "failed";
        c.auth_error = "timeout";
        let v = classify(&c);
        assert_eq!(v.hint, "login");
        assert!(v.detail.contains("timeout"));
        c.helper_installed = false;
        assert!(classify(&c).detail.contains("登录助手"));
    }

    #[test]
    fn key_expiry_and_network_health() {
        let mut c = base();
        c.backend = Some("NeedsLogin");
        c.key_expired = true;
        assert_eq!(classify(&c).verdict, "login-expired");
        let h = vec!["not connected to home DERP".to_string()];
        let mut c = base();
        c.health = &h;
        assert_eq!(classify(&c).verdict, "network-issue");
        let h2 = vec!["Some peers are advertising routes".to_string()];
        let mut c = base();
        c.health = &h2;
        assert_eq!(classify(&c).verdict, "degraded");
        assert!(health_is_benign("Tailscale failed to fetch the DNS configuration of your device: open /etc/resolv.conf: no such file or directory"));
        assert!(health_is_benign("open /etc/resolv.conf: no such file or directory"));
        assert!(!health_is_benign("not connected to home DERP"));
    }

    #[test]
    fn data_plane_checks() {
        let mut c = base();
        c.tun_exists = false;
        assert_eq!(classify(&c).verdict, "degraded");
        let mut c = base();
        c.addrs_ok = false;
        assert_eq!(classify(&c).verdict, "degraded");
    }

    #[test]
    fn timestamp_parsing() {
        assert_eq!(util::parse_rfc3339_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(util::parse_rfc3339_secs("2027-05-08T01:38:34Z"), Some(1809740314));
        assert_eq!(util::parse_rfc3339_secs("not-a-date"), None);
    }

    #[test]
    fn redaction() {
        assert!(util::redact_line("visit https://example.com/a/b now").contains("[REDACTED_URL]"));
        assert_eq!(util::redact_line("https://login.tailscale.com/a/xyz"), "[REDACTED_URL]");
        assert!(util::redact_line("AuthURL=https://x").contains("REDACTED"));
        assert_eq!(util::redact_line("tskey-auth-abc"), "[REDACTED sensitive log entry]");
        assert_eq!(util::redact_line("plain line"), "plain line");
    }

    #[test]
    fn project_peers_extracts_display_fields_and_sorts_online_first() {
        let st = json!({
            "Peer": {
                "a": {"HostName": "zzz", "DNSName": "zzz.tail.ts.net.", "Online": false,
                      "TailscaleIPs": ["100.64.0.2", "fd7a::2"], "Relay": "hkg", "CurAddr": "",
                      "OS": "android", "LastSeen": "2026-12-22T00:00:00Z", "PrivateKey": "secret"},
                "b": {"HostName": "alpha", "DNSName": "alpha.tail.ts.net.", "Online": true,
                      "TailscaleIPs": ["fd7a::1", "100.64.0.1"], "Relay": "hkg", "CurAddr": "1.2.3.4:41641",
                      "OS": "linux"}
            }
        });
        let peers = project_peers(&st);
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0]["name"], "alpha.tail.ts.net");
        assert_eq!(peers[0]["ipv4"], "100.64.0.1");
        assert_eq!(peers[0]["online"], true);
        assert_eq!(peers[0]["direct"], true);
        assert_eq!(peers[1]["online"], false);
        assert_eq!(peers[1]["direct"], false);
        assert_eq!(peers[1]["name"], "zzz.tail.ts.net");
        assert!(!peers[1].to_string().contains("secret"));
        assert_eq!(project_peers(&json!({})).len(), 0);
    }


    #[test]
    fn diagnose_classifies_network_dns_account_engine_starting_and_ok() {
        let no_health: Vec<String> = vec![];
        let no_diags: Vec<Value> = vec![];
        let h = |s: &str| vec![s.to_string()];
        // ok
        assert_eq!(diagnose("ok", Some("Running"), &no_health, false, "idle", "", true, &no_diags)["cause"], "ok");
        // network: intercepted controlplane connection
        let v = diagnose(
            "network-issue",
            Some("Running"),
            &h("Tailscale could not establish an encrypted connection with 'controlplane.tailscale.com': likely intercepted connection"),
            false, "idle", "", true, &no_diags,
        );
        assert_eq!(v["cause"], "network");
        // DNS beats generic network keywords (lookup error also matches timeout/dial)
        let v = diagnose(
            "network-issue",
            Some("Running"),
            &h("Control server dial failed: dial tcp: lookup controlplane.tailscale.com: no such host"),
            false, "idle", "", true, &no_diags,
        );
        assert_eq!(v["cause"], "dns");
        // account: NeedsLogin
        let v = diagnose("needs-login", Some("NeedsLogin"), &no_health, false, "idle", "", true, &no_diags);
        assert_eq!(v["cause"], "account");
        assert_eq!(v["label"], "账号");
        // account: key expired even without NeedsLogin
        let v = diagnose("degraded", Some("Running"), &no_health, true, "idle", "", true, &no_diags);
        assert_eq!(v["cause"], "account");
        // engine: api unavailable diagnostics item wins over starting backend None
        let diags = vec![json!({"code": "api-unavailable", "severity": "error", "message": "socket timeout"})];
        let v = diagnose("daemon-down", None, &no_health, false, "idle", "", true, &diags);
        assert_eq!(v["cause"], "engine");
        assert_eq!(v["evidence"][0], "socket timeout");
        // starting: NoState without health evidence
        let v = diagnose("starting", Some("NoState"), &no_health, false, "idle", "", true, &no_diags);
        assert_eq!(v["cause"], "starting");
        // stopped/disabled are not faults
        assert_eq!(diagnose("stopped", None, &no_health, false, "idle", "", true, &no_diags)["cause"], "none");
        // adb-only warning with a healthy backend
        let diags = vec![json!({"code": "adbd-not-listening", "severity": "warning", "message": "port 5354 not listening"})];
        let v = diagnose("ok", Some("Running"), &no_health, false, "idle", "", true, &diags);
        assert_eq!(v["cause"], "ok");
        let v = diagnose("degraded", Some("Running"), &no_health, false, "idle", "", true, &diags);
        assert_eq!(v["cause"], "adb");
    }

}
