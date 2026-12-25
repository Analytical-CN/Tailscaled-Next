import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => fs.readFileSync(path.join(ROOT, p), "utf8");

test("adbd maintenance is wired through config, daemon and status", () => {
  const adbd = read("core/src/adbd.rs");
  assert.match(adbd, /service\.adb\.tcp\.port/);
  assert.match(adbd, /ctl\.restart/);
  assert.match(adbd, /ctl\.start/);
  assert.match(adbd, /tcp_listening_any/);
  const config = read("core/src/config.rs");
  assert.match(config, /DEFAULT_ADBD_PORT: u16 = 5354/);
  assert.match(config, /adbdKeep/);
  assert.match(config, /adbdPort/);
  const daemon = read("core/src/daemon.rs");
  for (const token of ['"adbd-on"', '"adbd-off"', '"adbd-port"', "fn adbd_tick", "adbd_next_check_at"]) {
    assert.ok(daemon.includes(token), `missing ${token}`);
  }
  const status = read("core/src/status.rs");
  assert.match(status, /"adbd": \{/);
  assert.match(status, /connectCommand/);
  assert.match(status, /adbd-not-listening/);
  assert.match(status, /adbd-listening-external/);
  const health = read("core/src/health.rs");
  assert.match(health, /tcp_listening_any/);
});

test("adbd maintenance keeps the authorization boundary in adbd.rs", () => {
  const adbd = read("core/src/adbd.rs");
  assert.doesNotMatch(adbd, /write.*adb_keys|adb_keys.*write/i);
  assert.doesNotMatch(adbd, /"pair"|adb pair|uiautomator|input tap/i);
  assert.doesNotMatch(adbd, /am start|monkey/);
});

test("adb proxy only auto-authorizes tailnet-presented keys without UI automation", () => {
  const proxy = read("core/src/adbproxy.rs");
  const daemon = read("core/src/daemon.rs");
  assert.match(proxy, /fn is_tailnet_ip/);
  assert.match(proxy, /o\[0\] == 100 && \(o\[1\] & 0xc0\) == 64/);
  assert.match(proxy, /ADB_AUTH_RSAPUBLICKEY/);
  assert.match(proxy, /ADB_KEYS_PATH/);
  assert.doesNotMatch(proxy, /uiautomator|input tap|input keyevent|am start|monkey|accessibility/i);
  assert.match(daemon, /"adb-usb-on" \| "adb-usb-off"/);
  assert.match(daemon, /"adb-silent"/);
  assert.match(daemon, /"adb-usb-on" \| "adb-usb-off" \| "adb-silent"/);
  assert.match(daemon, /_adb-proxy/);
  const status = read("core/src/status.rs");
  for (const field of ["usbDebugging", "silentActive", "proxyRunning", "backendPort", "secureOverride", "autoAuthorized", "adb-silent-not-ready"]) {
    assert.ok(status.includes(field), `missing status field ${field}`);
  }
  const config = read("core/src/config.rs");
  assert.match(config, /adbSilent/);
  assert.match(config, /parse_adb_silent/);
  assert.match(config, /cfg\.adb_silent = settings/);
});

test("USB debugging master switch and silent modes are documented", () => {
  const readme = read("README.md");
  assert.match(readme, /USB 调试/);
  assert.match(readme, /仅特权/);
  assert.match(readme, /一律允许/);
  const changelog = read("CHANGELOG.md");
  assert.match(changelog, /静默/);
});

test("adbd maintenance is off by default and documented", () => {
  const config = read("core/src/config.rs");
  assert.match(config, /adbd_keep: false/);
  const indexHtml = read("web/index.html");
  assert.match(indexHtml, /维持 ADB 调试/);
  const readme = read("README.md");
  assert.match(readme, /维持 ADB 调试/);
  assert.match(readme, /adbd-on/);
  const changelog = read("CHANGELOG.md");
  assert.match(changelog, /维持 ADB 调试/);
  const verification = read("docs/verification-beta1001.md");
  assert.match(verification, /维持 adbd/);
});

test("ADB authorization lifecycle is wired through proxy, daemon and status", () => {
  const proxy = read("core/src/adbproxy.rs");
  for (const token of [
    "GRANT_MODES",
    "PENDING_TTL_SECS",
    "fn fp_for_token",
    "fn remove_key_line",
    "fn conn_enter",
    "fn conn_leave",
    "pub fn set_grant_mode",
    "pub fn revoke_fp",
    "pub fn allow_fp",
    "pub fn cleanup_grants",
    "libc::flock",
    "AuthOutcome::Rejected",
  ]) {
    assert.ok(proxy.includes(token), `adbproxy missing ${token}`);
  }
  const daemon = read("core/src/daemon.rs");
  for (const token of ['"adb-grant"', '"adb-revoke"', '"adb-grants"', '"pair-accept"', "cleanup_grants", "fn open_login_url", "fn normalize_invite_url"]) {
    assert.ok(daemon.includes(token), `daemon missing ${token}`);
  }
  const status = read("core/src/status.rs");
  for (const field of ["grantMode", "grants", "adb_grants_file"]) {
    assert.ok(status.includes(field) || read("core/src/paths.rs").includes(field), `missing ${field}`);
  }
  assert.match(read("core/src/paths.rs"), /adb_grants_file/);
  assert.match(read("core/src/paths.rs"), /adb_grants_lock/);
  // Invite helper flow must never inject auto.js (LoginActivity pair extra).
  assert.match(read("auth-app/src/main/java/com/analyticalcn/tailscalednext/AuthWeb.java"), /injectScript/);
  assert.match(read("auth-app/src/main/java/com/analyticalcn/tailscalednext/LoginActivity.java"), /getBooleanExtra\("pair", false\)/);
  assert.match(read("auth-app/assets/auto.js"), /\/admin\/invite/);
});

test("share-side pair API commands are wired with a 0600 token store", () => {
  const pair = read("core/src/pair.rs");
  for (const token of ["tskey-api-", "capture_timeout_stdin", "device-invites", "inviteUrl", "pub fn share", "pub fn list_invites", "pub fn revoke", "pub fn set_token"]) {
    assert.ok(pair.includes(token), `pair.rs missing ${token}`);
  }
  assert.doesNotMatch(pair, /-u\b|Authorization: Bearer \{tok\}.*args/);
  const daemon = read("core/src/daemon.rs");
  for (const token of ['"pair-share"', '"pair-share-open"', '"pair-invites"', '"pair-revoke"', '"pair-token-set"', "open_login_page"]) {
    assert.ok(daemon.includes(token), `daemon missing ${token}`);
  }
  const status = read("core/src/status.rs");
  assert.match(status, /"pair": \{/);
  assert.match(status, /tokenReady/);
  const util = read("core/src/util.rs");
  assert.match(util, /fn capture_timeout_stdin/);
});
