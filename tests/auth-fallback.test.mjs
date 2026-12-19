import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => fs.readFileSync(path.join(ROOT, p), "utf8");

test("silent auth supports microsoft, google and github but not apple", () => {
  const auto = read("auth-app/assets/auto.js");
  const service = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/SilentAuthService.java");
  const receiver = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/AuthReceiver.java");
  const config = read("core/src/config.rs");
  const daemon = read("core/src/daemon.rs");
  assert.match(auto, /patterns\s*=\s*\{\s*microsoft:\s*\/microsoft\/i,\s*google:\s*\/google\/i,\s*github:\s*\/github\/i\s*\}/);
  assert.doesNotMatch(auto, /apple\s*:/i);
  assert.match(auto, /hasCredentialPrompt/);
  assert.match(auto, /needs-credentials/);
  assert.match(auto, /data-identifier/);
  assert.match(service, /DEFAULT_PROVIDERS = \{"microsoft", "google", "github"\}/);
  assert.match(service, /providerIndex \+ 1 < providers\.size\(\)/);
  assert.match(receiver, /getStringExtra\("providers"\)/);
  assert.match(config, /ALLOWED_PROVIDERS: \[&str; 3\] = \["microsoft", "google", "github"\]/);
  const allowedLine = config.split("\n").find((l) => l.includes("ALLOWED_PROVIDERS"));
  assert.ok(allowedLine && !allowedLine.includes("apple"));
  assert.match(daemon, /"--es", "providers"/);
});

test("visible helper copy uses generic login wording", () => {
  const activity = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/LoginActivity.java");
  const strings = read("auth-app/res/values/strings.xml");
  const index = read("web/index.html");
  assert.match(activity, /完成登录后将自动返回/);
  assert.match(activity, /登录一次，保存会话以便以后自动恢复/);
  assert.doesNotMatch(activity, /完成 Microsoft 登录/);
  assert.match(strings, /Tailscaled Next 登录助手/);
  assert.doesNotMatch(index, /完成一次 Microsoft 登录/);
});

test("android resolv.conf health warning is benign and self-healed", () => {
  const status = read("core/src/status.rs");
  const daemon = read("core/src/daemon.rs");
  assert.match(status, /fn health_is_benign/);
  assert.match(status, /resolv\.conf/);
  assert.match(status, /fetch the dns configuration/);
  assert.match(status, /effective_health/);
  assert.match(daemon, /fn heal_dns_prefs/);
  assert.match(daemon, /--accept-dns=false/);
});
