use serde_json::{json, Value};
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::paths;
use crate::util;

#[derive(Clone, Debug)]
pub struct Engine {
    pub dir: PathBuf,
    pub version: String,
    pub source: &'static str,
    pub tailscale: PathBuf,
    pub tailscaled: PathBuf,
    pub hev: PathBuf,
}

pub fn version_valid(v: &str) -> bool {
    let v = v.strip_prefix('v').unwrap_or(v);
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

pub fn version_tuple(v: &str) -> Option<(u32, u32, u32)> {
    let v = v.strip_prefix('v').unwrap_or(v);
    let mut it = v.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

pub fn version_at_least(a: &str, b: &str) -> bool {
    match (version_tuple(a), version_tuple(b)) {
        (Some(x), Some(y)) => x >= y,
        _ => false,
    }
}

pub fn bundled_version() -> String {
    util::read_trim(&paths::mod_dir().join("engine-version"))
        .or_else(|| util::read_trim(&paths::mod_dir().join("files/VERSION.txt")))
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| version_valid(v))
        .unwrap_or_else(|| "0.0.0".into())
}

fn ham_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        "amd64"
    }
}

pub fn verify_dir(dir: &Path) -> Result<(), String> {
    let manifest = fs::read_to_string(dir.join("engine.sha256")).map_err(|e| format!("engine.sha256: {e}"))?;
    let mut seen = 0;
    for line in manifest.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() != 2 {
            return Err("invalid engine manifest".into());
        }
        let (hash, rel) = (cols[0], cols[1]);
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid engine hash".into());
        }
        if !matches!(rel, "bin/tailscale" | "bin/tailscaled" | "engine-version") {
            return Err("unexpected engine file".into());
        }
        let path = dir.join(rel);
        let meta = fs::symlink_metadata(&path).map_err(|_| format!("missing {rel}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("{rel} is not a regular file"));
        }
        let actual = util::sha256_file(&path)?;
        if !actual.eq_ignore_ascii_case(hash) {
            return Err(format!("checksum mismatch for {rel}"));
        }
        seen += 1;
    }
    if seen != 3 {
        return Err("incomplete engine manifest".into());
    }
    Ok(())
}

pub fn select() -> Result<Engine, String> {
    let moddir = paths::mod_dir();
    let base_ver = bundled_version();
    let bundled = Engine {
        dir: moddir.clone(),
        version: base_ver.clone(),
        source: "bundled",
        tailscale: moddir.join("bin/tailscale"),
        tailscaled: moddir.join("bin/tailscaled"),
        hev: moddir.join("bin/hev-socks5-tunnel"),
    };
    let pointer = paths::engine_current();
    if let Ok(meta) = fs::symlink_metadata(&pointer) {
        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::canonicalize(&pointer) {
                let root = fs::canonicalize(paths::engines_dir()).ok();
                let inside = match (&root, target.parent()) {
                    (Some(root), Some(parent)) => root == parent,
                    _ => false,
                };
                if inside && verify_dir(&target).is_ok() {
                    let ver = util::read_trim(&target.join("engine-version"))
                        .map(|v| v.trim_start_matches('v').to_string())
                        .filter(|v| version_valid(v));
                    if let Some(ver) = ver {
                        if version_at_least(&ver, &base_ver) {
                            return Ok(Engine {
                                tailscale: target.join("bin/tailscale"),
                                tailscaled: target.join("bin/tailscaled"),
                                hev: PathBuf::from("/data/adb/modules/tailscaled-next/bin/hev-socks5-tunnel"),
                                dir: target,
                                version: ver,
                                source: "external",
                            });
                        }
                    }
                }
            }
        }
    }
    if !bundled.tailscaled.is_file() || !bundled.tailscale.is_file() {
        return Err("runtime daemon executable is missing".into());
    }
    Ok(bundled)
}

pub fn current_external() -> Option<PathBuf> {
    let pointer = paths::engine_current();
    let meta = fs::symlink_metadata(&pointer).ok()?;
    if !meta.file_type().is_symlink() {
        return None;
    }
    let target = fs::canonicalize(&pointer).ok()?;
    let root = fs::canonicalize(paths::engines_dir()).ok()?;
    if target.parent() == Some(root.as_path()) {
        Some(target)
    } else {
        None
    }
}

