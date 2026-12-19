import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const logic = await import(path.join(ROOT, "web/assets/logic.js"));
const appJs = fs.readFileSync(path.join(ROOT, "web/assets/app.js"), "utf8");
const indexHtml = fs.readFileSync(path.join(ROOT, "web/index.html"), "utf8");
const css = fs.readFileSync(path.join(ROOT, "web/assets/style.css"), "utf8");

test("command whitelist is fixed and rooted at nextd", () => {
  const expected = [
    "status", "restart", "start", "stop", "enable", "disable",
    "web-ensure", "web-restart", "auth-open", "auth-url", "auth-retry",
    "auto-auth-on", "auto-auth-off", "adbd-on", "adbd-off", "adbd-port",
    "adb-usb-on", "adb-usb-off", "adb-silent",
    "lan-auto", "lan-local", "lan-tailscale",
    "engine-status", "engine-check", "engine-prepare", "engine-apply", "engine-reset",
    "diagnostics", "logs",
  ];
  assert.deepEqual(Object.keys(logic.COMMANDS).sort(), expected.sort());
  for (const value of Object.values(logic.COMMANDS)) {
    assert.ok(value.startsWith(logic.NEXTD + " "), value);
  }
});

test("every COMMANDS key used by app.js exists", () => {
  const used = [...appJs.matchAll(/COMMANDS(?:\.([a-z-]+)|\[\s*"([a-z-]+)"\s*\])/g)]
    .map((m) => m[1] || m[2]);
  const dynamic = new Set(["command", "action"]);
  for (const key of used) {
    if (dynamic.has(key)) continue;
    assert.ok(Object.hasOwn(logic.COMMANDS, key), `unknown command ${key}`);
  }
  for (const key of ["command", "action"]) {
    assert.ok(Object.hasOwn(logic.COMMANDS, key) === false);
  }
});

test("verdict tone and primary action mapping", () => {
  assert.equal(logic.toneForVerdict("ok"), "ok");
  assert.equal(logic.toneForVerdict("stopped"), "idle");
  assert.equal(logic.toneForVerdict("needs-login"), "warn");
  assert.equal(logic.toneForVerdict("daemon-down"), "bad");
  assert.equal(logic.toneForVerdict("starting"), "accent");
  assert.equal(logic.primaryAction({ verdict: "disabled" }).id, "enable");
  assert.equal(logic.primaryAction({ verdict: "stopped" }).id, "start");
  assert.equal(logic.primaryAction({ verdict: "ok" }).id, "open-panel");
  assert.equal(logic.primaryAction({ verdict: "needs-login", hint: "login" }).id, "auth-open");
  assert.equal(logic.primaryAction({ verdict: "daemon-down" }).id, "restart");
});

test("secondary actions stay context aware", () => {
  const ok = logic.secondaryActions({ verdict: "ok" });
  assert.deepEqual(ok.map((a) => a.id), ["restart"]);
  const login = logic.secondaryActions({ verdict: "needs-login", hint: "login" });
  assert.ok(login.some((a) => a.id === "open-panel"));
  assert.deepEqual(logic.secondaryActions({ verdict: "disabled" }).map((a) => a.id), ["open-panel"]);
  assert.equal(logic.secondaryActions({ verdict: "starting" })[0].id, "restart");
});

test("auth summary reflects helper and daemon states", () => {
  assert.equal(logic.authSummary({ auth: { enabled: false } }).tone, "idle");
  assert.equal(logic.authSummary({ auth: { enabled: true, helperInstalled: false } }).tone, "bad");
  assert.equal(logic.authSummary({ auth: { enabled: true, helperInstalled: true, state: "attempting" } }).tone, "warn");
  assert.equal(logic.authSummary({ auth: { enabled: true, helperInstalled: true, state: "failed" } }).tone, "bad");
  assert.equal(logic.authSummary({ auth: { enabled: true, helperInstalled: true, state: "idle", lastSuccessAt: 12 } }).tone, "ok");
});

test("status parsing validates schema", () => {
  assert.equal(logic.parseStatus(null), null);
  assert.equal(logic.parseStatus({ schemaVersion: 2, verdict: "ok", title: "x" }), null);
  assert.equal(logic.parseStatus({ schemaVersion: 3, verdict: "ok", title: "运行正常" }).verdict, "ok");
});

test("expiry and LAN labels", () => {
  assert.equal(logic.expiryText({ keyExpiryDays: 139 }), "剩余 139 天");
  assert.equal(logic.expiryText({ keyExpiryDays: 0 }), "今天到期");
  assert.equal(logic.expiryText({ keyExpiryDays: -2 }), "已过期 2 天");
  assert.equal(logic.lanLabel("local"), "本地优先");
  assert.equal(logic.lanLabel("whatever"), "自动");
  assert.match(logic.lanDescription("tailscale"), /Tailscale/);
});

