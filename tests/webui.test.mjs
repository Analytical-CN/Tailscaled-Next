import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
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
    "adb-grant", "adb-revoke", "adb-grants", "pair-accept",
    "pair-share", "pair-share-open", "pair-invites", "pair-revoke", "pair-token-set",
    "usb-pref", "usb-default",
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
  assert.deepEqual(ok.map((a) => a.id), ["restart", "stop"]);
  assert.equal(ok[1].label, "禁用服务");
  const degraded = logic.secondaryActions({ verdict: "degraded" });
  assert.deepEqual(degraded.map((a) => a.id), ["stop", "refresh"]);
  assert.ok(!degraded.some((a) => a.id === "restart"));
  const login = logic.secondaryActions({ verdict: "needs-login", hint: "login" });
  assert.ok(login.some((a) => a.id === "open-panel"));
  assert.deepEqual(logic.secondaryActions({ verdict: "disabled" }).map((a) => a.id), ["open-panel"]);
  assert.deepEqual(logic.secondaryActions({ verdict: "starting" }).map((a) => a.id), ["stop"]);
  assert.deepEqual(logic.secondaryActions({ verdict: "stopped" }).map((a) => a.id), []);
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
  assert.doesNotMatch(indexHtml, /adb-silent-apply/);
  assert.doesNotMatch(appJs, /adb-silent-apply/);
  assert.match(appJs, /adbSilentDescription\(silentDraft\)/);
  assert.match(appJs, /adbSilentHint\(status\)/);
  assert.match(appJs, /toggle-usb-debug/);
  assert.match(appJs, /void handleAction\("apply-adb-silent"\)/);
  assert.match(appJs, /ro\.adb\.secure=0/);
  assert.match(css, /\.adb-silent-block/);
});