pub fn staged_version() -> String {
    let pointer = paths::engine_ready();
    let Ok(meta) = fs::symlink_metadata(&pointer) else { return String::new() };
    if !meta.file_type().is_symlink() {
        return String::new();
    }
    let Ok(target) = fs::canonicalize(&pointer) else { return String::new() };
    let Some(root) = fs::canonicalize(paths::engines_dir()).ok() else { return String::new() };
    if target.parent() != Some(root.as_path()) {
        return String::new();
    }
    if verify_dir(&target).is_err() {
        return String::new();
    }
    util::read_trim(&target.join("engine-version"))
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| version_valid(v))
        .unwrap_or_default()
}

pub fn offer_version() -> String {
    util::read_trim(&paths::engine_offer())
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| version_valid(v))
        .unwrap_or_default()
}

pub fn status_json() -> Value {
    let (current, source, engine_err) = match select() {
        Ok(e) => (e.version, e.source, String::new()),
        Err(e) => (String::new(), "missing", e),
    };
    let latest = offer_version();
    let staged = staged_version();
    let update_available = !latest.is_empty()
        && version_tuple(&latest).zip(version_tuple(&current)).map(|(a, b)| a > b).unwrap_or(false);
    json!({
        "current": current,
        "source": source,
        "bundled": bundled_version(),
        "latest": latest,
        "staged": staged,
        "policy": "official",
        "arch": ham_arch(),
        "updateAvailable": update_available,
        "error": engine_err,
    })
}

fn tool(name: &str, abs: &str) -> String {
    if Path::new(abs).exists() {
        abs.to_string()
    } else {
        name.to_string()
    }
}

fn curl(args: &[String]) -> Result<(), String> {
    let curl_bin = tool("curl", "/system/bin/curl");
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, _, stderr) = util::capture_timeout(220, &curl_bin, &refs)?;
    if code != 0 {
        return Err(format!("curl failed ({code}): {}", stderr.trim()));
    }
    Ok(())
}

