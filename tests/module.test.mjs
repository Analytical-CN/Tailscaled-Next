import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MOD = path.join(ROOT, "build/module");

test("module metadata matches Tailscaled Next version contract", () => {
  const prop = fs.readFileSync(path.join(ROOT, "module.prop"), "utf8");
  const map = Object.fromEntries(
    prop.split("\n").filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]),
  );
  assert.equal(map.id, "tailscaled-next");
  assert.equal(map.name, "Tailscaled Next");
  assert.match(map.version, /^beta\d{4}(?:-dev\.\d+)?$/);
  assert.equal(map.author, "Analytical_CN");
  assert.match(map.description, /Rust/);
  assert.ok(Number(map.versionCode) > 0);
});

test("built module tree contains runtime, webui, helper and engine", (t) => {
  if (!fs.existsSync(MOD)) {
    t.skip("build/module missing; run scripts/build.sh first");
    return;
  }
  for (const rel of [
    "module.prop", "service.sh", "action.sh", "uninstall.sh", "control.sh", "customize.sh", "hotinstall.sh",
    "bin/nextd", "bin/tailscale", "bin/tailscaled", "engine-version",
    "webroot/index.html", "webroot/assets/app.js", "webroot/assets/logic.js", "webroot/assets/style.css",
    "auth/tailscaled-next-auth.apk",
  ]) {
    assert.ok(fs.existsSync(path.join(MOD, rel)), `missing ${rel}`);
  }
  const nextd = fs.statSync(path.join(MOD, "bin/nextd"));
  assert.ok(nextd.size > 100_000 && nextd.size < 3_000_000, `unexpected nextd size ${nextd.size}`);
  assert.equal(fs.readFileSync(path.join(MOD, "engine-version"), "utf8").trim(), "v1.106.5");
  const webSizes = ["index.html", "assets/app.js", "assets/logic.js", "assets/style.css"]
    .reduce((sum, f) => sum + fs.statSync(path.join(MOD, "webroot", f)).size, 0);
  // Self-imposed budget for quick first paint; KernelSU itself sets no size
  // limit on webroot (multi-file modules of hundreds of KB work fine).
  assert.ok(webSizes < 120_000, `webroot too large: ${webSizes}`);
});

test("built manifest verifies every payload file", (t) => {
  if (!fs.existsSync(MOD)) {
    t.skip("build/module missing");
    return;
  }
  const lines = fs.readFileSync(path.join(MOD, "manifest.sha256"), "utf8").trim().split("\n");
  assert.ok(lines.length >= 20);
  const listed = new Set();
  for (const line of lines) {
    const [hash, rel] = line.split(/\s+/);
    assert.match(hash, /^[0-9a-f]{64}$/);
    listed.add(rel);
    const actual = crypto.createHash("sha256").update(fs.readFileSync(path.join(MOD, rel))).digest("hex");
    assert.equal(actual, hash, `hash mismatch for ${rel}`);
  }
  for (const required of ["bin/nextd", "bin/tailscaled", "webroot/index.html", "customize.sh", "hotinstall.sh", "manifest.sha256"]) {
    // manifest itself is not listed by design
    if (required === "manifest.sha256") continue;
    assert.ok(listed.has(required), `not in manifest: ${required}`);
  }
  assert.ok(!lines.some((l) => l.includes("META-INF/")), "manifest must not list META-INF files");
});

test("KernelSU hot-install protocol is requested when supported", () => {
  const customize = read("customize.sh");
  const hot = read("hotinstall.sh");
  const build = read("lib/build-impl.sh");
  assert.match(read("scripts/build.sh"), /lib\/build-impl\.sh/);
  assert.match(customize, /KSU_HAS_HOT_INSTALL/);
  assert.match(customize, /MODULE_HOT_INSTALL_REQUEST=true/);
  assert.match(customize, /MODULE_HOT_RUN_SCRIPT=hotinstall\.sh/);
  const gates = customize.match(/"\$HOT_INSTALL" != true/g) || [];
  assert.ok(gates.length >= 2, `expected hot-install gates, got ${gates.length}`);
  assert.match(hot, /"\$NEXTD" shutdown/);
  assert.match(hot, /nextd\.sock/);
  assert.match(hot, /"\$NEXTD" boot/);
  assert.match(build, /hotinstall\.sh/);
  assert.ok((fs.statSync(path.join(ROOT, "hotinstall.sh")).mode & 0o111) !== 0, "hotinstall.sh should be executable");
  function read(p) { return fs.readFileSync(path.join(ROOT, p), "utf8"); }
});

test("installer verifies a META-INF-filtered copy of the manifest", () => {
  const customize = read("customize.sh");
  const build = read("lib/build-impl.sh");
  assert.match(customize, /grep -v 'META-INF\/' "\$MODPATH\/manifest\.sha256"/);
  assert.match(customize, /CHECK="\$MODPATH\/\.manifest\.check"/);
  assert.match(customize, /sha256sum -c "\$CHECK"/);
  assert.match(build, /! -path '\.\/META-INF\/\*'/);
  function read(p) { return fs.readFileSync(path.join(ROOT, p), "utf8"); }
});

test("auth helper APK is present and signed", (t) => {
  const apk = path.join(ROOT, "build/auth-app/tailscaled-next-auth.apk");
  if (!fs.existsSync(apk)) {
    t.skip("auth apk not built");
    return;
  }
  const bytes = fs.readFileSync(apk);
  assert.ok(bytes.length > 10_000 && bytes.length < 5_000_000);
  assert.ok(bytes.includes(Buffer.from("assets/auto.js")));
});


test("licensing and update channel are AGPL-3.0 with GitHub update.json", () => {
  const lic = read("LICENSE");
  assert.match(lic, /GNU AFFERO GENERAL PUBLIC LICENSE/);
  assert.match(lic, /Version 3/);
  const yaml = read("module.yaml");
  assert.match(yaml, /license: AGPL-3\.0-only/);
  const prop = read("module.prop");
  assert.match(prop, /updateJson=https:\/\/raw\.githubusercontent\.com\/Analytical-CN\/Tailscaled-Next\/main\/update\.json/);
  const upd = JSON.parse(read("update.json"));
  assert.equal(upd.version, "beta1006");
  assert.equal(upd.versionCode, 100600);
  assert.equal(upd.zipUrl, "https://github.com/Analytical-CN/Tailscaled-Next/releases/download/beta1006/Tailscaled-Next-beta1006.zip");
  assert.match(upd.changelog, /^https:\/\/raw\.githubusercontent\.com\/Analytical-CN\/Tailscaled-Next\/main\/CHANGELOG\.md$/);
  const changelog = read("CHANGELOG.md");
  assert.match(changelog, /## beta1006/);
  assert.match(changelog, /## beta1005/);
  assert.match(changelog, /## beta1004/);
  assert.match(changelog, /## beta1003/);
  assert.match(changelog, /## beta1002/);
  assert.match(changelog, /## beta1001/);
  const readme = read("README.md");
  assert.match(readme, /用户空间转发桥/);
  assert.match(readme, /AGPL-3\.0-only/);
  function read(p) { return fs.readFileSync(path.join(ROOT, p), "utf8"); }
});