test("auto-login switch is merged into the status page card", () => {
  const page = (id) => {
    const m = indexHtml.match(new RegExp(`<section id="page-${id}"[\\s\\S]*?<\\/section>`));
    assert.ok(m, `missing page-${id}`);
    return m[0];
  };
  const statusPage = page("status");
  const settingsPage = page("settings");
  for (const id of ["auth-badge", "auto-auth", "auth-line", "auth-actions"]) {
    assert.ok(statusPage.includes(`id="${id}"`), `status page should contain #${id}`);
    assert.ok(!settingsPage.includes(`id="${id}"`), `settings page should not contain #${id}`);
  }
  assert.doesNotMatch(indexHtml, /settings-auth-actions/);
  assert.doesNotMatch(appJs, /settings-auth-actions/);
  assert.match(appJs, /authActions\.appendChild\(makeButton\("立即重试自动恢复", "auth-retry"\)\)/);
  assert.match(appJs, /auto\.setAttribute\("aria-checked"/);
  assert.match(css, /\.card-title \.pill \{ margin-left: auto; \}/);
  assert.doesNotMatch(indexHtml, /service-actions/);
  assert.doesNotMatch(appJs, /service-actions/);
  assert.match(settingsPage, /详细诊断与日志/);
});

test("WebUI polls fast while reconnecting and slowly when healthy", () => {
  assert.match(appJs, /const POLL_FAST_MS = 2000;/);
  assert.match(appJs, /const POLL_IDLE_MS = 12000;/);
  assert.match(appJs, /function pollDelayMs\(\)/);
  assert.match(appJs, /status\.verdict === "ok" \|\| status\.verdict === "stopped" \|\| status\.verdict === "disabled"/);
  assert.match(appJs, /\? POLL_IDLE_MS\s*:\s*POLL_FAST_MS/);
  assert.match(appJs, /function schedulePoll\(delay = pollDelayMs\(\)\)/);
  assert.match(appJs, /refreshTimer = window\.setTimeout\(/);
  assert.match(appJs, /window\.clearTimeout\(refreshTimer\)/);
  assert.doesNotMatch(appJs, /window\.setInterval\(/);
  assert.match(appJs, /if \(!busy\) schedulePoll\(\);/);
});

test("ADB page selects the system default USB configuration through UsbDeviceManager", () => {
  const adbPage = (indexHtml.match(/<section id="page-adb"[\s\S]*?<\/section>/) || [""])[0];
  assert.match(adbPage, /id="usb-pref-card"/);
  assert.match(adbPage, /id="usb-pref-badge"/);
  assert.match(adbPage, /id="usb-pref-options"[^>]*role="radiogroup"/);
  for (const [mode, label] of [["none", "仅充电"], ["mtp", "文件传输"], ["ptp", "照片传输"], ["midi", "MIDI"], ["rndis", "网络共享"]]) {
    assert.match(adbPage, new RegExp(`data-usb-pref="${mode}"[^>]*>${label}<`));
  }
  const prefOrder = [...adbPage.matchAll(/data-usb-pref="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(prefOrder, ["none", "ptp", "rndis", "midi", "mtp"]);
  assert.match(adbPage, /id="usb-pref-hint"/);
  assert.match(appJs, /COMMANDS\["usb-pref"\]/);
  assert.match(appJs, /usbDefaultCommand\(usbPrefPending\)/);
  assert.match(appJs, /apply-usb-pref/);
  assert.match(appJs, /usbPrefLabel\(/);
  assert.match(appJs, /tab === "adb"\).*loadUsbPref/);
  assert.match(appJs, /UsbDeviceManager 持久化/);
  assert.match(appJs, /pref\.configured/);
  assert.match(appJs, /充电时自动再应用一次已保存配置/);
  assert.match(appJs, /尚未保存默认配置；充电时不会自动改写 USB 组合/);
  assert.match(indexHtml, /power_supply uevent 自动再应用一次配置/);
  assert.match(css, /\.usb-pref-options\b/);
  assert.equal(logic.usbDefaultCommand("none"), `${logic.NEXTD} usb-default none`);
  assert.equal(logic.usbDefaultCommand("mtp"), `${logic.NEXTD} usb-default mtp`);
  for (const mode of ["ptp", "midi", "rndis"]) assert.equal(logic.usbDefaultCommand(mode), `${logic.NEXTD} usb-default ${mode}`);
  assert.throws(() => logic.usbDefaultCommand("mtp;reboot"));
  assert.throws(() => logic.usbDefaultCommand("ncm"));
  assert.equal(logic.usbPrefLabel("none"), "仅充电");
  assert.equal(logic.usbPrefLabel("mtp"), "文件传输（MTP）");
  assert.equal(logic.usbPrefLabel("rndis"), "USB 网络共享（RNDIS）");
  assert.equal(logic.usbPrefLabel("mtp+adb"), "文件传输（MTP） + USB 调试（ADB）");
});

test("segmented option groups share visible boundaries and readable selected states", () => {
  for (const [id, labels] of [
    ["adb-silent-options", ["关闭", "仅特权（Tailscale）", "一律允许"]],
    ["usb-pref-options", ["仅充电", "照片传输", "网络共享", "MIDI", "文件传输"]],
    ["lan-options", ["自动", "本地优先", "Tailscale"]],
  ]) {
    const block = indexHtml.match(new RegExp(`<div id="${id}"[^>]*class="([^"]*segmented[^"]*)"[^>]*>([\\s\\S]*?)<\\/div>`));
    assert.ok(block, `missing segmented group ${id}`);
    assert.match(block[1], /\bsegmented\b/);
    const order = [...block[2].matchAll(/role="radio"[^>]*>([^<]+)</g)].map((m) => m[1]);
    assert.deepEqual(order, labels);
  }
  assert.match(css, /--seg-line: rgba\(15, 23, 42, 0\.18\)/);
  assert.match(css, /--seg-line: rgba\(255, 255, 255, 0\.18\)/);
  assert.match(css, /--seg-active-fg: #1d4ed8/);
  assert.match(css, /--seg-active-fg: #8fc0ff/);
  assert.match(css, /\.segmented button \{[^}]*background: var\(--card\);[^}]*box-shadow: inset 0 0 0 1px var\(--seg-line\)/);
  assert.match(css, /\.segmented button\[aria-checked="true"\] \{[^}]*background: var\(--accent-soft\);[^}]*color: var\(--seg-active-fg\);[^}]*box-shadow: inset 0 0 0 1\.5px var\(--seg-active-line\)/);
  assert.match(css, /\.segmented button:active:not\(:disabled\)/);
  assert.match(css, /\.segmented button:focus-visible/);
  assert.match(css, /prefers-reduced-motion: reduce[\s\S]*\.segmented button \{ transition: none; \}/);
});

test("ADB has its own page and home shows disable-service beside restart", () => {
  const page = (id) => {
    const m = indexHtml.match(new RegExp(`<section id="page-${id}"[\\s\\S]*?<\\/section>`));
    assert.ok(m, `missing page-${id}`);
    return m[0];
  };
  const adbPage = page("adb");
  const settingsPage = page("settings");
  for (const id of ["adb-debug-card", "adb-usb", "adb-silent-options", "adbd-card", "adbd-keep", "adbd-port", "adbd-connect"]) {
    assert.ok(adbPage.includes(`id="${id}"`), `ADB page should contain #${id}`);
    assert.ok(!settingsPage.includes(`id="${id}"`), `settings page should not contain #${id}`);
  }
  assert.match(indexHtml, /<button type="button" class="tab" data-tab="adb">[\s\S]*?<span>ADB<\/span>/);
  const tabs = [...indexHtml.matchAll(/class="tab(?: active)?" data-tab="(\w+)"/g)].map((m) => m[1]);
  assert.deepEqual(tabs, ["status", "engine", "adb", "settings"]);
  const pages = [...indexHtml.matchAll(/<section id="page-(\w+)" class="page"/g)].map((m) => m[1]);
  assert.deepEqual(pages, ["status", "engine", "adb", "settings"]);
  assert.ok(indexHtml.indexOf('id="page-adb"') < indexHtml.indexOf('id="page-settings"'));
  assert.match(css, /grid-template-columns: repeat\(4, 1fr\)/);
  assert.match(appJs, /function renderAdbPage\(\)/);
  assert.match(appJs, /renderAdbPage\(\);/);
  // service control card removed; disable-service lives on the home/status hero instead
  assert.doesNotMatch(indexHtml, /<h2>服务控制<\/h2>/);
  assert.doesNotMatch(indexHtml, /id="service-actions"/);
  assert.doesNotMatch(indexHtml, />禁用模块</);
  assert.match(appJs, /action === "stop"/);
  assert.match(appJs, /禁用服务会停止 Tailscale 服务并取消开机自启/);
});

test("page section tags stay balanced", () => {
  for (const tag of ["div", "section", "button", "nav", "main", "ol", "dl", "p"]) {
    const open = (indexHtml.match(new RegExp(`<${tag}\\b`, "g")) || []).length;
    const close = (indexHtml.match(new RegExp(`</${tag}>`, "g")) || []).length;
    assert.equal(open, close, `unbalanced <${tag}> tags (${open} open vs ${close} close)`);
  }
  const pages = [...indexHtml.matchAll(/<section id="page-(\w+)" class="page"/g)].map((m) => m[1]);
  assert.deepEqual(pages, ["status", "engine", "adb", "settings"]);
});

test("about card shows a compact bright support entry that opens the WeChat QR sheet", () => {
  const asset = path.join(ROOT, "web/assets/donate-wechat.png");
  assert.ok(fs.existsSync(asset), "missing donate QR asset");
  const buf = fs.readFileSync(asset);
  assert.deepEqual([...buf.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  assert.equal(buf.readUInt32BE(16), 660);
  assert.equal(buf.readUInt32BE(20), 660);
  // 2026-12-25 换新微信商户收款码：从 1308×1781 原图裁出二维码区（556×556 + 四边 52px 白边），与旧图同布局
  assert.equal(crypto.createHash("md5").update(buf).digest("hex"), "8034007390a401f576a0968b1e93c40c");

  const settings = indexHtml.slice(indexHtml.indexOf('id="page-settings"'), indexHtml.indexOf("</main>"));
  assert.doesNotMatch(settings, /id="donate-card"/);
  assert.doesNotMatch(settings, /donate-qr-btn/);
  const aboutStart = settings.indexOf('id="about-card"');
  const supportStart = settings.indexOf('id="support-entry"');
  assert.ok(aboutStart > 0 && supportStart > aboutStart, "support entry should live inside the about card");
  const about = settings.slice(aboutStart);
  assert.match(about, /<button[^>]*class="about-item support-entry"[^>]*id="support-entry"[^>]*data-donate="open"/);
  assert.match(about, /支持开发/);
  assert.match(about, /id="support-sub"/);
  assert.doesNotMatch(about, /<img/);

  assert.match(indexHtml, /id="donate-modal"[^>]*role="dialog"[^>]*aria-modal="true"[^>]*hidden/);
  assert.ok(indexHtml.indexOf('id="donate-modal"') > indexHtml.indexOf("</main>"), "modal should live outside the tab panels");
  assert.match(indexHtml, /class="donate-[^"]*"[^>]*data-donate="close"/);
  assert.match(indexHtml, /id="donate-lead"/);
  assert.match(indexHtml, /id="donate-qr"[^>]*src="\.\/assets\/donate-wechat\.png"[^>]*width="660" height="660"/);
  assert.match(appJs, /\[data-donate\]/);
  assert.match(appJs, /setDonateOpen\(true, DONATE_DEFAULT_LEAD\)/);
  assert.match(appJs, /event\.key !== "Escape"/);
  assert.match(appJs, /document\.body\.style\.overflow/);
  assert.match(css, /\.support-entry\b/);
  assert.match(css, /\.support-icon\b/);
  assert.match(css, /\.donate-sheet\b/);
  assert.match(css, /\.donate-qr-wrap\b/);
  assert.match(css, /\.donate-modal\[hidden\] \{ display: none; \}/);
  assert.match(css, /#07c160/);
});

test("auto-restore counter triggers the support sheet once at five successes", () => {
  assert.match(appJs, /DONATE_PROMPT_COUNT = 5/);
  assert.match(appJs, /DONATE_PROMPT_KEY/);
  assert.match(appJs, /auth\?\.successCount/);
  assert.match(appJs, /count < DONATE_PROMPT_COUNT/);
  assert.match(appJs, /localStorage\.getItem\(DONATE_PROMPT_KEY\)/);
  assert.match(appJs, /localStorage\.setItem\(DONATE_PROMPT_KEY/);
  assert.match(appJs, /Tailscaled Next 已经帮你自动恢复登录 \$\{count\} 次了/);
  assert.match(appJs, /如果它确实帮到了你/);
  assert.match(appJs, /谢谢/);
  assert.match(appJs, /累计 \$\{count\} 次/);
  assert.match(appJs, /已自动恢复登录 \$\{restoreCount\} 次/);
  assert.match(appJs, /maybePromptDonate\(\);/);
  assert.match(appJs, /function maybePromptDonate\(\)/);
});

test("status page lists tailnet peers on the home page with a copy action", () => {
  assert.match(indexHtml, /id="peers-card"/);
  assert.match(indexHtml, /id="peers-list"/);
  assert.match(indexHtml, /id="peers-badge"/);
  assert.match(appJs, /function renderPeers\(/);
  assert.match(appJs, /status\?\.peers/);
  assert.match(appJs, /dataset\.act = "copy-peer"/);
  assert.match(appJs, /if \(act === "copy-peer"\)/);
  // Peer-supplied strings (hostnames, OS names) must be rendered as text,
  // never injected as HTML.
  const fnBody = appJs.slice(appJs.indexOf("function renderPeers("), appJs.indexOf("function renderEnginePage("));
  assert.doesNotMatch(fnBody, /innerHTML/);
  assert.match(fnBody, /textContent = p\.name \|\| p\.host/);
  assert.match(css, /\.peer\.online \.peer-dot/);
});

test("status page shows the coarse diagnosis label from status.diagnosis", () => {
  assert.match(indexHtml, /<dt>诊断<\/dt><dd id="f-diag">/);
  assert.match(appJs, /status\?\.diagnosis/);
  assert.match(appJs, /diagCell\.textContent = diag\?\.label/);
  assert.match(appJs, /diagCell\.title = diag\?\.summary/);
});

test("cross-account ADB card and grant commands are wired", () => {
  assert.match(indexHtml, /id="pair-card"/);
  assert.match(indexHtml, /id="pair-invite-input"/);
  assert.match(indexHtml, /id="adb-grant-options"/);
  assert.match(indexHtml, /id="adb-grants-list"/);
  assert.match(appJs, /pairAcceptCommand/);
  assert.match(appJs, /adbGrantCommand/);
  assert.match(appJs, /adbRevokeCommand/);
  assert.match(appJs, /adbGrantAllowCommand/);
  assert.match(appJs, /"apply-adb-grant"/);
  assert.match(appJs, /"pair-accept"/);
  assert.equal(logic.adbGrantCommand("long"), `${logic.NEXTD} adb-grant long`);
  assert.equal(logic.adbGrantCommand("once"), `${logic.NEXTD} adb-grant once`);
  assert.equal(logic.adbGrantCommand("off"), `${logic.NEXTD} adb-grant off`);
  assert.throws(() => logic.adbGrantCommand("bogus"));
  assert.equal(logic.adbRevokeCommand("0123456789ab"), `${logic.NEXTD} adb-revoke 0123456789ab`);
  assert.throws(() => logic.adbRevokeCommand("not-a-fp"));
  assert.equal(logic.adbGrantAllowCommand("0123456789ab"), `${logic.NEXTD} adb-grant allow 0123456789ab`);
  assert.throws(() => logic.adbGrantAllowCommand("x; rm -rf"));
  assert.equal(logic.adbGrantLabel("once"), "一次");
  assert.equal(logic.adbGrantLabel("off"), "关闭");
  assert.equal(logic.adbGrantLabel("long"), "长期");
  assert.equal(logic.adbGrantStateLabel("pending"), "待连接");
  assert.equal(logic.adbGrantStateLabel("used"), "已失效");
  assert.match(logic.adbGrantDescription("once"), /删除/);
  assert.match(logic.adbGrantDescription("off"), /弹窗/);
});

test("pair-accept input is validated before reaching the shell", () => {
  const url = "https://login.tailscale.com/admin/invite/abc123XYZ";
  assert.equal(logic.pairAcceptCommand(url), `${logic.NEXTD} pair-accept ${url}`);
  assert.equal(logic.pairAcceptCommand("abc123XYZ"), `${logic.NEXTD} pair-accept abc123XYZ`);
  assert.throws(() => logic.pairAcceptCommand(""));
  assert.throws(() => logic.pairAcceptCommand("   "));
  assert.throws(() => logic.pairAcceptCommand("abc; rm -rf /"));
  assert.throws(() => logic.pairAcceptCommand("abc $(id)"));
  assert.throws(() => logic.pairAcceptCommand("abc\ndef"));
});

test("share-side invite controls and token validation are wired", () => {
  assert.match(indexHtml, /id="pair-share-no-token"/);
  assert.match(indexHtml, /id="pair-share-token"/);
  assert.match(indexHtml, /id="pair-share-btn"/);
  assert.match(indexHtml, /id="pair-share-open"/);
  assert.match(indexHtml, /id="pair-invite-url"/);
  assert.match(indexHtml, /id="pair-copy-invite"/);
  assert.match(indexHtml, /id="pair-token-input"/);
  assert.match(appJs, /pairShareCommand/);
  assert.match(appJs, /pairTokenCommand/);
  assert.match(appJs, /pairRevokeCommand/);
  assert.match(appJs, /"copy-invite"/);
  assert.equal(logic.pairShareCommand(""), `${logic.NEXTD} pair-share`);
  assert.equal(logic.pairShareCommand("a.b@example.com"), `${logic.NEXTD} pair-share a.b@example.com`);
  assert.throws(() => logic.pairShareCommand("a;rm@example.com"));
  assert.throws(() => logic.pairShareCommand("not-an-email"));
  const tok = `tskey-api-${"A".repeat(24)}`;
  assert.equal(logic.pairTokenCommand(tok), `${logic.NEXTD} pair-token-set ${tok}`);
  assert.equal(logic.pairTokenCommand("clear"), `${logic.NEXTD} pair-token-set clear`);
  assert.throws(() => logic.pairTokenCommand(""));
  assert.throws(() => logic.pairTokenCommand("tskey-client-abc"));
  assert.throws(() => logic.pairTokenCommand("tskey-api-abc; id"));
  assert.equal(logic.pairRevokeCommand("12347"), `${logic.NEXTD} pair-revoke 12347`);
  assert.throws(() => logic.pairRevokeCommand("12 34"));
  assert.equal(logic.pairInviteStateLabel({ accepted: false }), "待接受");
  assert.equal(logic.pairInviteStateLabel({ accepted: true }), "已接受");
  assert.equal(logic.pairInviteStateLabel({ accepted: true, acceptedBy: "x@y" }), "已接受（x@y）");
});

test("cross-account guide splits roles with step lists and a FAQ", () => {
  assert.match(indexHtml, /id="pair-role"/);
  assert.match(indexHtml, /id="pair-pane-share"/);
  assert.match(indexHtml, /id="pair-pane-accept"/);
  assert.match(indexHtml, /id="pair-faq"/);
  assert.match(indexHtml, /class="pair-steps"/);
  assert.match(indexHtml, /class="pair-faq-list/);
  assert.match(appJs, /function applyPairRole/);
  assert.match(appJs, /data-pair-role/);
  assert.match(appJs, /tsnext\.pairRole/);
  assert.match(css, /#pair-role/);
  assert.match(css, /\.pair-steps/);
});

test("grant-mode warning lives in the grant block with a one-click privileged switch", () => {
  assert.match(indexHtml, /id="adb-grant-warn"/);
  assert.match(indexHtml, /id="adb-grant-switch"/);
  assert.match(indexHtml, /data-act="switch-privileged"/);
  assert.match(appJs, /switch-privileged/);
  assert.match(appJs, /silentAll/);
  assert.match(appJs, /adb-grant-warn/);
  assert.match(css, /\.pair-warn/);
});