pub fn check() -> Result<Value, String> {
    let tmp = paths::run_dir().join("engine-meta.tmp");
    let _ = fs::remove_file(&tmp);
    curl(&[
        "https://pkgs.tailscale.com/stable/?mode=json",
        "-o",
        tmp.to_str().ok_or("bad path")?,
        "--fail",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "10",
        "--max-time",
        "20",
        "--max-filesize",
        "524288",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect::<Vec<_>>())
    .map_err(|e| format!("检查更新失败：{e}"))?;
    let text = fs::read_to_string(&tmp).map_err(|e| format!("读取更新信息失败：{e}"))?;
    let _ = fs::remove_file(&tmp);
    let value: Value = serde_json::from_str(&text).map_err(|_| "更新信息格式错误".to_string())?;
    let version = value
        .get("TarballsVersion")
        .and_then(Value::as_str)
        .ok_or_else(|| "更新信息缺少版本号".to_string())?
        .to_string();
    if !version_valid(&version) {
        return Err("更新信息版本号无效".into());
    }
    util::write_private(&paths::engine_offer(), format!("{version}\n").as_bytes())
        .map_err(|e| format!("保存更新信息失败：{e}"))?;
    Ok(status_json())
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn prepare() -> Result<Value, String> {
    let version = offer_version();
    if version.is_empty() {
        return Err("请先点击“检查更新”".into());
    }
    let arch = ham_arch();
    if arch != "arm64" && arch != "arm" {
        return Err("Unsupported engine architecture".into());
    }
    fs::create_dir_all(paths::engines_dir()).map_err(|e| e.to_string())?;
    let work = paths::engines_dir().join(format!(".download.{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let guard = Cleanup(work.clone());
    let checksum_path = work.join("checksum");
    let archive = work.join("archive");

    let sha_url = format!("https://pkgs.tailscale.com/stable/tailscale_{version}_{arch}.tgz.sha256");
    curl(&[
        sha_url.as_str(),
        "-o",
        checksum_path.to_str().ok_or("bad path")?,
        "--fail",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "10",
        "--max-time",
        "20",
        "--max-filesize",
        "256",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect::<Vec<_>>())
    .map_err(|e| format!("下载校验信息失败：{e}"))?;
    let checksum_text = fs::read_to_string(&checksum_path).map_err(|e| e.to_string())?;
    let expected = checksum_text.split_whitespace().next().unwrap_or("").to_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("官方校验信息格式错误".into());
    }

    let tgz_url = format!("https://pkgs.tailscale.com/stable/tailscale_{version}_{arch}.tgz");
    curl(&[
        tgz_url.as_str(),
        "-o",
        archive.to_str().ok_or("bad path")?,
        "--fail",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "15",
        "--max-time",
        "180",
        "--max-filesize",
        "104857600",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect::<Vec<_>>())
    .map_err(|e| format!("下载引擎失败：{e}"))?;
    let actual = util::sha256_file(&archive)?;
    if actual != expected {
        return Err("官方压缩包校验失败".into());
    }
    fs::create_dir_all(work.join("bin")).map_err(|e| e.to_string())?;
    for binary in ["tailscale", "tailscaled"] {
        let member = format!("tailscale_{version}_{arch}/{binary}");
        let (lcode, listing, _) = util::capture_timeout(15, &tool("tar", "/system/bin/tar"), &["-tvzf", archive.to_str().unwrap(), &member])?;
        if lcode != 0 || listing.lines().count() != 1 || !listing.trim_start().starts_with('-') {
            return Err("引擎压缩包成员异常".into());
        }
        let dest = work.join("bin").join(binary);
        let out = fs::File::create(&dest).map_err(|e| e.to_string())?;
        let status = Command::new("timeout")
            .args([
                "-s",
                "KILL",
                "60",
                &tool("tar", "/system/bin/tar"),
                "-xOzf",
                archive.to_str().unwrap(),
                &member,
            ])
            .stdout(Stdio::from(out))
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("解压引擎失败：{e}"))?;
        if !status.success() {
            return Err("解压引擎失败".into());
        }
        let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o700));
        let ver_out = if binary == "tailscale" {
            util::capture_timeout(5, dest.to_str().unwrap(), &["version"])
        } else {
            util::capture_timeout(5, dest.to_str().unwrap(), &["--version"])
        }?;
        let reported = ver_out.1.lines().next().unwrap_or("").trim().to_string();
        if reported != version {
            return Err(format!("下载的引擎版本不匹配：{reported}"));
        }
    }
    util::write_private(&work.join("engine-version"), format!("{version}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut manifest = String::new();
    for rel in ["bin/tailscale", "bin/tailscaled", "engine-version"] {
        let hash = util::sha256_file(&work.join(rel))?;
        manifest.push_str(&format!("{hash}  {rel}\n"));
    }
    util::write_private(&work.join("engine.sha256"), manifest.as_bytes()).map_err(|e| e.to_string())?;
    verify_dir(&work)?;
    let _ = fs::remove_file(&archive);
    let _ = fs::remove_file(&checksum_path);
    let target = paths::engines_dir().join(format!("{version}-{arch}-{expected}"));
    if target.exists() {
        verify_dir(&target)?;
    } else {
        fs::rename(&work, &target).map_err(|e| format!("保存引擎失败：{e}"))?;
    }
    std::mem::forget(guard);
    set_link_atomic(&paths::engine_ready(), &target).map_err(|e| format!("标记待应用引擎失败：{e}"))?;
    Ok(status_json())
}

fn set_link_atomic(link: &Path, target: &Path) -> io::Result<()> {
    let tmp = link.with_extension(format!("tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    symlink(target, &tmp)?;
    fs::rename(&tmp, link)
}

pub fn set_current(target: Option<&Path>) -> Result<(), String> {
    let link = paths::engine_current();
    match target {
        Some(t) => set_link_atomic(&link, t).map_err(|e| e.to_string()),
        None => {
            if fs::symlink_metadata(&link).is_ok() {
                fs::remove_file(&link).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }
}

pub fn ready_target() -> Result<(PathBuf, String), String> {
    let link = paths::engine_ready();
    let meta = fs::symlink_metadata(&link).map_err(|_| "没有待应用的引擎，请先下载".to_string())?;
    if !meta.file_type().is_symlink() {
        return Err("待应用引擎记录无效".into());
    }
    let target = fs::canonicalize(&link).map_err(|_| "待应用引擎不存在".to_string())?;
    let root = fs::canonicalize(paths::engines_dir()).map_err(|e| e.to_string())?;
    if target.parent() != Some(root.as_path()) {
        return Err("待应用引擎路径无效".into());
    }
    verify_dir(&target)?;
    let version = util::read_trim(&target.join("engine-version"))
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| version_valid(v))
        .ok_or_else(|| "待应用引擎版本无效".to_string())?;
    Ok((target, version))
}

pub fn clear_ready() {
    let _ = fs::remove_file(paths::engine_ready());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(version_valid("1.106.5"));
        assert!(version_valid("v1.2.3"));
        assert!(!version_valid("1.2"));
        assert!(!version_valid("latest"));
        assert!(version_at_least("1.106.5", "1.104.7"));
        assert!(version_at_least("1.106.5", "1.106.5"));
        assert!(!version_at_least("1.104.7", "1.106.5"));
    }
}