test("webui is offline, self-contained, and theme-aware", () => {
  assert.match(indexHtml, /<meta name="color-scheme" content="light dark">/);
  assert.match(indexHtml, /<meta name="viewport"[^>]*viewport-fit=cover/);
  assert.doesNotMatch(indexHtml, /https?:\/\/[^"']+\.(js|css)/);
  assert.match(css, /prefers-color-scheme: dark/);
  assert.match(css, /prefers-reduced-motion: reduce/);
  assert.match(css, /safe-area-inset-bottom/);
  assert.doesNotMatch(css, /backdrop-filter|filter:\s*blur/);
  assert.match(appJs, /visibilitychange/);
  assert.match(appJs, /localStorage\.setItem/);
  assert.match(appJs, /ksu\.exec/);
});

test("webui source files stay small for quick first paint", () => {
  for (const file of ["web/index.html", "web/assets/app.js", "web/assets/logic.js", "web/assets/style.css"]) {
    const size = fs.statSync(path.join(ROOT, file)).size;
    assert.ok(size < 60_000, `${file} is ${size} bytes`);
  }
});


test("brand header shows version, author and Rust badge; about card reuses the top-left mark", () => {
  assert.match(indexHtml, /class="brand-row"/);
  assert.match(indexHtml, /id="version" class="version"/);
  assert.match(indexHtml, /class="badge-rust"[^>]*>Rust</);
  assert.match(indexHtml, /作者 <b>Analytical_CN<\/b>/);
  assert.match(indexHtml, /id="about-card"/);
  assert.match(indexHtml, /class="about-hero"/);
  assert.match(indexHtml, /class="about-logo"/);
  assert.match(indexHtml, /AGPL-3\.0/);
  assert.match(indexHtml, /github\.com\/Analytical-CN\/Tailscaled-Next/);
  assert.doesNotMatch(indexHtml, /hev-socks5-tunnel/);
  assert.match(indexHtml, /TUN→SOCKS5/);
  const topbarSvg = indexHtml.match(/class="brand-mark"[\s\S]*?<svg([\s\S]*?)<\/svg>/)?.[1] || "";
  const aboutSvg = indexHtml.match(/class="about-logo"[\s\S]*?<svg([\s\S]*?)<\/svg>/)?.[1] || "";
  assert.ok(topbarSvg.length > 50 && aboutSvg.length > 50);
  const path = (s) => (s.match(/d="[^"]+"/g) || []).join("|");
  assert.equal(path(aboutSvg), path(topbarSvg));
  assert.match(appJs, /Tailscaled-Next/);
  assert.match(appJs, /about-card/);
});

test("adbd helpers summarize state and build safe commands", () => {
  assert.equal(logic.adbdSummary({}).tone, "idle");
  assert.equal(logic.adbdSummary({ adbd: { enabled: false, listening: true } }).tone, "idle");
  const listening = logic.adbdSummary({ adbd: { enabled: true, listening: true, port: 5354 } });
  assert.equal(listening.tone, "ok");
  assert.match(listening.text, /5354/);
  assert.equal(logic.adbdSummary({ adbd: { enabled: true, listening: false, state: "failed" } }).tone, "bad");
  assert.equal(logic.adbdSummary({ adbd: { enabled: true, listening: false, state: "starting" } }).tone, "warn");
  assert.equal(logic.adbdConnectCommand({ ipv4: "100.115.103.14", adbd: { enabled: true, port: 5354 } }), "adb connect 100.115.103.14:5354");
  assert.equal(logic.adbdConnectCommand({ ipv4: "100.115.103.14", adbd: { enabled: false, port: 5354 } }), "");
  assert.equal(logic.adbdConnectCommand({ ipv4: "", adbd: { enabled: true, port: 5354 } }), "");
  assert.equal(logic.adbdPortCommand(" 5354 "), `${logic.NEXTD} adbd-port 5354`);
  assert.throws(() => logic.adbdPortCommand("80"));
  assert.throws(() => logic.adbdPortCommand("65536"));
  assert.throws(() => logic.adbdPortCommand("05354"));
  assert.throws(() => logic.adbdPortCommand("5354;reboot"));
  assert.throws(() => logic.adbdPortCommand(""));
  assert.equal(logic.adbdSummary({ adbd: { usbDebugging: false, enabled: true, listening: false } }).tone, "idle");
  assert.match(logic.adbdSummary({ adbd: { usbDebugging: false, enabled: true, listening: false } }).text, /USB 调试已关闭/);
  assert.equal(logic.adbdConnectCommand({ ipv4: "100.115.103.14", adbd: { usbDebugging: false, enabled: true, port: 5354 } }), "");
  assert.match(logic.adbdSummary({ adbd: { enabled: true, listening: true, port: 5354, silent: "privileged", silentActive: true } }).text, /仅特权/);
});

test("three-state silent adb helpers are pure and safe", () => {
  assert.equal(logic.adbSilentLabel("off"), "关闭");
  assert.match(logic.adbSilentLabel("privileged"), /仅特权/);
  assert.match(logic.adbSilentLabel("all"), /一律允许/);
  assert.match(logic.adbSilentDescription("privileged"), /Tailscale/);
  assert.match(logic.adbSilentDescription("all"), /ro\.adb\.secure=0/);
  assert.equal(logic.adbSilentCommand("off"), `${logic.NEXTD} adb-silent off`);
  assert.equal(logic.adbSilentCommand("privileged"), `${logic.NEXTD} adb-silent privileged`);
  assert.equal(logic.adbSilentCommand("all"), `${logic.NEXTD} adb-silent all`);
  assert.throws(() => logic.adbSilentCommand("all;reboot"));
  assert.match(logic.adbSilentHint({ adbd: { usbDebugging: true, silent: "privileged", silentActive: true, port: 5354, backendPort: 5355, autoAuthorized: 2, lastAutoHost: "pc@test" } }), /已自动授权 2 个 Tailscale 密钥/);
  assert.match(logic.adbSilentHint({ adbd: { usbDebugging: false, silent: "all" } }), /重新开启 USB 调试后生效/);
  assert.match(logic.adbSilentHint({ adbd: { usbDebugging: true, silent: "all", silentActive: true } }), /ro\.adb\.secure=0/);
  assert.match(logic.adbSilentHint({ adbd: { usbDebugging: true, silent: "privileged", silentActive: false, policyError: "boom" } }), /boom/);
});

test("settings page has the adbd maintenance card wired to the new commands", () => {
  assert.match(indexHtml, /id="adbd-card"/);
  assert.match(indexHtml, /id="adbd-keep"[^>]*role="switch"/);
  assert.match(indexHtml, /id="adbd-port"[^>]*min="1024"[^>]*max="65535"/);
  assert.match(indexHtml, /id="adbd-port-apply"/);
  assert.match(indexHtml, /id="adbd-connect"[^>]*hidden/);
  assert.match(indexHtml, /data-act="copy-adbd"/);
  assert.match(appJs, /adbdSummary\(status\)/);
  assert.match(appJs, /adbdConnectCommand\(status\)/);
  assert.match(appJs, /COMMANDS\[command\], 12000/);
  assert.match(css, /\.adbd-row/);
});

test("settings page has USB debugging master switch and three-state silent selector", () => {
  assert.match(indexHtml, /id="adb-debug-card"/);
  assert.match(indexHtml, /id="adb-usb"[^>]*role="switch"/);
  assert.match(indexHtml, /id="adb-silent-options"[^>]*role="radiogroup"/);
  for (const [mode, label] of [["off", "关闭"], ["privileged", "仅特权（Tailscale）"], ["all", "一律允许"]]) {
    assert.match(indexHtml, new RegExp(`data-silent="${mode}"[^>]*>${label}<`));
  }
  assert.match(indexHtml, /id="adb-silent-apply"/);
  assert.match(appJs, /adbSilentDescription\(silentDraft\)/);
  assert.match(appJs, /adbSilentHint\(status\)/);
  assert.match(appJs, /toggle-usb-debug/);
  assert.match(appJs, /apply-adb-silent/);
  assert.match(appJs, /ro\.adb\.secure=0/);
  assert.match(css, /\.adb-silent-block/);
});

test("engine page owns auto-login, service control and diagnostics cards", () => {
  const page = (id) => {
    const m = indexHtml.match(new RegExp(`<section id="page-${id}"[\\s\\S]*?<\\/section>`));
    assert.ok(m, `missing page-${id}`);
    return m[0];
  };
  const statusPage = page("status");
  const enginePage = page("engine");
  const settingsPage = page("settings");
  for (const id of ["auto-auth", "auth-badge", "auth-line", "auth-actions", "service-actions", "load-diag", "load-logs", "diag-output"]) {
    assert.ok(enginePage.includes(`id="${id}"`), `engine page should contain #${id}`);
    assert.ok(!statusPage.includes(`id="${id}"`), `status page should not contain #${id}`);
    assert.ok(!settingsPage.includes(`id="${id}"`), `settings page should not contain #${id}`);
  }
  assert.match(enginePage, /<h2>自动恢复登录<\/h2>/);
  assert.match(enginePage, /<h2>服务控制<\/h2>/);
  assert.match(enginePage, /<h2>详细诊断与日志<\/h2>/);
  assert.doesNotMatch(indexHtml, /settings-auth-actions/);
  assert.doesNotMatch(appJs, /settings-auth-actions/);
  assert.match(appJs, /function renderEngineOps\(\)/);
  assert.match(appJs, /renderEngineOps\(\);/);
  // status page keeps connection overview only; settings keeps preferences
  assert.match(statusPage, /连接信息/);
  assert.match(settingsPage, /局域网访问模式/);
  assert.match(settingsPage, /id="adb-debug-card"/);
  assert.match(settingsPage, /id="adbd-card"/);
});
