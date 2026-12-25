use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{adbd, config, engine, health, localapi, paths, util};

static SIG_PIPE_WR: AtomicI32 = AtomicI32::new(-1);

extern "C" fn sig_handler(_sig: libc::c_int) {
    let fd = SIG_PIPE_WR.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte: u8 = b'x';
        unsafe {
            libc::write(fd, &byte as *const u8 as *const libc::c_void, 1);
        }
    }
}

fn log_line(level: &str, message: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = paths::log_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("nextd.log");
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > 512 * 1024 {
        let _ = OpenOptions::new().write(true).truncate(true).open(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} [{}] {}", util::fmt_utc(util::now_secs()), level, util::redact_line(message));
    }
}

fn log_info(msg: &str) {
    log_line("INFO", msg);
}
fn log_error(msg: &str) {
    log_line("ERROR", msg);
}

fn silent_label(mode: &str) -> &'static str {
    match mode {
        "privileged" => "仅特权（Tailscale）",
        "all" => "一律允许",
        _ => "关闭",
    }
}

fn append_component_log(file: &str, line: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = paths::log_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(file);
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > 512 * 1024 {
        let _ = OpenOptions::new().write(true).truncate(true).open(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}", util::redact_line(line));
    }
}

fn spawn_reader<R: Read + Send + 'static>(reader: R, logfile: &'static str) {
    thread::spawn(move || {
        let mut br = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match br.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    append_component_log(logfile, line.trim_end_matches(['\r', '\n']));
                }
                Err(_) => break,
            }
        }
    });
}

