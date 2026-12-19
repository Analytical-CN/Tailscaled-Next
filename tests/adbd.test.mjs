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