fn escaped_command(program: &Path, args: &[String], envs: &[(String, Option<String>)]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Some module managers launch nextd with a deleted working directory and
    // an unusable TMPDIR/HOME (e.g. Honor MagicOS: cwd=/dev/tmp (deleted),
    // TMPDIR=/dev/tmp, no HOME). Tailscale's logpolicy then finds no writable
    // place and panics with "no safe place found to store log state", so
    // tailscaled never reaches ready. Pin every managed child to the module
    // data directory with writable TS_LOGS_DIR / HOME / TMPDIR defaults;
    // explicit `envs` entries below still take precedence.
    let data = paths::data_dir();
    let logs = paths::log_dir();
    let tmp = paths::run_dir().join("tmp");
    let _ = fs::create_dir_all(&logs);
    let _ = fs::create_dir_all(&tmp);
    cmd.current_dir(&data);
    cmd.env("TS_LOGS_DIR", &logs);
    cmd.env("HOME", &data);
    cmd.env("TMPDIR", &tmp);
    for (k, v) in envs {
        match v {
            Some(val) => {
                cmd.env(k, val);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd
}

fn stop_child(child: &mut Child, grace_ms: u64) {
    let pid = child.id() as i32;
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_millis(grace_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(_) => return,
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    let _ = child.wait();
}

/// Stop several managed children together: signal every live process first,
/// then wait for all of them in one 5 ms poll loop, escalating only children
/// that pass their own grace deadline. Serial stop_child() calls paid the sum
/// of web + tailscaled shutdown latencies on every service restart.
fn stop_children_parallel(children: Vec<(Child, u64)>) {
    if children.is_empty() {
        return;
    }
    for (child, _) in &children {
        unsafe {
            libc::kill(child.id() as i32, libc::SIGTERM);
        }
    }
    let started = Instant::now();
    let mut items: Vec<(Child, u64, bool)> = children.into_iter().map(|(c, g)| (c, g, false)).collect();
    loop {
        let mut all_done = true;
        for (child, grace_ms, done) in items.iter_mut() {
            if *done {
                continue;
            }
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => {
                    *done = true;
                }
                Ok(None) => {
                    all_done = false;
                    if started.elapsed() >= Duration::from_millis(*grace_ms) {
                        unsafe {
                            libc::kill(child.id() as i32, libc::SIGKILL);
                        }
                    }
                }
            }
        }
        if all_done {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn escape_self_cgroup() {
    let pid = std::process::id().to_string();
    let needs_escape = fs::read_to_string("/proc/self/cgroup")
        .map(|cg| {
            cg.lines().any(|l| {
                l.splitn(3, ':')
                    .nth(2)
                    .map(|p| p.starts_with("/apps") || p.contains("/uid_") || p.contains("/pid_"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    if !needs_escape {
        return;
    }
    let _ = fs::write("/sys/fs/cgroup/cgroup.procs", &pid);
    if let Ok(mi) = fs::read_to_string("/proc/self/mountinfo") {
        for line in mi.lines() {
            let Some((left, right)) = line.split_once(" - ") else { continue };
            let lf: Vec<&str> = left.split_whitespace().collect();
            let rf: Vec<&str> = right.split_whitespace().collect();
            if lf.len() < 5 || lf[3] != "/" {
                continue;
            }
            let mount = lf[4];
            match rf.first().copied() {
                Some("cgroup2") => {
                    let _ = fs::write(format!("{mount}/cgroup.procs"), &pid);
                }
                Some("cgroup") => {
                    if fs::write(format!("{mount}/cgroup.procs"), &pid).is_err() {
                        let _ = fs::write(format!("{mount}/tasks"), &pid);
                    }
                }
                _ => {}
            }
        }
    }
    log_info(&format!("cgroup escape attempted for nextd pid {pid}"));
}

fn setup_signal_pipe() -> i32 {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return -1;
    }
    unsafe {
        libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
    }
    SIG_PIPE_WR.store(fds[1], Ordering::Relaxed);
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        for sig in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT] {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = sig_handler as usize;
            sa.sa_flags = libc::SA_RESTART | libc::SA_NOCLDSTOP;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
        let fl = libc::fcntl(fds[0], libc::F_GETFL);
        libc::fcntl(fds[0], libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
    fds[0]
}

#[derive(Clone, Debug)]
struct AuthState {
    state: String,
    attempts: u32,
    last_error: String,
    last_attempt_at: u64,
    last_success_at: u64,
    success_count: u64,
    cooldown_until: u64,
    helper_started_at: u64,
}

impl Default for AuthState {
    fn default() -> Self {
        AuthState {
            state: "idle".into(),
            attempts: 0,
            last_error: String::new(),
            last_attempt_at: 0,
            last_success_at: 0,
            success_count: 0,
            cooldown_until: 0,
            helper_started_at: 0,
        }
    }
}

impl AuthState {
    fn to_json(&self) -> Value {
        json!({
            "state": self.state,
            "attempts": self.attempts,
            "lastError": self.last_error,
            "lastAttemptAt": self.last_attempt_at,
            "lastSuccessAt": self.last_success_at,
            "successCount": self.success_count,
            "cooldownUntil": self.cooldown_until,
            "helperStartedAt": self.helper_started_at,
        })
    }
    fn from_json(v: &Value) -> AuthState {
        let mut st = AuthState::default();
        st.state = v.get("state").and_then(Value::as_str).unwrap_or("idle").to_string();
        st.attempts = v.get("attempts").and_then(Value::as_u64).unwrap_or(0) as u32;
        st.last_error = v.get("lastError").and_then(Value::as_str).unwrap_or("").to_string();
        st.last_attempt_at = v.get("lastAttemptAt").and_then(Value::as_u64).unwrap_or(0);
        st.last_success_at = v.get("lastSuccessAt").and_then(Value::as_u64).unwrap_or(0);
        st.success_count = v.get("successCount").and_then(Value::as_u64).unwrap_or(0);
        st.cooldown_until = v.get("cooldownUntil").and_then(Value::as_u64).unwrap_or(0);
        st.helper_started_at = v.get("helperStartedAt").and_then(Value::as_u64).unwrap_or(0);
        st
    }
    fn load() -> AuthState {
        if let Ok(text) = fs::read_to_string(paths::auth_file()) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                return AuthState::from_json(&v);
            }
        }
        AuthState::default()
    }
}

struct Daemon {
    listener: UnixListener,
    sig_r: i32,
    cfg: config::Config,
    enabled: bool,
    wanted: bool,
    tailscaled: Option<Child>,
    tailscaled_pid: i32,
    daemon_started_at: u64,
    web: Option<Child>,
    web_pid: i32,
    web_backoff_until: u64,
    auth: AuthState,
    login_child: Option<Child>,
    auth_url: Arc<Mutex<String>>,
    last_status: Option<Value>,
    last_backend: Option<String>,
    lifecycle: String,
    backoff_secs: u64,
    next_restart_at: u64,
    next_health_at: u64,
    exit: bool,
    registered: Option<File>,
    last_pref_fix_at: u64,
    tun_bridge: Option<Child>,
    tun_bridge_pid: i32,
    tun_bridge_args: String,
    tun_backoff_secs: u64,
    tun_next_restart_at: u64,
    adbd_state: String,
    adbd_last_error: String,
    adbd_next_check_at: u64,
    adbd_backoff_secs: u64,
    adbd_last_apply_at: u64,
    adbd_pid: i32,
    adb_usb_cache: Option<bool>,
    adb_secure_state: Option<bool>,
    adb_proxy: Option<Child>,
    adb_proxy_pid: i32,
    adb_proxy_port: u16,
    adb_proxy_backend: u16,
    adb_proxy_backoff_secs: u64,
    adb_proxy_next_restart_at: u64,
    /// Next throttle window for dropping stale `once` ADB grants.
    adb_grants_cleanup_at: u64,
    adb_policy_error: String,
    /// Serialized runtime.json without `updatedAt`; unchanged ticks skip the
    /// atomic write so a quiet daemon stops rewriting flash every 10 s.
    runtime_key: String,
    /// Last time the DNS prefs heal path queried Tailscale (60 s throttle).
    last_dns_check_at: u64,
    /// (installed, at) cache for the login helper package scan.
    helper_cache: Option<(bool, u64)>,
    /// Next proactive login-helper liveness check / restart attempt.
    helper_ensure_at: u64,
    /// Watchdog state for a tailscaled backend stuck outside Running.
    stuck_since: u64,
    stuck_restart_at: u64,
    stuck_backoff_secs: u64,
}

impl Daemon {
    fn write_runtime(&mut self) {
        let mut runtime = json!({
            "wanted": self.wanted,
            "lifecycle": self.lifecycle,
            "nextdPid": std::process::id(),
            "daemonPid": self.tailscaled_pid,
            "daemonStartedAt": self.daemon_started_at,
            "webPid": self.web_pid,
            "tunBridgePid": self.tun_bridge_pid,
            "adbd": {
                "state": self.adbd_state,
                "lastError": self.adbd_last_error,
                "pid": self.adbd_pid,
            },
            "adbPolicy": {
                "silent": self.cfg.adb_silent,
                "proxyPid": self.adb_proxy_pid,
                "proxyPort": self.adb_proxy_port,
                "backendPort": self.adb_proxy_backend,
                "secureOverride": self.adb_secure_state == Some(true),
                "lastError": self.adb_policy_error,
            },
            "auth": self.auth.to_json(),
        });
        let key = runtime.to_string();
        if key == self.runtime_key {
            return;
        }
        runtime["updatedAt"] = json!(util::now_secs());
        let _ = util::write_private(&paths::runtime_file(), runtime.to_string().as_bytes());
        self.runtime_key = key;
    }

    fn save_auth(&self) {
        let _ = util::write_private(&paths::auth_file(), self.auth.to_json().to_string().as_bytes());
    }

    fn set_wanted(&mut self, value: bool) {
        self.wanted = value;
        // Skip the atomic rewrite when the on-disk marker already matches.
        let on_disk = util::read_trim(&paths::wanted_file()).map(|v| v != "0");
        if on_disk == Some(value) {
            return;
        }
        let _ = util::write_private(&paths::wanted_file(), if value { b"1\n" } else { b"0\n" });
    }

    fn service_env(&self) -> Vec<(String, Option<String>)> {
        let mut envs: Vec<(String, Option<String>)> = Vec::new();
        // Disable Tailscale's captive-portal feature for this engine: its
        // netcheck hook runs a full HTTP generate_204 probe that gates
        // Starting -> Running, which can stall reconnect on slow/intercepted
        // plain HTTP networks. The Android module does not use Tailscale's
        // captive-portal warning; system connectivity checks remain in place.
        envs.push(("TS_DISABLE_FEATURE".into(), Some("captiveportal".into())));
        envs.push((
            "TS_FORCE_LINUX_BIND_TO_DEVICE".into(),
            if self.cfg.mode == "native" { Some("true".into()) } else { None },
        ));
        if self.cfg.mode == "native" && matches!(self.cfg.lan_mode.as_str(), "auto" | "local") {
            envs.push(("KST_LOCAL_LAN_TUN".into(), Some(self.cfg.tun_name.clone())));
            envs.push(("KST_LAN_MODE".into(), Some(self.cfg.lan_mode.clone())));
        } else {
            envs.push(("KST_LOCAL_LAN_TUN".into(), None));
            envs.push(("KST_LAN_MODE".into(), None));
        }
        let proxy = if self.cfg.control_proxy.is_empty() { None } else { Some(self.cfg.control_proxy.clone()) };
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            envs.push((key.into(), proxy.clone()));
        }
        envs.push(("NO_PROXY".into(), proxy.as_ref().map(|_| "127.0.0.1,localhost".to_string())));
        envs.push(("no_proxy".into(), proxy.as_ref().map(|_| "127.0.0.1,localhost".to_string())));
        envs
    }

    fn spawn_tailscaled(&mut self) -> Result<(), String> {
        let started = Instant::now();
        if let Some(msg) = util::migrate_legacy_state_if_needed() {
            log_info(&msg);
        }
        let eng = engine::select()?;
        let args: Vec<String> = {
            let tun = if self.cfg.mode == "native" { self.cfg.tun_name.clone() } else { "userspace-networking".into() };
            let mut a = vec![
                format!("--tun={tun}"),
                format!("--state={}", paths::state_file().display()),
                format!("--statedir={}", paths::data_dir().display()),
                format!("--socket={}", paths::socket_file().display()),
                format!("--port={}", self.cfg.port),
                "--no-logs-no-support".to_string(),
            ];
            if self.cfg.mode == "userspace" {
                a.push(format!("--socks5-server={}", self.cfg.socks_listen));
            }
            a
        };
        let envs = self.service_env();
        let fresh = !paths::state_file().exists();
        let mut child = escaped_command(&eng.tailscaled, &args, &envs).spawn().map_err(|e| format!("启动 tailscaled 失败：{e}"))?;
        if let Some(out) = child.stdout.take() {
            spawn_reader(out, "tailscaled.log");
        }
        if let Some(err) = child.stderr.take() {
            spawn_reader(err, "tailscaled.log");
        }
        self.tailscaled_pid = child.id() as i32;
        log_info(&format!(
            "spawned tailscaled pid {} ({}, engine {})",
            self.tailscaled_pid, self.cfg.mode, eng.version
        ));
        self.tailscaled = Some(child);
        self.daemon_started_at = util::now_secs();
        self.next_restart_at = 0;
        if self.wait_ready(6000) {
            log_info(&format!("tailscaled ready in {} ms", started.elapsed().as_millis()));
            if fresh {
                self.init_fresh_prefs(&eng);
            }
            Ok(())
        } else {
            log_error("tailscaled did not become ready within 6s");
            self.stop_tailscaled();
            Err("Tailscale 启动超时".into())
        }
    }

    fn init_fresh_prefs(&self, eng: &engine::Engine) {
        let mut hostname = self.cfg.device_hostname.clone();
        if hostname.is_empty() {
            if let Ok((0, out, _)) = util::capture_timeout(1, "getprop", &["ro.product.name"]) {
                hostname = out.trim().to_string();
            }
        }
        if hostname.is_empty() {
            hostname = "android".into();
        }
        let sock = paths::socket_file().to_string_lossy().to_string();
        let hostname_arg = format!("--hostname={hostname}");
        let (code, _, err) = match util::capture_timeout(
            4,
            eng.tailscale.to_str().unwrap_or("/system/bin/false"),
            &[&format!("--socket={sock}"), "set", &hostname_arg, "--accept-dns=false", "--accept-routes=false", "--exit-node="],
        ) {
            Ok(v) => v,
            Err(_) => return,
        };
        if code != 0 {
            log_info(&format!("fresh prefs init failed: {}", err.trim()));
        }
    }

    fn wait_ready(&mut self, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if let Ok(()) = localapi::status(&paths::socket_file(), 250).map(|_| ()) {
                return true;
            }
            if let Some(child) = self.tailscaled.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    return false;
                }
            } else {
                return false;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    fn stop_tailscaled(&mut self) {
        if let Some(mut child) = self.tailscaled.take() {
            stop_child(&mut child, 2500);
        }
        self.tailscaled_pid = 0;
        let _ = fs::remove_file(paths::socket_file());
    }

    fn spawn_web(&mut self) -> Result<(), String> {
        let started = Instant::now();
        if health::tcp_listening(self.cfg.web_port()) {
            return Ok(());
        }
        if let Some(child) = self.web.as_mut() {
            if let Ok(Some(_)) = child.try_wait() {
                self.web = None;
                self.web_pid = 0;
            }
        }
        let eng = engine::select()?;
        let args = vec![
            format!("--socket={}", paths::socket_file().display()),
            "web".into(),
            format!("--listen={}", self.cfg.web_listen),
        ];
        let mut child = escaped_command(&eng.tailscale, &args, &[]).spawn().map_err(|e| format!("启动 web 面板失败：{e}"))?;
        if let Some(out) = child.stdout.take() {
            spawn_reader(out, "web.log");
        }
        if let Some(err) = child.stderr.take() {
            spawn_reader(err, "web.log");
        }
        self.web_pid = child.id() as i32;
        self.web = Some(child);
        let deadline = Instant::now() + Duration::from_millis(3000);
        loop {
            if health::tcp_listening(self.cfg.web_port()) {
                log_info(&format!("web panel ready in {} ms", started.elapsed().as_millis()));
                return Ok(());
            }
            if let Some(c) = self.web.as_mut() {
                if let Ok(Some(_)) = c.try_wait() {
                    self.web = None;
                    self.web_pid = 0;
                    return Err("web 面板进程提前退出".into());
                }
            }
            if Instant::now() >= deadline {
                self.stop_web();
                return Err("web 面板启动超时".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn stop_web(&mut self) {
        if let Some(mut c) = self.web.take() {
            stop_child(&mut c, 1000);
        }
        self.web_pid = 0;
    }

    /// Start the Rust userspace tunnel bridge (TUN + SOCKS5 forwarder). The
    /// bridge installs its own route for 100.64.0.0/10 and removes it on exit.
    fn spawn_tun_bridge(&mut self) -> Result<(), String> {
        if self.cfg.mode != "userspace" {
            return Ok(());
        }
        if let Some(c) = self.tun_bridge.as_mut() {
            if let Ok(Some(_)) = c.try_wait() {
                self.tun_bridge = None;
                self.tun_bridge_pid = 0;
            }
        }
        if self.tun_bridge.is_some() {
            return Ok(());
        }
        // A pre-existing interface with this name is not ours (native mode
        // tailscaled or a leftover); TUNSETIFF would fail or we would mistake
        // it for a successful start.
        if health::iface_exists(&self.cfg.tun_name) {
            return Err(format!("网卡 {} 已存在，可能被原生模式或其他进程占用", self.cfg.tun_name));
        }
        let exe = std::env::current_exe().map_err(|e| format!("定位 nextd 可执行文件失败：{e}"))?;
        let args = vec!["_tun-bridge".to_string()];
        let mut child = escaped_command(&exe, &args, &[]).spawn().map_err(|e| format!("启动用户空间转发失败：{e}"))?;
        if let Some(out) = child.stdout.take() {
            spawn_reader(out, "tun-bridge.log");
        }
        if let Some(err) = child.stderr.take() {
            spawn_reader(err, "tun-bridge.log");
        }
        self.tun_bridge_pid = child.id() as i32;
        self.tun_bridge = Some(child);
        self.tun_bridge_args = Self::bridge_key(&self.cfg);
        let deadline = Instant::now() + Duration::from_millis(3000);
        loop {
            if let Some(c) = self.tun_bridge.as_mut() {
                if let Ok(Some(st)) = c.try_wait() {
                    self.tun_bridge = None;
                    self.tun_bridge_pid = 0;
                    return Err(format!("用户空间转发进程提前退出（{st}），详见 tun-bridge.log"));
                }
            }
            if health::iface_exists(&self.cfg.tun_name) {
                log_info(&format!(
                    "userspace tunnel bridge ready (tun {}, pid {})",
                    self.cfg.tun_name, self.tun_bridge_pid
                ));
                self.tun_backoff_secs = 1;
                self.tun_next_restart_at = 0;
                return Ok(());
            }
            if Instant::now() >= deadline {
                self.stop_tun_bridge();
                return Err("用户空间转发启动超时".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn bridge_key(cfg: &config::Config) -> String {
        format!("{}|{}", cfg.tun_name, cfg.socks_listen)
    }

    fn stop_tun_bridge(&mut self) {
        if let Some(mut c) = self.tun_bridge.take() {
            stop_child(&mut c, 900);
        }
        self.tun_bridge_pid = 0;
    }

    fn stop_all_components(&mut self) {
        let mut children: Vec<(Child, u64)> = Vec::new();
        if let Some(c) = self.login_child.take() {
            children.push((c, 500));
        }
        if let Some(c) = self.web.take() {
            children.push((c, 1000));
        }
        if let Some(c) = self.tun_bridge.take() {
            children.push((c, 900));
        }
        if let Some(c) = self.tailscaled.take() {
            children.push((c, 2500));
        }
        self.login_child = None;
        self.web_pid = 0;
        self.tun_bridge_pid = 0;
        self.tailscaled_pid = 0;
        stop_children_parallel(children);
        let _ = fs::remove_file(paths::socket_file());
    }

    fn stop_login_child(&mut self) {
        if let Some(mut c) = self.login_child.take() {
            stop_child(&mut c, 500);
        }
    }

    fn start_runtime(&mut self) -> Result<(), String> {
        if !self.enabled {
            return Err("模块已禁用".into());
        }
        if let Some(msg) = util::migrate_legacy_state_if_needed() {
            log_info(&msg);
        }
        self.lifecycle = "starting".into();
        self.write_runtime();
        self.stop_web();
        if self.tailscaled.is_none() {
            if let Err(e) = self.spawn_tailscaled() {
                self.lifecycle = "failed".into();
                self.backoff_secs = 1;
                self.next_restart_at = util::now_secs() + 1;
                self.write_runtime();
                return Err(e);
            }
        }
        if let Err(e) = self.spawn_web() {
            log_info(&format!("web panel start failed: {e}"));
        }
        if self.cfg.mode == "userspace" && self.tailscaled.is_some() {
            if let Err(e) = self.spawn_tun_bridge() {
                log_info(&format!("userspace tunnel bridge start failed: {e}"));
                self.tun_backoff_secs = (self.tun_backoff_secs * 2).clamp(1, 60);
                self.tun_next_restart_at = util::now_secs() + self.tun_backoff_secs;
            }
        }
        self.lifecycle = "running".into();
        self.write_runtime();
        self.next_health_at = util::now_secs() + 2;
        Ok(())
    }

    fn stop_runtime(&mut self) {
        self.stop_all_components();
        self.lifecycle = if !self.enabled { "disabled".into() } else { "stopped".into() };
        self.next_restart_at = 0;
        self.write_runtime();
    }

    fn restart_runtime(&mut self) -> Result<(), String> {
        if !self.enabled {
            return Err("模块已禁用".into());
        }
        self.set_wanted(true);
        self.stop_all_components();
        self.start_runtime()
    }

    fn helper_installed(&mut self) -> bool {
        let now = util::now_secs();
        if let Some((installed, at)) = self.helper_cache {
            if now.saturating_sub(at) < 30 {
                return installed;
            }
        }
        let installed = health::package_installed(&self.cfg.auth_package);
        self.helper_cache = Some((installed, now));
        installed
    }

    fn am_bin() -> &'static str {
        if Path::new("/system/bin/am").exists() {
            "/system/bin/am"
        } else {
            "am"
        }
    }

    fn helper_process_alive(&self) -> bool {
        match util::capture_timeout(2, "pidof", &[self.cfg.auth_package.as_str()]) {
            Ok((0, out, _)) => !out.trim().is_empty(),
            _ => false,
        }
    }

    fn broadcast_helper_trigger(&self, url: &str, providers: &str) -> Result<(), String> {
        let action = format!("{}.TRIGGER", self.cfg.auth_package);
        let receiver = format!("{}/.AuthReceiver", self.cfg.auth_package);
        let (code, out, err) = util::capture_timeout(
            8,
            Self::am_bin(),
            &[
                "broadcast", "-a", &action, "-n", &receiver, "--es", "auth_url", url, "--es", "providers",
                providers,
            ],
        )?;
        let combined = format!("{} {}", out.trim(), err.trim());
        if code != 0
            || !combined.contains("Broadcast completed")
            || combined.contains("Error:")
            || combined.contains("Exception")
            || combined.contains("Permission Denial")
        {
            return Err(util::redact_line(&combined).chars().take(180).collect());
        }
        Ok(())
    }

    /// Start the persistent helper foreground service directly through root am.
    /// Works even when the helper process was killed by the ROM (the service
    /// reads auth_url/providers extras in onStartCommand); ZUI blocks shell
    /// component starts, so callers still fall back to the broadcast path.
    fn am_start_helper_service(&self, url: Option<&str>, providers: &str) -> Result<(), String> {
        let comp = format!("{}/.SilentAuthService", self.cfg.auth_package);
        let mut args: Vec<&str> = vec!["start-foreground-service", "--user", "0", "-n", &comp];
        if let Some(u) = url {
            if !u.is_empty() {
                args.extend_from_slice(&["--es", "auth_url", u]);
            }
        }
        if !providers.is_empty() {
            args.extend_from_slice(&["--es", "providers", providers]);
        }
        let (code, out, err) = util::capture_timeout(8, Self::am_bin(), &args)?;
        let combined = format!("{} {}", out.trim(), err.trim());
        let started = code == 0
            && (combined.contains("Starting service") || combined.contains("Started service"))
            && !combined.contains("Error:")
            && !combined.contains("Exception")
            && !combined.contains("Permission Denial")
            && !combined.contains("Unable to launch");
        if !started {
            return Err(util::redact_line(&combined).chars().take(180).collect());
        }
        for _ in 0..12 {
            thread::sleep(Duration::from_millis(100));
            if self.helper_process_alive() {
                return Ok(());
            }
        }
        Err("登录助手服务启动后进程未存活".into())
    }

    fn start_login_activity_auto(&self, url: &str) -> Result<(), String> {
        let action = format!("{}.OPEN", self.cfg.auth_package);
        let comp = format!("{}/.LoginActivity", self.cfg.auth_package);
        let args: Vec<&str> = vec![
            "start", "--user", "0", "-n", &comp, "-a", &action, "--es", "auth_url", url,
        ];
        let (code, out, err) = util::capture_timeout(8, Self::am_bin(), &args)?;
        let combined = format!("{} {}", out.trim(), err.trim());
        let launched = code == 0
            && combined.contains("Starting:")
            && !combined.contains("Error")
            && !combined.contains("Exception")
            && !combined.contains("Permission Denial");
        if launched {
            Ok(())
        } else {
            Err(util::redact_line(&combined).chars().take(180).collect())
        }
    }

    /// Start silent re-auth. Order:
    /// 1) broadcast TRIGGER to a live helper process (ZUI allows broadcasts to live apps)
    /// 2) root `am start-foreground-service` with auth extras (revives a killed helper,
    ///    including older helper APKs whose onStartCommand already accepts extras)
    /// 3) broadcast again and wait for the process (new AuthReceiver starts the service itself)
    /// 4) visible LoginActivity fallback (auto.js completes with saved cookies and closes)
    fn start_helper(&self, url: &str) -> Result<(), String> {
        let providers = self.cfg.auth_providers.join(",");
        let mut errors: Vec<String> = Vec::new();
        if self.helper_process_alive() {
            match self.broadcast_helper_trigger(url, &providers) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    errors.push(format!("broadcast: {e}"));
                    log_info(&format!("helper broadcast failed ({e}); trying service start"));
                }
            }
        }
        match self.am_start_helper_service(Some(url), &providers) {
            Ok(()) => {
                log_info("login helper service started via am start-foreground-service");
                return Ok(());
            }
            Err(e) => {
                errors.push(format!("service: {e}"));
                log_info(&format!("helper service start failed: {e}"));
            }
        }
        match self.broadcast_helper_trigger(url, &providers) {
            Ok(()) => {
                for _ in 0..8 {
                    thread::sleep(Duration::from_millis(100));
                    if self.helper_process_alive() {
                        log_info("login helper started via broadcast");
                        return Ok(());
                    }
                }
                errors.push("broadcast: helper process did not start".into());
            }
            Err(e) => errors.push(format!("broadcast2: {e}")),
        }
        match self.start_login_activity_auto(url) {
            Ok(()) => {
                log_info("login helper activity started as fallback");
                return Ok(());
            }
            Err(e) => errors.push(format!("activity: {e}")),
        }
        Err(errors.join("; "))
    }

    /// Keep the persistent helper alive when the ROM kills it (Honor/MagicOS etc).
    /// Throttled: every 5 min while healthy, 15 min after a blocked start attempt.
    fn ensure_helper_service(&mut self, now: u64) {
        if !self.cfg.auto_auth || now < self.helper_ensure_at || !self.helper_installed() {
            return;
        }
        if self.helper_process_alive() {
            self.helper_ensure_at = now + 300;
            return;
        }
        match self.am_start_helper_service(None, "") {
            Ok(()) => {
                log_info("login helper service proactively started");
                self.helper_ensure_at = now + 300;
            }
            Err(e) => {
                log_info(&format!("proactive login helper start unavailable: {e}"));
                self.helper_ensure_at = now + 900;
            }
        }
    }

    /// Restart tailscaled when its backend stays stuck in Starting/NoState or
    /// the local API is unavailable for over a minute (e.g. ROM network freeze).
    fn maybe_restart_stuck_backend(&mut self, backend: Option<&str>, now: u64) -> bool {
        let stuck = self.tailscaled.is_some()
            && matches!(backend, None | Some("Starting") | Some("NoState"));
        if !stuck {
            if backend == Some("Running") {
                self.stuck_backoff_secs = 60;
            }
            self.stuck_since = 0;
            return false;
        }
        if self.stuck_since == 0 {
            self.stuck_since = now;
            return false;
        }
        if now.saturating_sub(self.stuck_since) < 60 || now < self.stuck_restart_at {
            return false;
        }
        let state = backend.unwrap_or("unavailable");
        log_info(&format!(
            "backend stuck in {} for {}s; restarting tailscaled",
            state,
            now.saturating_sub(self.stuck_since)
        ));
        self.stop_tailscaled();
        let ok = match self.spawn_tailscaled() {
            Ok(()) => {
                log_info("tailscaled restarted after stuck backend");
                true
            }
            Err(e) => {
                log_error(&format!("stuck backend restart failed: {e}"));
                self.next_restart_at = now + self.backoff_secs.max(1);
                false
            }
        };
        self.stuck_since = 0;
        self.stuck_restart_at = now + self.stuck_backoff_secs;
        self.stuck_backoff_secs = (self.stuck_backoff_secs * 2).clamp(60, 600);
        if ok {
            self.last_backend = None;
            self.lifecycle = "running".into();
        }
        ok
    }

    fn stop_helper(&self) {
        let action = format!("{}.STOP", self.cfg.auth_package);
        let receiver = format!("{}/.AuthReceiver", self.cfg.auth_package);
        let _ = util::capture_timeout(5, Self::am_bin(), &["broadcast", "-a", &action, "-n", &receiver]);
    }

    /// Fire-and-forget STOP broadcast. `am broadcast` starts a fresh
    /// app_process JVM (~0.3-0.5 s); keeping it off the tick path lets the
    /// recovered state reach runtime.json / the WebUI immediately.
    fn stop_helper_async(&self) {
        let action = format!("{}.STOP", self.cfg.auth_package);
        let receiver = format!("{}/.AuthReceiver", self.cfg.auth_package);
        let am = Self::am_bin().to_string();
        thread::spawn(move || {
            let _ = util::capture_timeout(5, &am, &["broadcast", "-a", &action, "-n", &receiver]);
        });
    }

    fn ensure_auth_url(&mut self) -> Option<String> {
        {
            let guard = self.auth_url.lock().ok()?;
            if !guard.is_empty() {
                return Some(guard.clone());
            }
        }
        if let Some(last) = &self.last_status {
            if let Some(url) = last.get("AuthURL").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                if let Ok(mut guard) = self.auth_url.lock() {
                    *guard = url.to_string();
                }
                let _ = util::write_private(&paths::auth_url_file(), format!("{url}\n").as_bytes());
                return Some(url.to_string());
            }
        }
        if let Some(url) = util::read_trim(&paths::auth_url_file()).filter(|u| u.starts_with("https://login.tailscale.com/a/")) {
            if let Ok(mut guard) = self.auth_url.lock() {
                *guard = url.clone();
            }
            return Some(url);
        }
        // Ask tailscaled to start an interactive login. The CLI blocks until the
        // browser finishes; our reader thread captures the auth URL and the child
        // is cleaned up when the backend reaches Running.
        let eng = engine::select().ok()?;
        let sock = paths::socket_file();
        let args = vec!["--socket".to_string(), sock.to_string_lossy().to_string(), "login".to_string()];
        let mut child = escaped_command(&eng.tailscale, &args, &[]).spawn().ok()?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        self.login_child = Some(child);
        let shared = self.auth_url.clone();
        let handle_stream = |reader: Box<dyn Read + Send>, shared: Arc<Mutex<String>>| {
            thread::spawn(move || {
                let mut br = BufReader::new(reader);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match br.read_until(b'\n', &mut buf) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf).trim().to_string();
                            if let Some(pos) = line.find("https://login.tailscale.com/a/") {
                                let rest = &line[pos..];
                                let url: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != '"').collect();
                                if url.len() > 40 {
                                    if let Ok(mut g) = shared.lock() {
                                        if g.is_empty() {
                                            *g = url.clone();
                                        }
                                    }
                                    let _ = util::write_private(&paths::auth_url_file(), format!("{url}\n").as_bytes());
                                }
                            }
                            if !line.is_empty() {
                                log_info(&format!("tailscale login: {line}"));
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        if let Some(o) = stdout {
            handle_stream(Box::new(o), shared.clone());
        }
        if let Some(e) = stderr {
            handle_stream(Box::new(e), shared.clone());
        }
        let deadline = Instant::now() + Duration::from_millis(4000);
        loop {
            if let Ok(g) = shared.lock() {
                if !g.is_empty() {
                    return Some(g.clone());
                }
            }
            if let Ok(st) = localapi::status(&paths::socket_file(), 250) {
                if let Some(url) = st.get("AuthURL").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    if let Ok(mut g) = shared.lock() {
                        *g = url.to_string();
                    }
                    let _ = util::write_private(&paths::auth_url_file(), format!("{url}\n").as_bytes());
                    return Some(url.to_string());
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }

    fn auth_success(&mut self) {
        let now = util::now_secs();
        log_info("auto login recovered: backend is Running");
        self.auth.state = "idle".into();
        self.auth.attempts = 0;
        self.auth.last_error.clear();
        self.auth.last_success_at = now;
        self.auth.success_count = self.auth.success_count.saturating_add(1);
        log_info(&format!("auto login success count: {}", self.auth.success_count));
        self.auth.cooldown_until = 0;
        self.auth.helper_started_at = 0;
        self.stop_login_child();
        let _ = fs::remove_file(paths::auth_url_file());
        if let Ok(mut g) = self.auth_url.lock() {
            g.clear();
        }
        self.save_auth();
        self.write_runtime();
        self.stop_helper_async();
    }

    fn auth_fail(&mut self, reason: &str) {
        let now = util::now_secs();
        self.auth.attempts = self.auth.attempts.saturating_add(1);
        self.auth.last_error = reason.to_string();
        self.auth.state = if self.auth.attempts >= 3 { "failed".into() } else { "cooldown".into() };
        let delay = 15u64.saturating_mul(1u64 << (self.auth.attempts.saturating_sub(1)).min(5)).min(300);
        self.auth.cooldown_until = now + delay;
        self.auth.helper_started_at = 0;
        self.stop_login_child();
        log_error(&format!("auto login attempt failed ({}/3): {reason}", self.auth.attempts));
        self.save_auth();
        self.write_runtime();
        self.stop_helper_async();
    }

    fn trigger_auth(&mut self) {
        if !self.cfg.auto_auth {
            return;
        }
        if !self.helper_installed() {
            self.auth.last_error = "未安装登录助手".into();
            self.save_auth();
            return;
        }
        let now = util::now_secs();
        self.auth.last_attempt_at = now;
        let st_auth_url = self
            .last_status
            .as_ref()
            .and_then(|s| s.get("AuthURL"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let url = match st_auth_url.or_else(|| self.ensure_auth_url()) {
            Some(u) => u,
            None => {
                self.auth_fail("无法获取登录链接");
                return;
            }
        };
        match self.start_helper(&url) {
            Ok(()) => {
                self.auth.state = "attempting".into();
                self.auth.last_attempt_at = now;
                self.auth.helper_started_at = now;
                self.auth.last_error.clear();
                log_info("auto login helper started");
                self.save_auth();
                self.write_runtime();
            }
            Err(e) => {
                self.auth_fail(&format!("无法启动登录助手：{e}"));
            }
        }
    }

    /// On Android there is no /etc/resolv.conf. If accept-dns got enabled (for
    /// example by a fresh login profile), Tailscale emits a permanent health
    /// warning. Disable it on the live daemon so the service returns to a clean
    /// state; this is throttled and only applies when resolv.conf is absent.
    fn heal_dns_prefs(&mut self, status: Option<&Value>) -> bool {
        let Some(st) = status else { return false };
        if st.get("BackendState").and_then(Value::as_str) != Some("Running") {
            return false;
        }
        if Path::new("/etc/resolv.conf").exists() {
            return false;
        }
        let now = util::now_secs();
        // Probe tailscaled prefs at most once a minute while Running; the
        // previous tick path cost a localapi round trip every 10 s forever.
        if now.saturating_sub(self.last_dns_check_at) < 60 {
            return false;
        }
        self.last_dns_check_at = now;
        let Ok(prefs) = localapi::prefs(&paths::socket_file(), 600) else { return false };
        if prefs.get("CorpDNS").and_then(Value::as_bool) != Some(true) {
            return false;
        }
        if now.saturating_sub(self.last_pref_fix_at) < 30 {
            return false;
        }
        self.last_pref_fix_at = now;
        let Ok(eng) = engine::select() else { return false };
        let sock = paths::socket_file().to_string_lossy().to_string();
        let sock_arg = format!("--socket={sock}");
        match util::capture_timeout(
            4,
            eng.tailscale.to_str().unwrap_or(""),
            &[&sock_arg, "set", "--accept-dns=false"],
        ) {
            Ok((0, _, _)) => {
                log_info("auto-healed: disabled accept-dns because /etc/resolv.conf is unavailable on Android");
                true
            }
            Ok((code, _, err)) => {
                log_info(&format!("accept-dns auto-heal failed ({code}): {}", err.trim()));
                false
            }
            Err(e) => {
                log_info(&format!("accept-dns auto-heal error: {e}"));
                false
            }
        }
    }

    fn check_auth(&mut self, backend: Option<&str>) {
        let now = util::now_secs();
        if backend == Some("Running") {
            if self.auth.state == "attempting"
                || self.auth.attempts > 0
                || self.auth.state == "failed"
                || self.auth.state == "cooldown"
                || !self.auth.last_error.is_empty()
                || self.login_child.is_some()
            {
                self.auth_success();
            }
            return;
        }
        if backend != Some("NeedsLogin") {
            if self.auth.state == "attempting" {
                self.auth.state = "idle".into();
                self.auth.helper_started_at = 0;
                self.stop_login_child();
                self.save_auth();
                self.write_runtime();
                self.stop_helper_async();
            }
            return;
        }
        if self.auth.state == "attempting" {
            if now.saturating_sub(self.auth.helper_started_at) > 95 {
                self.auth_fail("自动登录超时");
            }
            return;
        }
        let auto_auth = self.cfg.auto_auth;
        if !auto_auth || !self.helper_installed() {
            return;
        }
        if self.auth.state == "failed" && self.auth.attempts >= 3 {
            if now.saturating_sub(self.auth.last_attempt_at) < 300 {
                return;
            }
            log_info("auto login failed cooldown elapsed; retrying");
            self.auth.state = "idle".into();
            self.auth.attempts = 0;
            self.auth.last_error.clear();
            self.auth.cooldown_until = 0;
            self.save_auth();
            self.write_runtime();
        }
        if now < self.auth.cooldown_until {
            return;
        }
        if now.saturating_sub(self.auth.last_attempt_at) < 5 {
            return;
        }
        self.trigger_auth();
    }

    fn open_login_visible(&mut self) -> Result<Value, String> {
        self.open_login_with(None, false, "已打开登录助手，请完成登录后关闭窗口")
    }

    /// Open the login helper on an arbitrary URL (used by `pair-accept`).
    /// `pair` tells the helper not to inject the auto-login script so the
    /// invite/Accept page is never auto-completed or auto-closed.
    fn open_login_url(&mut self, url: &str) -> Result<Value, String> {
        self.open_login_with(
            Some(url),
            true,
            "已打开登录助手，请登录后在页面点一次 Accept 确认，然后关闭窗口",
        )
    }

    /// Open a Tailscale admin page in the helper WebView (no auto.js).
    fn open_login_page(&mut self, url: &str, message: &str) -> Result<Value, String> {
        self.open_login_with(Some(url), true, message)
    }

    /// Accept either a full `https://login.tailscale.com/admin/invite/<code>`
    /// URL or a bare invite code; reject anything else.
    fn normalize_invite_url(raw: &str) -> Result<String, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err("缺少邀请链接或邀请码".into());
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            let rest = raw
                .strip_prefix("https://")
                .or_else(|| raw.strip_prefix("http://"))
                .unwrap_or("");
            let (host, path) = match rest.find('/') {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            if !host.eq_ignore_ascii_case("login.tailscale.com") || !path.starts_with("/admin/invite/") {
                return Err("只接受 login.tailscale.com/admin/invite/... 的邀请链接".into());
            }
            let code = path["/admin/invite/".len()..]
                .split(|c| c == '?' || c == '#')
                .next()
                .unwrap_or("");
            if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err("邀请链接格式无效".into());
            }
            return Ok(format!("https://login.tailscale.com/admin/invite/{code}"));
        }
        if raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Ok(format!("https://login.tailscale.com/admin/invite/{raw}"));
        }
        Err("邀请码格式无效（只允许字母、数字、-、_）".into())
    }

    fn open_login_with(&mut self, url_override: Option<&str>, pair: bool, opened_msg: &str) -> Result<Value, String> {
        if !self.helper_installed() {
            return Err("未安装登录助手".into());
        }
        let url = match url_override {
            Some(u) => Some(u.to_string()),
            None => self
                .last_status
                .as_ref()
                .and_then(|s| s.get("AuthURL"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| self.ensure_auth_url()),
        };
        let url_owned = url.unwrap_or_default();
        let action = format!("{}.OPEN", self.cfg.auth_package);
        let comp = format!("{}/.LoginActivity", self.cfg.auth_package);
        // Dualwifi-style explicit start: hidden activity, custom action, DUMP-protected,
        // compatible with root am. Falls back to the temporary launcher alias when
        // a ROM blocks background activity starts.
        let mut args: Vec<&str> = vec!["start", "--user", "current", "-n", &comp, "-a", &action];
        if !url_owned.is_empty() {
            args.push("--es");
            args.push("auth_url");
            args.push(&url_owned);
        }
        if pair {
            args.push("--ez");
            args.push("pair");
            args.push("true");
        }
        let (code, out, err) = util::capture_timeout(8, Self::am_bin(), &args)?;
        let combined = format!("{} {}", out.trim(), err.trim());
        let launched = code == 0
            && combined.contains("Starting:")
            && !combined.contains("Error")
            && !combined.contains("Exception")
            && !combined.contains("Permission Denial");
        if launched {
            return Ok(json!({"ok": true, "message": opened_msg}));
        }
        log_info(&format!("helper activity start via am failed: {}", util::redact_line(&combined)));
        // Re-enable the hidden launcher alias, then try monkey once. If monkey is
        // also blocked the icon stays visible so the user can tap it manually.
        let alias = format!("{}/.LaunchAlias", self.cfg.auth_package);
        let _ = util::capture_timeout(5, "pm", &["enable", &alias]);
        if let Ok((mcode, mout, _)) = util::capture_timeout(
            8,
            "monkey",
            &["-p", &self.cfg.auth_package, "-c", "android.intent.category.LAUNCHER", "1"],
        ) {
            if mcode == 0 && mout.contains("Events injected: 1") {
                return Ok(json!({"ok": true, "message": opened_msg}));
            }
        }
        Ok(json!({
            "ok": true,
            "message": "系统限制后台拉起界面，已临时在桌面显示“Tailscaled Next 登录助手”图标，请从桌面点击打开完成登录"
        }))
    }

    fn get_auth_url(&mut self) -> Result<String, String> {
        self.ensure_auth_url().ok_or_else(|| "无法获取 Tailscale 登录链接，请确认 Tailscale 正在运行".to_string())
    }

    fn cmd_engine_apply(&mut self) -> Value {
        let (target, version) = match engine::ready_target() {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "message": e}),
        };
        let current = match engine::select() {
            Ok(e) => e,
            Err(e) => return json!({"ok": false, "message": e}),
        };
        if !engine::version_at_least(&version, &current.version) {
            return json!({"ok": false, "message": "引擎降级被拒绝"});
        }
        let was_running = self
            .last_status
            .as_ref()
            .and_then(|s| s.get("BackendState"))
            .and_then(Value::as_str)
            == Some("Running");
        let prev_external = engine::current_external();
        let state_path = paths::state_file();
        let backup = paths::run_dir().join("state.engine-backup");
        let had_state = state_path.exists();
        if had_state {
            if let Err(e) = fs::copy(&state_path, &backup) {
                return json!({"ok": false, "message": format!("备份状态失败：{e}")});
            }
        }
        self.stop_all_components();
        if let Err(e) = engine::set_current(Some(&target)) {
            let _ = self.start_runtime();
            return json!({"ok": false, "message": format!("切换引擎失败：{e}")});
        }
        let started = self.start_runtime();
        let mut running_ok = started.is_ok();
        if running_ok && was_running {
            let deadline = Instant::now() + Duration::from_secs(20);
            running_ok = false;
            loop {
                if let Ok(st) = localapi::status(&paths::socket_file(), 500) {
                    if st.get("BackendState").and_then(Value::as_str) == Some("Running") {
                        running_ok = true;
                        break;
                    }
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
        }
        if running_ok {
            engine::clear_ready();
            log_info(&format!("engine switched to {version}"));
            self.last_status = localapi::status(&paths::socket_file(), 500).ok();
            return json!({"ok": true, "message": format!("引擎已更新到 {version}"), "engine": engine::status_json()});
        }
        // Rollback engine pointer and saved identity.
        log_error("new engine failed to regain running state; rolling back");
        self.stop_all_components();
        let _ = engine::set_current(prev_external.as_deref());
        if had_state {
            if let Ok(data) = fs::read(&backup) {
                let _ = util::atomic_write(&state_path, &data, 0o600);
            }
        }
        let _ = fs::remove_file(&backup);
        let _ = self.start_runtime();
        json!({"ok": false, "message": "新引擎启动失败，已回滚到原引擎"})
    }

    fn dispatch(&mut self, value: &Value) -> Value {
        let cmd = value.get("cmd").and_then(Value::as_str).unwrap_or("");
        if cmd != "ping" {
            // Any control command may change values cached for status probes.
            crate::probe::invalidate();
            self.helper_cache = None;
        }
        self.dispatch_inner(value)
    }

    fn dispatch_inner(&mut self, value: &Value) -> Value {
        // Commands that act on mode-dependent settings (restart/start after a
        // config edit) must see the current module.conf, not the last tick's.
        if let Ok(c) = config::load() {
            self.cfg = c;
        }
        let cmd = value.get("cmd").and_then(Value::as_str).unwrap_or("");
        match cmd {
            "ping" => json!({"ok": true, "message": "pong", "pid": std::process::id()}),
            "start" => {
                self.enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
                if !self.enabled {
                    return json!({"ok": false, "message": "模块已禁用"});
                }
                self.set_wanted(true);
                if self.tailscaled.is_some() {
                    return json!({"ok": true, "message": "服务已在运行"});
                }
                match self.start_runtime() {
                    Ok(()) => json!({"ok": true, "message": "服务已启动"}),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "stop" => {
                self.set_wanted(false);
                self.stop_runtime();
                json!({"ok": true, "message": "服务已停止"})
            }
            "enable" => {
                let _ = fs::remove_file(paths::mod_dir().join("disable"));
                let _ = fs::remove_file(paths::mod_dir().join("remove"));
                self.enabled = true;
                self.set_wanted(true);
                let res = if self.tailscaled.is_some() { Ok(()) } else { self.start_runtime() };
                match res {
                    Ok(()) => json!({"ok": true, "message": "模块已启用并启动"}),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "disable" => {
                let _ = fs::write(paths::mod_dir().join("disable"), b"");
                self.enabled = false;
                self.set_wanted(false);
                self.stop_runtime();
                self.lifecycle = "disabled".into();
                self.write_runtime();
                json!({"ok": true, "message": "模块已禁用"})
            }
            "toggle" => {
                self.enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
                if self.enabled {
                    let _ = fs::write(paths::mod_dir().join("disable"), b"");
                    self.enabled = false;
                    self.set_wanted(false);
                    self.stop_runtime();
                    self.lifecycle = "disabled".into();
                    self.write_runtime();
                    json!({"ok": true, "message": "模块已禁用"})
                } else {
                    let _ = fs::remove_file(paths::mod_dir().join("disable"));
                    self.enabled = true;
                    self.set_wanted(true);
                    match self.start_runtime() {
                        Ok(()) => json!({"ok": true, "message": "模块已启用并启动"}),
                        Err(e) => json!({"ok": false, "message": e}),
                    }
                }
            }
            "restart" => {
                let t0 = Instant::now();
                self.enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
                match self.restart_runtime() {
                    Ok(()) => json!({"ok": true, "message": format!("服务已重启（{} ms）", t0.elapsed().as_millis()), "ms": t0.elapsed().as_millis() as u64}),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "shutdown" => {
                self.stop_all_components();
                self.exit = true;
                json!({"ok": true, "message": "已停止并退出守护进程"})
            }
            "web-ensure" | "web-restart" => {
                let t0 = Instant::now();
                let already = health::tcp_listening(self.cfg.web_port());
                if cmd == "web-restart" || !already {
                    if cmd == "web-restart" {
                        self.stop_web();
                    }
                    if let Err(e) = self.spawn_web() {
                        return json!({"ok": false, "message": e, "ms": t0.elapsed().as_millis() as u64});
                    }
                }
                json!({
                    "ok": true,
                    "message": "面板已就绪",
                    "url": self.cfg.web_url(),
                    "ready": health::tcp_listening(self.cfg.web_port()),
                    "already": already && cmd != "web-restart",
                    "ms": t0.elapsed().as_millis() as u64,
                })
            }
            "lan-auto" | "lan-local" | "lan-tailscale" => {
                let mode = cmd.trim_start_matches("lan-");
                let previous = self.cfg.lan_mode.clone();
                if let Err(e) = config::write_lan_override(mode) {
                    return json!({"ok": false, "message": e});
                }
                if let Ok(c) = config::load() {
                    self.cfg = c;
                } else {
                    let _ = config::write_lan_override(&previous);
                    return json!({"ok": false, "message": "配置校验失败，已恢复原局域网模式"});
                }
                if self.tailscaled.is_some() {
                    self.stop_tailscaled();
                    if let Err(e) = self.spawn_tailscaled() {
                        let _ = config::write_lan_override(&previous);
                        let _ = config::load().map(|c| self.cfg = c);
                        let _ = self.start_runtime();
                        return json!({"ok": false, "message": format!("切换局域网模式失败，已恢复原设置：{e}")});
                    }
                }
                log_info(&format!("lan mode set to {mode}"));
                json!({"ok": true, "message": format!("局域网模式已切换为 {mode}"), "lanMode": mode})
            }
            "auto-auth-on" | "auto-auth-off" => {
                let on = cmd == "auto-auth-on";
                if let Err(e) = config::save_auto_auth(on) {
                    return json!({"ok": false, "message": e});
                }
                self.cfg.auto_auth = on;
                if !on {
                    if self.auth.state == "attempting" {
                        self.stop_helper();
                        self.stop_login_child();
                    }
                    self.auth.state = "idle".into();
                    self.auth.helper_started_at = 0;
                } else {
                    self.auth.attempts = 0;
                    self.auth.state = "idle".into();
                    self.auth.cooldown_until = 0;
                    self.auth.last_error.clear();
                }
                self.save_auth();
                self.write_runtime();
                json!({"ok": true, "message": if on { "已开启自动恢复登录" } else { "已关闭自动恢复登录" }})
            }
            "adb-usb-on" | "adb-usb-off" => {
                let on = cmd == "adb-usb-on";
                match adbd::set_usb_enabled(on) {
                    Ok(()) => {
                        self.adb_usb_cache = Some(on);
                        self.adb_policy_error.clear();
                        self.adbd_last_error.clear();
                        self.adbd_backoff_secs = 2;
                        self.adbd_last_apply_at = 0;
                        self.adbd_next_check_at = 0;
                        self.adb_proxy_next_restart_at = 0;
                        self.adb_proxy_backoff_secs = 1;
                        self.adbd_state = if on {
                            if self.cfg.adbd_keep || self.cfg.adb_silent != "off" {
                                "starting".into()
                            } else {
                                "off".into()
                            }
                        } else {
                            "off".into()
                        };
                        self.next_health_at = util::now_secs();
                        self.write_runtime();
                        let msg = if on {
                            format!("已开启 USB 调试（系统 adb_enabled=1），正在应用 ADB 策略（静默模式：{}）", silent_label(&self.cfg.adb_silent))
                        } else {
                            "已关闭 USB 调试（系统 adb_enabled=0）：adbd 已停止，USB/无线/尾网 ADB 连接均已断开；可在本机面板重新开启".to_string()
                        };
                        json!({"ok": true, "message": msg})
                    }
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "usb-pref" => match crate::usbpref::read_state() {
                Ok(mut state) => {
                    state["configured"] = json!(self.cfg.usb_default);
                    state["chargeReapply"] = json!(true);
                    json!({"ok": true, "message": "ok", "usbPref": state})
                }
                Err(e) => json!({"ok": false, "message": e}),
            },
            "usb-default" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("");
                let mode = match crate::usbpref::parse_mode(raw) {
                    Ok(m) => m,
                    Err(e) => return json!({"ok": false, "message": e}),
                };
                match crate::usbpref::apply_mode(&mode) {
                    Ok(v) => {
                        if let Err(e) = config::save_usb_default(&mode) {
                            log_error(&format!("save usbDefault failed: {e}"));
                            return json!({"ok": false, "message": format!("系统已应用，但保存配置失败：{e}")});
                        }
                        self.cfg.usb_default = mode.clone();
                        log_info(&format!("usb default preference set to {mode}"));
                        v
                    }
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "adb-silent" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("");
                let mode = match config::parse_adb_silent(raw) {
                    Ok(m) => m,
                    Err(e) => return json!({"ok": false, "message": e}),
                };
                if mode == "privileged" && !self.cfg.adbd_keep {
                    if let Err(e) = config::save_adbd_keep(true) {
                        return json!({"ok": false, "message": e});
                    }
                    self.cfg.adbd_keep = true;
                }
                if let Err(e) = config::save_adb_silent(&mode) {
                    return json!({"ok": false, "message": e});
                }
                self.cfg.adb_silent = mode.clone();
                if let Some(live) = adbd::usb_enabled() {
                    self.adb_usb_cache = Some(live);
                }
                self.adbd_last_error.clear();
                self.adb_policy_error.clear();
                self.adbd_last_apply_at = 0;
                self.adbd_backoff_secs = 2;
                self.adbd_next_check_at = 0;
                self.adb_proxy_next_restart_at = 0;
                self.adb_proxy_backoff_secs = 1;
                self.adbd_state = if self.adb_usb_cache == Some(false) {
                    "off".into()
                } else if mode == "off" && !self.cfg.adbd_keep {
                    "off".into()
                } else {
                    "starting".into()
                };
                self.next_health_at = util::now_secs();
                self.write_runtime();
                let usb_on = self.adb_usb_cache.unwrap_or(false);
                let msg = if !usb_on {
                    format!(
                        "静默调试已保存为 {}，但 USB 调试总开关当前关闭，开启 USB 调试后生效",
                        silent_label(&mode)
                    )
                } else if mode == "privileged" {
                    format!(
                        "已开启仅特权静默调试：仅经本模块 Tailscale 地址进入的 ADB 免弹窗（模块代理端口 {}，adbd 内部端口 {}）；USB/局域网连接仍需系统确认",
                        self.cfg.adbd_port,
                        adbd::proxy_backend_port(self.cfg.adbd_port)
                    )
                } else if mode == "all" {
                    "已开启一律允许：将关闭 adbd 认证（ro.adb.secure=0），任意公钥免弹窗；仅建议临时使用".into()
                } else {
                    "已关闭静默调试，恢复系统 RSA 授权弹窗".into()
                };
                json!({"ok": true, "message": msg, "adbSilent": mode})
            }
            "adb-grant" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("").trim();
                let mut parts = raw.split_whitespace();
                let first = parts.next().unwrap_or("");
                if first == "allow" {
                    let fp = parts.next().unwrap_or("");
                    match crate::adbproxy::allow_fp(fp) {
                        Ok(m) => json!({"ok": true, "message": m}),
                        Err(e) => json!({"ok": false, "message": e}),
                    }
                } else {
                    match crate::adbproxy::set_grant_mode(first) {
                        Ok(m) => json!({"ok": true, "message": format!("授权模式已设为 {m}"), "grantMode": m}),
                        Err(e) => json!({"ok": false, "message": e}),
                    }
                }
            }
            "adb-revoke" => {
                let fp = value.get("arg").and_then(Value::as_str).unwrap_or("").trim();
                match crate::adbproxy::revoke_fp(fp) {
                    Ok(m) => json!({"ok": true, "message": m}),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "adb-grants" => {
                let grants = crate::adbproxy::list_grants();
                json!({"ok": true, "message": "ok", "grants": grants})
            }
            "pair-accept" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("").trim();
                let url = match Self::normalize_invite_url(raw) {
                    Ok(u) => u,
                    Err(e) => return json!({"ok": false, "message": e}),
                };
                match self.open_login_url(&url) {
                    Ok(v) => v,
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "pair-share-open" => match self.open_login_page(
                "https://login.tailscale.com/admin/machines",
                "已打开 Tailscale 管理页，请找到本机点 Share → Copy invite link，复制后关闭窗口",
            ) {
                Ok(v) => v,
                Err(e) => json!({"ok": false, "message": e}),
            },
            "pair-token-set" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("");
                match crate::pair::set_token(raw) {
                    Ok(m) => {
                        log_info("pair api token updated");
                        json!({"ok": true, "message": m})
                    }
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "pair-share" => {
                let email = value
                    .get("arg")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match crate::pair::share(email) {
                    Ok(v) => json!({
                        "ok": true,
                        "message": "已生成邀请链接（只显示这一次，请复制发给对方）",
                        "inviteUrl": v.get("inviteUrl").cloned().unwrap_or(Value::Null),
                        "inviteId": v.get("inviteId").cloned().unwrap_or(Value::Null),
                        "email": v.get("email").cloned().unwrap_or(Value::Null),
                    }),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "pair-invites" => match crate::pair::list_invites() {
                Ok(v) => json!({"ok": true, "message": "ok", "invites": v}),
                Err(e) => json!({"ok": false, "message": e}),
            },
            "pair-revoke" => {
                let id = value.get("arg").and_then(Value::as_str).unwrap_or("");
                match crate::pair::revoke(id) {
                    Ok(m) => json!({"ok": true, "message": m}),
                    Err(e) => json!({"ok": false, "message": e}),
                }
            }
            "adbd-on" => {
                if let Err(e) = config::save_adbd_keep(true) {
                    return json!({"ok": false, "message": e});
                }
                self.cfg.adbd_keep = true;
                self.adbd_state = "starting".into();
                self.adbd_last_error.clear();
                self.adbd_last_apply_at = 0;
                self.adbd_next_check_at = 0;
                self.adbd_backoff_secs = 2;
                self.adbd_pid = 0;
                self.next_health_at = util::now_secs();
                self.write_runtime();
                json!({
                    "ok": true,
                    "message": format!("已开启维持 ADB 调试：adbd 将监听端口 {}（如需重启 adbd，当前 adb 连接会短暂断开并自动重连）", self.cfg.adbd_port),
                    "adbdPort": self.cfg.adbd_port
                })
            }
            "adbd-off" => {
                if self.cfg.adb_silent == "privileged" {
                    return json!({"ok": false, "message": "仅特权静默调试依赖维持 ADB 调试（TCP 监听）；请先把静默调试切回“关闭”再关闭维持 ADB 调试"});
                }
                if let Err(e) = config::save_adbd_keep(false) {
                    return json!({"ok": false, "message": e});
                }
                let now = util::now_secs();
                self.cfg.adbd_keep = false;
                self.adbd_last_error.clear();
                self.adbd_last_apply_at = 0;
                self.adbd_backoff_secs = 2;
                let prop = adbd::current_port_prop().unwrap_or_default();
                if adbd::listening(self.cfg.adbd_port) || !prop.trim().is_empty() {
                    self.adbd_state = "stopping".into();
                    self.adbd_next_check_at = now + 1;
                    self.next_health_at = now;
                    self.write_runtime();
                    json!({"ok": true, "message": "已关闭维持 ADB 调试，正在停止 TCP 调试监听（adbd 将重启）"})
                } else {
                    self.adbd_state = "off".into();
                    self.adbd_next_check_at = 0;
                    self.write_runtime();
                    json!({"ok": true, "message": "已关闭维持 ADB 调试"})
                }
            }
            "adbd-port" => {
                let raw = value.get("arg").and_then(Value::as_str).unwrap_or("");
                let port = match config::parse_adbd_port(raw) {
                    Ok(p) => p,
                    Err(e) => return json!({"ok": false, "message": e}),
                };
                if let Err(e) = config::save_adbd_port(port) {
                    return json!({"ok": false, "message": e});
                }
                let changed = self.cfg.adbd_port != port;
                self.cfg.adbd_port = port;
                let now = util::now_secs();
                if self.cfg.adbd_keep {
                    if changed {
                        self.adbd_state = "starting".into();
                        self.adbd_last_error.clear();
                        self.adbd_last_apply_at = 0;
                        self.adbd_backoff_secs = 2;
                    }
                    self.adbd_next_check_at = 0;
                    self.adb_proxy_next_restart_at = 0;
                    self.adb_proxy_backoff_secs = 1;
                    self.next_health_at = now;
                    self.write_runtime();
                    let note = if self.cfg.adb_silent == "privileged" {
                        format!("（仅特权静默的内部端口将改为 {}）", adbd::proxy_backend_port(port))
                    } else {
                        String::new()
                    };
                    json!({"ok": true, "message": format!("已保存 ADB 端口 {}{}，正在应用", port, note), "adbdPort": port})
                } else {
                    json!({"ok": true, "message": format!("已保存 ADB 端口 {}（开启“维持 ADB 调试”后生效）", port), "adbdPort": port})
                }
            }
            "auth-retry" => {
                self.auth.attempts = 0;
                self.auth.state = "idle".into();
                self.auth.cooldown_until = 0;
                self.auth.last_error.clear();
                self.auth.last_attempt_at = 0;
                self.save_auth();
                self.tick();
                json!({"ok": true, "message": "已触发自动登录重试"})
            }
            "auth-open" => match self.open_login_visible() {
                Ok(v) => v,
                Err(e) => json!({"ok": false, "message": e}),
            },
            "auth-url" => match self.get_auth_url() {
                Ok(url) => json!({"ok": true, "message": "ok", "url": url}),
                Err(e) => json!({"ok": false, "message": e}),
            },
            "engine-check" => match engine::check() {
                Ok(v) => json!({"ok": true, "message": "已检查最新引擎版本", "engine": v}),
                Err(e) => json!({"ok": false, "message": e}),
            },
            "engine-prepare" => match engine::prepare() {
                Ok(v) => json!({"ok": true, "message": "引擎已下载并校验，等待应用", "engine": v}),
                Err(e) => json!({"ok": false, "message": e}),
            },
            "engine-apply" => self.cmd_engine_apply(),
            "engine-reset" => {
                self.stop_all_components();
                match engine::set_current(None) {
                    Ok(()) => match self.start_runtime() {
                        Ok(()) => json!({"ok": true, "message": "已恢复内置兼容引擎", "engine": engine::status_json()}),
                        Err(e) => json!({"ok": false, "message": e}),
                    },
                    Err(e) => json!({"ok": false, "message": format!("恢复内置引擎失败：{e}")}),
                }
            }
            "migrate-state" => {
                match util::migrate_legacy_state_if_needed() {
                    Some(msg) => json!({"ok": true, "message": msg}),
                    None => json!({"ok": true, "message": "无需迁移"}),
                }
            }
            other => json!({"ok": false, "message": format!("不支持的命令：{other}")}),
        }
    }

    fn handle_conn(&mut self, stream: UnixStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(3000)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(5000)));
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        });
        let mut line = String::new();
        let mut writer = stream;
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.len() > 65536 {
            let _ = writeln!(writer, "{{\"ok\":false,\"message\":\"request too large\"}}");
            return;
        }
        let value: Value = match serde_json::from_str(line.trim()) {
            Ok(v) => v,
            Err(_) => {
                let _ = writeln!(writer, "{{\"ok\":false,\"message\":\"invalid request\"}}");
                return;
            }
        };
        let resp = self.dispatch(&value);
        let _ = writeln!(writer, "{}", resp);
        let _ = writer.flush();
    }

    fn stop_adb_proxy(&mut self) -> bool {
        let had = self.adb_proxy.is_some();
        if let Some(mut c) = self.adb_proxy.take() {
            stop_child(&mut c, 800);
        }
        self.adb_proxy_pid = 0;
        self.adb_proxy_port = 0;
        self.adb_proxy_backend = 0;
        had
    }

    fn spawn_adb_proxy(&mut self, listen: u16, backend: u16) -> Result<(), String> {
        self.stop_adb_proxy();
        let exe = std::env::current_exe().map_err(|e| format!("定位 nextd 可执行文件失败：{e}"))?;
        let args = vec!["_adb-proxy".to_string(), listen.to_string(), backend.to_string()];
        let mut cmd = escaped_command(&exe, &args, &[]);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
                if libc::getppid() == 1 {
                    libc::_exit(0);
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("启动静默 ADB 代理失败：{e}"))?;
        self.adb_proxy_pid = child.id() as i32;
        self.adb_proxy = Some(child);
        self.adb_proxy_port = listen;
        self.adb_proxy_backend = backend;
        for _ in 0..40 {
            if health::tcp_listening_any(listen) {
                return Ok(());
            }
            if let Some(c) = self.adb_proxy.as_mut() {
                if let Ok(Some(_)) = c.try_wait() {
                    self.adb_proxy = None;
                    self.adb_proxy_pid = 0;
                    self.adb_proxy_port = 0;
                    self.adb_proxy_backend = 0;
                    return Err("静默 ADB 代理启动后立即退出".into());
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.stop_adb_proxy();
        Err(format!("静默 ADB 代理未在端口 {listen} 监听"))
    }

    /// Apply/restore the global `ro.adb.secure` override. Returns whether adbd
    /// needs a restart for the new value to take effect.
    fn adb_apply_secure(&mut self, want_insecure: bool) -> Result<bool, String> {
        if want_insecure {
            if self.adb_secure_state == Some(true) {
                return Ok(false);
            }
            let cur = adbd::secure_prop().unwrap_or_else(|| "1".into());
            let orig_path = paths::cfg_dir().join("adb-secure-orig");
            if !orig_path.exists() {
                let orig = if cur == "0" { "1".to_string() } else { cur.clone() };
                adbd::save_secure_orig(&orig)?;
            }
            if cur != "0" {
                adbd::set_secure_prop("0")?;
            }
            self.adb_secure_state = Some(true);
            Ok(cur != "0")
        } else {
            if self.adb_secure_state == Some(false) {
                return Ok(false);
            }
            let orig = adbd::load_secure_orig();
            let cur = adbd::secure_prop().unwrap_or_default();
            let changed = cur == "0";
            if changed {
                adbd::set_secure_prop(&orig)?;
            }
            self.adb_secure_state = Some(false);
            Ok(changed)
        }
    }

    fn adb_suspend_cleanup(&mut self) {
        if self.adb_proxy.is_some() {
            self.stop_adb_proxy();
        }
        let mut restart = false;
        if self.adb_secure_state != Some(false) {
            match self.adb_apply_secure(false) {
                Ok(changed) => restart = changed,
                Err(e) => log_error(&format!("restore ro.adb.secure failed: {e}")),
            }
        }
        if restart && util::pid_of_comm("adbd").is_some() {
            if let Err(e) = adbd::restart_adbd() {
                log_error(&format!("restart adbd after restoring auth failed: {e}"));
            }
        }
        self.adb_policy_error.clear();
        self.adb_proxy_next_restart_at = 0;
        self.adbd_state = "off".into();
        self.adbd_last_error.clear();
        self.adbd_pid = 0;
        self.write_runtime();
    }

    /// Reconcile the ADB master switch, three-state silent policy and TCP
    /// maintenance. Called from tick(); commands reset `adbd_next_check_at`.
    fn adbd_tick(&mut self, now: u64) {
        if self.adbd_next_check_at > now {
            return;
        }
        let mut adbd_pid = if self.adbd_pid > 0 && util::pid_alive(self.adbd_pid) {
            self.adbd_pid
        } else {
            util::pid_of_comm("adbd").unwrap_or(0)
        };
        let mut usb = self.adb_usb_cache;
        if usb.is_none() {
            usb = adbd::usb_enabled();
            if usb.is_some() {
                self.adb_usb_cache = usb;
            }
        }
        if usb == Some(false) && adbd_pid != 0 {
            if let Some(live) = adbd::usb_enabled() {
                if live {
                    usb = Some(true);
                    self.adb_usb_cache = Some(true);
                }
            }
        } else if usb == Some(true) && adbd_pid == 0 {
            if let Some(live) = adbd::usb_enabled() {
                if !live {
                    usb = Some(false);
                    self.adb_usb_cache = Some(false);
                }
            }
        }
        let Some(usb_on) = usb else {
            self.adbd_next_check_at = now + 5;
            return;
        };
        let silent = self.cfg.adb_silent.clone();
        let want_proxy = usb_on && silent == "privileged";
        let want_secure_zero = usb_on && silent == "all";
        let backend = if want_proxy { adbd::proxy_backend_port(self.cfg.adbd_port) } else { 0 };
        let want_tcp: Option<u16> = if !usb_on {
            None
        } else if silent == "privileged" {
            Some(backend)
        } else if self.cfg.adbd_keep {
            Some(self.cfg.adbd_port)
        } else {
            None
        };

        if !usb_on {
            let mut changed = false;
            if self.adb_proxy.is_some() {
                self.stop_adb_proxy();
                changed = true;
            }
            if self.adb_secure_state != Some(false) {
                match self.adb_apply_secure(false) {
                    Ok(_) => changed = true,
                    Err(e) => {
                        self.adb_policy_error = util::redact_line(&e);
                        log_error(&format!("restore ro.adb.secure failed: {e}"));
                        self.adbd_next_check_at = now + 5;
                        self.write_runtime();
                        return;
                    }
                }
            }
            adbd_pid = util::pid_of_comm("adbd").unwrap_or(0);
            if self.adbd_pid != 0 || adbd_pid != 0 || self.adbd_state != "off" {
                let _ = adbd::stop_adbd_raw();
                changed = true;
            }
            if changed || self.adbd_state != "off" {
                self.adbd_state = "off".into();
                self.adbd_last_error.clear();
                self.adb_policy_error.clear();
                self.adbd_pid = 0;
                self.adbd_last_apply_at = 0;
                self.adbd_next_check_at = now + if self.cfg.adbd_keep || silent != "off" { 2 } else { 10 };
                self.write_runtime();
            } else {
                self.adbd_next_check_at = now + if self.cfg.adbd_keep || silent != "off" { 2 } else { 10 };
            }
            return;
        }

        if silent == "privileged" && !self.cfg.adbd_keep {
            if config::save_adbd_keep(true).is_ok() {
                self.cfg.adbd_keep = true;
            }
        }
        if !want_proxy && self.adb_proxy.is_some() {
            self.stop_adb_proxy();
        }
        if want_proxy
            && self.adb_proxy.is_some()
            && (self.adb_proxy_port != self.cfg.adbd_port || self.adb_proxy_backend != backend)
        {
            self.stop_adb_proxy();
        }

        let need_restart = match self.adb_apply_secure(want_secure_zero) {
            Ok(changed) => changed,
            Err(e) => {
                let msg = util::redact_line(&e);
                self.adb_policy_error = msg.clone();
                self.adbd_last_error = msg.clone();
                self.adbd_state = "failed".into();
                self.adbd_backoff_secs = (self.adbd_backoff_secs * 2).clamp(2, 60);
                self.adbd_next_check_at = now + self.adbd_backoff_secs;
                log_error(&format!("adb secure policy failed: {msg}"));
                self.write_runtime();
                return;
            }
        };

        if let Some(port) = want_tcp {
            let alive = if adbd_pid > 0 && util::pid_alive(adbd_pid) {
                adbd_pid
            } else {
                util::pid_of_comm("adbd").unwrap_or(0)
            };
            let listening = adbd::listening(port);
            if listening && alive != 0 && !need_restart {
                if want_proxy {
                    let proxy_ok = self.adb_proxy.is_some()
                        && self.adb_proxy_pid > 0
                        && util::pid_alive(self.adb_proxy_pid)
                        && self.adb_proxy_port == self.cfg.adbd_port
                        && self.adb_proxy_backend == backend
                        && adbd::listening(self.cfg.adbd_port);
                    if !proxy_ok {
                        if self.adb_proxy.is_some() {
                            self.stop_adb_proxy();
                        }
                        if now < self.adb_proxy_next_restart_at {
                            self.adbd_next_check_at = now + 1;
                            self.write_runtime();
                            return;
                        }
                        match self.spawn_adb_proxy(self.cfg.adbd_port, backend) {
                            Ok(()) => {
                                self.adb_proxy_backoff_secs = 1;
                                self.adb_proxy_next_restart_at = 0;
                                self.adb_policy_error.clear();
                                self.adbd_last_error.clear();
                                self.adbd_state = "ok".into();
                                self.adbd_pid = alive;
                                self.adbd_next_check_at = now + 10;
                            }
                            Err(e) => {
                                let msg = util::redact_line(&e);
                                self.stop_adb_proxy();
                                self.adb_policy_error = msg.clone();
                                self.adbd_last_error = msg.clone();
                                self.adbd_state = "failed".into();
                                self.adb_proxy_backoff_secs = (self.adb_proxy_backoff_secs * 2).clamp(1, 60);
                                self.adb_proxy_next_restart_at = now + self.adb_proxy_backoff_secs;
                                self.adbd_next_check_at = now + 1;
                                log_error(&format!("adb silent proxy failed: {msg}"));
                            }
                        }
                    } else {
                        self.adb_policy_error.clear();
                        self.adbd_last_error.clear();
                        self.adbd_state = "ok".into();
                        self.adbd_pid = alive;
                        self.adbd_next_check_at = now + 10;
                    }
                } else {
                    self.adb_policy_error.clear();
                    self.adbd_last_error.clear();
                    self.adbd_state = "ok".into();
                    self.adbd_pid = alive;
                    self.adbd_next_check_at = now + 10;
                }
                self.write_runtime();
                return;
            }
            if self.adbd_state == "starting" && self.adbd_last_apply_at > 0 && !need_restart && alive != 0 {
                if now < self.adbd_last_apply_at.saturating_add(4) {
                    self.adbd_next_check_at = now + 1;
                    return;
                }
                let err = format!("adbd 未在端口 {port} 监听");
                self.adbd_backoff_secs = (self.adbd_backoff_secs * 2).clamp(2, 60);
                self.adbd_state = "failed".into();
                self.adbd_last_error = err.clone();
                self.adb_policy_error = err.clone();
                self.adbd_next_check_at = now + self.adbd_backoff_secs;
                log_error(&format!("adbd policy failed: {err} (retry in {}s)", self.adbd_backoff_secs));
                self.write_runtime();
                return;
            }
            if self.adb_proxy.is_some() {
                self.stop_adb_proxy();
            }
            let prev = self.adbd_state.clone();
            match adbd::apply(port) {
                Ok(()) => {
                    self.adbd_state = "starting".into();
                    self.adbd_last_error.clear();
                    self.adb_policy_error.clear();
                    self.adbd_last_apply_at = now;
                    self.adbd_next_check_at = now + 1;
                    self.adbd_pid = util::pid_of_comm("adbd").unwrap_or(0);
                    log_info(&format!("adbd policy apply requested on tcp port {port}"));
                }
                Err(e) => {
                    let msg = util::redact_line(&e);
                    self.adbd_backoff_secs = (self.adbd_backoff_secs * 2).clamp(2, 60);
                    self.adbd_state = "failed".into();
                    self.adbd_last_error = msg.clone();
                    self.adb_policy_error = msg.clone();
                    self.adbd_next_check_at = now + self.adbd_backoff_secs;
                    if prev != "failed" {
                        log_error(&format!("adbd policy apply failed: {msg} (retry in {}s)", self.adbd_backoff_secs));
                    }
                }
            }
            self.write_runtime();
            return;
        }

        // No TCP listener desired (USB-only or allow-all with keep off).
        let alive = if adbd_pid > 0 && util::pid_alive(adbd_pid) {
            adbd_pid
        } else {
            util::pid_of_comm("adbd").unwrap_or(0)
        };
        let leave_tcp = self.adbd_state != "off";
        if need_restart || leave_tcp || alive == 0 {
            if leave_tcp {
                let _ = adbd::set_prop("service.adb.tcp.port", "");
            }
            match adbd::restart_adbd() {
                Ok(()) => {
                    self.adbd_state = "off".into();
                    self.adbd_last_error.clear();
                    self.adb_policy_error.clear();
                    self.adbd_pid = util::pid_of_comm("adbd").unwrap_or(0);
                    self.adbd_next_check_at = now + 10;
                }
                Err(e) => {
                    let msg = util::redact_line(&e);
                    self.adbd_backoff_secs = (self.adbd_backoff_secs * 2).clamp(2, 60);
                    self.adbd_state = "failed".into();
                    self.adbd_last_error = msg.clone();
                    self.adb_policy_error = msg.clone();
                    self.adbd_next_check_at = now + self.adbd_backoff_secs;
                    log_error(&format!("adbd restart failed: {msg}"));
                }
            }
            self.write_runtime();
            return;
        }
        if self.adbd_state != "off" || self.adbd_pid != alive {
            self.adbd_state = "off".into();
            self.adbd_pid = alive;
            self.adbd_last_error.clear();
            self.adb_policy_error.clear();
            self.write_runtime();
        }
        self.adbd_next_check_at = now + 10;
    }

    fn check_children(&mut self) {
        let now = util::now_secs();
        if let Some(child) = self.tailscaled.as_mut() {
            match child.try_wait() {
                Ok(Some(st)) => {
                    log_error(&format!("tailscaled exited unexpectedly ({st})"));
                    self.tailscaled = None;
                    self.tailscaled_pid = 0;
                    self.lifecycle = "failed".into();
                    self.next_restart_at = now + self.backoff_secs.max(1);
                    self.write_runtime();
                }
                Ok(None) => {}
                Err(_) => {}
            }
        }
        if let Some(child) = self.web.as_mut() {
            if let Ok(Some(_)) = child.try_wait() {
                self.web = None;
                self.web_pid = 0;
            }
        }
        if let Some(child) = self.tun_bridge.as_mut() {
            if let Ok(Some(st)) = child.try_wait() {
                log_error(&format!("userspace tunnel bridge exited unexpectedly ({st})"));
                self.tun_bridge = None;
                self.tun_bridge_pid = 0;
                self.tun_next_restart_at = now + self.tun_backoff_secs.max(1);
                self.tun_backoff_secs = (self.tun_backoff_secs * 2).clamp(1, 60);
            }
        }
        if let Some(child) = self.adb_proxy.as_mut() {
            if let Ok(Some(st)) = child.try_wait() {
                log_error(&format!("adb silent proxy exited unexpectedly ({st})"));
                self.adb_proxy = None;
                self.adb_proxy_pid = 0;
                self.adb_proxy_port = 0;
                self.adb_proxy_backend = 0;
                self.adb_policy_error = format!("静默 ADB 代理已退出（{st}）");
                self.adbd_state = "failed".into();
                self.adb_proxy_next_restart_at = now + self.adb_proxy_backoff_secs.max(1);
                self.adb_proxy_backoff_secs = (self.adb_proxy_backoff_secs * 2).clamp(1, 60);
                self.adbd_next_check_at = 0;
                self.next_health_at = now;
                self.write_runtime();
            }
        }
    }

    fn tick(&mut self) {
        let now = util::now_secs();
        let old_mode = self.cfg.mode.clone();
        if let Ok(c) = config::load() {
            self.cfg = c;
        }
        if self.cfg.mode != old_mode && self.tailscaled.is_some() {
            log_info(&format!("mode changed {} -> {}; restarting runtime", old_mode, self.cfg.mode));
            self.stop_all_components();
            self.next_restart_at = now;
            self.last_backend = None;
        }
        if self.cfg.mode != "userspace" && self.tun_bridge.is_some() {
            self.stop_tun_bridge();
        }
        self.enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
        if !self.enabled {
            if self.lifecycle != "disabled" {
                self.stop_all_components();
                self.lifecycle = "disabled".into();
                self.write_runtime();
            }
            if self.adb_proxy.is_some() || self.adb_secure_state != Some(false) {
                self.adb_suspend_cleanup();
            }
            self.next_health_at = now + 5;
            return;
        }
        if !self.wanted {
            if self.lifecycle != "stopped" {
                self.stop_all_components();
                self.lifecycle = "stopped".into();
                self.write_runtime();
            }
            if self.adb_proxy.is_some() || self.adb_secure_state != Some(false) {
                self.adb_suspend_cleanup();
            }
            self.next_health_at = now + 5;
            return;
        }
        // adbd maintenance is independent of the Tailscale backend state.
        self.adbd_tick(now);
        // Drop stale `once` ADB grants (pending keys that were never used).
        if now >= self.adb_grants_cleanup_at {
            crate::adbproxy::cleanup_grants();
            self.adb_grants_cleanup_at = now + 30;
        }
        // Ensure tailscaled is running with bounded restart backoff.
        if self.tailscaled.is_none() {
            if self.next_restart_at == 0 {
                self.next_restart_at = now;
            }
            if now >= self.next_restart_at {
                self.stop_web();
                match self.spawn_tailscaled() {
                    Ok(()) => {
                        log_info("tailscaled started");
                        self.lifecycle = "running".into();
                        self.last_backend = None;
                        if let Err(e) = self.spawn_web() {
                            log_info(&format!("web panel start failed: {e}"));
                        }
                    }
                    Err(e) => {
                        log_error(&e);
                        self.backoff_secs = (self.backoff_secs * 2).clamp(1, 60);
                        self.next_restart_at = now + self.backoff_secs;
                        self.lifecycle = "failed".into();
                    }
                }
                self.write_runtime();
            }
        } else {
            // Reset backoff once the daemon has been healthy for a minute.
            if now.saturating_sub(self.daemon_started_at) > 60 {
                self.backoff_secs = 1;
            }
        }
        // Web panel watchdog: recreate when wanted, missing and past its backoff.
        if self.tailscaled.is_some() && !health::tcp_listening(self.cfg.web_port()) && now >= self.web_backoff_until {
            if let Err(e) = self.spawn_web() {
                log_info(&format!("web panel recovery failed: {e}"));
                self.web_backoff_until = now + 10;
            } else {
                self.web_backoff_until = 0;
            }
        }
        // Userspace tunnel bridge watchdog.
        if self.cfg.mode == "userspace" && self.tailscaled.is_some() {
            let desired = Self::bridge_key(&self.cfg);
            if self.tun_bridge.is_some() && self.tun_bridge_args != desired {
                self.stop_tun_bridge();
            }
            if self.tun_bridge.is_none() && now >= self.tun_next_restart_at {
                match self.spawn_tun_bridge() {
                    Ok(()) => {}
                    Err(e) => {
                        log_info(&format!("userspace tunnel bridge start failed: {e}"));
                        self.tun_backoff_secs = (self.tun_backoff_secs * 2).clamp(1, 60);
                        self.tun_next_restart_at = now + self.tun_backoff_secs;
                    }
                }
            }
        }
        self.ensure_helper_service(now);
        let status = if self.tailscaled.is_some() {
            localapi::status(&paths::socket_file(), 700).ok()
        } else {
            None
        };
        let backend = status
            .as_ref()
            .and_then(|s| s.get("BackendState"))
            .and_then(Value::as_str)
            .map(String::from);
        if self.last_backend.as_deref() != backend.as_deref() {
            log_info(&format!("backend -> {}", backend.as_deref().unwrap_or("unknown")));
            self.last_backend = backend.clone();
        }
        let has_health = status
            .as_ref()
            .map(|s| s.get("Health").and_then(Value::as_array).map(|a| !a.is_empty()).unwrap_or(false))
            .unwrap_or(false);
        let healed = self.heal_dns_prefs(status.as_ref());
        self.last_status = status;
        self.check_auth(backend.as_deref());
        if self.tailscaled.is_some() {
            self.lifecycle = match backend.as_deref() {
                Some("Running") => "running".into(),
                None => "starting".into(),
                _ => "degraded".into(),
            };
        }
        let restarted_stuck = self.maybe_restart_stuck_backend(backend.as_deref(), now);
        self.write_runtime();
        if restarted_stuck {
            self.next_health_at = now + 1;
            return;
        }
        let urgent = matches!(backend.as_deref(), Some("NeedsLogin") | Some("Starting"))
            || backend.is_none()
            || self.auth.state == "attempting"
            || self.tailscaled.is_none()
            || (self.cfg.mode == "userspace" && self.tun_bridge.is_none())
            || healed
            || has_health;
        let interval = if urgent { 1 } else { 10 };
        // Wake up in time for auth cooldown and daemon restart deadlines.
        let mut next = now + interval;
        if self.auth.state == "cooldown" && self.auth.cooldown_until > now {
            next = next.min(self.auth.cooldown_until + 1);
        }
        if self.next_restart_at > now {
            next = next.min(self.next_restart_at);
        }
        if self.tun_next_restart_at > now {
            next = next.min(self.tun_next_restart_at);
        }
        if self.adbd_next_check_at > 0 {
            next = next.min(self.adbd_next_check_at);
        }
        self.next_health_at = next;
    }

    fn reapply_usb_default_on_charge(&mut self, reason: &str) {
        if !self.enabled || !self.wanted {
            return;
        }
        let mode = self.cfg.usb_default.trim().to_string();
        // Only re-apply a preference the user explicitly chose in the ADB page.
        // Falling back to the system default would switch USB composition on
        // devices that never used this feature (e.g. Honor default "none"
        // dropped the USB ADB interface while charging).
        if mode.is_empty() {
            log_info(&format!("charging re-apply skipped ({reason}): no saved default USB preference"));
            return;
        }
        if !crate::usbpref::MODES.contains(&mode.as_str()) {
            log_info(&format!("charging re-apply skipped ({reason}): invalid default USB preference {mode}"));
            return;
        }
        log_info(&format!("charging event ({reason}): re-applying default USB preference {mode}"));
        thread::spawn(move || {
            // Some ROMs clear the developer-options USB debugging switch on
            // boot. Restore it *before* applying the default USB mode:
            // usbpref::apply_mode only adds the ADB interface back when
            // adb_enabled is already 1, so doing this afterwards would leave
            // a charging-only composition with no ADB interface. Only act on
            // a definite "off" reading; never guess when the switch is
            // unreadable.
            if crate::adbd::usb_enabled() == Some(false) {
                match crate::adbd::set_usb_enabled(true) {
                    Ok(()) => log_info("charging re-apply: USB debugging switch restored (adb_enabled=1)"),
                    Err(e) => log_info(&format!("charging re-apply: failed to restore USB debugging: {e}")),
                }
            }
            match crate::usbpref::apply_mode(&mode) {
                Ok(_) => log_info(&format!("charging re-apply ok: {mode}")),
                Err(e) => log_info(&format!("charging re-apply failed: {e}")),
            }
        });
    }

    fn run_loop(&mut self) {
        let charge_events = crate::uevent::ChargeEvents::open();
        if charge_events.is_none() {
            log_info("charge uevent listener unavailable; charging re-apply disabled");
        }
        let charge_fd = charge_events.as_ref().map(|e| e.fd()).unwrap_or(-1);
        let mut charging = crate::uevent::is_charging();
        // Re-apply once on every daemon start, not only while charging: ROMs
        // that reset developer options on boot clear adb_enabled even when the
        // device is running on battery. The charge edge below still covers
        // plug-in later in the session.
        self.reapply_usb_default_on_charge("startup");
        while !self.exit {
            let now = util::now_secs();
            let mut deadline = self.next_health_at.max(now + 1);
            if self.next_restart_at > 0 && self.next_restart_at < deadline {
                deadline = self.next_restart_at.max(now + 1);
            }
            if self.tun_next_restart_at > 0 && self.tun_next_restart_at < deadline {
                deadline = self.tun_next_restart_at.max(now + 1);
            }
            if self.adbd_next_check_at > 0 && self.adbd_next_check_at < deadline {
                deadline = self.adbd_next_check_at.max(now + 1);
            }
            let timeout_ms = ((deadline.saturating_sub(now)) * 1000).clamp(20, 10_000) as i32;
            let mut fds = [
                libc::pollfd { fd: self.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: self.sig_r, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: charge_fd, events: libc::POLLIN, revents: 0 },
            ];
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 3, timeout_ms) };
            if rc > 0 {
                if fds[1].revents & libc::POLLIN != 0 {
                    let mut sig_buf = [0u8; 64];
                    let mut stop_requested = false;
                    loop {
                        let n = unsafe { libc::read(self.sig_r, sig_buf.as_mut_ptr() as *mut libc::c_void, sig_buf.len()) };
                        if n <= 0 {
                            break;
                        }
                    }
                    // SIGTERM/SIGINT share the pipe; distinguish by whether the
                    // daemon was signalled externally is not trivial here, so just
                    // reap children. External termination is uncommon; ownership
                    // files allow a later start to clean up.
                    self.check_children();
                    let _ = &mut stop_requested;
                    self.next_health_at = self.next_health_at.min(util::now_secs() + 2);
                }
                if fds[0].revents & libc::POLLIN != 0 {
                    loop {
                        match self.listener.accept() {
                            Ok((stream, _)) => self.handle_conn(stream),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(_) => break,
                        }
                    }
                }
                if fds[2].revents & libc::POLLIN != 0 {
                    if let Some(events) = charge_events.as_ref() {
                        if events.drain() {
                            let now_charging = crate::uevent::is_charging();
                            if now_charging && !charging {
                                charging = true;
                                self.reapply_usb_default_on_charge("uevent");
                            } else if !now_charging {
                                charging = false;
                            }
                        }
                    }
                }
            }
            if self.exit {
                break;
            }
            let now2 = util::now_secs();
            if now2 >= self.next_health_at
                || (self.next_restart_at > 0 && now2 >= self.next_restart_at)
                || (self.tun_next_restart_at > 0 && now2 >= self.tun_next_restart_at)
                || (self.adbd_next_check_at > 0 && now2 >= self.adbd_next_check_at)
            {
                self.tick();
            }
        }
        self.stop_all_components();
        self.adb_suspend_cleanup();
        let _ = fs::remove_file(paths::control_sock());
        let _ = fs::remove_file(paths::nextd_pid_file());
    }
}

/// System exemption bits that let the helper survive Doze / background limits,
/// matching what dualwifi grants for its portal APK. These do not bypass the
/// vendor auto-run check for a cold process start; the helper still needs to be
/// opened once (from WebUI or the temporary launcher alias) to start its FGS.
fn ensure_helper_exemptions(pkg: &str) {
    let commands: Vec<Vec<String>> = vec![
        vec!["pm".into(), "grant".into(), pkg.into(), "android.permission.POST_NOTIFICATIONS".into()],
        vec!["appops".into(), "set".into(), pkg.into(), "START_FOREGROUND".into(), "allow".into()],
        vec!["appops".into(), "set".into(), pkg.into(), "RUN_IN_BACKGROUND".into(), "allow".into()],
        vec!["appops".into(), "set".into(), pkg.into(), "RUN_ANY_IN_BACKGROUND".into(), "allow".into()],
        vec!["appops".into(), "set".into(), pkg.into(), "SYSTEM_ALERT_WINDOW".into(), "allow".into()],
        vec!["appops".into(), "set".into(), pkg.into(), "WAKE_LOCK".into(), "allow".into()],
        vec!["cmd".into(), "deviceidle".into(), "whitelist".into(), format!("+{pkg}")],
    ];
    for cmd in commands {
        let refs: Vec<&str> = cmd.iter().map(String::as_str).collect();
        match util::capture_timeout(5, &refs[0], &refs[1..]) {
            Ok((0, _, _)) => {}
            Ok((code, _, err)) => log_info(&format!("helper exemption failed ({code}): {} ({})", cmd.join(" "), err.trim())),
            Err(e) => log_info(&format!("helper exemption error: {} ({e})", cmd.join(" "))),
        }
    }
    log_info("helper exemptions applied");
}

pub fn run(boot: bool) -> i32 {
    if paths::ensure_dirs().is_err() {
        eprintln!("无法创建数据目录");
        return 1;
    }
    // Normalize our own environment before any child or helper command is
    // spawned: inherited cwd/TMPDIR/HOME may be invalid when a module manager
    // starts us (see escaped_command).
    let data = paths::data_dir();
    let logs = paths::log_dir();
    let tmp = paths::run_dir().join("tmp");
    let _ = fs::create_dir_all(&logs);
    let _ = fs::create_dir_all(&tmp);
    let _ = std::env::set_current_dir(&data);
    std::env::set_var("TS_LOGS_DIR", &logs);
    std::env::set_var("HOME", &data);
    std::env::set_var("TMPDIR", &tmp);
    // Single instance flock.
    let lock_path = paths::lock_file();
    let lock = match OpenOptions::new().create(true).write(true).open(&lock_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("open lock: {e}");
            return 1;
        }
    };
    let locked = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if locked != 0 {
        // Another daemon is already alive.
        return 0;
    }
    escape_self_cgroup();
    let _ = util::write_private(&paths::nextd_pid_file(), format!("{}\n", std::process::id()).as_bytes());

    let sig_r = setup_signal_pipe();
    let sock_path = paths::control_sock();
    let _ = fs::remove_file(&sock_path);
    let listener = match UnixListener::bind(&sock_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind control socket: {e}");
            return 1;
        }
    };
    if let Err(e) = listener.set_nonblocking(true) {
        eprintln!("set_nonblocking: {e}");
        return 1;
    }

    let cfg = config::load().unwrap_or_default();
    let enabled = !(paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists());
    let mut wanted = util::read_trim(&paths::wanted_file()).map(|v| v != "0").unwrap_or(true);
    if boot {
        wanted = true;
    }
    let daemon_secret = Arc::new(Mutex::new(String::new()));
    let mut d = Daemon {
        listener,
        sig_r,
        cfg,
        enabled,
        wanted,
        tailscaled: None,
        tailscaled_pid: 0,
        daemon_started_at: 0,
        web: None,
        web_pid: 0,
        web_backoff_until: 0,
        auth: AuthState::load(),
        login_child: None,
        auth_url: daemon_secret,
        last_status: None,
        last_backend: None,
        lifecycle: "starting".into(),
        backoff_secs: 1,
        next_restart_at: 0,
        next_health_at: util::now_secs(),
        exit: false,
        registered: Some(lock),
        last_pref_fix_at: 0,
        tun_bridge: None,
        tun_bridge_pid: 0,
        tun_bridge_args: String::new(),
        tun_backoff_secs: 1,
        tun_next_restart_at: 0,
        adbd_state: "off".into(),
        adbd_last_error: String::new(),
        adbd_next_check_at: 0,
        adbd_backoff_secs: 2,
        adbd_last_apply_at: 0,
        adbd_pid: 0,
        adb_usb_cache: None,
        adb_secure_state: None,
        adb_proxy: None,
        adb_proxy_pid: 0,
        adb_proxy_port: 0,
        adb_proxy_backend: 0,
        adb_proxy_backoff_secs: 1,
        adb_proxy_next_restart_at: 0,
        adb_grants_cleanup_at: 0,
        adb_policy_error: String::new(),
        runtime_key: String::new(),
        last_dns_check_at: 0,
        helper_cache: None,
        helper_ensure_at: 0,
        stuck_since: 0,
        stuck_restart_at: 0,
        stuck_backoff_secs: 60,
    };
    if boot && enabled {
        d.set_wanted(true);
    } else if boot {
        d.set_wanted(false);
    }
    if d.auth.state == "attempting" {
        // A previous daemon died mid-attempt; treat as a fresh failure so the
        // next tick can retry after cooldown instead of hanging in attempting.
        d.auth.state = "cooldown".into();
        d.auth.helper_started_at = 0;
        d.auth.cooldown_until = util::now_secs() + 5;
    }
    log_info(&format!(
        "daemon starting pid={} enabled={} wanted={} version={}",
        std::process::id(),
        d.enabled,
        d.wanted,
        paths::module_version()
    ));
    d.write_runtime();
    d.tick();
    let pkg_for_exempt = d.cfg.auth_package.clone();
    if health::package_installed(&pkg_for_exempt) {
        thread::spawn(move || ensure_helper_exemptions(&pkg_for_exempt));
    }
    d.run_loop();
    log_info("daemon stopped");
    0
}

pub fn cli_boot() -> i32 {
    if paths::mod_dir().join("disable").exists() || paths::mod_dir().join("remove").exists() {
        return 0;
    }
    if UnixStream::connect(paths::control_sock()).is_ok() {
        // Already running; ask for a start so boot always brings the service up.
        let _ = send_cmd("start", 20_000);
        return 0;
    }
    let _ = spawn_daemon(true);
    match wait_control(3000) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn spawn_daemon(boot: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon");
    if boot {
        cmd.arg("--boot");
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().map_err(|e| format!("启动守护进程失败：{e}"))?;
    Ok(())
}

fn wait_control(timeout_ms: u64) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if UnixStream::connect(paths::control_sock()).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("守护进程未在预期时间内就绪".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn ensure_daemon() -> Result<(), String> {
    if UnixStream::connect(paths::control_sock()).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(paths::control_sock());
    spawn_daemon(false)?;
    wait_control(3000)
}

pub fn send_cmd(cmd: &str, timeout_ms: u64) -> Result<Value, String> {
    send_cmd_arg(cmd, None, timeout_ms)
}

pub fn send_cmd_arg(cmd: &str, arg: Option<&str>, timeout_ms: u64) -> Result<Value, String> {
    let mut stream = UnixStream::connect(paths::control_sock()).map_err(|e| format!("连接守护进程失败：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
    let mut req = json!({"cmd": cmd});
    if let Some(a) = arg {
        req["arg"] = json!(a);
    }
    let req = req.to_string();
    stream.write_all(format!("{req}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|e| format!("等待守护进程响应失败：{e}"))?;
    if n == 0 {
        return Err("守护进程没有响应".into());
    }
    serde_json::from_str(line.trim()).map_err(|e| format!("响应格式错误：{e}"))
}

pub fn cli_command(cmd: &str, extra: Option<&str>) -> i32 {
    let (timeout, structured) = match cmd {
        "engine-prepare" => (240_000, true),
        "engine-apply" | "engine-reset" => (70_000, true),
        "engine-check" => (45_000, true),
        "restart" | "start" | "stop" | "enable" | "disable" | "toggle" | "lan-auto" | "lan-local" | "lan-tailscale" => (40_000, false),
        "web-ensure" | "web-restart" => (15_000, true),
        "usb-pref" => (12_000, true),
        "usb-default" => (18_000, false),
        "auth-url" => (15_000, true),
        "auth-open" | "auth-retry" | "auto-auth-on" | "auto-auth-off" | "adbd-on" | "adbd-off" | "adbd-port"
        | "adb-usb-on" | "adb-usb-off" | "adb-silent" | "migrate-state" | "shutdown" | "ping" => (20_000, false),
        "adb-grant" | "adb-revoke" | "pair-accept" | "pair-token-set" | "pair-revoke" | "pair-share-open" => (20_000, false),
        "adb-grants" => (15_000, true),
        "pair-share" | "pair-invites" => (40_000, true),
        _ => {
            eprintln!("未知命令：{cmd}");
            return 2;
        }
    };
    if let Err(e) = ensure_daemon() {
        eprintln!("{e}");
        return 1;
    }
    match send_cmd_arg(cmd, extra.map(str::trim).filter(|s| !s.is_empty()), timeout) {
        Ok(resp) => {
            let ok = resp.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if structured && ok {
                if let Some(engine) = resp.get("engine") {
                    util::print_stdout_line(&engine.to_string());
                } else {
                    util::print_stdout_line(&resp.to_string());
                }
                return 0;
            }
            let message = resp.get("message").and_then(Value::as_str).unwrap_or("").to_string();
            if ok {
                util::print_stdout_line(&message);
                0
            } else {
                util::print_stderr_line(&message);
                1
            }
        }
        Err(e) => {
            util::print_stderr_line(&e);
            1
        }
    }
}

#[cfg(test)]
mod auth_state_tests {
    use super::*;

    #[test]
    fn auto_restore_success_counter_roundtrips() {
        let mut st = AuthState::from_json(&json!({"lastSuccessAt": 100, "successCount": 4}));
        assert_eq!(st.last_success_at, 100);
        assert_eq!(st.success_count, 4);
        st.success_count = st.success_count.saturating_add(1);
        let saved = st.to_json();
        assert_eq!(saved.get("successCount").and_then(Value::as_u64), Some(5));
        assert_eq!(AuthState::from_json(&saved).success_count, 5);
        assert_eq!(AuthState::from_json(&json!({})).success_count, 0);
    }
}
